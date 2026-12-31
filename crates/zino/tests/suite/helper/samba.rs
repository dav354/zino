//! Changes to Zino's Samba shares.

use super::shares::{MEDIA, datasets, grants, host, ran, send};
use super::*;
use zino_core::dataset;
use zino_core::share::{
    Access, OWN_SHARES, Reading, SmbChanges, SmbPlan, SmbShare, effective, key, write_shares,
};
use zino_helper::ShareOp;

fn share(name: &str, path: &str, write: bool) -> SmbShare {
    SmbShare {
        name: name.into(),
        path: path.into(),
        accounts: vec![Access {
            who: "anna".into(),
            write,
        }],
        ..SmbShare::default()
    }
}

/// A host whose Samba offers these shares of Zino.
fn samba(own: &[SmbShare]) -> Fake {
    let root = host(&[]);
    root.exports.lock().unwrap().files.smbd_runs = true;
    root.samba.lock().unwrap().own = (!own.is_empty()).then(|| write_shares(own));
    root
}

fn plan(root: &Fake, changes: &[(&str, Option<SmbShare>)]) -> SmbPlan {
    let changes = changes.iter().cloned();
    let changes: SmbChanges = changes.map(|(name, share)| (key(name), share)).collect();
    let native = dataset::sharing(root.reading(&Query::Sharing).capture()).unwrap();
    let samba = root.samba.lock().unwrap();
    let mut files = root.exports.lock().unwrap().files.clone();
    files.own_shares = Ok(samba.own.clone().unwrap_or_default());
    let reading = Reading {
        files: &files,
        datasets: &datasets(root),
        native: &native,
    };
    let configuration = effective(samba.read().capture());
    let configuration = configuration.as_deref().map_err(|error| *error);
    SmbPlan::inspect(&reading, configuration, &changes).unwrap()
}

async fn apply(root: &Fake, plan: &SmbPlan) -> Response {
    send(root, &grants(), false, ShareOp::Samba(plan.clone())).await
}

fn own(root: &Fake) -> Option<String> {
    root.samba.lock().unwrap().own.clone()
}

#[tokio::test]
async fn a_share_is_tried_then_written_loaded_and_its_clients_leave() {
    let root = samba(&[]);
    let media = share("Media", MEDIA, false);
    let created = plan(&root, &[("Media", Some(media.clone()))]);
    let answer = apply(&root, &created).await;
    assert_eq!((answer.reason, answer.payload), (None, Payload::None));
    assert_eq!(ran(&root), ["try", "replace", "load"]);
    assert_eq!(own(&root), Some(write_shares(std::slice::from_ref(&media))));
    assert!(
        root.samba.lock().unwrap().closed.is_empty(),
        "nobody knew it"
    );

    // A share that stays as it is keeps its clients.
    let photos = share("photos", MEDIA, true);
    let changed = plan(
        &root,
        &[
            ("media", Some(share("Media", MEDIA, true))),
            ("photos", Some(photos.clone())),
        ],
    );
    assert!(apply(&root, &changed).await.ok());
    assert_eq!(root.samba.lock().unwrap().closed, ["Media"]);
    let removed = plan(&root, &[("media", None)]);
    assert!(apply(&root, &removed).await.ok());
    assert_eq!(own(&root), Some(write_shares(&[photos])));
    assert_eq!(root.samba.lock().unwrap().closed, ["Media", "Media"]);

    // A stopped server reads the file when it starts.
    let root = samba(&[]);
    root.exports.lock().unwrap().files.smbd_runs = false;
    let created = plan(&root, &[("Media", Some(media))]);
    assert!(apply(&root, &created).await.ok());
    assert_eq!(ran(&root), ["try", "replace"]);
}

#[tokio::test]
async fn an_unusable_configuration_replaces_nothing() {
    let root = samba(&[]);
    let wanted = plan(&root, &[("media", Some(share("media", MEDIA, true)))]);
    root.samba.lock().unwrap().rejects = Some("[media]");
    let answer = apply(&root, &wanted).await;
    assert_eq!(answer.reason, Some(Reason::SharesRefused));
    assert!(matches!(&answer.payload, Payload::Refused(why) if why.len() == 1));
    assert_eq!((ran(&root), own(&root)), (vec!["try".to_owned()], None));

    // A line after the include would land in the last share of the file.
    let root = samba(&[]);
    let wanted = plan(&root, &[("media", Some(share("media", MEDIA, true)))]);
    root.samba.lock().unwrap().main += "\tworkgroup = HOME\n";
    let answer = apply(&root, &wanted).await;
    assert_eq!(answer.reason, Some(Reason::SharesRefused));
    let Payload::Refused(why) = answer.payload else {
        panic!("expected the reasons")
    };
    assert_eq!(why[0], "media");
    assert!(why[1].starts_with("[global]"), "{why:?}");
    assert_eq!(own(&root), None);
}

#[tokio::test]
async fn a_failed_load_brings_the_former_shares_back_or_says_so() {
    let old = share("media", MEDIA, false);
    for (loads, writable, reason) in [
        (0, true, Reason::SharesNotRestored),
        (usize::MAX, false, Reason::SharesRefused),
    ] {
        let root = samba(std::slice::from_ref(&old));
        let wanted = plan(&root, &[("media", Some(share("media", MEDIA, true)))]);
        {
            let mut samba = root.samba.lock().unwrap();
            (samba.loads, samba.writable) = (loads, writable);
        }
        let answer = apply(&root, &wanted).await;
        assert_eq!(answer.reason, Some(reason));
        assert!(matches!(answer.payload, Payload::Refused(_)));
        assert_eq!(own(&root), Some(write_shares(std::slice::from_ref(&old))));
    }
}

#[tokio::test]
async fn samba_shares_follow_the_grant_and_the_reviewed_state() {
    let root = samba(&[]);
    let op = ShareOp::Samba(plan(&root, &[("media", Some(share("media", MEDIA, true)))]));
    let photos = Grant {
        name: "tank/media/photos".into(),
        guid: "8299729217290187709".into(),
        ..media()
    };
    for (grants, read_only, reason) in [
        (granted(Some(&media())), false, Reason::SharesNotGranted),
        (grants(), true, Reason::ReadOnly),
        (
            granted(Some(&photos)).with_shares(true),
            false,
            Reason::NotGranted,
        ),
    ] {
        let answer = send(&root, &grants, read_only, op.clone()).await;
        assert_eq!(answer.reason, Some(reason));
    }
    type Meanwhile = fn(&mut common::samba::Samba);
    let cases: [(Meanwhile, Reason); 5] = [
        // Another share of Zino, with which the same change would still work.
        (
            |samba| samba.own = Some(write_shares(&[share("other", MEDIA, false)])),
            Reason::Stale,
        ),
        (|samba| samba.own = Some("[media]\n".into()), Reason::Stale),
        (
            |samba| samba.main += "\n[Media]\n\tpath = /srv\n",
            Reason::Stale,
        ),
        (
            |samba| samba.main = samba.main.replace(OWN_SHARES, "/x"),
            Reason::Stale,
        ),
        (|samba| samba.rejects = Some(""), Reason::StatusFailed),
    ];
    for (meanwhile, reason) in cases {
        *root.samba.lock().unwrap() = common::samba::Samba::new(common::samba::INCLUDING);
        meanwhile(&mut root.samba.lock().unwrap());
        assert_eq!(
            send(&root, &grants(), false, op.clone()).await.reason,
            Some(reason)
        );
    }
    assert!(root.commands().is_empty());
}
