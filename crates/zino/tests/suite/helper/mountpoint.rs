use super::*;
use zino_core::change::MountpointChange;
use zino_core::dataset;

const MEDIA: &str = "tank/media";

fn plan(root: &Fake, path: Option<&str>) -> MountpointChange {
    let listed = dataset::list(root.reading(&Query::DatasetList).capture()).unwrap();
    MountpointChange::inspect(&listed, MEDIA, path).unwrap()
}

async fn send(root: &Fake, grant: &Grant, plan: MountpointChange) -> Option<Reason> {
    let request = DatasetRequest::new(grant.clone(), DatasetOp::Mountpoint(plan));
    let body = serde_json::to_vec(&request).unwrap();
    helper::handle(root, false, &granted(Some(grant)), &body)
        .await
        .reason
}

/// `tank/media` and its child as they are once they moved to `at`.
fn moved(root: &Fake, at: &str) {
    let copy = Fake::inventory(&["idle"]);
    copy.edit(Query::DatasetList, |doc| {
        set_source(doc, MEDIA, "mountpoint", at, "LOCAL", "-");
        let photos = format!("{at}/photos");
        let child = "tank/media/photos";
        set_source(doc, child, "mountpoint", &photos, "INHERITED", MEDIA);
    });
    root.after(Query::DatasetList, copy.reading(&Query::DatasetList));
}

#[tokio::test]
async fn a_filesystem_moves_with_its_children() {
    let root = Fake::inventory(&["idle"]);
    let wanted = plan(&root, Some("/srv/new"));
    assert_eq!(wanted.moves.len(), 2);
    moved(&root, "/srv/new");
    assert_eq!(send(&root, &media(), wanted.clone()).await, None);
    assert_eq!(
        root.commands(),
        [["set", "--", "mountpoint=/srv/new", MEDIA]]
    );
    // The command said yes, but they are elsewhere.
    let root = Fake::inventory(&["idle"]);
    moved(&root, "/srv/other");
    let reason = send(&root, &media(), wanted).await;
    assert_eq!(reason, Some(Reason::Unverified));
}

#[tokio::test]
async fn a_failure_says_whether_something_moved() {
    let root = Fake::inventory(&["idle"]).failing();
    let wanted = plan(&root, Some("/srv/new"));
    let reason = send(&root, &media(), wanted.clone()).await;
    assert_eq!(reason, Some(Reason::InUse));
    let root = Fake::inventory(&["idle"]).failing();
    moved(&root, "/srv/new");
    let reason = send(&root, &media(), wanted).await;
    assert_eq!(reason, Some(Reason::CommandFailed));
}

#[tokio::test]
async fn nothing_runs_for_a_path_or_filesystem_that_changed() {
    let root = Fake::inventory(&["idle"]);
    let good = plan(&root, Some("/srv/new"));
    let change = |edit: fn(&mut MountpointChange)| {
        let mut plan = good.clone();
        edit(&mut plan);
        plan
    };
    for (wanted, reason) in [
        (
            change(|p| p.moves[0].dataset.guid = "1".into()),
            Reason::Stale,
        ),
        (change(|p| p.moves.truncate(1)), Reason::Stale),
        (change(|p| p.moves[1].to = "/etc".into()), Reason::Stale),
        (
            change(|p| {
                p.path = Some("/etc/x".into());
                p.moves[0].to = "/etc/x".into();
            }),
            Reason::BadRequest,
        ),
        (change(|p| p.moves.clear()), Reason::BadRequest),
        (
            change(|p| {
                p.moves.truncate(1);
                p.moves[0].dataset.name = "tank/volume".into();
            }),
            Reason::NotGranted,
        ),
    ] {
        assert_eq!(send(&root, &media(), wanted).await, Some(reason));
    }
    // Another dataset got the path after the review.
    root.edit(Query::DatasetList, |doc| {
        set_source(doc, "tank", "mountpoint", "/srv/new", "LOCAL", "-");
    });
    let reason = send(&root, &media(), good.clone()).await;
    assert_eq!(reason, Some(Reason::MountpointInUse));

    for reason in [Reason::MountpointInUse, Reason::UnsafeMountpoint] {
        let root = Fake::inventory(&["idle"]);
        *root.mountpoint.lock().unwrap() = Err(reason);
        assert_eq!(send(&root, &media(), good.clone()).await, Some(reason));
        assert!(root.commands().is_empty());
    }
    root.set(Query::DatasetList, Run::Error(ReadError::Denied));
    let reason = send(&root, &media(), good).await;
    assert_eq!(reason, Some(Reason::StatusFailed));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_shared_child_keeps_everything_in_place() {
    for shared in ["/mnt/media", "/mnt/media/photos"] {
        let root = Fake::inventory(&["idle"]);
        let wanted = plan(&root, Some("/srv/new"));
        let line = format!("{shared} 10.0.0.1(ro)\n");
        root.exports.lock().unwrap().replace(Some(line));
        let reason = send(&root, &media(), wanted).await;
        assert_eq!(reason, Some(Reason::Shared), "{shared}");
        assert!(root.commands().is_empty());
    }
}
