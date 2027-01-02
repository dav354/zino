//! Native commands and the write lock.
//!
//! A process shares every open descriptor, and so the lock, until it runs its program. Commands
//! started here would block helpers under test elsewhere, so this needs a test binary of its own.

use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};

use zino_core::native::{NativeText, Wrote};
use zino_core::query::{Query, Run, observe_pools};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_helper::WriteLock;
use zino_system::host::{Native, Secret, run, write};

// Only a part is used here; `suite` compiles it without this.
#[allow(dead_code)]
mod common;
use common::{EMPTY, LIST, Recorder, ok};

/// Resolve test helpers from the caller's PATH; `run` itself uses a fixed Debian PATH.
fn which(name: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("{name} on PATH"))
}

fn sh() -> PathBuf {
    which("sh")
}

fn tool(name: &str) -> String {
    which(name).display().to_string()
}

async fn script(code: &str, limit: usize, timeout: Duration) -> Run {
    run(&sh(), &["-c", code], limit, timeout).await
}

const SECOND: Duration = Duration::from_secs(1);

#[tokio::test]
async fn captures_both_streams_of_a_successful_command() {
    let result = script("printf out; printf err >&2", 64, SECOND).await;
    assert_eq!(
        result,
        Run::Success {
            stdout: b"out".to_vec(),
            stderr: b"err".to_vec()
        }
    );
}

#[tokio::test]
async fn failures_are_not_successes() {
    assert_eq!(
        script("printf partial; exit 3", 64, SECOND).await,
        Run::Error(ReadError::CommandFailed)
    );
    assert_eq!(
        script("kill -9 $$", 64, SECOND).await,
        Run::Error(ReadError::CommandFailed)
    );
    let missing = run(&PathBuf::from("/nonexistent/zpool"), &[], 64, SECOND).await;
    assert_eq!(missing, Run::Error(ReadError::Unavailable));
}

#[tokio::test]
async fn slow_commands_time_out_and_are_killed() {
    let start = Instant::now();
    let result = script(
        &format!("{} 30", tool("sleep")),
        64,
        Duration::from_millis(200),
    )
    .await;
    assert_eq!(result, Run::Error(ReadError::TimedOut));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn oversized_output_is_truncated_not_parsed() {
    let head = tool("head");
    for code in [
        format!("{head} -c 100000 /dev/zero"),
        format!("{head} -c 100000 /dev/zero >&2"),
    ] {
        let start = Instant::now();
        assert_eq!(
            script(&code, 1000, Duration::from_secs(5)).await,
            Run::Error(ReadError::Truncated)
        );
        assert!(start.elapsed() < Duration::from_secs(4));
    }
    let exact = script(&format!("{head} -c 1000 /dev/zero"), 1000, SECOND).await;
    assert!(matches!(exact, Run::Success { stdout, .. } if stdout.len() == 1000));
}

#[tokio::test]
async fn the_environment_is_not_inherited() {
    let result = script(
        r#"printf '%s|%s|%s' "${HOME-unset}" "$LC_ALL" "$PATH""#,
        256,
        SECOND,
    )
    .await;
    let Run::Success { stdout, .. } = result else {
        panic!("{result:?}")
    };
    assert_eq!(stdout, b"unset|C|/usr/sbin:/usr/bin:/sbin:/bin");
}

#[test]
fn fixed_queries_match_the_debian_guest() {
    let probes = common::probes();
    for (query, probe) in [
        Query::Version,
        Query::PoolList,
        Query::PoolStatus,
        Query::PoolFeatures,
        Query::DatasetList,
        Query::DatasetProperties,
    ]
    .into_iter()
    .zip(std::iter::once(&probes["baseline"][1]).chain(probes["empty"].as_array().unwrap()))
    {
        let argv: Vec<_> = std::iter::once(query.program())
            .chain(query.args().iter().copied())
            .collect();
        assert_eq!(serde_json::json!(argv), probe["argv"]);
    }
}

#[test]
fn snapshot_queries_match_the_guest_and_stop_at_the_selected_dataset() {
    // The guest ran these without the column that the first two have now.
    let (tree, own) = ("name,guid,creation", "name,guid,creation,used");
    for (query, columns, probe) in [
        (Query::Snapshots("tank/media".into()), own, "depth-one"),
        (
            Query::Snapshots("tank/media/volume".into()),
            own,
            "volume-list",
        ),
        (
            Query::SnapshotTree("tank/media".into()),
            tree,
            "after-collision",
        ),
    ] {
        let mut argv: Vec<_> = std::iter::once(query.program())
            .chain(query.args())
            .collect();
        let shown = argv.iter_mut().find(|arg| **arg == columns).unwrap();
        *shown = tree;
        assert_eq!(
            serde_json::json!(argv),
            common::dataset_probe(probe)["argv"]
        );
    }
}

#[test]
fn lifecycle_queries_match_the_native_probes() {
    for (query, probe) in [
        (
            Query::Origin("tank/media/last-clone".into()),
            "clone-origin-alice",
        ),
        (
            Query::SnapshotState {
                anchor: "tank/media/deferred@send".into(),
                recursive: false,
            },
            "deferred-alice",
        ),
        (
            Query::SnapshotState {
                anchor: "tank/media".into(),
                recursive: true,
            },
            "snap-state-alice",
        ),
        (
            Query::Bookmarks("tank/media/docs".into()),
            "bookmarks-alice",
        ),
        (
            Query::DestroyPreview {
                target: "tank/media/old@two".into(),
                recursive: false,
            },
            "dry-one-alice",
        ),
        (
            Query::DestroyPreview {
                target: "tank/media@old".into(),
                recursive: true,
            },
            "dry-snap-alice",
        ),
        (
            Query::Dependencies("tank/media/docs".into()),
            "marked-deps-alice",
        ),
    ] {
        let argv = std::iter::once(query.program())
            .chain(query.args())
            .collect::<Vec<_>>();
        assert_eq!(
            serde_json::json!(argv),
            common::lifecycle_probe(probe)["argv"],
            "{probe}"
        );
    }
}

#[test]
fn the_task_status_query_matches_the_guest_capture() {
    let report = common::report();
    let argv: Vec<_> = std::iter::once(Query::TaskStatus.program())
        .chain(Query::TaskStatus.args().iter().copied())
        .collect();
    assert_eq!(
        serde_json::json!(argv),
        report["stages"][0]["probes"][0]["argv"]
    );
    // History and unit queries are fixed too and name no pool.
    for query in [Query::TaskUnits, Query::ZedHistory, Query::UnitHistory] {
        assert!(
            query.args().iter().all(|a| !a.contains("tank")),
            "{query:?}"
        );
    }
}

#[tokio::test]
async fn journal_permission_errors_are_denials() {
    let report = common::report();
    let denied = &report["journal"][0];
    assert_eq!(denied["as"], "watcher");
    let result = run(
        &sh(),
        &[
            "-c",
            r#"printf '%s' "$1" >&2; exit 1"#,
            "sh",
            denied["stderr"].as_str().unwrap(),
        ],
        256,
        SECOND,
    )
    .await;
    assert_eq!(result, Run::Error(ReadError::Denied));
}

/// Measured on Debian 13; Ubuntu 26.04 and Proxmox VE 9 answer the same.
#[tokio::test]
async fn a_journal_without_scrub_units_is_empty_and_a_damaged_one_an_error() {
    let probes: serde_json::Value =
        serde_json::from_slice(&common::fixture("debian-13/journal-units.json")).unwrap();
    let fields = Query::UnitHistory.args()[6];
    let failed = Run::Error(ReadError::CommandFailed);
    let expected = [
        ok(b""),
        Run::Error(ReadError::Denied),
        failed.clone(),
        failed.clone(),
        failed.clone(),
    ];
    let probes = probes.as_array().unwrap();
    assert_eq!(probes.len(), expected.len());
    let argv = probes[0]["argv"].as_array().unwrap();
    assert_eq!(argv[1..], Query::UnitHistory.args());

    let script = r#"printf '%s' "$2" >&2; exit "$3""#;
    let answer = async |stderr: &str, exit: &str, option: &str| {
        let args = ["-c", script, "sh", option, stderr, exit];
        run(&sh(), &args, 256, SECOND).await
    };
    for (probe, expected) in probes.iter().zip(expected) {
        let result = answer(probe["stderr"].as_str().unwrap(), "1", fields).await;
        assert_eq!(result, expected, "{}", probe["name"]);
    }
    // Only this exit code, and only from the journal.
    let none = probes[0]["stderr"].as_str().unwrap();
    assert_eq!(answer(none, "2", fields).await, failed);
    assert_eq!(answer(none, "1", "-u").await, failed);
}

#[tokio::test]
async fn only_explicit_diagnostics_identify_denied_or_unsupported_queries() {
    let probes = common::probes();
    let unsupported: serde_json::Value =
        serde_json::from_slice(&common::fixture("synthetic/unsupported-get.json")).unwrap();
    let diagnostic = unsupported["stderr"].as_str().unwrap();
    for (message, flag, expected) in [
        (
            probes["denied"][0]["stderr"].as_str().unwrap(),
            "-jp",
            ReadError::Denied,
        ),
        (diagnostic, "-jp", ReadError::UnsupportedOption),
        (diagnostic, "version", ReadError::CommandFailed),
        ("unknown failure", "-j", ReadError::CommandFailed),
    ] {
        let result = run(
            &sh(),
            &["-c", r#"printf '%s' "$1" >&2; exit 2"#, "sh", message, flag],
            256,
            SECOND,
        )
        .await;
        assert_eq!(result, Run::Error(expected));
    }
}

#[tokio::test]
async fn a_populated_listing_needs_no_status_query() {
    let recorder = Recorder::new(ok(LIST), Run::Error(ReadError::CommandFailed));
    assert_eq!(observe_pools(&recorder).await.unwrap()[0].name, "tank");
    assert_eq!(recorder.calls(), [Query::PoolList]);
}

#[tokio::test]
async fn a_blank_listing_is_confirmed_by_status() {
    let recorder = Recorder::new(ok(b""), ok(EMPTY));
    assert_eq!(observe_pools(&recorder).await, Ok(Vec::new()));
    assert_eq!(recorder.calls(), [Query::PoolList, Query::PoolStatus]);

    let recorder = Recorder::new(ok(b""), Run::Error(ReadError::TimedOut));
    assert_eq!(observe_pools(&recorder).await, Err(ReadError::TimedOut));
}

#[tokio::test]
async fn a_failed_listing_is_reported_without_a_status_query() {
    for error in [
        ReadError::CommandFailed,
        ReadError::TimedOut,
        ReadError::Truncated,
        ReadError::Denied,
    ] {
        let recorder = Recorder::new(Run::Error(error), ok(EMPTY));
        assert_eq!(observe_pools(&recorder).await, Err(error));
        assert_eq!(recorder.calls(), [Query::PoolList]);
    }
}

#[test]
fn the_snapshot_command_matches_the_atomic_guest_probe() {
    let argv = common::dataset_probe("tree")["argv"].clone();
    let names: Vec<_> = argv.as_array().unwrap()[3..]
        .iter()
        .map(|n| n.as_str().unwrap().strip_suffix("@daily").unwrap())
        .collect();
    let plan = zino_core::change::Snapshot {
        dataset: "tank/media".into(),
        recursive: true,
        name: "daily".into(),
        targets: names
            .iter()
            .map(|name| zino_core::change::Target {
                name: (*name).into(),
                guid: "1".into(),
            })
            .collect(),
    };
    assert!(plan.well_formed());
    let ours: Vec<_> = std::iter::once(zino_core::query::ZFS.to_owned())
        .chain(plan.args())
        .collect();
    assert_eq!(serde_json::json!(ours), argv);
}

#[test]
fn the_settable_query_and_decoder_match_the_dataset_probe() {
    let probe = common::dataset_probe("properties-root");
    let argv: Vec<_> = std::iter::once(Query::Settable.program())
        .chain(Query::Settable.args())
        .collect();
    assert_eq!(serde_json::json!(argv), probe["argv"]);
    let stdout = probe["stdout"].as_str().unwrap().as_bytes();
    let capture = zino_core::zpool::Capture::Success {
        stdout,
        stderr: b"",
    };
    let read = zino_core::dataset::settable(capture).unwrap();
    use zino_core::change::Setting::*;
    let keys = |name: &str| read[name].values.keys().copied().collect::<Vec<_>>();
    assert_eq!(
        keys("tank/media"),
        [Compression, Atime, Recordsize, Sync, Quota, Reservation]
    );
    // A volume reports `-` for the filesystem-only properties.
    assert_eq!(keys("tank/media/volume"), [Compression, Sync, Reservation]);
    // After clearing, the dataset probe saw a local zero.
    let cleared = common::dataset_probe("restored");
    let stdout = cleared["stdout"].as_str().unwrap().as_bytes();
    let read = zino_core::dataset::settable(zino_core::zpool::Capture::Success {
        stdout,
        stderr: b"",
    })
    .unwrap();
    let quota = &read["tank/media"].values[&Quota];
    assert_eq!(
        (quota.value.as_str(), &quota.source),
        ("0", &zino_core::dataset::Source::Local)
    );
}

/// A native write as the helper runs it: mark the start, take a while, mark the end.
async fn slow_write(dir: &Path) -> bool {
    let lock = WriteLock::beside(&dir.join("helper.sock"));
    let writing = lock.acquire().unwrap();
    let code = format!(
        "echo early >&2; echo $$ >{dir}/pid; {touch} {dir}/started; {sleep} 1; \
         echo noise; echo noise >&2 && {touch} {dir}/done",
        touch = tool("touch"),
        sleep = tool("sleep"),
        dir = dir.display()
    );
    shell(dir, &code, Secret::Nothing, writing.as_fd())
        .await
        .is_ok()
}

/// A native write that is a script, with its error text in `dir`.
async fn shell(dir: &Path, code: &str, secret: Secret<'_, [u8]>, lock: BorrowedFd<'_>) -> Wrote {
    write(Native {
        program: &sh(),
        args: vec!["-c".into(), code.into()],
        secret,
        runtime: dir,
        lock,
    })
    .await
}

async fn appears(path: &Path) {
    for _ in 0..500 {
        if path.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{} never appeared", path.display());
}

/// Whether the lock becomes free. A process that another test is just starting shares
/// every open descriptor until it runs its program, and so the lock for a moment.
async fn released(lock: &WriteLock) -> bool {
    for _ in 0..500 {
        if lock.acquire().is_ok() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

const DOOMED: &str = "ZINO_TEST_DOOMED_HELPER";

#[tokio::test]
async fn a_write_outlives_its_helper_and_keeps_the_lock_until_it_ends() {
    // This test runs itself as the helper that is about to be stopped.
    if let Some(dir) = std::env::var_os(DOOMED) {
        slow_write(Path::new(&dir)).await;
        return;
    }
    for signal in [Signal::INT, Signal::TERM, Signal::HUP, Signal::KILL] {
        let scratch = common::helper::Scratch::new();
        let dir = &scratch.0;
        let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_write_outlives_its_helper_and_keeps_the_lock_until_it_ends",
            ])
            .env(DOOMED, dir)
            .stdout(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        appears(&dir.join("started")).await;
        // The whole foreground process group gets the signal, as with Ctrl-C in a terminal.
        rustix::process::kill_process_group(Pid::from_child(&helper), signal).unwrap();
        assert!(!helper.wait().unwrap().success(), "{signal:?}");
        assert!(!dir.join("done").exists(), "{signal:?}: still writing");
        let restarted = WriteLock::beside(&dir.join("helper.sock"));
        assert_eq!(restarted.acquire().err(), Some(Reason::Busy), "{signal:?}");
        // The command still holds its file, which has no name.
        let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
        let errors = std::fs::read_link(format!("/proc/{}/fd/2", pid.trim())).unwrap();
        let errors = errors.to_string_lossy();
        assert!(errors.starts_with(&*dir.to_string_lossy()), "{errors}");
        assert!(errors.ends_with(" (deleted)"), "{errors}");
        appears(&dir.join("done")).await;
        assert!(
            released(&restarted).await,
            "{signal:?}: released at the end"
        );
        let left = std::fs::read_dir(dir).unwrap();
        let mut left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["done", "pid", "started", "write.lock"], "{signal:?}");
    }
}

#[tokio::test]
async fn writes_report_success_and_take_a_secret_on_standard_input() {
    let scratch = common::helper::Scratch::new();
    let lock = WriteLock::beside(&scratch.0.join("helper.sock"));
    let writing = lock.acquire().unwrap();
    assert_eq!(lock.acquire().err(), Some(Reason::Busy), "one at a time");
    let run = async |code: &str, secret: Option<&[u8]>| {
        let secret = secret.map_or(Secret::Nothing, Secret::Given);
        shell(&scratch.0, code, secret, writing.as_fd())
            .await
            .is_ok()
    };
    assert!(run("true", None).await);
    assert!(!run("exit 3", None).await);
    let check = r#"read -r line; [ "$line" = "example words" ]"#;
    assert!(run(check, Some(b"example words")).await);
    assert!(!run(check, Some(b"something else")).await);
    assert!(!run(check, None).await, "no terminal or inherited input");
    // Either way the command holds the lock itself.
    let held = |fd| {
        format!(
            "test /proc/$$/fd/{fd} -ef {}/write.lock",
            scratch.0.display()
        )
    };
    assert!(run(&held(0), None).await);
    // Leaving the secret unread would fail the write or not, depending on who is faster.
    let read_first = format!("read -r line; {}", held(1));
    assert!(run(&read_first, Some(b"example words")).await);
    let missing = write(Native {
        program: Path::new("/nonexistent/zfs"),
        args: Vec::new(),
        secret: Secret::Nothing,
        runtime: &scratch.0,
        lock: writing.as_fd(),
    });
    assert_eq!(missing.await, Err(None));
    drop(writing);
    assert!(released(&lock).await);
    let nowhere = WriteLock::beside(&scratch.0.join("missing/helper.sock"));
    assert_eq!(nowhere.acquire().err(), Some(Reason::LockFailed));
}

/// What a script that fails says, and whether it was cut.
async fn said(code: &str, secret: Secret<'_, [u8]>) -> Option<NativeText> {
    let scratch = common::helper::Scratch::new();
    let lock = std::fs::File::open("/dev/null").unwrap();
    let wrote = shell(&scratch.0, code, secret, lock.as_fd()).await;
    let left = std::fs::read_dir(&scratch.0).unwrap().count();
    assert_eq!(left, 0, "no file with a name");
    wrote.unwrap_err()
}

#[tokio::test]
async fn a_failed_write_says_why_as_plain_text() {
    let code = r"echo out; printf 'cannot \033[31m<b>\a\nuse -r\n' >&2; exit 1";
    let text = said(code, Secret::Nothing).await.unwrap();
    assert_eq!(text.lines, ["cannot [31m<b>", "use -r"]);
    assert!(!text.cut);
    assert_eq!(said("exit 1", Secret::Nothing).await, None);
    let killed = said("echo last >&2; kill -9 $$", Secret::Nothing).await;
    assert_eq!(killed.unwrap().text(), "last");
}

#[tokio::test]
async fn a_very_long_text_neither_stops_the_command_nor_the_helper() {
    let code = format!(
        "{} -c 10485760 /dev/zero | {} '\\0' x >&2; echo; echo the end >&2; exit 1",
        tool("head"),
        tool("tr"),
    );
    let text = said(&code, Secret::Nothing).await.unwrap();
    assert!(text.cut && text.text().ends_with("xthe end"));
    assert_eq!(text.text().len(), NativeText::MAX_BYTES - 1);
    // Exactly the limit is not cut.
    let code = format!(
        "{} -c {} /dev/zero | {} '\\0' x >&2; exit 1",
        tool("head"),
        NativeText::MAX_BYTES,
        tool("tr"),
    );
    let text = said(&code, Secret::Nothing).await.unwrap();
    assert_eq!(
        (text.text().len(), text.cut),
        (NativeText::MAX_BYTES, false)
    );
}

#[tokio::test]
async fn a_command_that_reads_a_secret_says_nothing() {
    let code = "read -r line; echo \"$line\" >&2; exit 1";
    let given = said(code, Secret::Given(b"example words")).await;
    assert_eq!(given, None);
    assert_eq!(said("echo key >&2; exit 1", Secret::InFile).await, None);
}

#[tokio::test]
async fn a_write_needs_no_place_for_its_text() {
    let lock = std::fs::File::open("/dev/null").unwrap();
    let nowhere = Path::new("/nonexistent");
    let run = async |code| shell(nowhere, code, Secret::Nothing, lock.as_fd()).await;
    assert_eq!(run("echo >&2").await, Ok(()));
    assert_eq!(run("echo why >&2; exit 1").await, Err(None));
}

#[test]
fn help_goes_to_standard_output_and_wrong_options_keep_systemd_from_retrying() {
    let run = |args: &[&str]| {
        let mut zino = std::process::Command::new(env!("CARGO_BIN_EXE_zino"));
        zino.args(args).output().unwrap()
    };
    let help = run(&["--help"]);
    assert!(help.status.success() && help.stderr.is_empty());
    assert!(help.stdout.starts_with(b"Usage: zino serve"));
    let wrong = run(&["serve", "--help"]);
    assert_eq!((wrong.status.code(), wrong.stdout.len()), (Some(2), 0));
}

#[test]
fn the_version_is_that_of_the_package() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zino"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    let version = concat!("zino ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(output.stdout, version.as_bytes());
}
