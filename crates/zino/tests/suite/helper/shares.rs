//! Changes to Zino's exports and to top directories.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::*;
use crate::common::helper::Step;
use zino_core::acl::{Acl, Permissions};
use zino_core::change::{Directory, Owner};
use zino_core::dataset;
use zino_core::share::{
    Access, Changes, EXPORTS, Export, ExportPlan, NfsRestart, OWN_EXPORTS, Offer, Reading,
    write_exports,
};
use zino_helper::{Reply, ShareOp, ShareRequest};

pub(super) const MEDIA: &str = "/mnt/media";
const PHOTOS: &str = "/mnt/media/photos";

fn export(path: &str, who: &str, write: bool) -> Export {
    Export {
        path: path.into(),
        clients: vec![Access {
            who: who.into(),
            write,
        }],
        asynchronous: false,
        trust_root: false,
        descendants: false,
    }
}

/// The inventory with an NFS server whose files are `files`; nothing is shared by OpenZFS.
pub(super) fn host(files: &[(&str, &str)]) -> Fake {
    let root = Fake::inventory(&["idle"]);
    let Run::Success { stdout, .. } = root.reading(&Query::DatasetList) else {
        panic!("expected a listing")
    };
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    doc["output_version"]["command"] = json!("zfs get");
    for record in doc["datasets"].as_object_mut().unwrap().values_mut() {
        for (key, value) in [
            ("sharenfs", "off"),
            ("sharesmb", "off"),
            ("canmount", "on"),
            ("setuid", "off"),
            ("devices", "off"),
        ] {
            record["properties"][key] =
                json!({"value": value, "source": {"type": "LOCAL", "data": "-"}});
        }
    }
    root.set(
        Query::Sharing,
        common::ok(&serde_json::to_vec(&doc).unwrap()),
    );
    *root.exports.lock().unwrap() = common::exports::Exports::new(files);
    root
}

fn owned(mode: u32) -> Permissions {
    let anna = Owner {
        uid: 1000,
        gid: 100,
        mode,
    };
    Permissions::plain(anna)
}

pub(super) fn datasets(root: &Fake) -> std::collections::BTreeMap<String, dataset::Dataset> {
    dataset::list(root.reading(&Query::DatasetList).capture()).unwrap()
}

/// The plan for these exports by path, made from what `root` sees now.
fn plan(root: &Fake, changes: &[(&str, Option<Export>)]) -> ExportPlan {
    let changes = changes.iter().cloned();
    let changes: Changes = changes
        .map(|(path, e)| (path.to_owned(), e.map(Into::into)))
        .collect();
    plan_offers(root, &changes)
}

fn plan_offers(root: &Fake, changes: &Changes) -> ExportPlan {
    let native = dataset::sharing(root.reading(&Query::Sharing).capture()).unwrap();
    let exports = root.exports.lock().unwrap();
    let reading = Reading {
        files: &exports.files,
        datasets: &datasets(root),
        native: &native,
    };
    ExportPlan::inspect(&reading, changes).unwrap()
}

pub(super) async fn send(root: &Fake, grants: &Grants, read_only: bool, op: ShareOp) -> Response {
    let body = serde_json::to_vec(&ShareRequest::new(op)).unwrap();
    helper::handle(root, read_only, grants, &body).await
}

pub(super) fn grants() -> Grants {
    granted(Some(&media())).with_shares(true)
}

async fn apply(root: &Fake, plan: &ExportPlan) -> Response {
    send(root, &grants(), false, ShareOp::Exports(plan.clone())).await
}

pub(super) fn ran(root: &Fake) -> Vec<String> {
    let commands = root.commands().into_iter();
    commands.map(|mut command| command.remove(0)).collect()
}

#[tokio::test]
async fn an_export_is_written_loaded_and_compared_with_the_server() {
    let root = host(&[]);
    let new = export(MEDIA, "10.20.0.0/24", true);
    let created = plan(&root, &[(MEDIA, Some(new.clone()))]);
    let answer = apply(&root, &created).await;
    assert_eq!((answer.reason, answer.payload), (None, Payload::None));
    assert_eq!(ran(&root), ["replace", "load"]);
    let text = write_exports(std::slice::from_ref(&new));
    assert_eq!(root.exports.lock().unwrap().own(), Some(text.as_str()));
    assert!(root.exports.lock().unwrap().active().contains(MEDIA));

    let removed = plan(&root, &[(MEDIA, None)]);
    assert!(apply(&root, &removed).await.ok());
    assert_eq!(root.exports.lock().unwrap().active(), "");
}

#[tokio::test]
async fn the_nfs_server_restarts_only_as_reviewed() {
    let saved = export(PHOTOS, "10.20.0.5", false);
    let own = write_exports(std::slice::from_ref(&saved));
    let root = host(&[(EXPORTS, "/opt 10.1.0.1(ro)\n"), (OWN_EXPORTS, &own)]);
    let inspect = |root: &Fake| NfsRestart::inspect(&root.exports.lock().unwrap().files);
    let quiet = inspect(&root).unwrap().unwrap();
    assert!(quiet.activated.is_empty() && quiet.ended.is_empty());
    // It loads every file, those of Zino as well.
    let by_hand = "/tmp\t10.1.0.2(rw)\n";
    root.exports.lock().unwrap().files.active = Ok(by_hand.into());
    let plan = inspect(&root).unwrap().unwrap();
    assert_eq!(
        plan.activated,
        [
            "/opt for 10.1.0.1 (ro), from /etc/exports".to_owned(),
            format!("{PHOTOS} for 10.20.0.5 (ro,mountpoint), from {OWN_EXPORTS}"),
        ]
    );
    assert_eq!(plan.ended, ["/tmp for 10.1.0.2 (rw)"]);

    let op = || ShareOp::RestartNfs(plan.clone());
    let without = granted(Some(&media()));
    for (grants, read_only, op, reason) in [
        (&without, false, op(), Reason::SharesNotGranted),
        (&grants(), true, op(), Reason::ReadOnly),
        (&grants(), false, ShareOp::RestartNfs(quiet), Reason::Stale),
    ] {
        let answer = send(&root, grants, read_only, op).await;
        assert_eq!(answer.reason, Some(reason));
    }
    root.exports.lock().unwrap().files.nfsd_runs = false;
    let answer = send(&root, &grants(), false, op()).await;
    assert_eq!(answer.reason, Some(Reason::NotAllowed));
    let mut unreadable = root.exports.lock().unwrap().files.clone();
    unreadable.nfsd_runs = true;
    unreadable.active = Err(zino_core::zpool::ReadError::Denied);
    let readable = std::mem::replace(&mut root.exports.lock().unwrap().files, unreadable);
    let answer = send(&root, &grants(), false, op()).await;
    assert_eq!(answer.reason, Some(Reason::StatusFailed));
    assert!(root.commands().is_empty());

    root.exports.lock().unwrap().files = readable;
    root.exports.lock().unwrap().files.nfsd_runs = true;
    assert!(send(&root, &grants(), false, op()).await.ok());
    assert_eq!(ran(&root), ["restart"]);
    assert!(root.exports.lock().unwrap().active().contains(PHOTOS));

    // The command fails, or reports success although the server is gone.
    let again = ShareOp::RestartNfs(inspect(&root).unwrap().unwrap());
    root.exports.lock().unwrap().loads = 0;
    let answer = send(&root, &grants(), false, again.clone()).await;
    assert_eq!(answer.reason, Some(Reason::CommandFailed));
    root.exports.lock().unwrap().loads = 1;
    root.exports.lock().unwrap().returns = false;
    let answer = send(&root, &grants(), false, again).await;
    assert_eq!(answer.reason, Some(Reason::Unverified));
}

#[tokio::test]
async fn an_option_change_invalidates_both_ways_to_reload_exports() {
    let root = host(&[(EXPORTS, "/opt client(ro,no_root_squash)\n")]);
    root.exports.lock().unwrap().files.active = Ok(String::new());
    let restart = NfsRestart::inspect(&root.exports.lock().unwrap().files)
        .unwrap()
        .unwrap();
    let exports = plan(&root, &[(MEDIA, Some(export(MEDIA, "*", false)))]);
    assert_eq!(
        restart.activated,
        ["/opt for client (ro,no_root_squash), from /etc/exports"]
    );
    // Even an option outside the review summary must invalidate the plan.
    root.exports.lock().unwrap().files.exports.as_mut().unwrap()[0].1 =
        "/opt client(ro,no_root_squash,insecure)\n".into();
    for op in [ShareOp::RestartNfs(restart), ShareOp::Exports(exports)] {
        assert_eq!(
            send(&root, &grants(), false, op).await.reason,
            Some(Reason::Stale)
        );
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn shares_need_their_own_grant_and_a_dataset_inside_it() {
    let root = host(&[]);
    let wanted = plan(&root, &[(MEDIA, Some(export(MEDIA, "*", false)))]);
    let photos = Grant {
        name: "tank/media/photos".into(),
        guid: "8299729217290187709".into(),
        ..media()
    };
    let without = granted(Some(&media()));
    let elsewhere = granted(Some(&photos)).with_shares(true);
    let replaced = granted(Some(&Grant {
        guid: "1".into(),
        ..media()
    }));
    let owner = Directory {
        dataset: Target {
            name: "tank/media".into(),
            guid: media().guid,
        },
        mountpoint: MEDIA.into(),
        before: root.top.lock().unwrap().clone(),
        after: owned(0o2770),
        enable: Vec::new(),
    };
    for op in [ShareOp::Exports(wanted), ShareOp::Directory(owner.into())] {
        for (grants, read_only, reason) in [
            (&without, false, Reason::SharesNotGranted),
            (&Grants::default(), false, Reason::SharesNotGranted),
            (&grants(), true, Reason::ReadOnly),
            (&elsewhere, false, Reason::NotGranted),
            (
                &replaced.clone().with_shares(true),
                false,
                Reason::ScopeChanged,
            ),
        ] {
            let answer = send(&root, grants, read_only, op.clone()).await;
            assert_eq!(answer.reason, Some(reason), "{op:?}");
        }
    }
    assert!(root.commands().is_empty());

    let scope = send(&root, &without, false, ShareOp::Scope).await;
    assert_eq!(scope.reason, Some(Reason::SharesNotGranted));
    let scope = send(&root, &grants(), false, ShareOp::Scope).await;
    assert_eq!((scope.reason, scope.payload), (None, usable(&[media()])));
}

#[tokio::test]
async fn an_export_never_offers_a_filesystem_outside_the_grant() {
    let deep = || Export {
        descendants: true,
        ..export(MEDIA, "*", false)
    };
    let root = host(&[]);
    let inside = plan(&root, &[(MEDIA, Some(deep()))]);
    assert_eq!(apply(&root, &inside).await.reason, None);

    let root = host(&[]);
    let Run::Success { stdout, .. } = root.reading(&Query::DatasetList) else {
        panic!("expected a listing")
    };
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    let mut other = doc["datasets"][&media().name].clone();
    other["name"] = json!("tank/private");
    other["properties"]["guid"]["value"] = json!("4711");
    other["properties"]["mountpoint"]["value"] = json!(format!("{MEDIA}/private"));
    doc["datasets"]["tank/private"] = other;
    root.set(
        Query::DatasetList,
        common::ok(&serde_json::to_vec(&doc).unwrap()),
    );
    let outside = plan(&root, &[(MEDIA, Some(deep()))]);
    let refused = apply(&root, &outside).await.reason;
    assert_eq!(refused, Some(Reason::NotGranted));
    assert!(root.commands().is_empty());
}

/// `setuid` and `devices` of tank/media as `(value, source, from)`.
fn set_programs(doc: &mut serde_json::Value, (value, source, from): (&str, &str, &str)) {
    for key in ["setuid", "devices"] {
        set_source(doc, "tank/media", key, value, source, from);
    }
}

#[test]
fn only_what_is_off_on_the_filesystem_itself_protects_it() {
    let root = host(&[]);
    for (setuid, devices, programs, protected) in [
        (("off", "LOCAL"), ("off", "LOCAL"), false, true),
        (("on", "LOCAL"), ("off", "LOCAL"), true, false),
        (("off", "LOCAL"), ("on", "LOCAL"), true, false),
        (("on", "DEFAULT"), ("on", "DEFAULT"), true, false),
        (("off", "RECEIVED"), ("off", "LOCAL"), false, false),
        (("off", "LOCAL"), ("off", "RECEIVED"), false, false),
        (("off", "TEMPORARY"), ("off", "TEMPORARY"), false, false),
    ] {
        root.edit(Query::Sharing, |doc| {
            for (key, (value, source)) in [("setuid", setuid), ("devices", devices)] {
                set_source(doc, "tank/media", key, value, source, "-");
            }
        });
        let found = dataset::sharing(root.reading(&Query::Sharing).capture()).unwrap();
        let found = &found["tank/media"];
        assert_eq!(
            (found.programs, found.protected),
            (programs, protected),
            "{setuid:?} {devices:?}"
        );
    }
}

#[tokio::test]
async fn files_of_clients_lose_their_rights_before_the_export_starts() {
    let set = |value: &str| {
        let pair = |key: &str| format!("{key}={value}");
        let args = ["set".into(), "--".into(), pair("setuid"), pair("devices")];
        [&args[..], &["tank/media".into()]].concat()
    };
    let open = ("on", "DEFAULT", "-");
    let taken = ("off", "LOCAL", "-");
    // Saying "off" is not enough: a child keeps its rights until it is mounted again.
    let inherited = ("off", "INHERITED", "tank");
    for (before, wanted, after, reason) in [
        (open, false, taken, None),
        (inherited, false, taken, None),
        (taken, true, ("on", "LOCAL", "-"), None),
        (open, false, open, Some(Reason::Unverified)),
        (open, false, inherited, Some(Reason::Unverified)),
    ] {
        let root = host(&[]);
        root.edit(Query::Sharing, |doc| set_programs(doc, before));
        let offer = Offer {
            export: export(MEDIA, "*", true),
            programs: wanted,
        };
        let plan = plan_offers(&root, &Changes::from([(MEDIA.into(), Some(offer))]));
        let now = {
            let other = host(&[]);
            other.edit(Query::Sharing, |doc| set_programs(doc, after));
            other.reading(&Query::Sharing)
        };
        root.steps.lock().unwrap().push_back(Step {
            ok: true,
            readings: vec![(Query::Sharing, now)],
            meanwhile: None,
        });
        let answer = apply(&root, &plan).await;
        assert_eq!(answer.reason, reason, "{before:?} {after:?}");
        let commands = root.commands();
        assert_eq!(commands[0], set(if wanted { "on" } else { "off" }));
        let exported = ["replace", "load"].map(|name| vec![name.to_owned()]);
        assert_eq!(
            commands[1..],
            exported[..if reason.is_none() { 2 } else { 0 }]
        );
    }

    // A command that fails exports nothing either, and neither does an unreadable result.
    for (ok, now, reason) in [
        (false, None, Reason::CommandFailed),
        (true, Some(ReadError::Denied), Reason::Unverified),
    ] {
        let root = host(&[]);
        root.edit(Query::Sharing, |doc| set_programs(doc, open));
        let plan = plan(&root, &[(MEDIA, Some(export(MEDIA, "*", true)))]);
        let readings = now.map(|error| (Query::Sharing, Run::Error(error)));
        root.steps.lock().unwrap().push_back(Step {
            ok,
            readings: readings.into_iter().collect(),
            meanwhile: None,
        });
        assert_eq!(apply(&root, &plan).await.reason, Some(reason));
        assert_eq!(root.commands(), [set("off")]);
    }

    // What the review did not name is not changed.
    let root = host(&[]);
    let reviewed = plan(&root, &[(MEDIA, Some(export(MEDIA, "*", true)))]);
    root.edit(Query::Sharing, |doc| set_programs(doc, open));
    let answer = apply(&root, &reviewed).await;
    assert_eq!(answer.reason, Some(Reason::Stale));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_reviewed_plan_ends_with_any_change_of_what_it_came_from() {
    let own = write_exports(&[export(PHOTOS, "*", false)]);
    type Meanwhile = fn(&Fake);
    let cases: [(Meanwhile, Reason); 6] = [
        (
            |root| {
                let mut exports = root.exports.lock().unwrap();
                exports.replace(Some(write_exports(&[])));
            },
            Reason::Stale,
        ),
        (
            |root| {
                let mut exports = root.exports.lock().unwrap();
                exports.replace(Some("/mnt/media/photos *(rw)\n".into()));
            },
            Reason::Stale,
        ),
        (
            |root| {
                root.edit(Query::DatasetList, |doc| {
                    set_source(doc, "tank/media", "mounted", "no", "NONE", "-");
                });
            },
            Reason::Stale,
        ),
        (
            |root| {
                root.edit(Query::Sharing, |doc| {
                    set_source(doc, "tank/media", "sharenfs", "on", "LOCAL", "-");
                });
            },
            Reason::Stale,
        ),
        (
            |root| root.set(Query::Sharing, Run::Error(ReadError::Denied)),
            Reason::StatusFailed,
        ),
        (
            |root| {
                root.exports.lock().unwrap().files.active = Err(ReadError::Denied);
            },
            Reason::StatusFailed,
        ),
    ];
    for (i, (meanwhile, reason)) in cases.into_iter().enumerate() {
        let root = host(&[(OWN_EXPORTS, &own)]);
        let wanted = plan(&root, &[(MEDIA, Some(export(MEDIA, "*", true)))]);
        meanwhile(&root);
        let answer = apply(&root, &wanted).await;
        assert_eq!(answer.reason, Some(reason), "case {i}");
        assert!(root.commands().is_empty(), "case {i}");
    }
}

#[tokio::test]
async fn a_refused_export_brings_the_former_file_back() {
    let old = export(MEDIA, "10.20.0.0/24", false);
    let own = write_exports(std::slice::from_ref(&old));
    for files in [
        &[][..],
        &[(EXPORTS, "/opt *(ro)\n"), (OWN_EXPORTS, own.as_str())],
    ] {
        let root = host(files).saying("nothing failed");
        let (text, active) = {
            let mut exports = root.exports.lock().unwrap();
            exports.skips.push("unknown.lan".into());
            (
                exports.own().map(str::to_owned),
                exports.active().to_owned(),
            )
        };
        let wanted = plan(&root, &[(MEDIA, Some(export(MEDIA, "unknown.lan", true)))]);
        let answer = apply(&root, &wanted).await;
        assert_eq!(answer.reason, Some(Reason::ExportRefused));
        let refused = vec!["/mnt/media for unknown.lan".into()];
        assert_eq!(answer.payload, Payload::Refused(refused));
        // `exportfs` skips a host without an error, and only failed commands are quoted.
        assert_eq!(answer.native, None);
        assert_eq!(ran(&root), ["replace", "load", "replace", "load"]);
        let exports = root.exports.lock().unwrap();
        assert_eq!(exports.own(), text.as_deref());
        assert_eq!(exports.active(), active);
    }
}

/// The helper that stops, and the client whose change it works on.
type Changing = (
    JoinHandle<()>,
    JoinHandle<Result<Reply<Payload>, Unreachable>>,
);

/// Start a change that the server refuses and stop the helper while it loads.
async fn stopped_while_loading() -> (Arc<Fake>, PathBuf, Changing, oneshot::Sender<()>) {
    let root = Arc::new(host(&[]));
    root.exports
        .lock()
        .unwrap()
        .skips
        .push("unknown.lan".into());
    let wanted = plan(&root, &[(MEDIA, Some(export(MEDIA, "unknown.lan", true)))]);
    let (loading, loads) = oneshot::channel();
    let (resume, resumed) = oneshot::channel();
    *root.exports_gate.lock().unwrap() = Some((loading, resumed));
    let scratch = Scratch::new();
    let listen = Listen {
        grants: grants(),
        ..scratch.listen(own_uid())
    };
    let socket = listen.socket.clone();
    let listener = helper::bind(&listen).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = root.clone();
    let server = tokio::spawn(async move {
        let _scratch = scratch;
        let stopped = async {
            let _ = stopped.await;
        };
        helper::serve(&*serving, &listen, listener, stopped, |_| {}).await;
    });
    let to = socket.clone();
    let client = tokio::spawn(async move {
        let request = ShareRequest::new(ShareOp::Exports(wanted));
        helper::call(&to, &request).await
    });
    loads.await.unwrap();
    stop.send(()).unwrap();
    while socket.exists() {
        tokio::task::yield_now().await;
    }
    (root, socket, (server, client), resume)
}

#[tokio::test]
async fn a_helper_that_stops_still_undoes_a_refused_change() {
    let (root, socket, (server, client), resume) = stopped_while_loading().await;
    assert_eq!(ran(&root), ["replace", "load"]);
    let next = helper::call(&socket, &Request::hello()).await;
    assert_eq!(next, Err(Unreachable::NotRunning));
    resume.send(()).unwrap();
    server.await.unwrap();
    assert_eq!(
        client.await.unwrap().unwrap().result,
        Err(Reason::ExportRefused)
    );
    assert_eq!(ran(&root), ["replace", "load", "replace", "load"]);
    assert_eq!(root.exports.lock().unwrap().own(), None);
}

#[tokio::test(start_paused = true)]
async fn a_command_that_hangs_does_not_keep_the_helper() {
    let begin = Instant::now();
    let (_, _, (server, client), _resume) = stopped_while_loading().await;
    server.await.unwrap();
    // systemd would kill it after 90 seconds.
    let waited = begin.elapsed().as_secs();
    assert!((60..80).contains(&waited), "{waited} s");
    assert!(client.await.unwrap().is_err());
}

#[tokio::test]
async fn a_failed_way_back_is_never_called_restored() {
    let own = write_exports(&[export(MEDIA, "10.20.0.0/24", true)]);
    let root = host(&[(OWN_EXPORTS, &own)]).saying("exportfs: no");
    {
        let mut exports = root.exports.lock().unwrap();
        exports.skips.push("unknown.lan".into());
        exports.loads = 1;
    }
    let wanted = plan(&root, &[(MEDIA, Some(export(MEDIA, "unknown.lan", true)))]);
    let answer = apply(&root, &wanted).await;
    assert_eq!(answer.reason, Some(Reason::SharesNotRestored));
    assert_eq!(answer.native.unwrap().text(), "exportfs: no");

    // Nothing was written, so everything is as before.
    let root = host(&[(OWN_EXPORTS, &own)]);
    root.exports.lock().unwrap().writable = false;
    let wanted = plan(&root, &[(MEDIA, None)]);
    let answer = apply(&root, &wanted).await;
    assert_eq!(answer.reason, Some(Reason::ExportRefused));
    assert_eq!(root.exports.lock().unwrap().own(), Some(own.as_str()));
}

#[tokio::test]
async fn the_owner_of_a_top_directory_changes_only_where_it_is_mounted() {
    let root = host(&[]);
    let before = root.top.lock().unwrap().clone();
    let after = owned(0o2770);
    let reviewed = Directory {
        dataset: Target {
            name: "tank/media".into(),
            guid: media().guid,
        },
        mountpoint: MEDIA.into(),
        before: before.clone(),
        after: after.clone(),
        enable: Vec::new(),
    };
    let send = |plan: Directory| send(&root, &GRANTS, false, ShareOp::Directory(plan.into()));
    static GRANTS: std::sync::LazyLock<Grants> = std::sync::LazyLock::new(grants);
    let photos = Target {
        name: "tank/media/photos".into(),
        guid: "8299729217290187709".into(),
    };
    let other = Target {
        guid: "1".into(),
        ..reviewed.dataset.clone()
    };
    for (plan, reason) in [
        (
            Directory {
                after: before,
                ..reviewed.clone()
            },
            Reason::BadRequest,
        ),
        (
            Directory {
                mountpoint: "/etc".into(),
                ..reviewed.clone()
            },
            Reason::Stale,
        ),
        (
            Directory {
                dataset: photos,
                mountpoint: PHOTOS.into(),
                ..reviewed.clone()
            },
            Reason::Stale,
        ),
        (
            Directory {
                dataset: other,
                ..reviewed.clone()
            },
            Reason::Stale,
        ),
    ] {
        let answer = send(plan.clone()).await;
        assert_eq!(answer.reason, Some(reason), "{plan:?}");
    }
    assert!(root.commands().is_empty());

    // Someone is faster than the helper: nothing ran, and the answer says so.
    let reading = root.top.lock().unwrap().clone();
    *root.next_top.lock().unwrap() = Some(owned(0o700));
    let answer = send(reviewed.clone()).await;
    assert_eq!(answer.reason, Some(Reason::Stale));
    assert_eq!(*root.top.lock().unwrap(), owned(0o700));
    *root.top.lock().unwrap() = reading;
    root.commands.lock().unwrap().clear();

    assert!(send(reviewed.clone()).await.ok());
    assert_eq!(*root.top.lock().unwrap(), after);
    assert_eq!(root.commands(), [["own", "tank/media", MEDIA]]);
    assert_eq!(send(reviewed).await.reason, Some(Reason::Stale));
}

/// `acltype` of these filesystems, with where it comes from.
fn acl_types(types: &[(&str, &str, &str, &str)]) -> Run {
    let record = |(number, (name, value, source, from)): (usize, &(&str, &str, &str, &str))| {
        let property =
            |value, kind, data| json!({"value": value, "source": {"type": kind, "data": data}});
        let guid = number.to_string();
        let record = json!({
            "name": name, "type": "FILESYSTEM", "pool": "tank",
            "properties": {
                "guid": property(guid.as_str(), "NONE", "-"),
                "acltype": property(*value, *source, *from),
            },
        });
        ((*name).to_owned(), record)
    };
    let records: serde_json::Map<_, _> = types.iter().enumerate().map(record).collect();
    let version = json!({"command": "zfs get", "vers_major": 0, "vers_minor": 1});
    let doc = json!({"output_version": version, "datasets": records});
    common::ok(&serde_json::to_vec(&doc).unwrap())
}

#[tokio::test]
async fn acls_are_turned_on_where_the_review_said() {
    let media = "tank/media";
    let off = acl_types(&[
        (media, "off", "INHERITED", "tank"),
        ("tank/media/a", "off", "INHERITED", "tank"),
        ("tank/media/a/own", "off", "LOCAL", "-"),
        (
            "tank/media/a/own/below",
            "off",
            "INHERITED",
            "tank/media/a/own",
        ),
        ("tank/media/on", "posix", "LOCAL", "-"),
        ("tank/media/z", "off", "DEFAULT", "-"),
    ]);
    let enable = ["tank/media", "tank/media/a", "tank/media/z"].map(str::to_owned);
    assert_eq!(
        dataset::without_acls(off.capture(), media),
        Ok(enable.to_vec())
    );
    let own = acl_types(&[(media, "off", "LOCAL", "-")]);
    assert_eq!(
        dataset::without_acls(own.capture(), media),
        Ok(vec![media.into()])
    );
    let on = acl_types(&[(media, "posix", "LOCAL", "-")]);
    assert_eq!(dataset::without_acls(on.capture(), media), Ok(Vec::new()));
    assert!(dataset::without_acls(on.capture(), "tank").is_err());

    let query = || Query::AclTypes(media.into());
    let after = Permissions::granting(owned(0o750).owner, [(1001, 7)].into(), [].into());
    let plan = |root: &Fake, enable: &[String]| {
        ShareOp::Directory(Box::new(Directory {
            dataset: Target {
                name: media.into(),
                guid: common::helper::media().guid,
            },
            mountpoint: MEDIA.into(),
            before: root.top.lock().unwrap().clone(),
            after: after.clone(),
            enable: enable.to_vec(),
        }))
    };
    let set = ["set", "--", "acltype=posix", media];
    // Another filesystem inherits it by now, or it is on already.
    for (now, reviewed) in [(&off, &enable[..2]), (&on, &enable[..]), (&off, &[])] {
        let root = host(&[]);
        root.set(query(), now.clone());
        let answer = send(&root, &grants(), false, plan(&root, reviewed)).await;
        assert_eq!(answer.reason, Some(Reason::Stale));
        assert!(root.commands().is_empty());
    }
    let root = host(&[]);
    let answer = send(&root, &grants(), false, plan(&root, &enable)).await;
    assert_eq!(answer.reason, Some(Reason::StatusFailed));

    // The command says that it worked, but nothing changed.
    root.set(query(), off.clone());
    let answer = send(&root, &grants(), false, plan(&root, &enable)).await;
    assert_eq!(answer.reason, Some(Reason::Unverified));
    assert_eq!(root.commands(), [set]);

    // The owner changes while ACLs are turned on.
    let root = Arc::new(host(&[]));
    root.set(query(), off.clone());
    let other = root.clone();
    root.steps.lock().unwrap().push_back(Step {
        ok: true,
        readings: vec![(query(), on.clone())],
        meanwhile: Some(Box::new(move || {
            other.top.lock().unwrap().owner.uid = 1002;
        })),
    });
    let answer = send(&root, &grants(), false, plan(&root, &enable)).await;
    assert_eq!(answer.reason, Some(Reason::Unverified));
    assert_eq!(root.top.lock().unwrap().owner.uid, 1002);

    // An ACL from earlier counts again. Nobody could review it, and it goes.
    let root = Arc::new(host(&[]));
    root.set(query(), off.clone());
    let other = root.clone();
    root.steps.lock().unwrap().push_back(Step {
        ok: true,
        readings: vec![(query(), on.clone())],
        meanwhile: Some(Box::new(move || {
            other.top.lock().unwrap().acl = Some(Acl::default());
        })),
    });
    let answer = send(&root, &grants(), false, plan(&root, &enable)).await;
    assert_eq!(answer.reason, None);
    assert_eq!(*root.top.lock().unwrap(), after);

    let root = host(&[]);
    root.set(query(), off);
    root.after_zfs.lock().unwrap().insert(query(), on.clone());
    let answer = send(&root, &grants(), false, plan(&root, &enable)).await;
    assert_eq!(answer.reason, None);
    assert_eq!(root.commands(), [&set[..], &["own", media, MEDIA]]);
    assert_eq!(*root.top.lock().unwrap(), after);

    let root = host(&[]);
    root.set(query(), on);
    assert!(send(&root, &grants(), false, plan(&root, &[])).await.ok());
    assert_eq!(root.commands(), [["own", media, MEDIA]]);
}
