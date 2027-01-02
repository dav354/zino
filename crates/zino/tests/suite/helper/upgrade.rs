//! The upgrade of a pool through the real socket of the helper.

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::*;
use zino_core::native::NativeText;
use zino_core::record::Change;
use zino_core::upgrade::{Host, UpgradePlan};
use zino_helper::{Entry, Root, UpgradeOp, UpgradeRequest, Write};

const NEW: [&str; 2] = ["fast_dedup", "head_errlog"];

struct Served {
    root: Arc<Fake>,
    scratch: Scratch,
    log: Arc<Mutex<Vec<Entry>>>,
    _stop: oneshot::Sender<()>,
}

/// Set features of `tank` in what root reads.
fn features(doc: &mut Value, names: &[&str], state: &str) {
    for name in names {
        doc["pools"]["tank"]["properties"][format!("feature@{name}")] =
            json!({"value": state, "source": {"type": "LOCAL", "data": "-"}});
    }
}

/// `tank` lacks two features. The helper may upgrade it, but not `backup`.
fn serve(prepare: impl FnOnce(&mut Fake), read_only: bool) -> Served {
    let mut root = Fake::inventory(&["idle"]);
    root.edit(Query::PoolFeatures, |doc| features(doc, &NEW, "disabled"));
    *root.features.lock().unwrap() = Host {
        about: Ok(BTreeMap::new()),
        own: Ok(BTreeMap::new()),
        shipped: Ok(BTreeMap::new()),
        mounts: Ok("/dev/sda1 / ext4 rw 0 0\n".into()),
    };
    prepare(&mut root);
    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::default().with_upgrades(&["tank".to_owned()]),
        read_only,
        ..scratch.listen(own_uid())
    };
    let listener = helper::bind(&listen).unwrap();
    let (root, log) = (Arc::new(root), Arc::new(Mutex::new(Vec::new())));
    let (stop, stopped) = oneshot::channel::<()>();
    let (serving, lines) = (root.clone(), log.clone());
    tokio::spawn(async move {
        let stopped = async {
            let _ = stopped.await;
        };
        let write = |line| lines.lock().unwrap().push(line);
        helper::serve(&*serving, &listen, listener, stopped, write).await;
    });
    Served {
        root,
        scratch,
        log,
        _stop: stop,
    }
}

impl Served {
    async fn plan(&self) -> UpgradePlan {
        let host = Root::features(&*self.root).await;
        UpgradePlan::inspect(&self.root.reading(&Query::PoolFeatures), &host, "tank").unwrap()
    }

    /// These are enabled once the command ran.
    fn enables(&self, names: &[&str]) {
        let mut doc = match self.root.reading(&Query::PoolFeatures) {
            Run::Success { stdout, .. } => serde_json::from_slice::<Value>(&stdout).unwrap(),
            other => panic!("{other:?}"),
        };
        features(&mut doc, names, "enabled");
        let after = common::ok(&serde_json::to_vec(&doc).unwrap());
        self.root.after(Query::PoolFeatures, after);
    }

    async fn ask(&self, op: UpgradeOp) -> (Option<Reason>, Payload) {
        let reply = self.reply(op).await;
        (reply.result.err(), reply.evidence)
    }

    async fn reply(&self, op: UpgradeOp) -> helper::Reply<Payload> {
        let socket = self.scratch.listen(own_uid()).socket;
        let request = UpgradeRequest::new(op).by("ada");
        helper::call(&socket, &request).await.unwrap()
    }

    async fn apply(&self, plan: &UpgradePlan) -> (Option<Reason>, Payload) {
        self.ask(UpgradeOp::Upgrade(Box::new(plan.clone()))).await
    }

    async fn may(&self, pool: &str) -> Option<Reason> {
        self.ask(UpgradeOp::MayUpgrade(pool.into())).await.0
    }

    /// What the history gets, without the questions.
    fn changes(&self) -> Vec<Change> {
        let log = self.log.lock().unwrap();
        log.iter()
            .filter_map(|entry| entry.change.clone())
            .collect()
    }
}

fn upgraded(names: &[&str]) -> Payload {
    Payload::Upgraded(names.iter().map(|name| (*name).to_owned()).collect())
}

#[tokio::test]
async fn the_reviewed_upgrade_runs_once() {
    let served = serve(|_| {}, false);
    assert_eq!(served.may("tank").await, None);
    let plan = served.plan().await;
    assert_eq!(plan.enables, NEW);
    served.enables(&NEW);
    assert_eq!(served.apply(&plan).await, (None, upgraded(&NEW)));
    assert_eq!(served.root.commands(), [["upgrade", "tank"]]);
    // The same request again finds nothing left to enable.
    let again = (Some(Reason::Stale), Payload::None);
    assert_eq!(served.apply(&plan).await, again);
    assert_eq!(served.root.commands().len(), 1);
    let change = |result: &str| Change {
        op: "pool.upgrade".into(),
        objects: vec!["tank".into()],
        person: Some("ada".into()),
        result: result.into(),
        error: None,
    };
    assert_eq!(served.changes(), [change("done"), change("stale")]);
}

#[tokio::test]
async fn a_failure_keeps_what_zpool_said() {
    let said = "cannot set property for 'tank': out of space";
    let fail = |root: &mut Fake| {
        root.command = Run::Error(ReadError::CommandFailed);
        *root.said.lock().unwrap() = NativeText::read(said.as_bytes(), false);
    };
    let served = serve(fail, false);
    let plan = Box::new(served.plan().await);
    served.enables(&NEW[..1]);
    let reply = served.reply(UpgradeOp::Upgrade(plan)).await;
    assert_eq!(reply.result, Err(Reason::CommandFailed));
    assert_eq!(reply.evidence, upgraded(&NEW[..1]));
    assert_eq!(reply.native.unwrap().text(), said);
    let change = served.changes().pop().unwrap();
    assert_eq!(change.result, "command_failed");
    assert_eq!(change.error.as_deref(), Some(said));
}

#[tokio::test]
async fn only_a_named_pool_is_upgraded() {
    let served = serve(|_| {}, false);
    let mut plan = served.plan().await;
    for (pool, reason) in [
        ("backup", Reason::UpgradeNotGranted),
        ("tank ", Reason::InvalidPool),
        ("-a", Reason::InvalidPool),
        ("tank -a", Reason::InvalidPool),
    ] {
        assert_eq!(served.may(pool).await, Some(reason), "{pool:?}");
        plan.pool = pool.into();
        assert_eq!(served.apply(&plan).await.0, Some(reason), "{pool:?}");
    }
    assert!(served.root.commands().is_empty());
}

#[tokio::test]
async fn no_other_grant_implies_an_upgrade() {
    let served = serve(|_| {}, false);
    let request = UpgradeRequest::new(UpgradeOp::Upgrade(Box::new(served.plan().await)));
    let listen = Listen {
        grants: Grants::new(&["tank".to_owned()])
            .with_shares(true)
            .with_schedules(true)
            .with_parameters(true),
        ..served.scratch.listen(own_uid())
    };
    let (client, stream) = tokio::net::UnixStream::pair().unwrap();
    let mut body = serde_json::to_vec(&request).unwrap();
    body.push(b'\n');
    client.try_write(&body).unwrap();
    let log = helper::answer(&*served.root, &listen, stream)
        .await
        .unwrap();
    assert!(log.contains("result=upgrade_not_granted"), "{log}");
    assert!(served.root.commands().is_empty());
}

#[tokio::test]
async fn read_only_mode_runs_nothing() {
    let served = serve(|_| {}, true);
    let plan = served.plan().await;
    assert_eq!(served.may("tank").await, Some(Reason::ReadOnly));
    let refused = (Some(Reason::ReadOnly), Payload::None);
    assert_eq!(served.apply(&plan).await, refused);
    assert!(served.root.commands().is_empty());
}

#[tokio::test]
async fn whatever_the_review_showed_has_to_be_true_still() {
    type Edit = fn(&mut Value);
    let edits: [(&str, Edit); 5] = [
        ("a feature", |doc| features(doc, &NEW[..1], "enabled")),
        ("health", |doc| {
            doc["pools"]["tank"]["properties"]["health"]["value"] = json!("DEGRADED");
        }),
        ("checkpoint", |doc| {
            doc["pools"]["tank"]["properties"]["checkpoint"] =
                json!({"value": "132096", "source": {"type": "NONE", "data": "-"}});
        }),
        ("compatibility", |doc| {
            doc["pools"]["tank"]["properties"]["compatibility"] =
                json!({"value": "legacy", "source": {"type": "LOCAL", "data": "-"}});
        }),
        ("bootfs", |doc| {
            doc["pools"]["tank"]["properties"]["bootfs"] =
                json!({"value": "tank/system", "source": {"type": "LOCAL", "data": "-"}});
        }),
    ];
    for (what, edit) in edits {
        let served = serve(|_| {}, false);
        let plan = served.plan().await;
        served.root.edit(Query::PoolFeatures, edit);
        assert_eq!(served.apply(&plan).await.0, Some(Reason::Stale), "{what}");
        assert!(served.root.commands().is_empty(), "{what}");
    }
    // What `serve` leaves out does not help either.
    let served = serve(|_| {}, false);
    let mut plan = served.plan().await;
    plan.enables.pop();
    assert_eq!(served.apply(&plan).await.0, Some(Reason::Stale));
    assert!(served.root.commands().is_empty());
}

#[tokio::test]
async fn a_suspended_pool_is_refused_before_the_command() {
    let served = serve(|_| {}, false);
    let mut plan = served.plan().await;
    served.root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["health"]["value"] = json!("SUSPENDED");
    });
    let refused = (Some(Reason::PoolSuspended), Payload::None);
    assert_eq!(served.apply(&plan).await, refused);
    // Not even a request that knows the state gets through.
    plan.health = "SUSPENDED".into();
    assert_eq!(served.apply(&plan).await, refused);
    assert!(served.root.commands().is_empty());
    assert_eq!(served.changes()[0].result, "pool_suspended");
}

#[tokio::test]
async fn another_pool_with_the_name_is_not_upgraded() {
    let served = serve(|_| {}, false);
    let plan = served.plan().await;
    assert_eq!(served.may("tank").await, None);
    served.root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["pool_guid"] = json!("7");
        doc["pools"]["tank"]["properties"]["guid"]["value"] = json!("7");
    });
    assert_eq!(served.apply(&plan).await.0, Some(Reason::IdentityChanged));
    // The grant stays with the pool that the helper found first, also for a new review.
    served.root.edit(Query::PoolList, |doc| {
        doc["pools"]["tank"]["pool_guid"] = json!("7");
        doc["pools"]["tank"]["properties"]["guid"]["value"] = json!("7");
    });
    served.root.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank"]["properties"]["guid"]["value"] = json!("70");
    });
    let plan = served.plan().await;
    assert_eq!(served.apply(&plan).await.0, Some(Reason::PoolReplaced));
    assert!(served.root.commands().is_empty());
}

#[tokio::test]
async fn a_failure_reports_what_is_enabled_now() {
    for (enabled, fails, reason) in [
        (&NEW[..1], true, Reason::CommandFailed),
        (&NEW[..0], true, Reason::CommandFailed),
        (&NEW[..], true, Reason::CommandFailed),
        (&NEW[..1], false, Reason::Unverified),
    ] {
        let fail = |root: &mut Fake| {
            if fails {
                root.command = Run::Error(ReadError::CommandFailed);
            }
        };
        let served = serve(fail, false);
        let plan = served.plan().await;
        served.enables(enabled);
        let answer = (Some(reason), upgraded(enabled));
        assert_eq!(served.apply(&plan).await, answer);
    }
    // Nothing is claimed if the features cannot be read afterwards.
    let served = serve(|_| {}, false);
    let plan = served.plan().await;
    let unread = Run::Error(ReadError::TimedOut);
    served.root.after(Query::PoolFeatures, unread);
    let answer = (Some(Reason::Unverified), Payload::None);
    assert_eq!(served.apply(&plan).await, answer);
}
