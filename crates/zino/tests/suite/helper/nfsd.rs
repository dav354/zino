//! The clients of the NFS server and changes to its settings.

use super::shares::{grants, host, ran, send};
use super::*;
use zino_core::share::{
    NFS_CONF, NfsClient, NfsSettings, NfsSettingsPlan, NfsVersion, OWN_NFS_CONF,
};
use zino_core::zpool::ReadError;
use zino_helper::ShareOp;

const LATER: &str = "/etc/nfs.conf.d/zz.conf";

fn settings(threads: u32) -> NfsSettings {
    NfsSettings {
        threads,
        versions: [NfsVersion::V4_1, NfsVersion::V4_2].into(),
    }
}

fn plan(root: &Fake, threads: u32) -> NfsSettingsPlan {
    let exports = root.exports.lock().unwrap();
    let running = &exports.server.settings;
    NfsSettingsPlan::inspect(&exports.files, running, settings(threads)).unwrap()
}

async fn apply(root: &Fake, plan: &NfsSettingsPlan) -> Response {
    let op = ShareOp::NfsSettings(plan.clone());
    send(root, &grants(), false, op).await
}

fn refused(answer: Response) -> (Option<Reason>, Vec<String>) {
    match answer.payload {
        Payload::Refused(refused) => (answer.reason, refused),
        other => panic!("{:?} {other:?}", answer.reason),
    }
}

/// Zino's file and how the server runs.
fn state(root: &Fake) -> (Option<String>, NfsSettings) {
    let exports = root.exports.lock().unwrap();
    let own = exports.own_conf().map(str::to_owned);
    (own, exports.server.settings.clone())
}

#[tokio::test]
async fn clients_need_the_share_grant_but_no_right_to_change() {
    let root = host(&[]);
    let client = NfsClient {
        address: "10.20.0.15".parse().unwrap(),
        minor: 2,
        name: "desk".into(),
    };
    root.exports.lock().unwrap().server.clients = [client].into();
    let server = root.exports.lock().unwrap().server.clone();
    for read_only in [false, true] {
        let answer = send(&root, &grants(), read_only, ShareOp::NfsServer).await;
        let wanted = Payload::NfsServer(server.clone());
        assert_eq!((answer.reason, answer.payload), (None, wanted));
    }
    let without = granted(Some(&media()));
    let answer = send(&root, &without, false, ShareOp::NfsServer).await;
    assert_eq!(answer.reason, Some(Reason::SharesNotGranted));
    root.exports.lock().unwrap().files.nfsd_runs = false;
    let answer = send(&root, &grants(), false, ShareOp::NfsServer).await;
    assert_eq!(answer.reason, Some(Reason::StatusFailed));
}

#[tokio::test]
async fn settings_are_written_compared_and_in_use_after_a_restart() {
    let root = host(&[]);
    let first = plan(&root, 8);
    let answer = apply(&root, &first).await;
    assert_eq!((answer.reason, answer.payload), (None, Payload::None));
    assert_eq!(ran(&root), ["configure", "restart"]);
    assert_eq!(state(&root), (Some(settings(8).write()), settings(8)));
    assert!(apply(&root, &plan(&root, 9)).await.ok());
    assert_eq!(state(&root), (Some(settings(9).write()), settings(9)));
}

#[tokio::test]
async fn settings_change_only_as_reviewed() {
    let root = host(&[]);
    let reviewed = plan(&root, 8);
    let op = || ShareOp::NfsSettings(reviewed.clone());
    let without = granted(Some(&media()));
    for (grants, read_only, reason) in [
        (&without, false, Reason::SharesNotGranted),
        (&grants(), true, Reason::ReadOnly),
    ] {
        let answer = send(&root, grants, read_only, op()).await;
        assert_eq!(answer.reason, Some(reason));
    }
    let configure = |file: &str, text: Option<&str>| {
        let mut exports = root.exports.lock().unwrap();
        exports.configure(file, text.map(Into::into));
    };
    // Someone else changes how it runs, or a file of theirs or of Zino.
    root.exports.lock().unwrap().server.settings.threads = 4;
    assert_eq!(apply(&root, &reviewed).await.reason, Some(Reason::Stale));
    root.exports.lock().unwrap().server.settings.threads = 16;
    for (file, text) in [
        (LATER, "[nfsd]\nthreads=9\n"),
        (OWN_NFS_CONF, "[nfsd]\nthreads=9\n"),
    ] {
        configure(file, Some(text));
        assert_eq!(apply(&root, &reviewed).await.reason, Some(Reason::Stale));
        configure(file, None);
    }
    let conf = std::mem::replace(
        &mut root.exports.lock().unwrap().files.nfs_conf,
        Err(ReadError::Denied),
    );
    let answer = apply(&root, &reviewed).await;
    assert_eq!(answer.reason, Some(Reason::StatusFailed));
    root.exports.lock().unwrap().files.nfs_conf = conf;
    root.exports.lock().unwrap().files.nfsd_runs = false;
    let answer = apply(&root, &reviewed).await;
    assert_eq!(answer.reason, Some(Reason::NotAllowed));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn the_former_settings_return_if_the_new_ones_do_not_count() {
    let all = |answer| {
        let (reason, refused) = refused(answer);
        (reason, refused.join("; "))
    };
    for saved in [None, Some(settings(12))] {
        let root = host(&[]);
        if let Some(saved) = &saved {
            assert!(apply(&root, &plan(&root, saved.threads)).await.ok());
        }
        let before = state(&root);
        let wanted = plan(&root, 8);
        let commands = || root.commands.lock().unwrap().clear();

        commands();
        root.exports.lock().unwrap().writable = false;
        let (reason, why) = all(apply(&root, &wanted).await);
        assert_eq!(reason, Some(Reason::SettingsRefused), "{why}");
        assert!(why.contains("could not be written"), "{why}");
        assert_eq!(state(&root), before);
        root.exports.lock().unwrap().writable = true;

        // A line that only `nfsconf` understands. Nothing restarts for it.
        commands();
        let odd = "[nfsd]\nport=1\nthreads=9\n".replace("[nfsd]", "[nfsd \"odd\"]");
        root.exports.lock().unwrap().configure(LATER, Some(odd));
        let (reason, why) = all(apply(&root, &wanted).await);
        assert_eq!(reason, Some(Reason::SettingsRefused), "{why}");
        assert_eq!(why, "threads=8, because nfsconf reads another value");
        assert_eq!(ran(&root), ["configure", "configure"]);
        assert_eq!(state(&root), before);
        root.exports.lock().unwrap().configure(LATER, None);

        // The server keeps its threads whatever the file says.
        commands();
        root.exports.lock().unwrap().ignores = vec!["threads"];
        let (reason, why) = all(apply(&root, &wanted).await);
        let threads = before.1.threads;
        assert_eq!(reason, Some(Reason::SettingsRefused), "{why}");
        assert_eq!(
            why,
            format!("threads=8, because the server runs with {threads}")
        );
        assert_eq!(ran(&root), ["configure", "restart", "configure", "restart"]);
        assert_eq!(state(&root), before);
        root.exports.lock().unwrap().ignores.clear();

        // It does not come back, whatever is in the file.
        root.exports.lock().unwrap().returns = false;
        let (reason, why) = all(apply(&root, &wanted).await);
        assert_eq!(reason, Some(Reason::SharesNotRestored), "{why}");
        assert!(why.contains("does not say how it runs"), "{why}");
        assert_eq!(state(&root).0, before.0);
    }
}

#[tokio::test]
async fn a_server_with_neither_the_former_nor_the_waiting_settings_is_not_restored() {
    let root = host(&[]);
    let waits = "[nfsd]\nthreads=4\nvers3=n\n".to_owned();
    root.exports
        .lock()
        .unwrap()
        .configure(NFS_CONF, Some(waits));
    let wanted = plan(&root, 8);
    // Nothing restarted, so the waiting settings still wait.
    root.exports.lock().unwrap().writable = false;
    let (reason, _) = refused(apply(&root, &wanted).await);
    assert_eq!(reason, Some(Reason::SettingsRefused));
    root.exports.lock().unwrap().writable = true;
    // It takes the waiting versions, but not the threads.
    root.exports.lock().unwrap().ignores = vec!["threads"];
    let (reason, _) = refused(apply(&root, &wanted).await);
    assert_eq!(reason, Some(Reason::SharesNotRestored));
}

#[tokio::test]
async fn a_failed_change_also_brings_what_waited_for_a_restart() {
    let root = host(&[]);
    let waits = "[nfsd]\nthreads=4\n".to_owned();
    root.exports
        .lock()
        .unwrap()
        .configure(NFS_CONF, Some(waits));
    let wanted = plan(&root, 8);
    root.exports.lock().unwrap().loads = 0;
    let (reason, refused) = refused(apply(&root, &wanted).await);
    assert_eq!(refused, ["all, because the server did not restart"]);
    assert_eq!(reason, Some(Reason::SettingsRefused));
    let (own, now) = state(&root);
    assert_eq!((own, now.threads), (None, 4));
}
