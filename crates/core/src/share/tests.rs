use super::*;
use crate::dataset::{Property, Source};

fn filesystem(at: &str, mounted: bool) -> Dataset {
    Dataset {
        guid: 1,
        used_bytes: 0,
        available_bytes: 0,
        referenced_bytes: 0,
        kind: DatasetKind::Filesystem {
            mounted,
            mountpoint: Property {
                value: at.into(),
                source: Source::Default,
            },
        },
    }
}

fn saved(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let files = files.iter();
    files.map(|(p, t)| ((*p).into(), (*t).into())).collect()
}

fn access(share: &Share) -> Vec<(&str, bool)> {
    let access = share.access.iter();
    access.map(|a| (a.who.as_str(), a.write)).collect()
}

/// As the Debian guest with nfs-utils 2.8.3 wrote them on 2026-12-24.
const ETAB: &str = "\
/srv/media\t10.20.0.0/24(ro,sync,wdelay,hide,nocrossmnt,secure,root_squash,no_all_squash,no_subtree_check,secure_locks,acl,no_pnfs,mountpoint,anonuid=65534,anongid=65534,sec=sys,ro,secure,root_squash,no_all_squash)
/srv/media\t10.99.0.0/16(rw,sync,wdelay,hide,nocrossmnt,secure,root_squash,no_all_squash,no_subtree_check,secure_locks,acl,no_pnfs,mountpoint,anonuid=65534,anongid=65534,sec=sys,rw,secure,root_squash,no_all_squash)
/srv/with\\040space\t*(ro,sync,wdelay,hide,nocrossmnt,secure,root_squash,no_all_squash,no_subtree_check,secure_locks,acl,no_pnfs,anonuid=65534,anongid=65534,sec=sys,ro,secure,root_squash,no_all_squash)
";
const MEDIA: &str = "/srv/media 10.20.0.0/24(ro,sync,no_subtree_check,mountpoint) 10.99.0.0/16(rw,sync,no_subtree_check,mountpoint)\n";

#[test]
fn exports_are_compared_with_what_the_server_offers() {
    let files = saved(&[
        (
            EXPORTS,
            "# mine\n\"/srv/with space\" *(ro) # all\n\nsrv/relative *(ro)\n",
        ),
        (OWN_EXPORTS, MEDIA),
    ]);
    let shares = nfs::shares(&files, ETAB);
    let [space, media] = &shares[..] else {
        panic!("{shares:?}")
    };
    assert_eq!(
        (space.origin, space.state),
        (Origin::External, State::Active)
    );
    assert_eq!(
        (space.path.as_str(), space.guarded),
        ("/srv/with space", false)
    );
    assert_eq!(
        (media.origin, media.state),
        (Origin::Managed, State::Active)
    );
    assert!(media.guarded);
    assert_eq!(
        access(media),
        [("10.20.0.0/24", false), ("10.99.0.0/16", true)]
    );
}

#[test]
fn an_export_that_is_only_saved_or_only_in_use_says_so() {
    let changed = MEDIA.replace("(ro", "(rw");
    for text in [
        changed.as_str(),
        "/srv/media 10.20.0.0/24(ro,mp) 10.1.1.1(ro,mp)\n",
    ] {
        let shares = nfs::shares(&saved(&[(EXPORTS, text)]), ETAB);
        assert_eq!(shares[0].state, State::Inactive, "{text}");
    }
    let shares = nfs::shares(&[], ETAB);
    assert_eq!(shares.len(), 3);
    assert!(
        shares
            .iter()
            .all(|s| s.state == State::Unsaved && s.file.is_none())
    );
}

#[test]
fn every_way_to_write_an_export_is_understood() {
    let text = "/a -rw,async one two(ro) \\\n  @team(no_root_squash,sec=krb5:krb5p)\n/b\n/c (rw)\n";
    let shares = nfs::shares(&saved(&[(EXPORTS, text)]), "");
    assert_eq!(
        access(&shares[0]),
        [("one", true), ("two", false), ("@team", true)]
    );
    assert_eq!(access(&shares[1]), [("*", false)]);
    assert_eq!(access(&shares[2]), [("*", true)]);
    // The server lists the full name of a host.
    let shares = nfs::shares(
        &saved(&[(EXPORTS, "/a nas(ro)\n")]),
        "/a\tnas.lan(ro,sync)\n",
    );
    assert_eq!((shares.len(), shares[0].state), (1, State::Active));
    let files = saved(&[(EXPORTS, "/a nas(ro) other(ro)\n")]);
    assert_eq!(
        nfs::shares(&files, "/a\tnas.lan(ro)\n")[0].state,
        State::Inactive
    );
    // Options that change who may do what make it another export.
    for option in [
        "async",
        "no_root_squash",
        "all_squash",
        "crossmnt",
        "sec=krb5",
    ] {
        let files = saved(&[(EXPORTS, &format!("/a *(ro,{option})\n"))]);
        assert_eq!(
            nfs::shares(&files, "/a\t*(ro)\n")[0].state,
            State::Inactive,
            "{option}"
        );
        let active = format!("/a\t*(ro,{option})\n");
        assert_eq!(
            nfs::shares(&files, &active)[0].state,
            State::Active,
            "{option}"
        );
    }
}

#[test]
fn the_same_export_in_zinos_file_and_another_is_a_conflict() {
    let twice = saved(&[
        (EXPORTS, "/srv/media 10.20.0.0/24(rw)\n"),
        (OWN_EXPORTS, MEDIA),
    ]);
    let shares = nfs::shares(&twice, ETAB);
    assert!(shares[..2].iter().all(|s| s.origin == Origin::Conflict));
    // Another client of the same path is not one, nor are two files of others.
    let beside = saved(&[(EXPORTS, "/srv/media 10.1.1.1(rw)\n"), (OWN_EXPORTS, MEDIA)]);
    let origins = nfs::shares(&beside, "")
        .iter()
        .map(|s| s.origin)
        .collect::<Vec<_>>();
    assert_eq!(origins, [Origin::External, Origin::Managed]);
    let others = saved(&[(EXPORTS, MEDIA), ("/etc/exports.d/zfs.exports", MEDIA)]);
    let origins = nfs::shares(&others, "")
        .iter()
        .map(|s| s.origin)
        .collect::<Vec<_>>();
    assert_eq!(origins, [Origin::External, Origin::OpenZfs]);
}

const SAMBA: &str = "# Global parameters
[global]
\tmap to guest = Bad User

[homes]
\tbrowseable = No
\tcomment = Home Directories
\tvalid users = %S

[printers]
\tpath = /var/tmp
\tprintable = Yes

[print$]
\tpath = /var/lib/samba/printers

[docs]
\tpath = /srv/docs
\tread only = No
\troot preexec = /usr/bin/mountpoint -q /srv/docs
\troot preexec close = Yes
\tvalid users = anna, \"DOM\\two words\" @staff
\tread list = @staff

[open]
\tguest ok = Yes
\tpath = /srv/open
\twrite list = anna
";

#[test]
fn samba_shares_name_who_may_do_what() {
    let shares = smb::shares(SAMBA, "", true);
    let names: Vec<_> = shares.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["homes", "docs", "open"]);
    let docs = [("anna", true), ("DOM\\two words", true), ("@staff", false)];
    assert_eq!(access(&shares[1]), docs);
    assert!(shares[1].guarded && !shares[2].guarded);
    let open = [
        ("guests", false),
        ("all SMB accounts", false),
        ("anna", true),
    ];
    assert_eq!(access(&shares[2]), open);
    assert!(shares.iter().all(|s| s.origin == Origin::External));
    assert!(shares.iter().all(|s| s.state == State::Active));
    let stopped = smb::shares(SAMBA, "", false);
    assert!(stopped.iter().all(|s| s.state == State::Inactive));
}

#[test]
fn zinos_samba_file_decides_what_is_managed() {
    let own = "[Open]\n   path = /srv/open\n   guest ok = yes\n   write list = anna\n[later]\n   path = /srv/later\n";
    let shares = smb::shares(SAMBA, own, true);
    assert_eq!(
        (shares[2].origin, shares[2].state),
        (Origin::Managed, State::Active)
    );
    // Without the include Samba does not know it.
    assert_eq!(
        (shares[3].origin, shares[3].state),
        (Origin::Managed, State::Inactive)
    );
    for other in [
        own.replace("/srv/open", "/srv/other"),
        own.replace("anna", "ben"),
    ] {
        assert_eq!(
            smb::shares(SAMBA, &other, true)[2].origin,
            Origin::Conflict,
            "{other}"
        );
    }
}

#[test]
fn a_path_belongs_to_the_closest_filesystem() {
    let datasets = BTreeMap::from([
        ("rpool".into(), filesystem("/", true)),
        ("tank".into(), filesystem("/srv", true)),
        ("tank/media".into(), filesystem("/srv/media", false)),
        ("tank/copy".into(), filesystem("/srv/media", true)),
        ("tank/none".into(), filesystem("none", false)),
    ]);
    let native = BTreeMap::new();
    let holder = |path| holder(&datasets, &native, path);
    assert_eq!(holder("/srv/media/films"), Some(("tank/copy".into(), true)));
    assert_eq!(holder("/srv/media-old"), Some(("tank".into(), true)));
    assert_eq!(holder("/home"), Some(("rpool".into(), true)));
    assert_eq!(super::holder(&BTreeMap::new(), &native, "/srv"), None);
    let parent = Sharing {
        nfs: "off".into(),
        smb: "off".into(),
        mountable: false,
    };
    let native = BTreeMap::from([("tank".into(), parent)]);
    let found = super::holder(&datasets, &native, "/srv/other");
    assert_eq!(found, Some(("rpool".into(), true)));
}
