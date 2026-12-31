//! `status`, `tasks` and `tasks follow` against guest captures, without ZFS.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::common::nas::documents::versions;
use crate::common::{self, EMPTY, Recorder, guest, journal, ok, probes, report, stage};
use zino::cli::{self, FAILED, OK};
use zino_core::query::{Query, Run, Runner};
use zino_core::zpool::ReadError;

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

async fn status(runner: &impl Runner) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::status(runner, &mut out, &mut err).await.unwrap();
    (code, text(out), text(err))
}

async fn tasks(runner: &impl Runner) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::tasks(runner, &mut out, &mut err).await.unwrap();
    (code, text(out), text(err))
}

/// A task runner with readable units and the given journal replies.
fn task_runner(status: Run, history: [Run; 2]) -> Recorder {
    let [zed, units] = history;
    let mut runner = Recorder::new(
        Run::Error(ReadError::Unavailable),
        Run::Error(ReadError::Unavailable),
    );
    runner.replies.extend([
        (Query::TaskStatus, status),
        (Query::TaskUnits, ok(b"[]")),
        (Query::ZedHistory, zed),
        (Query::UnitHistory, units),
    ]);
    runner
}

const DENIED: Run = Run::Error(ReadError::Denied);

#[tokio::test]
async fn status_reports_versions_and_a_degraded_pool_exactly() {
    let runner = guest();
    let (code, out, err) = status(&runner).await;
    assert_eq!(code, OK, "{err}");
    assert!(err.is_empty(), "{err}");
    let recorded = probes()["baseline"][1]["stdout"].clone();
    let recorded: Value = serde_json::from_str(recorded.as_str().unwrap()).unwrap();
    for part in ["userland", "kernel"] {
        let version = recorded["zfs_version"][part].as_str().unwrap();
        assert!(out.contains(version), "{version}");
    }
    let list: Value = serde_json::from_slice(match runner.replies.get(&Query::PoolList).unwrap() {
        Run::Success { stdout, .. } => stdout,
        Run::Error(_) => unreachable!(),
    })
    .unwrap();
    let archive = &list["pools"]["archive"]["properties"];
    assert!(out.contains("\narchive\n"), "{out}");
    assert!(out.contains("  health     DEGRADED\n"), "{out}");
    for (field, key) in [
        ("size", "size"),
        ("allocated", "allocated"),
        ("free", "free"),
    ] {
        let bytes = archive[key]["value"].as_str().unwrap();
        assert!(out.contains(&format!(" ({bytes} bytes)")), "{field}: {out}");
    }
    // A populated listing needs no confirmation and nothing else is queried.
    assert_eq!(runner.calls(), [Query::Version, Query::PoolList]);
}

#[tokio::test]
async fn an_empty_host_differs_from_an_unreadable_one() {
    let mut empty = Recorder::new(ok(b""), ok(EMPTY));
    empty.replies.insert(Query::Version, DENIED);
    let (code, out, err) = status(&empty).await;
    assert_eq!(code, OK, "{err}");
    assert!(out.contains("No imported pools."));
    assert!(out.contains("OpenZFS tools   unavailable (denied)"));

    let denied = Recorder::new(DENIED, ok(EMPTY));
    let (code, out, err) = status(&denied).await;
    assert_eq!(code, FAILED);
    assert!(!out.contains("No imported pools"), "{out}");
    assert!(
        err.starts_with("zino: cannot read imported pools: denied."),
        "{err}"
    );
    assert!(err.contains("never retries as root"), "{err}");
    assert_eq!(denied.calls(), [Query::Version, Query::PoolList]);
}

#[tokio::test]
async fn terminal_controls_in_host_names_are_shown_not_executed() {
    let mut runner = guest();
    let name = "tank\u{1b}]0;owned\u{7}\u{202e}";
    common::change(&mut runner, Query::PoolList, |doc| {
        let pools = doc["pools"].as_object_mut().unwrap();
        let mut tank = pools.remove("tank").unwrap();
        tank["name"] = name.into();
        pools.insert(name.into(), tank);
    });
    let (code, out, _) = status(&runner).await;
    assert_eq!(code, OK);
    assert!(!out.contains('\u{1b}') && !out.contains('\u{7}') && !out.contains('\u{202e}'));
    assert!(out.contains(r"tank\u{1b}]0;owned\u{7}\u{202e}"), "{out}");
    assert_eq!(cli::clean("ok\tline\n"), r"ok\u{9}line\u{a}");
}

#[tokio::test]
async fn tasks_without_the_journal_still_show_the_scrub() {
    let runner = task_runner(stage("scrub-running"), [DENIED, DENIED]);
    let (code, out, err) = tasks(&runner).await;
    assert_eq!(code, OK, "{err}");
    let report = report();
    let root = &report["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "scrub-running")
        .unwrap()["probes"][0]["stdout"];
    let root: Value = serde_json::from_str(root.as_str().unwrap()).unwrap();
    let scan = &root["pools"]["tank"]["scan_stats"];
    let id = format!(
        "scrub-{}-{}",
        root["pools"]["tank"]["pool_guid"].as_str().unwrap(),
        scan["start_time"].as_str().unwrap()
    );
    assert!(out.contains(&format!("\n{id}\n")), "{out}");
    for line in [
        "  pool       tank",
        "  kind       scrub",
        "  state      running",
        "  origin     external",
        "  rate       unknown",
    ] {
        assert!(out.contains(line), "{line}: {out}");
    }
    let issued = scan["issued"].as_str().unwrap();
    let total = scan["to_examine"].as_str().unwrap();
    assert!(
        out.contains(&format!("; {issued} of {total} bytes)")),
        "{out}"
    );
    assert!(!out.contains("journal"), "{out}");
    assert!(err.contains("journal history unavailable"), "{err}");
    assert!(err.contains("Live tasks do not need it"), "{err}");
}

#[tokio::test]
async fn readable_history_is_context_not_more_tasks() {
    let runner = task_runner(stage("scrub-running"), [journal(2), journal(3)]);
    let (code, out, err) = tasks(&runner).await;
    assert_eq!(code, OK, "{err}");
    assert!(err.is_empty(), "{err}");
    let (live, history) = out
        .split_once("Recent journal entries, newest first")
        .unwrap();
    assert_eq!(live.matches("\nscrub-").count(), 1, "{live}");
    assert!(history.contains("zed      tank  eid="), "{history}");
    assert!(history.contains("class=scrub_resume"), "{history}");
    assert!(history.contains("zfs-scrub@tank.service"), "{history}");
    assert!(history.lines().filter(|l| l.starts_with("  ")).count() <= 20);
}

#[tokio::test]
async fn unreadable_task_status_fails_without_history() {
    let runner = task_runner(DENIED, [journal(2), journal(3)]);
    let (code, out, err) = tasks(&runner).await;
    assert_eq!(code, FAILED);
    assert!(out.is_empty(), "{out}");
    assert!(
        err.starts_with("zino: cannot read task status: denied."),
        "{err}"
    );
    assert_eq!(runner.calls(), [Query::TaskStatus]);
}

/// Replays task readings in order, then repeats the last one.
struct Script {
    status: Mutex<VecDeque<Run>>,
    inner: Recorder,
}

impl Runner for Script {
    async fn run(&self, query: Query) -> Run {
        if query == Query::TaskStatus {
            let next = {
                let mut queue = self.status.lock().unwrap();
                if queue.len() > 1 {
                    queue.pop_front()
                } else {
                    queue.front().cloned()
                }
            };
            self.inner.run(query).await;
            return next.unwrap();
        }
        self.inner.run(query).await
    }
}

#[tokio::test(start_paused = true)]
async fn follow_reports_pause_failure_and_recovery_of_one_scrub() {
    let paused = stage("scrub-paused");
    let Run::Success { stdout, .. } = &paused else {
        unreachable!()
    };
    let mut resumed: Value = serde_json::from_slice(stdout).unwrap();
    resumed["pools"]["tank"]["scan_stats"]["scrub_pause"] = "0".into();
    let script = Arc::new(Script {
        status: Mutex::new(VecDeque::from([
            stage("scrub-running"),
            paused,
            DENIED,
            ok(&serde_json::to_vec(&resumed).unwrap()),
        ])),
        inner: task_runner(Run::Error(ReadError::Unavailable), [DENIED, DENIED]),
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    // Paused work is read less often.
    let stop = tokio::time::sleep(3 * zino_web::live::IDLE);
    let code = cli::follow(&script, &mut out, &mut err, stop)
        .await
        .unwrap();
    let (out, err) = (text(out), text(err));
    assert_eq!(code, OK);
    let ids: std::collections::BTreeSet<_> = out
        .lines()
        .filter_map(|l| l.split_whitespace().find(|w| w.starts_with("scrub-")))
        .collect();
    assert_eq!(ids.len(), 1, "{out}");
    let order = [
        "running -> paused",
        "task status failed: denied",
        "(stale)",
        "task status readable again",
        "paused -> running",
    ];
    let mut rest = out.as_str();
    for step in order {
        let at = rest
            .find(step)
            .unwrap_or_else(|| panic!("{step} missing after: {rest}"));
        rest = &rest[at..];
    }
    assert!(!out.contains("completed"), "{out}");
    // Denied once; follow never retries the journal.
    assert_eq!(
        err.matches("journal history unavailable").count(),
        1,
        "{err}"
    );
    let calls = script.inner.calls();
    assert_eq!(calls.iter().filter(|q| **q == Query::ZedHistory).count(), 1);
    assert!(calls.iter().all(|q| matches!(
        q,
        Query::TaskStatus | Query::TaskUnits | Query::ZedHistory | Query::UnitHistory
    )));
}

#[tokio::test(start_paused = true)]
async fn interrupting_follow_stops_sampling() {
    let script = Arc::new(Script {
        status: Mutex::new(VecDeque::from([stage("scrub-running")])),
        inner: task_runner(Run::Error(ReadError::Unavailable), [journal(2), journal(3)]),
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::follow(
        &script,
        &mut out,
        &mut err,
        tokio::time::sleep(Duration::from_secs(5)),
    )
    .await
    .unwrap();
    assert_eq!(code, OK);
    let before = script.inner.calls().len();
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(script.inner.calls().len(), before);
    let samples = script
        .inner
        .calls()
        .iter()
        .filter(|q| **q == Query::TaskStatus)
        .count();
    // The first reading and one every two seconds while the scrub runs.
    assert_eq!(samples, 3);
    assert!(text(out).contains("Recent journal entries, oldest first"));
}

#[tokio::test]
async fn malformed_readings_fail_instead_of_looking_empty() {
    let runner = task_runner(ok(b"{\"pools\":"), [DENIED, DENIED]);
    let (code, out, err) = tasks(&runner).await;
    assert_eq!(code, FAILED);
    assert!(out.is_empty(), "{out}");
    assert!(
        err.starts_with("zino: cannot read task status: invalid output."),
        "{err}"
    );

    let mut pools = Recorder::new(ok(b"not json"), ok(EMPTY));
    pools
        .replies
        .insert(Query::Version, versions("zfs-2.3.9", "zfs-kmod-2.3.9"));
    let (code, out, err) = status(&pools).await;
    assert_eq!(code, FAILED);
    assert!(!out.contains("No imported pools"), "{out}");
    assert!(err.contains("invalid output"), "{err}");
}

#[tokio::test(start_paused = true)]
async fn vanished_work_is_unknown_never_completed() {
    let script = Arc::new(Script {
        status: Mutex::new(VecDeque::from([stage("scrub-running"), stage("idle")])),
        inner: task_runner(Run::Error(ReadError::Unavailable), [DENIED, DENIED]),
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let stop = tokio::time::sleep(Duration::from_secs(3));
    let code = cli::follow(&script, &mut out, &mut err, stop)
        .await
        .unwrap();
    let out = text(out);
    assert_eq!(code, OK);
    assert!(out.contains("running -> unknown"), "{out}");
    assert!(!out.contains("completed"), "{out}");
}

#[test]
fn a_command_that_cannot_start_fails() {
    let zino = |args: &[&str]| {
        let mut zino = std::process::Command::new(env!("CARGO_BIN_EXE_zino"));
        zino.args(args).env_remove("SUDO_UID").output().unwrap()
    };
    let usage = zino(&["unknown"]);
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("Usage: zino serve"));
    let helper = zino(&["helper"]);
    assert_eq!(helper.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&helper.stderr).contains("zino: "));
}
