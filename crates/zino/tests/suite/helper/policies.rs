//! Policies for snapshots through the real socket of the helper.

use std::sync::Arc;

use tokio::sync::oneshot;

use super::*;
use crate::common::snapshots::Snapshots;
use zino_core::schedule::policy::Policy;
use zino_core::schedule::snapshots::{QUERY, Readings, Refused, SERVICE, SnapshotPlan, UNITS};
use zino_helper::{Root, ScheduleOp, ScheduleRequest, Write};

const MEDIA: &str = "tank/media";

struct Served {
    root: Arc<Fake>,
    scratch: Scratch,
    log: Arc<Mutex<Vec<String>>>,
    _stop: oneshot::Sender<()>,
}

fn allowed() -> Grants {
    Grants::dataset(media()).with_schedules(true)
}

fn keep(guid: &str, text: &str) -> Option<Policy> {
    Some(Policy {
        guid: guid.parse().unwrap(),
        recursive: true,
        keep: text.parse().unwrap(),
    })
}

fn week(text: &str) -> Option<Policy> {
    keep(&media().guid, text)
}

fn serve(grants: Grants, host: Snapshots) -> Served {
    let root = Fake::inventory(&["idle"]);
    *root.snapshots.lock().unwrap() = Some(host);
    let scratch = Scratch::new();
    let listen = Listen {
        grants,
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
        let write = |line: helper::Entry| lines.lock().unwrap().push(line.to_string());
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
    fn host(&self) -> Snapshots {
        self.root.snapshots.lock().unwrap().clone().unwrap()
    }

    fn with(&self, change: impl FnOnce(&mut Snapshots)) {
        change(self.root.snapshots.lock().unwrap().as_mut().unwrap());
    }

    async fn plan(&self, dataset: &str, after: Option<Policy>) -> Result<SnapshotPlan, Refused> {
        let readings = Readings {
            host: self.root.snapshots().await,
            units: self.root.read(QUERY).await,
        };
        SnapshotPlan::inspect(&readings.state().unwrap(), dataset, after)
    }

    async fn apply(&self, plan: &SnapshotPlan) -> Option<Reason> {
        let socket = self.scratch.listen(own_uid()).socket;
        let op = ScheduleOp::Snapshots(Box::new(plan.clone()));
        let request = ScheduleRequest::new(op).by("ada");
        helper::call(&socket, &request).await.unwrap().result.err()
    }

    async fn set(&self, dataset: &str, after: Option<Policy>) -> Option<Reason> {
        let plan = self.plan(dataset, after).await.unwrap();
        self.apply(&plan).await
    }
}

/// Without what only counts for the test.
fn state(mut host: Snapshots) -> Snapshots {
    host.tried.clear();
    (host.changes, host.fails, host.dies, host.refuses) = (0, None, false, false);
    host
}

async fn with_one() -> Snapshots {
    let served = serve(allowed(), Snapshots::default());
    assert_eq!(served.set(MEDIA, week("7d")).await, None);
    state(served.host())
}

#[tokio::test]
async fn a_policy_comes_changes_and_goes() {
    let served = serve(allowed(), Snapshots::default());
    let first = served.plan(MEDIA, week("24h 30d 12m")).await.unwrap();
    assert_eq!(served.apply(&first).await, None);
    let host = served.host();
    assert!(host.enabled && host.active);
    assert_eq!(host.files, host.loaded);
    for unit in &UNITS {
        assert_eq!(host.files[unit.name], unit.texts[0]);
    }
    assert_eq!(host.policies().get(MEDIA), week("24h 30d 12m").as_ref());
    // sanoid saw exactly what was written.
    assert_eq!(host.tried, [host.config.clone().unwrap()]);
    // The same request again: the host is no longer as the review showed it.
    assert_eq!(served.apply(&first).await, Some(Reason::Stale));

    let photos = "tank/media/photos";
    let before = served.root.commands().len();
    let covered = served.plan(photos, week("1d")).await;
    assert!(matches!(covered, Err(Refused::Policy(_))));
    assert_eq!(served.set(MEDIA, week("3d")).await, None);
    assert_eq!(served.host().policies().get(MEDIA), week("3d").as_ref());
    assert_eq!(served.root.commands().len(), before, "the timer runs on");

    assert_eq!(served.set(MEDIA, None).await, None);
    assert_eq!(state(served.host()), Snapshots::default());
    let log = served.log.lock().unwrap().join("\n");
    assert!(
        log.contains("op=schedules.snapshots dataset=tank/media keep=24h,30d,12m"),
        "{log}"
    );
    assert!(log.contains("dataset=tank/media keep=off"), "{log}");
}

#[tokio::test]
async fn a_step_that_fails_brings_everything_back() {
    let one = with_one().await;
    for (start, after) in [(Snapshots::default(), week("7d")), (one, week("3d"))] {
        let mut tested = 0;
        for fails in 1.. {
            let host = Snapshots {
                fails: Some(fails),
                ..start.clone()
            };
            let served = serve(allowed(), host);
            let result = served.set(MEDIA, after.clone()).await;
            if served.host().changes < fails {
                break;
            }
            tested += 1;
            assert_eq!(result, Some(Reason::ScheduleRefused), "change {fails}");
            assert_eq!(state(served.host()), start, "change {fails}");
        }
        // Two units, the file, the reload and the switch; or only the file.
        assert_eq!(tested, if start.enabled { 1 } else { 5 });
    }
}

#[tokio::test]
async fn whatever_a_killed_helper_leaves_can_be_finished() {
    let one = with_one().await;
    for (start, after) in [
        (Snapshots::default(), week("7d")),
        (one.clone(), week("3d")),
        (one, None),
    ] {
        for fails in 1.. {
            let host = Snapshots {
                fails: Some(fails),
                dies: true,
                ..start.clone()
            };
            let served = serve(allowed(), host);
            if served.set(MEDIA, after.clone()).await.is_none() {
                break;
            }
            served.with(|host| (host.fails, host.dies) = (None, false));
            // Nothing may be on without its file, wherever it stopped.
            let left = served.host();
            assert!(
                !left.active || left.files.contains_key(SERVICE),
                "change {fails}"
            );
            assert_eq!(
                served.set(MEDIA, after.clone()).await,
                None,
                "change {fails}"
            );
            let done = served.host();
            assert_eq!(done.policies().get(MEDIA), after.as_ref());
            assert_eq!(done.active, after.is_some());
            assert_eq!(done.files, done.loaded);
        }
    }
}

#[tokio::test]
async fn sanoid_has_the_last_word_before_anything_is_written() {
    let start = with_one().await;
    let host = Snapshots {
        refuses: true,
        ..start.clone()
    };
    let served = serve(allowed(), host);
    assert_eq!(
        served.set(MEDIA, week("3d")).await,
        Some(Reason::ScheduleRefused)
    );
    assert_eq!(served.host().changes, 0);
    assert_eq!(state(served.host()), start);
    // Taking a policy away does not need it.
    assert_eq!(served.set(MEDIA, None).await, None);
}

#[tokio::test]
async fn a_policy_needs_both_grants_and_the_reviewed_dataset() {
    let served = serve(allowed(), Snapshots::default());
    let plan = served.plan(MEDIA, week("7d")).await.unwrap();
    for (grants, reason) in [
        (Grants::dataset(media()), Reason::SchedulesNotGranted),
        (Grants::default().with_schedules(true), Reason::NotGranted),
    ] {
        let served = serve(grants, Snapshots::default());
        assert_eq!(served.apply(&plan).await, Some(reason));
        assert_eq!(served.host(), Snapshots::default());
    }

    let served = serve(allowed(), Snapshots::default());
    for outside in ["tank", "tank/other", "tank/mediathek"] {
        assert_eq!(
            served.set(outside, week("7d")).await,
            Some(Reason::NotGranted),
            "{outside}"
        );
    }
    // Another dataset has the name now, or none.
    assert_eq!(
        served.set(MEDIA, keep("5", "7d")).await,
        Some(Reason::Stale)
    );
    let gone = served.set("tank/media/gone", week("7d")).await;
    assert_eq!(gone, Some(Reason::Stale));
    assert_eq!(served.host(), Snapshots::default());
}

#[tokio::test]
async fn the_policy_of_a_missing_dataset_can_still_go() {
    let mut host = with_one().await;
    let mut policies = host.policies();
    policies.remove(MEDIA);
    policies
        .set("tank/media/gone", week("7d").unwrap())
        .unwrap();
    policies.set("backup", week("7d").unwrap()).unwrap();
    host.config = Some(policies.text());
    let served = serve(allowed(), host);
    assert_eq!(served.set("tank/media/gone", None).await, None);
    let left = served.host();
    assert_eq!(
        left.policies()
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["backup"]
    );
    assert!(left.active);
    assert_eq!(served.set("backup", None).await, Some(Reason::NotGranted));
}

#[tokio::test]
async fn a_file_changed_after_the_review_stays() {
    let served = serve(allowed(), with_one().await);
    let plan = served.plan(MEDIA, week("3d")).await.unwrap();
    let by_hand = served.host().config.unwrap() + "pre_snapshot_script = /bin/x\n";
    served.with(|host| host.config = Some(by_hand.clone()));
    assert_eq!(served.apply(&plan).await, Some(Reason::ForeignFile));
    let end = SnapshotPlan {
        after: None,
        last: true,
        ..plan
    };
    assert_eq!(served.apply(&end).await, Some(Reason::ForeignFile));
    assert_eq!(served.host().config, Some(by_hand));
}
