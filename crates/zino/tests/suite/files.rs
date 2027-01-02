//! Rewriting files and changing their record size, through the real `serve` and helper
//! socket over an invented NAS (ADR 0043).

use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;

use crate::common::nas::{GRANT, Nas, Trouble};
use crate::common::router::{Pam, plan_id, post, reason, session, text};
use crate::common::{self, helper::Scratch};
use zino_core::acl::{Acl, Permissions};
use zino_core::change::{FileAction, FileWork, Job, JobResult, JobStep, Owner, Target};
use zino_core::dataset;
use zino_core::native::NativeText;
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_helper::{self as helper, DatasetOp, DatasetRequest, Grants, Listen, Payload, StopJob};
use zino_system::accounts::Account;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, router};

const PHOTOS: &str = "demo-media/photos/raw";

struct Site {
    nas: Arc<Nas>,
    router: Router,
    cookie: String,
    scratch: Scratch,
}

impl Site {
    async fn open(trouble: Trouble) -> Self {
        let scratch = Scratch::new();
        let nas = Arc::new(Nas::default());
        nas.trouble(trouble);
        let dir = scratch.0.join("nas");
        let router = common::nas::open_with(nas.clone(), Pam, &dir, 8080).await;
        let cookie = session(&router).await;
        Self {
            nas,
            router,
            cookie,
            scratch,
        }
    }

    /// Work on files waits for the test.
    async fn held() -> Self {
        let held = Trouble {
            held: true,
            ..Trouble::default()
        };
        Self::open(held).await
    }

    async fn post(&self, uri: &str, body: &str) -> (StatusCode, String) {
        post(&self.router, uri, Some(&self.cookie), body, None).await
    }

    async fn get(&self, uri: &str) -> String {
        text(&self.router, uri, Some(&self.cookie)).await.1
    }

    /// Review and apply a form.
    async fn apply(&self, uri: &str, body: &str) -> (StatusCode, String) {
        let (status, review) = self.post(uri, body).await;
        assert_eq!(status, StatusCode::OK, "{review}");
        let plan = format!("plan={}", plan_id(&review));
        self.post("/changes/apply", &plan).await
    }

    fn socket(&self) -> std::path::PathBuf {
        self.scratch.0.join("nas/run/helper.sock")
    }

    /// What the helper says about its job once `wanted` is true for it.
    async fn job(&self, wanted: impl Fn(&Job) -> bool) -> Job {
        for _ in 0..500 {
            let reply = helper::call(&self.socket(), &DatasetRequest::job()).await;
            if let Ok(Payload::Job(Some(job))) = reply.map(|r| r.evidence)
                && wanted(&job)
            {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the job never got there")
    }

    async fn ended(&self) -> JobResult {
        let job = self.job(|job| job.result.is_some()).await;
        // `serve` asks the helper every two seconds.
        for _ in 0..500 {
            let tasks = self.get("/api/v1/tasks").await;
            let tasks: serde_json::Value = serde_json::from_str(&tasks).unwrap();
            let shown = tasks["operations"].as_array().unwrap();
            if shown.iter().all(|task| task["outcome"] != "running") {
                return job.result.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("serve never learned of the end")
    }

    /// Whether the original is where it was, writable, with its record size.
    async fn unchanged(&self) -> bool {
        let page = self.get(&format!("/datasets/{PHOTOS}")).await;
        page.contains("Mounted")
            && page.contains("128.0 KiB")
            && self
                .nas
                .by_hand(&format!("mount -o remount,rw -- {PHOTOS}"))
    }
}

fn copying() -> String {
    format!("dataset={PHOTOS}&property=recordsize&action=set&value=1M&existing=on")
}

#[tokio::test]
async fn files_are_rewritten_in_the_background_and_shown_as_a_task() {
    let site = Site::open(Trouble::default()).await;
    let (status, result) = site
        .apply("/changes/rewrite", &format!("dataset={PHOTOS}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result.contains("Started: rewrite the files of demo-media/photos/raw"));
    assert_eq!(site.ended().await, JobResult::Done);
    assert_eq!(site.nas.ran(), ["rewrite /srv/media/photos/raw"]);
    for _ in 0..200 {
        let tasks = site.get("/api/v1/tasks").await;
        let tasks: serde_json::Value = serde_json::from_str(&tasks).unwrap();
        let shown = &tasks["operations"];
        assert_eq!(shown.as_array().unwrap().len(), 1, "{shown}");
        if shown[0]["outcome"] == "completed" {
            assert_eq!(shown[0]["account"], "alice");
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the task never completed");
}

#[tokio::test]
async fn all_files_get_the_permissions_of_the_top_directory() {
    let site = Site::open(Trouble::default()).await;
    let page = site.get(&format!("/datasets/{PHOTOS}?tab=sharing")).await;
    let form = format!("/changes/permissions?dataset={PHOTOS}");
    assert!(page.contains(&form), "{page}");
    assert!(site.get(&form).await.contains(r#"name="snapshot""#));

    let wanted = format!("dataset={PHOTOS}&snapshot=on");
    let (_, review) = site.post("/changes/permissions", &wanted).await;
    for text in [
        "Access: owner root (0), group root (0), mode 0755",
        "Snapshot first: demo-media/photos/raw@before-permissions-2",
        "Only the snapshot still has the former permissions.",
        "Links and mounted children stay as they are.",
        "zfs snapshot -- demo-media/photos/raw@before-permissions-2",
    ] {
        assert!(review.contains(text), "{text}: {review}");
    }
    let (status, done) = site.apply("/changes/permissions", &wanted).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("Started: change the permissions of all files"));
    assert_eq!(site.ended().await, JobResult::Done);
    let ran = site.nas.ran();
    let [snapshot, files] = ran.as_slice() else {
        panic!("{ran:?}")
    };
    assert!(snapshot.starts_with("snapshot -- "), "{snapshot}");
    assert_eq!(files, "permissions /srv/media/photos/raw");

    let without = format!("dataset={PHOTOS}");
    let (_, review) = site.post("/changes/permissions", &without).await;
    assert!(review.contains("nothing keeps the former permissions"));
    assert!(!review.contains("zfs snapshot"));
    // Someone else was faster.
    site.nas.set_acl(PHOTOS, Acl::default());
    let plan = format!("plan={}", plan_id(&review));
    let (_, page) = site.post("/changes/apply", &plan).await;
    assert_eq!(reason(&page), "changed");
    assert_eq!(site.nas.ran().len(), 2);
    // Not even the snapshot is taken then.
    let site = Site::open(Trouble::default()).await;
    let (_, review) = site.post("/changes/permissions", &wanted).await;
    let other = format!("dataset={PHOTOS}&owner=1000&group=0&group_right=read&others_right=none");
    let (_, faster) = site.post("/shares/directory", &other).await;
    let faster = format!("plan={}", plan_id(&faster));
    assert_eq!(site.post("/shares/apply", &faster).await.0, StatusCode::OK);
    let plan = format!("plan={}", plan_id(&review));
    let (_, page) = site.post("/changes/apply", &plan).await;
    assert_eq!(reason(&page), "changed");
    assert!(site.nas.ran().is_empty());

    // Zino would not set what the top directory has.
    site.nas.set_acl(
        PHOTOS,
        Acl {
            group: 8,
            ..Acl::default()
        },
    );
    let (status, page) = site.post("/changes/permissions", &wanted).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        page.contains("permissions that Zino does not set"),
        "{page}"
    );
}

#[tokio::test]
async fn the_snapshot_is_named_if_the_files_cannot_follow() {
    let site = Site::held().await;
    let form = format!("dataset={PHOTOS}");
    site.apply("/changes/rewrite", &form).await;
    let wanted = format!("{form}&snapshot=on");
    let (_, page) = site.apply("/changes/permissions", &wanted).await;
    assert!(page.contains("Changed: the snapshot."), "{page}");
    assert!(page.contains("The permissions of the files failed"));

    // Without the snapshot nothing else begins.
    let site = Site::open(Trouble {
        commands: vec!["snapshot".into()],
        ..Trouble::default()
    })
    .await;
    let (_, page) = site.apply("/changes/permissions", &wanted).await;
    assert_eq!(reason(&page), "command_failed");
    assert!(!page.contains("Changed: the snapshot."), "{page}");
    assert!(!site.nas.ran().iter().any(|ran| ran.starts_with("perm")));
}

#[tokio::test]
async fn a_change_of_permissions_can_be_stopped() {
    let site = Site::held().await;
    let body = format!("dataset={PHOTOS}");
    site.apply("/changes/permissions", &body).await;
    let changing = |job: &Job| job.step == JobStep::ChangingPermissions;
    let job = site.job(changing).await;
    let page = site.get(&format!("/datasets/{PHOTOS}")).await;
    assert!(page.contains("Existing files are getting new permissions."));
    let stop = format!("{body}&id={}", job.id);
    assert_eq!(site.post("/jobs/stop", &stop).await.0, StatusCode::OK);
    assert_eq!(site.ended().await, JobResult::Stopped);
    for _ in 0..200 {
        let tasks = site.get("/api/v1/tasks").await;
        if tasks.contains("changed: 0. The others keep their permissions.") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the task never ended");
}

#[tokio::test]
async fn files_that_got_former_permissions_are_reported() {
    let site = Site::held().await;
    site.apply("/changes/permissions", &format!("dataset={PHOTOS}"))
        .await;
    site.job(|job: &Job| job.step == JobStep::ChangingPermissions)
        .await;
    site.nas.set_acl(PHOTOS, Acl::default());
    site.nas.finish().await;
    assert_eq!(site.ended().await, JobResult::Failed(Reason::Unverified));
    for _ in 0..200 {
        let tasks = site.get("/api/v1/tasks").await;
        if tasks.contains("The top directory changed meanwhile.") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the task never ended");
}

#[tokio::test]
async fn permissions_of_files_need_shares_and_the_current_state() {
    let nas = Arc::new(Nas::default());
    let raw = helper::resolve(&*nas, PHOTOS).await.unwrap();
    let start = |mode| {
        let top = Permissions::plain(Owner {
            uid: 0,
            gid: 0,
            mode,
        });
        let work = FileWork {
            dataset: Target {
                name: raw.name.clone(),
                guid: raw.guid.clone(),
            },
            action: FileAction::Permissions(Box::new(top)),
            copy_from: None,
            physical: false,
        };
        DatasetRequest::new(raw.clone(), DatasetOp::Files(work))
    };
    let scratch = Scratch::new();
    let (socket, _) = limited(&nas, &scratch, PHOTOS, pending()).await;
    let reply = helper::call(&socket, &start(0o755)).await.unwrap();
    assert_eq!(reply.result, Err(Reason::SharesNotGranted));

    let site = Site::open(Trouble::default()).await;
    let grant = helper::resolve(&*site.nas, GRANT).await.unwrap();
    let ask = async |mode| {
        let request = DatasetRequest {
            grant: Some(grant.clone()),
            ..start(mode)
        };
        helper::call(&site.socket(), &request).await.unwrap().result
    };
    assert_eq!(ask(0o750).await, Err(Reason::Stale));
    // Zino never sets the set-user-ID bit.
    assert_eq!(ask(0o4755).await, Err(Reason::BadRequest));
    assert!(site.nas.ran().is_empty());
    assert_eq!(ask(0o755).await, Ok(()));
}

#[tokio::test]
async fn a_rewrite_keeps_birth_times_where_the_pool_allows_it() {
    let site = Site::open(Trouble {
        physical_rewrite: true,
        ..Trouble::default()
    })
    .await;
    let form = format!("dataset={PHOTOS}&property=compression&existing=on");
    let (_, commands) = site.post("/changes/property/commands", &form).await;
    assert!(commands.contains("rewrite -r -x -P"));
    let body = format!("dataset={PHOTOS}");
    let (_, review) = site.post("/changes/rewrite", &body).await;
    assert!(review.contains("activates the enabled pool feature feature@physical_rewrite"));
    assert!(review.contains("Incremental backups skip the rewritten files"));
    let (status, result) = site.apply("/changes/rewrite", &body).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(site.ended().await, JobResult::Done);
    assert_eq!(site.nas.ran(), ["rewrite -P /srv/media/photos/raw"]);
}

#[tokio::test]
async fn new_compression_can_be_applied_to_existing_files() {
    let site = Site::open(Trouble::default()).await;
    let form = site
        .get(&format!(
            "/changes/property?dataset={PHOTOS}&property=compression"
        ))
        .await;
    assert!(form.contains(r#"name="existing""#));
    let body = format!("dataset={PHOTOS}&property=compression&action=set&value=zstd&existing=on");
    let (status, result) = site.apply("/changes/property", &body).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(site.ended().await, JobResult::Done);
    let expected = [
        "set -- compression=zstd demo-media/photos/raw",
        "rewrite /srv/media/photos/raw",
    ];
    assert_eq!(site.nas.ran(), expected);
}

#[tokio::test]
async fn a_different_starting_record_size_needs_another_review() {
    let site = Site::open(Trouble::default()).await;
    let (_, review) = site.post("/changes/property", &copying()).await;
    let change = format!("set -- recordsize=262144 {PHOTOS}");
    assert!(site.nas.by_hand(&change));
    let (_, page) = site
        .post("/changes/apply", &format!("plan={}", plan_id(&review)))
        .await;
    assert_eq!(reason(&page), "changed");
    assert_eq!(site.nas.ran(), [change]);
}

#[tokio::test]
async fn a_new_record_size_copies_compares_and_swaps() {
    let site = Site::open(Trouble {
        busy: 1,
        ..Trouble::default()
    })
    .await;
    assert!(
        site.nas
            .by_hand(&format!("set -- quota=8796093022208 {PHOTOS}"))
    );
    assert!(
        site.nas
            .by_hand(&format!("set -- org.example:note=mine {PHOTOS}"))
    );
    assert!(site.nas.by_hand(&format!("set -- sharenfs=on {PHOTOS}")));
    assert!(site.nas.by_hand(&format!("set -- readonly=off {PHOTOS}")));
    let (status, review) = site.post("/changes/property", &copying()).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for told in ["raw-new", "raw-old", "read-only", "128K", "1M", "chattr"] {
        assert!(review.contains(told), "{told}: {review}");
    }
    // As the helper runs it, first to copy and then to compare.
    let rsync = "/usr/bin/rsync -aHAXSx --numeric-ids --delete --exclude=/.zfs";
    let (from, to) = (
        "/srv/media/photos/raw/",
        "&#39;&#60;private directory&#62;/&#39;",
    );
    for options in ["", " --dry-run --checksum --itemize-changes"] {
        let line = format!("{rsync}{options} {from} {to}");
        assert!(review.contains(&line), "{line}: {review}");
    }
    let plan = format!("plan={}", plan_id(&review));
    assert_eq!(site.post("/changes/apply", &plan).await.0, StatusCode::OK);
    // Programs still use the original at first.
    site.job(|job| job.step == JobStep::Waiting).await;
    assert_eq!(site.ended().await, JobResult::Done);
    let ran = site.nas.ran();
    let create = &ran[5];
    for option in [
        "-o canmount=noauto -o mountpoint=/run/zino/copy/",
        "-o recordsize=1048576",
        "-o casesensitivity=sensitive",
        "-o quota=8796093022208",
        "-o org.example:note=mine",
        "-o readonly=off",
    ] {
        assert!(create.contains(option), "{create}");
    }
    assert!(!create.contains("sharenfs"), "{create}");
    assert_eq!(ran[4], format!("mount -o remount,ro -- {PHOTOS}"));
    let rest = [
        "mount -- demo-media/photos/raw-new",
        "copy /srv/media/photos/raw demo-media/photos/raw-new",
        "mount -o remount,ro -- demo-media/photos/raw-new",
        "compare /srv/media/photos/raw demo-media/photos/raw-new",
        "unmount -- demo-media/photos/raw",
        "unmount -- demo-media/photos/raw",
        "unmount -- demo-media/photos/raw-new",
        "set -- canmount=noauto demo-media/photos/raw",
        "rename -- demo-media/photos/raw demo-media/photos/raw-old",
        "rename -- demo-media/photos/raw-new demo-media/photos/raw",
        "inherit -- mountpoint demo-media/photos/raw",
        "set -- canmount=on demo-media/photos/raw",
        "set -- sharenfs=on demo-media/photos/raw",
        "mount -- demo-media/photos/raw",
        "share -- demo-media/photos/raw",
    ];
    assert_eq!(ran[6..], rest);
    let page = site.get(&format!("/datasets/{PHOTOS}")).await;
    assert!(
        page.contains("1.0 MiB")
            && page
                .replace("<wbr />", "")
                .contains("/srv/media/photos/raw")
    );
    let kept = site.get(&format!("/datasets/{PHOTOS}-old")).await;
    assert!(kept.contains("Not mounted"));
}

#[tokio::test]
async fn a_failed_copy_leaves_the_original_writable_in_its_place() {
    let said = NativeText::read(b"cannot do it\n", false);
    let failing = |command: &str| Trouble {
        commands: vec![command.into()],
        said: said.clone(),
        ..Trouble::default()
    };
    for (trouble, reason) in [
        (failing("mount -o remount,ro"), Reason::InUse),
        (failing("create"), Reason::CommandFailed),
        (
            failing("mount -o remount,ro -- demo-media/photos/raw-new"),
            Reason::CopyFailed,
        ),
        (
            Trouble {
                files: Some(Reason::CopyDiffers),
                ..Trouble::default()
            },
            Reason::CopyDiffers,
        ),
        (
            failing("rename -- demo-media/photos/raw "),
            Reason::CommandFailed,
        ),
        (
            failing("rename -- demo-media/photos/raw-new"),
            Reason::CommandFailed,
        ),
    ] {
        let said = trouble.said.clone();
        let site = Site::open(trouble).await;
        site.apply("/changes/property", &copying()).await;
        assert_eq!(site.ended().await, JobResult::Failed(reason));
        let job = site.job(|job| job.result.is_some()).await;
        assert_eq!(job.native, said, "{reason:?}");
        let page = site.get(&format!("/datasets/{PHOTOS}")).await;
        assert_eq!(page.contains("cannot do it"), said.is_some(), "{page}");
        site.nas.trouble(Trouble::default());
        assert!(site.unchanged().await, "{reason:?}: {:?}", site.nas.ran());
    }
}

#[tokio::test]
async fn a_failed_create_never_unmounts_the_name_it_did_not_create() {
    let site = Site::open(Trouble {
        commands: vec!["create".into()],
        ..Trouble::default()
    })
    .await;
    site.apply("/changes/property", &copying()).await;
    assert_eq!(site.ended().await, JobResult::Failed(Reason::CommandFailed));
    assert!(!site.nas.ran().contains(&format!("unmount -- {PHOTOS}-new")));
    assert!(site.unchanged().await);
}

#[tokio::test]
async fn a_replacement_at_the_copy_name_is_never_unmounted_or_swapped() {
    let site = Site::open(Trouble {
        busy: 1,
        ..Trouble::default()
    })
    .await;
    site.apply("/changes/property", &copying()).await;
    site.job(|job| job.step == JobStep::Waiting).await;
    assert!(
        site.nas
            .by_hand(&format!("rename -- {PHOTOS}-new {PHOTOS}-away"))
    );
    assert!(site.nas.by_hand(&format!("create -- {PHOTOS}-new")));
    assert_eq!(site.ended().await, JobResult::Failed(Reason::Stale));
    assert!(!site.nas.ran().contains(&format!("unmount -- {PHOTOS}-new")));
    assert!(site.unchanged().await);
}

#[tokio::test]
async fn cleanup_does_not_remount_a_replacement_original() {
    let site = Site::held().await;
    site.apply("/changes/property", &copying()).await;
    site.nas.finish().await;
    site.job(|job| job.step == JobStep::Comparing).await;
    assert!(
        site.nas
            .by_hand(&format!("rename -- {PHOTOS} {PHOTOS}-away"))
    );
    assert!(site.nas.by_hand(&format!("create -- {PHOTOS}")));
    site.nas.finish().await;
    assert_eq!(site.ended().await, JobResult::Failed(Reason::NotRestored));
    assert_eq!(
        site.nas.ran().last(),
        Some(&format!("unmount -- {PHOTOS}-new"))
    );
}

#[tokio::test]
async fn a_changed_copy_or_new_child_prevents_the_swap() {
    for change in [
        "rollback -- demo-media/photos/raw-new@early",
        "set -- recordsize=262144 demo-media/photos/raw-new",
        "create -- demo-media/photos/raw/child",
        "create -- demo-media/photos/raw-new/child",
    ] {
        let site = Site::held().await;
        site.apply("/changes/property", &copying()).await;
        site.job(|job| job.step == JobStep::Copying).await;
        assert!(site.nas.by_hand(&format!("snapshot -- {PHOTOS}-new@early")));
        site.nas.finish().await;
        site.job(|job| job.step == JobStep::Comparing).await;
        assert!(site.nas.by_hand(change));
        site.nas.finish().await;
        assert_eq!(
            site.ended().await,
            JobResult::Failed(Reason::Stale),
            "{change}"
        );
        assert!(site.unchanged().await);
    }
}

#[tokio::test]
async fn a_stop_during_the_swap_is_refused() {
    let site = Site::open(Trouble {
        rename: Duration::from_millis(300),
        ..Trouble::default()
    })
    .await;
    site.apply("/changes/property", &copying()).await;
    let job = site.job(|job| job.step == JobStep::Swapping).await;
    let stop = format!("dataset={PHOTOS}&id={}", job.id);
    let (status, page) = site.post("/jobs/stop", &stop).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "swapping");
    assert_eq!(site.ended().await, JobResult::Done);
}

#[tokio::test]
async fn a_shared_dataset_is_shared_again() {
    let share = format!("share -- {PHOTOS}");
    for (commands, result) in [
        (
            vec!["rename -- demo-media/photos/raw-new".into()],
            JobResult::Failed(Reason::CommandFailed),
        ),
        (vec![share.clone()], JobResult::Failed(Reason::NotShared)),
    ] {
        let site = Site::open(Trouble {
            commands,
            ..Trouble::default()
        })
        .await;
        assert!(site.nas.by_hand(&format!("set -- sharenfs=on {PHOTOS}")));
        site.apply("/changes/property", &copying()).await;
        assert_eq!(site.ended().await, result);
        assert_eq!(site.nas.ran().last(), Some(&share));
    }
}

#[tokio::test]
async fn a_property_changed_meanwhile_is_not_lost() {
    let site = Site::held().await;
    site.apply("/changes/property", &copying()).await;
    site.job(|job| job.step == JobStep::Copying).await;
    let limited = format!("set -- quota=8796093022208 {PHOTOS}");
    assert!(site.nas.by_hand(&limited));
    site.nas.finish().await;
    site.nas.finish().await;
    assert_eq!(site.ended().await, JobResult::Failed(Reason::Stale));
    assert!(site.unchanged().await);
}

#[tokio::test]
async fn a_copy_from_before_a_rollback_replaces_nothing() {
    let after_new = [
        format!("rollback -r -- {PHOTOS}@b"),
        format!("snapshot -- {PHOTOS}@d"),
    ];
    let pruned = [
        format!("destroy -- {PHOTOS}@c"),
        format!("snapshot -- {PHOTOS}@d"),
    ];
    for (meanwhile, result) in [
        (
            &[format!("rollback -- {PHOTOS}@c")][..],
            JobResult::Failed(Reason::Stale),
        ),
        (
            &[format!("rollback -r -- {PHOTOS}@a")],
            JobResult::Failed(Reason::Stale),
        ),
        (&after_new, JobResult::Failed(Reason::Stale)),
        (&[format!("snapshot -- {PHOTOS}@d")], JobResult::Done),
        (&pruned, JobResult::Done),
        (
            &[format!("destroy -- {PHOTOS}@a,b,c")],
            JobResult::Failed(Reason::Stale),
        ),
    ] {
        let site = Site::open(Trouble {
            time: Duration::from_millis(300),
            ..Trouble::default()
        })
        .await;
        for name in ["a", "b", "c"] {
            assert!(site.nas.by_hand(&format!("snapshot -- {PHOTOS}@{name}")));
        }
        site.apply("/changes/property", &copying()).await;
        site.job(|job| job.step == JobStep::Copying).await;
        for command in meanwhile {
            assert!(site.nas.by_hand(command), "{command}");
        }
        assert_eq!(site.ended().await, result, "{meanwhile:?}");
        if result != JobResult::Done {
            assert!(site.unchanged().await, "{meanwhile:?}");
        }
    }
}

#[tokio::test]
async fn a_swap_that_cannot_be_undone_says_so() {
    let site = Site::open(Trouble {
        commands: vec!["inherit -- mountpoint".into()],
        ..Trouble::default()
    })
    .await;
    site.apply("/changes/property", &copying()).await;
    assert_eq!(site.ended().await, JobResult::Failed(Reason::PartlySwapped));
    // Nothing more is tried.
    let ran = site.nas.ran();
    assert_eq!(
        ran.last().unwrap(),
        &format!("inherit -- mountpoint {PHOTOS}")
    );
}

/// Another `serve` finds a job that is over. Its next page shows what the job left behind.
#[tokio::test]
async fn a_page_after_the_end_of_a_job_is_not_from_before() {
    let site = Site::open(Trouble::default()).await;
    site.apply("/changes/rewrite", &format!("dataset={PHOTOS}"))
        .await;
    assert_eq!(site.ended().await, JobResult::Done);

    let account = Account {
        uid: zino_system::host::ids().0,
        name: "alice".into(),
    };
    let nas = site.nas.clone();
    let app = App::with_reader(nas.clone(), Pam, account, 8080, IDLE, LIFETIME, nas);
    app.enable_writes(site.socket());
    let router = router(app.clone());
    let cookie = session(&router).await;
    let page = async || {
        let uri = format!("/datasets/{PHOTOS}");
        text(&router, &uri, Some(&cookie)).await.1
    };
    assert!(!page().await.contains("demo-media/later"));
    assert!(site.nas.by_hand("create -- demo-media/later"));
    app.follow().await;
    assert!(page().await.contains("demo-media/later"));
}

/// After a boot `serve` can be up before the helper that carries on with the work.
#[tokio::test]
async fn a_job_of_a_helper_that_starts_later_is_followed() {
    let site = Site::open(Trouble {
        time: Duration::from_secs(30),
        ..Trouble::default()
    })
    .await;
    let account = Account {
        uid: zino_system::host::ids().0,
        name: "alice".into(),
    };
    let nas = site.nas.clone();
    let app = App::with_reader(nas.clone(), Pam, account, 8080, IDLE, LIFETIME, nas);
    let later = site.scratch.0.join("later.sock");
    app.enable_writes(later.clone());
    let router = router(app.clone());
    let cookie = session(&router).await;
    let following = tokio::spawn(app.follow());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!following.is_finished());

    site.apply("/changes/rewrite", &format!("dataset={PHOTOS}"))
        .await;
    std::os::unix::fs::symlink(site.socket(), &later).unwrap();
    for _ in 0..500 {
        let (_, tasks) = text(&router, "/api/v1/tasks", Some(&cookie)).await;
        if tasks.contains("Rewrite the files of demo-media/photos/raw") {
            following.abort();
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("serve never asked the helper again")
}

/// Hold the write lock as another change does.
fn other_change(site: &Site) -> std::fs::File {
    let path = site.socket().with_file_name("write.lock");
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.lock().unwrap();
    file
}

#[tokio::test]
async fn a_copy_waits_for_another_change() {
    let site = Site::held().await;
    let limited = format!("set -- defaultuserquota=1073741824 {PHOTOS}");
    assert!(site.nas.by_hand(&limited));
    site.apply("/changes/property", &copying()).await;
    site.job(|job| job.step == JobStep::Copying).await;
    site.nas.finish().await;
    site.job(|job| job.step == JobStep::Comparing).await;
    let other = other_change(&site);
    // The comparison ends, and the next command finds the lock taken.
    site.nas.finish().await;
    drop(other);
    assert_eq!(site.ended().await, JobResult::Done);
    let ran = site.nas.ran();
    assert!(ran.contains(&format!("{limited}-new")), "{ran:?}");
    // Nobody shared it before.
    assert_eq!(ran.last().unwrap(), &format!("mount -- {PHOTOS}"));
}

#[tokio::test]
async fn a_copy_can_be_stopped_while_it_waits_for_another_change() {
    let site = Site::held().await;
    site.apply("/changes/property", &copying()).await;
    let job = site.job(|job| job.step == JobStep::Copying).await;
    site.nas.finish().await;
    site.job(|job| job.step == JobStep::Comparing).await;
    let other = other_change(&site);
    site.nas.finish().await;
    let stop = format!("dataset={PHOTOS}&id={}", job.id);
    assert_eq!(site.post("/jobs/stop", &stop).await.0, StatusCode::OK);
    // It looks again every two seconds.
    tokio::time::sleep(Duration::from_millis(2200)).await;
    drop(other);
    assert_eq!(site.ended().await, JobResult::Stopped);
    assert!(site.unchanged().await);
}

#[tokio::test]
async fn a_rewrite_can_be_stopped() {
    let site = Site::held().await;
    let body = format!("dataset={PHOTOS}");
    site.apply("/changes/rewrite", &body).await;
    let job = site.job(|job| job.step == JobStep::Rewriting).await;
    let stop = format!("{body}&id={}", job.id);
    assert_eq!(site.post("/jobs/stop", &stop).await.0, StatusCode::OK);
    assert_eq!(site.ended().await, JobResult::Stopped);
}

#[tokio::test]
async fn a_copy_needs_exactly_its_own_space() {
    let site = Site::open(Trouble::default()).await;
    let bytes = async |name: &str, property: &str| {
        let run = site.nas.run(Query::AllProperties(name.into())).await;
        let all = dataset::all_properties(run.capture(), name).unwrap();
        all.bytes(property).unwrap()
    };
    let limit = |quota: u64| {
        let limited = format!("set -- quota={quota} demo-media/photos");
        assert!(site.nas.by_hand(&limited));
    };
    let needed = bytes(PHOTOS, "referenced").await;
    let quota = 4 << 40;
    limit(quota);
    let fitting = quota - bytes("demo-media/photos", "available").await + needed;
    limit(fitting - 1);
    let (_, page) = site.post("/changes/property", &copying()).await;
    assert!(page.contains("too little space"), "{page}");
    limit(fitting);
    let (status, page) = site.post("/changes/property", &copying()).await;
    assert_eq!(status, StatusCode::OK, "{page}");
}

#[tokio::test]
async fn a_name_in_use_or_a_reservation_prevents_the_copy() {
    for (command, told) in [
        (
            format!("create -- {PHOTOS}-new"),
            "kept original (-old) exists",
        ),
        (
            format!("create -- {PHOTOS}-old"),
            "kept original (-old) exists",
        ),
        (
            format!("set -- refreservation=1073741824 {PHOTOS}"),
            "Remove the reservation first",
        ),
    ] {
        let site = Site::open(Trouble::default()).await;
        assert!(site.nas.by_hand(&command), "{command}");
        let (status, page) = site.post("/changes/property", &copying()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains(told), "{command}: {page}");
    }
    let site = Site::open(Trouble::default()).await;
    let none = format!("set -- refreservation=0 {PHOTOS}");
    assert!(site.nas.by_hand(&none));
    let (status, page) = site.post("/changes/property", &copying()).await;
    assert_eq!(status, StatusCode::OK, "{page}");
}

#[tokio::test]
async fn an_original_that_became_writable_is_not_replaced() {
    let site = Site::held().await;
    site.apply("/changes/property", &copying()).await;
    site.nas.finish().await;
    assert!(
        site.nas
            .by_hand(&format!("mount -o remount,rw -- {PHOTOS}"))
    );
    site.nas.finish().await;
    assert_eq!(site.ended().await, JobResult::Failed(Reason::Stale));
    assert!(site.unchanged().await);
}

#[tokio::test]
async fn work_can_be_stopped_and_only_one_runs_at_a_time() {
    let site = Site::held().await;
    site.apply("/changes/property", &copying()).await;
    let job = site.job(|job| job.step == JobStep::Copying).await;
    let (status, refused) = site
        .apply("/changes/rewrite", "dataset=demo-media/downloads")
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        refused.contains(r#"data-reason="job_running""#),
        "{refused}"
    );
    // The page follows the job a moment later than the helper reports it.
    let stop = format!("dataset={PHOTOS}&id={}", job.id);
    let page = site.get(&format!("/datasets/{PHOTOS}")).await;
    assert!(page.contains(r#"action="/jobs/stop""#));
    let wrong = site.post("/jobs/stop", &format!("{stop}1")).await;
    assert_eq!(wrong.0, StatusCode::CONFLICT);
    let (status, page) = site.post("/jobs/stop", &stop).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(site.ended().await, JobResult::Stopped);
    assert!(site.unchanged().await);
}

#[tokio::test]
async fn work_that_cannot_succeed_is_refused_before_it_starts() {
    let site = Site::open(Trouble::default()).await;
    let copy = |dataset: &str| copying().replace(PHOTOS, dataset);
    for (uri, body, told) in [
        ("property", copy("demo-media"), "cannot be replaced"),
        ("property", copy("demo-media/photos"), "has children"),
        ("property", copy("demo-media/vault"), "key of its own"),
        (
            "property",
            copying().replace("1M", "128K"),
            "already has this record size",
        ),
        (
            "property",
            copying().replace("action=set", "action=inherit"),
            "select Set",
        ),
        (
            "property",
            copying() + "&atime=off",
            "leave the other properties",
        ),
        (
            "property",
            format!("dataset={PHOTOS}&property=atime&action=set&value=on&existing=on"),
            "Only compression and record size",
        ),
        ("rewrite", "dataset=demo-media/vm".into(), "no files"),
    ] {
        let (status, page) = site.post(&format!("/changes/{uri}"), &body).await;
        assert!(!status.is_success(), "{body}");
        assert!(page.contains(told), "{told}: {page}");
    }
    assert!(site.nas.by_hand(&format!("unmount -- {PHOTOS}")));
    let (_, page) = site
        .post("/changes/rewrite", &format!("dataset={PHOTOS}"))
        .await;
    assert!(
        page.contains(&format!(
            "Mount it first with <code>zfs mount {PHOTOS}</code> as root."
        )),
        "{page}"
    );
}

/// A helper on its own socket, with the grant for `dataset` and nothing else.
async fn limited(
    nas: &Arc<Nas>,
    scratch: &Scratch,
    dataset: &str,
    stop: impl Future<Output = ()> + Send + 'static,
) -> (std::path::PathBuf, tokio::task::JoinHandle<()>) {
    let grant = helper::resolve(&**nas, dataset).await.unwrap();
    let listen = Listen {
        grants: Grants::dataset(grant),
        ..scratch.listen(common::helper::own_uid())
    };
    let socket = listen.socket.clone();
    let listener = helper::bind(&listen).unwrap();
    let nas = nas.clone();
    let served = tokio::spawn(async move {
        helper::serve(&*nas, &listen, listener, stop, |_| {}).await;
    });
    (socket, served)
}

#[tokio::test]
async fn a_job_is_told_and_stopped_only_inside_the_grant() {
    let nas = Arc::new(Nas::default());
    let scratch = Scratch::new();
    let raw = helper::resolve(&*nas, PHOTOS).await.unwrap();
    let work = FileWork {
        dataset: Target {
            name: raw.name.clone(),
            guid: raw.guid.clone(),
        },
        action: FileAction::Rewrite,
        copy_from: None,
        physical: false,
    };
    let (socket, _) = limited(&nas, &scratch, PHOTOS, pending()).await;
    // The pool cannot keep birth times, so this was planned from another state.
    let outdated = FileWork {
        physical: true,
        ..work.clone()
    };
    let start = DatasetRequest::new(raw.clone(), DatasetOp::Files(outdated));
    let refused = helper::call(&socket, &start).await.unwrap();
    assert_eq!(refused.result, Err(Reason::Stale));
    let start = DatasetRequest::new(raw, DatasetOp::Files(work.clone()));
    let reply = helper::call(&socket, &start).await.unwrap();
    let Payload::Job(Some(job)) = reply.evidence else {
        panic!("{:?}", reply.result)
    };
    std::fs::remove_file(&socket).unwrap();
    // Another helper with the same job file, but for another dataset.
    let (other, _) = limited(&nas, &scratch, "demo-media/downloads", pending()).await;
    let told = helper::call(&other, &DatasetRequest::job()).await.unwrap();
    assert_eq!(told.evidence, Payload::Job(None));
    let grant = helper::resolve(&*nas, "demo-media/downloads")
        .await
        .unwrap();
    let stop = DatasetOp::StopJob(StopJob {
        id: job.id,
        dataset: work.dataset,
    });
    let stopped = helper::call(&other, &DatasetRequest::new(grant, stop)).await;
    assert_eq!(stopped.unwrap().result, Err(Reason::NotGranted));
}

#[tokio::test]
async fn a_job_whose_helper_is_gone_has_an_unknown_outcome() {
    let nas = Arc::new(Nas::default());
    let scratch = Scratch::new();
    let raw = helper::resolve(&*nas, PHOTOS).await.unwrap();
    let work = FileWork {
        dataset: Target {
            name: raw.name.clone(),
            guid: raw.guid.clone(),
        },
        action: FileAction::Rewrite,
        copy_from: None,
        physical: false,
    };
    let (socket, served) = limited(&nas, &scratch, PHOTOS, pending()).await;
    let start = DatasetRequest::new(raw, DatasetOp::Files(work));
    assert_eq!(helper::call(&socket, &start).await.unwrap().result, Ok(()));
    served.abort();
    assert!(served.await.unwrap_err().is_cancelled());
    std::fs::remove_file(&socket).unwrap();
    let (next, _) = limited(&nas, &scratch, PHOTOS, pending()).await;
    let told = helper::call(&next, &DatasetRequest::job()).await.unwrap();
    let Payload::Job(Some(job)) = told.evidence else {
        panic!("{:?}", told.result)
    };
    assert_eq!(job.result, Some(JobResult::Unknown));
    // A native command that outlives its helper holds the lock and cannot be stopped from here.
    let left = std::fs::File::open(socket.with_file_name("job")).unwrap();
    left.lock().unwrap();
    let grant = helper::resolve(&*nas, PHOTOS).await.unwrap();
    let stop = DatasetOp::StopJob(StopJob {
        id: job.id,
        dataset: job.work.dataset,
    });
    let stopped = helper::call(&next, &DatasetRequest::new(grant, stop)).await;
    assert_eq!(stopped.unwrap().result, Err(Reason::EarlierHelper));
    let busy = helper::call(&next, &start).await.unwrap();
    assert_eq!(busy.result, Err(Reason::JobRunning));
    drop(left);
    // Nothing keeps the next one from starting.
    assert_eq!(helper::call(&next, &start).await.unwrap().result, Ok(()));
}

#[tokio::test]
async fn a_helper_that_stops_finishes_a_swap_but_no_copy() {
    // The copy lies next to the dataset, so the grant has to cover both.
    const PARENT: &str = "demo-media/photos";
    let trouble = || Trouble {
        time: Duration::from_millis(300),
        rename: Duration::from_millis(300),
        ..Trouble::default()
    };
    for (step, result) in [
        (JobStep::Swapping, JobResult::Done),
        (JobStep::Copying, JobResult::Unknown),
    ] {
        let nas = Arc::new(Nas::default());
        nas.trouble(trouble());
        let scratch = Scratch::new();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let stopped = async {
            let _ = stopped.await;
        };
        let (socket, served) = limited(&nas, &scratch, PARENT, stopped).await;
        let raw = helper::resolve(&*nas, PHOTOS).await.unwrap();
        let work = FileWork {
            dataset: Target {
                name: raw.name,
                guid: raw.guid,
            },
            action: FileAction::Recordsize("1048576".into()),
            copy_from: Some(131072),
            physical: false,
        };
        let grant = helper::resolve(&*nas, PARENT).await.unwrap();
        let outdated = FileWork {
            copy_from: Some(262144),
            ..work.clone()
        };
        let stale = DatasetRequest::new(grant.clone(), DatasetOp::Files(outdated));
        assert_eq!(
            helper::call(&socket, &stale).await.unwrap().result,
            Err(Reason::Stale)
        );
        let start = DatasetRequest::new(grant, DatasetOp::Files(work));
        assert_eq!(helper::call(&socket, &start).await.unwrap().result, Ok(()));
        let job = async |socket: &std::path::Path| {
            let told = helper::call(socket, &DatasetRequest::job()).await.unwrap();
            let Payload::Job(Some(job)) = told.evidence else {
                panic!("{:?}", told.result)
            };
            job
        };
        while job(&socket).await.step != step {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        stop.send(()).unwrap();
        served.await.unwrap();
        let (next, _) = limited(&nas, &scratch, PARENT, pending()).await;
        assert_eq!(job(&next).await.result, Some(result));
        let ran = nas.ran();
        let swapped = ran.last().unwrap() == &format!("mount -- {PHOTOS}");
        assert_eq!(swapped, step == JobStep::Swapping, "{ran:?}");
    }
}
