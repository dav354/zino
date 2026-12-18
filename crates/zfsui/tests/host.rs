use std::path::PathBuf;
use std::time::{Duration, Instant};

use zfsui::host::{Query, Run, observe_pools, run};
use zfsui::zpool::ReadError;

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
        Run::Failed
    );
    assert_eq!(script("kill -9 $$", 64, SECOND).await, Run::Failed);
    let missing = run(&PathBuf::from("/nonexistent/zpool"), &[], 64, SECOND).await;
    assert_eq!(missing, Run::Failed);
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
    assert_eq!(result, Run::TimedOut);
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
            Run::Truncated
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
fn only_the_two_verified_queries_exist() {
    assert_eq!(
        Query::PoolList.args(),
        ["list", "-jp", "-o", "name,guid,health,size,allocated,free"]
    );
    assert_eq!(Query::PoolStatus.args(), ["status", "-j"]);
}

#[tokio::test]
async fn a_populated_listing_needs_no_status_query() {
    let recorder = Recorder::new(ok(LIST), Run::Failed);
    assert_eq!(observe_pools(&recorder).await.unwrap()[0].name, "tank");
    assert_eq!(recorder.calls(), [Query::PoolList]);
}

#[tokio::test]
async fn a_blank_listing_is_confirmed_by_status() {
    let recorder = Recorder::new(ok(b""), ok(EMPTY));
    assert_eq!(observe_pools(&recorder).await, Ok(Vec::new()));
    assert_eq!(recorder.calls(), [Query::PoolList, Query::PoolStatus]);

    let recorder = Recorder::new(ok(b""), Run::TimedOut);
    assert_eq!(observe_pools(&recorder).await, Err(ReadError::TimedOut));
}

#[tokio::test]
async fn a_failed_listing_is_reported_without_a_status_query() {
    for (list, error) in [
        (Run::Failed, ReadError::CommandFailed),
        (Run::TimedOut, ReadError::TimedOut),
        (Run::Truncated, ReadError::Truncated),
    ] {
        let recorder = Recorder::new(list, ok(EMPTY));
        assert_eq!(observe_pools(&recorder).await, Err(error));
        assert_eq!(recorder.calls(), [Query::PoolList]);
    }
}
