use super::*;
use crate::Peer;
use std::fs::Permissions;
use std::os::unix::fs::{PermissionsExt, symlink};
use zino_core::change::Target;

/// A new directory of this account's own, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("zino-jobs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn begun(dir: &Dir) -> (Jobs, Running) {
    let (jobs, mut started) = Jobs::beside(&dir.0.join("helper.sock"));
    let dataset = Target {
        name: "tank/media".into(),
        guid: "7".into(),
    };
    let grant = Grant {
        name: dataset.name.clone(),
        pool_guid: "1".into(),
        guid: dataset.guid.clone(),
    };
    let work = FileWork {
        dataset,
        action: FileAction::Rewrite,
        copy_from: None,
        physical: false,
    };
    let peer = Peer {
        uid: 1000,
        gid: 1000,
        groups: None,
    };
    let caller = Caller::new(None, &peer, &|| true);
    jobs.begin(work, grant, &caller).unwrap();
    (jobs, started.try_recv().unwrap())
}

#[test]
fn a_record_that_does_not_fit_is_not_written() {
    let dir = Dir::new("record");
    let (jobs, mut running) = begun(&dir);
    let short = serde_json::to_vec(&running.job).unwrap().len();
    let name = |length| "x".repeat(length);
    let full = "tank/media".len() + RECORD - short;
    running.job.work.dataset.name = name(full);
    running.save().unwrap();
    assert_eq!(jobs.last().unwrap().work.dataset.name.len(), full);
    running.job.work.dataset.name = name(full + 1);
    assert_eq!(
        running.save().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(jobs.last().unwrap().work.dataset.name.len(), full);
}

#[test]
fn a_record_tells_how_many_files_changed() {
    let dir = Dir::new("progress");
    let (jobs, running) = begun(&dir);
    let counted = || jobs.last().map(|job| (job.changed, job.failed));
    assert_eq!(counted(), Some((0, 0)));
    running.progress.changed.store(5, Ordering::Relaxed);
    running.progress.failed.store(2, Ordering::Relaxed);
    running.save().unwrap();
    assert_eq!(counted(), Some((5, 2)));

    // The thread ends also when the helper drops the job.
    drop(EndsWith(running.progress.clone()));
    assert!(running.progress.stop.load(Ordering::Relaxed));
}

#[tokio::test]
async fn only_the_running_job_itself_can_be_stopped() {
    let dir = Dir::new("stop");
    let (jobs, mut running) = begun(&dir);
    let stop = |id, guid: &str| StopJob {
        id,
        dataset: Target {
            name: "tank/media".into(),
            guid: guid.into(),
        },
    };
    let id = running.job.id;
    assert_eq!(jobs.stop(&stop(id, "8")), Err(Reason::Stale));
    assert_eq!(jobs.stop(&stop(id + 1, "7")), Err(Reason::Stale));
    let soon = Duration::from_millis(20);
    assert!(tokio::time::timeout(soon, running.stop()).await.is_err());
    assert_eq!(jobs.stop(&stop(id, "7")), Ok(()));
    let long = Duration::from_secs(5);
    assert!(tokio::time::timeout(long, running.stop()).await.is_ok());
    running.end(JobResult::Stopped, None);
    assert_eq!(jobs.stop(&stop(id, "7")), Err(Reason::Stale));
}

#[test]
fn a_text_that_does_not_fit_the_record_is_left_out_of_it() {
    let dir = Dir::new("text");
    let said = NativeText::read(b"cannot open", false);
    let (jobs, mut running) = begun(&dir);
    running.end(JobResult::Failed(Reason::CopyFailed), said.clone());
    assert_eq!(jobs.last().unwrap().native, said);

    let dir = Dir::new("long-text");
    let (jobs, mut running) = begun(&dir);
    let long = NativeText {
        lines: vec!["x".repeat(RECORD)],
        cut: true,
    };
    running.end(JobResult::Failed(Reason::CopyFailed), Some(long));
    let job = jobs.last().unwrap();
    assert_eq!(job.result, Some(JobResult::Failed(Reason::CopyFailed)));
    assert_eq!(job.native, None);
}

#[test]
fn the_copy_is_mounted_only_where_nobody_else_can_look() {
    let dir = Dir::new("private");
    let (owner, _) = host::ids();
    let parent = dir.0.join("copy");
    let expected = Ok(format!("{}/7", parent.display()));
    // New, and left by an earlier job.
    assert_eq!(private_directory(&parent, owner, 7), expected);
    assert_eq!(private_directory(&parent, owner, 7), expected);
    let refused = Err(Reason::CommandFailed);
    assert_eq!(private_directory(&parent, owner + 1, 7), refused);
    let link = dir.0.join("link");
    symlink(&parent, &link).unwrap();
    assert_eq!(private_directory(&link, owner, 7), refused);
    std::fs::set_permissions(&parent, Permissions::from_mode(0o710)).unwrap();
    assert_eq!(private_directory(&parent, owner, 7), refused);
    let missing = dir.0.join("missing/copy");
    assert_eq!(private_directory(&missing, owner, 7), refused);
}

#[test]
fn how_a_command_ended_decides_the_reason() {
    let rewrite = FileCommand::Rewrite { physical: false };
    let place = Mounted {
        dataset: "tank/media-new".into(),
        at: "/run/zino/copy/7".into(),
    };
    let copy = FileCommand::Copy(place.clone());
    let compare = FileCommand::Compare(place);
    let full = Some(libc::ENOSPC);
    for (command, code, output, expected) in [
        (&rewrite, Some(0), false, Ok(())),
        (&rewrite, full, false, Err(Reason::NoSpace)),
        (&rewrite, Some(1), false, Err(Reason::CommandFailed)),
        (&rewrite, None, false, Err(Reason::CommandFailed)),
        (&copy, Some(0), false, Ok(())),
        (&copy, full, false, Err(Reason::CopyFailed)),
        (&compare, Some(0), false, Ok(())),
        (&compare, Some(0), true, Err(Reason::CopyDiffers)),
        (&compare, None, false, Err(Reason::CopyFailed)),
    ] {
        let found = outcome(
            command,
            &Ended {
                code,
                output,
                errors: None,
            },
        );
        assert_eq!(found, expected, "{command:?} {code:?} {output}");
    }
}

#[tokio::test]
async fn permissions_change_only_in_a_mounted_dataset() {
    let dir = Dir::new("permissions");
    let (_jobs, running) = begun(&dir);
    let place = Mounted {
        dataset: "tank/media".into(),
        at: dir.0.to_str().unwrap().into(),
    };
    let top = zino_core::acl::Permissions::plain(zino_core::change::Owner {
        uid: 1000,
        gid: 1000,
        mode: 0o750,
    });
    let result = change_permissions(top, &place, &running).await;
    assert_eq!(result, Err(Reason::UnsafeFile));
}
