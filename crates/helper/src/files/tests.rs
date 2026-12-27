use super::*;
use std::os::unix::net::UnixStream;

use rustix::fs::XattrFlags;
use zino_core::acl::{self, Acl};

fn directory(mode: u32) -> (std::path::PathBuf, File) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("zino-may-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir(&path).unwrap();
    std::fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
    let file = open(
        CWD,
        path.to_str().unwrap(),
        DIRECTORY,
        ResolveFlags::empty(),
        0,
    )
    .unwrap();
    (path, file)
}

#[test]
fn a_restore_target_needs_the_peers_own_write_permission() {
    let me = Peer::current();
    if me.uid == 0 {
        // Root may write anywhere; the Debian guest checks other accounts.
        return;
    }
    let (open_path, open_dir) = directory(0o700);
    assert_eq!(
        may_create(&open_dir, open_path.to_str().unwrap(), &me),
        Ok(())
    );
    let (closed_path, closed_dir) = directory(0o500);
    assert_eq!(
        may_create(&closed_dir, closed_path.to_str().unwrap(), &me),
        Err(Reason::TargetNotWritable)
    );
    let unknown = Peer {
        groups: None,
        ..me.clone()
    };
    // Without root the check cannot become anyone else, so it must not answer for them.
    let mut groups = me.groups.clone().unwrap();
    groups.push(me.gid + 1);
    let more_groups = Peer {
        groups: Some(groups),
        ..me.clone()
    };
    let other_user = Peer {
        uid: me.uid + 1,
        ..me.clone()
    };
    let other_group = Peer {
        gid: me.gid + 1,
        ..me.clone()
    };
    // The kernel would read these IDs as "keep the current one".
    let no_user = Peer {
        uid: u32::MAX,
        ..me.clone()
    };
    let no_group = Peer {
        gid: u32::MAX,
        ..me.clone()
    };
    for peer in [
        unknown,
        more_groups,
        other_user,
        other_group,
        no_user,
        no_group,
    ] {
        let found = may_create(&open_dir, open_path.to_str().unwrap(), &peer);
        assert_eq!(found, Err(Reason::TargetNotWritable), "{peer:?}");
    }
    // An open directory below one that the peer cannot enter, and another directory.
    let (parent, _) = directory(0o700);
    let inner = parent.join("inner");
    std::fs::create_dir(&inner).unwrap();
    let inner_dir = File::open(&inner).unwrap();
    let inner = inner.to_str().unwrap();
    assert_eq!(may_create(&inner_dir, inner, &me), Ok(()));
    let elsewhere = may_create(&open_dir, inner, &me);
    assert_eq!(elsewhere, Err(Reason::TargetNotWritable));
    std::fs::set_permissions(&parent, Permissions::from_mode(0o600)).unwrap();
    let hidden = may_create(&inner_dir, inner, &me);
    assert_eq!(hidden, Err(Reason::TargetNotWritable));
    // The check ran in its own thread; this one may still write here.
    std::fs::write(open_path.join("still-mine"), b"").unwrap();
    for path in [open_path, closed_path, parent] {
        std::fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn the_socket_reports_the_peers_groups() {
    let (ours, _theirs) = UnixStream::pair().unwrap();
    let mut reported = peer_groups(ours.as_raw_fd()).unwrap();
    let mut own = own_groups().unwrap();
    reported.sort_unstable();
    own.sort_unstable();
    assert_eq!(reported, own);
}

#[test]
fn mount_identity_requires_the_exact_zfs_root_at_the_expected_location() {
    let entry = "77 20 0:44 / /mnt/my\\040docs rw - zfs tank/my\\040docs rw\n";
    assert!(is_zfs_mount(entry, 77, "/mnt/my docs", "tank/my docs"));
    assert!(!is_zfs_mount(entry, 78, "/mnt/my docs", "tank/my docs"));
    assert!(!is_zfs_mount(entry, 77, "/mnt/my docs", "tank/other"));
    assert!(!is_zfs_mount(
        &entry.replace("44 / /mnt", "44 /sub /mnt"),
        77,
        "/mnt/my docs",
        "tank/my docs"
    ));
    assert!(!is_zfs_mount(
        &entry.replace("- zfs", "- ext4"),
        77,
        "/mnt/my docs",
        "tank/my docs"
    ));
}

/// A live directory and one snapshot below it, without ZFS. Publishing as a
/// regular user needs Linux 6.10 or later; root can always link an unnamed file.
struct Tree(std::path::PathBuf);

impl Tree {
    fn new() -> Self {
        let (path, _) = directory(0o700);
        let tree = Self(path.canonicalize().unwrap());
        std::fs::create_dir_all(tree.snapshot("dir")).unwrap();
        std::fs::create_dir(tree.live("dir")).unwrap();
        let source = tree.snapshot("dir/report.txt");
        std::fs::write(&source, b"before").unwrap();
        std::fs::set_permissions(&source, Permissions::from_mode(0o640)).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::new(1_600_000_000, 123_456_789);
        let file = File::options().write(true).open(&source).unwrap();
        file.set_times(FileTimes::new().set_modified(old)).unwrap();
        tree
    }

    fn live(&self, path: &str) -> std::path::PathBuf {
        self.0.join(path)
    }

    fn snapshot(&self, path: &str) -> std::path::PathBuf {
        self.0.join(".zfs/snapshot/daily").join(path)
    }

    fn location(&self) -> &str {
        self.0.to_str().unwrap()
    }

    fn check(&self, path: &str) -> Result<FileFacts, Reason> {
        inspect(
            &input(path),
            self.location(),
            Some(&Peer::current()),
            two_mounts,
        )
        .map(|o| o.facts)
    }

    fn stage(&self, deadline: Instant) -> Result<Staged, Reason> {
        let facts = self.check(REPORT)?;
        let peer = Some(Peer::current());
        stage_on(
            &input(REPORT),
            self.location(),
            &facts,
            deadline,
            peer,
            two_mounts,
        )
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(self.live("dir"), Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const REPORT: &str = "dir/report.txt";

fn input(path: &str) -> RestoreInput {
    RestoreInput {
        snapshot: "tank/media@daily".into(),
        path: path.into(),
        name: "restored.txt".into(),
    }
}

/// The live dataset and its snapshot as two mounts, like ZFS.
fn two_mounts(_: &File, _: &str, source: &str) -> Result<u64, Reason> {
    Ok(if source.contains('@') { 2 } else { 1 })
}

fn soon() -> Instant {
    Instant::now() + std::time::Duration::from_secs(60)
}

#[test]
fn a_restore_copies_contents_and_metadata_and_appears_only_when_published() {
    let tree = Tree::new();
    let staged = tree.stage(soon()).unwrap();
    let names = |dir| std::fs::read_dir(tree.live(dir)).unwrap().count();
    assert_eq!(names("dir"), 0, "the staged copy has no name");
    assert_eq!(staged.publish(&|| true), Ok(()));
    let target = tree.live("dir/restored.txt");
    assert_eq!(std::fs::read(&target).unwrap(), b"before");
    let (new, old) = (
        target.metadata().unwrap(),
        tree.snapshot(REPORT).metadata().unwrap(),
    );
    assert_eq!(new.mode(), old.mode());
    assert_eq!((new.uid(), new.gid()), (old.uid(), old.gid()));
    assert_eq!(
        (new.mtime(), new.mtime_nsec()),
        (1_600_000_000, 123_456_789)
    );
    assert_eq!(names("dir"), 1);
}

#[test]
fn a_copy_without_the_acl_allows_nobody_more() {
    // The mode of the source shows the mask as the rights of the group.
    for (group, user, named_group, mask, source, copy) in [
        (0, 6, 7, 6, 0o664, 0o604),
        (6, 6, 7, 4, 0o644, 0o644),
        (4, 6, 7, 7, 0o674, 0o644),
        // The account may be one of the group or of the others, the named group of the others.
        (6, 0, 7, 7, 0o674, 0o600),
        (6, 6, 2, 7, 0o674, 0o620),
        (6, 4, 4, 7, 0o674, 0o644),
    ] {
        let tree = Tree::new();
        let report = tree.snapshot(REPORT);
        let acl = Acl {
            group,
            mask: Some(mask),
            users: [(1234, user)].into(),
            groups: [(1235, named_group)].into(),
        };
        let value = acl.encode(0o604);
        rustix::fs::setxattr(&report, acl::ACCESS, &value, XattrFlags::empty()).unwrap();
        assert_eq!(report.metadata().unwrap().mode() & 0o777, source);
        assert_eq!(tree.check(REPORT).unwrap().mode, copy, "as reviewed");
        tree.stage(soon()).unwrap().publish(&|| true).unwrap();
        let restored = tree.live("dir/restored.txt");
        assert_eq!(restored.metadata().unwrap().mode() & 0o7777, copy);
        let left = rustix::fs::getxattr(&restored, acl::ACCESS, &mut [0; 64]);
        assert_eq!(left, Err(Errno::NODATA));
    }
}

#[test]
fn a_copy_longer_than_one_buffer_is_complete() {
    let tree = Tree::new();
    let long: Vec<u8> = (0..300_000_u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(tree.snapshot(REPORT), &long).unwrap();
    tree.stage(soon()).unwrap().publish(&|| true).unwrap();
    assert!(std::fs::read(tree.live("dir/restored.txt")).unwrap() == long);
}

#[test]
fn unsafe_sources_and_targets_are_refused_before_staging() {
    use std::os::unix::fs::symlink;
    type Change = fn(&Tree);
    let cases: [(&str, &str, Change, Reason); 14] = [
        ("parent component", "../x", |_| (), Reason::BadRequest),
        ("absolute path", "/etc/passwd", |_| (), Reason::BadRequest),
        ("missing source", "dir/none", |_| (), Reason::SourceMissing),
        (
            "missing directories",
            "none/file",
            |_| (),
            Reason::SourceMissing,
        ),
        ("directory source", "dir", |_| (), Reason::UnsafeFile),
        (
            "symlinked source",
            "dir/link",
            |t| symlink("report.txt", t.snapshot("dir/link")).unwrap(),
            Reason::UnsafeFile,
        ),
        (
            "symlinked snapshot directory",
            "link/report.txt",
            |t| {
                std::fs::create_dir(t.live("link")).unwrap();
                symlink("dir", t.snapshot("link")).unwrap();
            },
            Reason::UnsafeFile,
        ),
        (
            "symlinked snapshot",
            REPORT,
            |t| {
                std::fs::rename(t.snapshot(""), t.live(".zfs/snapshot/other")).unwrap();
                symlink("other", t.live(".zfs/snapshot/daily")).unwrap();
            },
            Reason::UnsafeFile,
        ),
        (
            "symlinked live directory",
            "other/report.txt",
            |t| {
                std::fs::create_dir(t.snapshot("other")).unwrap();
                std::fs::write(t.snapshot("other/report.txt"), b"x").unwrap();
                symlink("dir", t.live("other")).unwrap();
            },
            Reason::UnsafeFile,
        ),
        (
            "setuid source",
            REPORT,
            |t| {
                std::fs::set_permissions(t.snapshot(REPORT), Permissions::from_mode(0o4755))
                    .unwrap()
            },
            Reason::UnsafeFile,
        ),
        (
            "too large",
            REPORT,
            |t| {
                let file = File::options()
                    .write(true)
                    .open(t.snapshot(REPORT))
                    .unwrap();
                file.set_len(MAX_RESTORE_BYTES + 1).unwrap();
            },
            Reason::FileTooLarge,
        ),
        (
            "existing target",
            REPORT,
            |t| std::fs::write(t.live("dir/restored.txt"), b"mine").unwrap(),
            Reason::DestinationExists,
        ),
        (
            "missing live directory",
            REPORT,
            |t| std::fs::remove_dir(t.live("dir")).unwrap(),
            Reason::DirectoryMissing,
        ),
        (
            "missing snapshot",
            REPORT,
            |t| std::fs::remove_dir_all(t.live(".zfs")).unwrap(),
            Reason::UnsafeFile,
        ),
    ];
    for (case, path, change, reason) in cases {
        let tree = Tree::new();
        change(&tree);
        assert_eq!(tree.check(path), Err(reason), "{case}");
    }
}

#[test]
fn a_file_of_exactly_the_largest_size_is_accepted() {
    let tree = Tree::new();
    let source = File::options()
        .write(true)
        .open(tree.snapshot(REPORT))
        .unwrap();
    source.set_len(MAX_RESTORE_BYTES).unwrap();
    assert_eq!(tree.check(REPORT).unwrap().bytes, MAX_RESTORE_BYTES);
}

#[test]
fn directories_need_no_permission_to_list_them() {
    let tree = Tree::new();
    let directories = [tree.snapshot("dir"), tree.live("dir"), tree.live("")];
    let set = |mode| {
        for directory in &directories {
            std::fs::set_permissions(directory, Permissions::from_mode(mode)).unwrap();
        }
    };
    set(0o300);
    let found = tree.check(REPORT);
    set(0o700);
    assert!(found.is_ok(), "{found:?}");
}

#[test]
fn a_copy_with_any_other_metadata_is_not_the_reviewed_file() {
    let tree = Tree::new();
    let meta = tree.snapshot(REPORT).metadata().unwrap();
    let facts = tree.check(REPORT).unwrap();
    let mode = meta.mode() & 0o7777;
    assert!(verify_metadata(&meta, mode, &facts));
    type Edit = fn(&mut FileFacts);
    let edits: [(&str, Edit); 6] = [
        ("size", |f| f.bytes += 1),
        ("owner", |f| f.uid += 1),
        ("group", |f| f.gid += 1),
        ("mode", |f| f.mode ^= 0o002),
        ("time", |f| f.mtime += 1),
        ("nanoseconds", |f| f.mtime_ns += 1),
    ];
    for (field, edit) in edits {
        let mut other = facts.clone();
        edit(&mut other);
        assert!(!verify_metadata(&meta, mode, &other), "{field}");
    }
}

#[test]
fn a_dangling_symlink_occupies_the_target_name() {
    let tree = Tree::new();
    std::os::unix::fs::symlink("nowhere", tree.live("dir/restored.txt")).unwrap();
    assert!(tree.check(REPORT).is_err());
}

#[test]
fn a_snapshot_must_be_its_own_mount() {
    let tree = Tree::new();
    let me = Peer::current();
    let one_mount: MountCheck = |_, _, _| Ok(1);
    let not_zfs: MountCheck = |_, _, _| Err(Reason::UnsafeFile);
    for mount in [one_mount, not_zfs, zfs_mount] {
        let found = inspect(&input(REPORT), tree.location(), Some(&me), mount);
        assert_eq!(found.err(), Some(Reason::UnsafeFile));
    }
    let live = File::open(tree.location()).unwrap();
    let real = zfs_mount(&live, tree.location(), "tank/media");
    assert_eq!(real, Err(Reason::UnsafeFile), "not a mount of its own");
    let table = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    assert_eq!(mounts(), Ok(table), "every mount is considered");
}

#[test]
fn a_changed_source_or_an_expired_deadline_stops_staging() {
    let tree = Tree::new();
    let mut facts = tree.check(REPORT).unwrap();
    facts.bytes += 1;
    let me = Peer::current();
    let stale = stage_on(
        &input(REPORT),
        tree.location(),
        &facts,
        soon(),
        Some(me),
        two_mounts,
    );
    assert_eq!(stale.err(), Some(Reason::Stale));
    assert_eq!(
        tree.stage(Instant::now()).err(),
        Some(Reason::RestoreTimeout)
    );
}

#[test]
fn nothing_is_published_after_the_target_or_the_client_changed() {
    // An entry created meanwhile is never replaced.
    let tree = Tree::new();
    let staged = tree.stage(soon()).unwrap();
    std::fs::write(tree.live("dir/restored.txt"), b"mine").unwrap();
    assert_eq!(staged.publish(&|| true), Err(Reason::DestinationExists));
    assert_eq!(
        std::fs::read(tree.live("dir/restored.txt")).unwrap(),
        b"mine"
    );

    // Another directory under the same name is not the reviewed one.
    let tree = Tree::new();
    let staged = tree.stage(soon()).unwrap();
    std::fs::rename(tree.live("dir"), tree.live("moved")).unwrap();
    std::fs::create_dir(tree.live("dir")).unwrap();
    assert_eq!(staged.publish(&|| true), Err(Reason::Stale));
    for dir in ["dir", "moved"] {
        assert_eq!(std::fs::read_dir(tree.live(dir)).unwrap().count(), 0);
    }

    let tree = Tree::new();
    assert_eq!(
        tree.stage(soon()).unwrap().publish(&|| false),
        Err(Reason::RestoreTimeout)
    );
    let mut late = tree.stage(soon()).unwrap();
    late.deadline = Instant::now();
    assert_eq!(late.publish(&|| true), Err(Reason::RestoreTimeout));
    if Peer::current().uid != 0 {
        let staged = tree.stage(soon()).unwrap();
        std::fs::set_permissions(tree.live("dir"), Permissions::from_mode(0o500)).unwrap();
        assert_eq!(staged.publish(&|| true), Err(Reason::TargetNotWritable));
    }
    assert_eq!(std::fs::read_dir(tree.live("dir")).unwrap().count(), 0);
}

#[test]
fn key_files_must_belong_to_root_and_have_no_symlink_in_their_path() {
    let tree = Tree::new();
    let key = tree.live("key");
    std::fs::write(&key, b"example words").unwrap();
    std::fs::set_permissions(&key, Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&key, tree.live("link")).unwrap();
    if Peer::current().uid != 0 {
        assert!(key_file(key.to_str().unwrap()).is_err(), "not root's");
    }
    let link = tree.live("link");
    assert!(key_file(link.to_str().unwrap()).is_err());
    assert!(key_file("/nonexistent/key").is_err());
}

proptest::proptest! {
    #[test]
    fn mount_paths_survive_the_kernels_escaping(path in r"/[ -~\t\n]{0,20}") {
        let escaped: String = path
            .chars()
            .map(|c| match c {
                ' ' | '\t' | '\n' | '\\' => format!("\\{:03o}", c as u32),
                _ => c.to_string(),
            })
            .collect();
        proptest::prop_assert_eq!(unescape(&escaped), Some(path.clone().into_bytes()));
        let row = format!("7 1 0:4 / {escaped} rw shared:1 - zfs tank/media rw\n");
        proptest::prop_assert!(is_zfs_mount(&row, 7, &path, "tank/media"));
        let twice = row.repeat(2);
        proptest::prop_assert!(!is_zfs_mount(&twice, 7, &path, "tank/media"));
    }

    #[test]
    fn mount_rows_never_panic(text in "([0-9 /\\\\a-z:-]|\n| - zfs ){0,60}") {
        let _ = is_zfs_mount(&text, 1, "/", "tank");
        let _ = unescape(&text);
    }
}

#[test]
fn a_mountpoint_is_missing_or_empty_below_directories_of_its_owner() {
    use Reason::{MountpointInUse, UnsafeMountpoint};
    let owner = Peer::current().uid;
    let (base, _) = directory(0o755);
    let make = |name: &str, mode| {
        std::fs::create_dir_all(base.join(name)).unwrap();
        std::fs::set_permissions(base.join(name), Permissions::from_mode(mode)).unwrap();
    };
    let check = |path: &str, owner| {
        let dir = open(
            CWD,
            base.to_str().unwrap(),
            DIRECTORY,
            ResolveFlags::empty(),
            0,
        );
        free_below(dir.unwrap(), path, owner)
    };
    make("empty", 0o755);
    make("closed", 0o700);
    make("full/sub", 0o755);
    make("group", 0o775);
    make("all", 0o777);
    std::fs::write(base.join("file"), "x").unwrap();
    std::os::unix::fs::symlink("empty", base.join("link")).unwrap();
    std::os::unix::fs::symlink("nowhere", base.join("dangling")).unwrap();
    for (path, expected) in [
        ("/new", Ok(())),
        ("/new/below", Ok(())),
        ("/empty", Ok(())),
        ("/empty/new", Ok(())),
        ("/closed/new", Ok(())),
        ("/full/new", Ok(())),
        // Who may write there does not matter once it is covered.
        ("/all", Ok(())),
        ("/full", Err(MountpointInUse)),
        ("/file", Err(UnsafeMountpoint)),
        ("/file/new", Err(UnsafeMountpoint)),
        ("/link", Err(UnsafeMountpoint)),
        ("/link/new", Err(UnsafeMountpoint)),
        ("/dangling", Err(UnsafeMountpoint)),
        ("/group/new", Err(UnsafeMountpoint)),
        ("/all/new", Err(UnsafeMountpoint)),
        ("/all/new/deep", Err(UnsafeMountpoint)),
    ] {
        assert_eq!(check(path, owner), expected, "{path}");
    }
    assert_eq!(check("/new", owner + 1), Err(UnsafeMountpoint));
    std::fs::remove_dir_all(&base).unwrap();
    // `/proc` is a mount, and root's rules hold from `/` on.
    assert_eq!(mountpoint("/proc"), Err(MountpointInUse));
    assert_eq!(mountpoint("/tmp/zino-new"), Err(UnsafeMountpoint));
}

#[test]
fn a_restore_that_root_granted_needs_no_right_of_the_peer() {
    if Peer::current().uid == 0 {
        return;
    }
    // Nobody without root can write there, so only the check itself shows here.
    let tree = Tree::new();
    std::fs::set_permissions(tree.live("dir"), Permissions::from_mode(0o500)).unwrap();
    assert_eq!(tree.check(REPORT), Err(Reason::TargetNotWritable));
    let granted = inspect(&input(REPORT), tree.location(), None, two_mounts);
    assert!(granted.is_ok());
    // Everything else is still refused.
    let outside = inspect(&input("../report.txt"), tree.location(), None, two_mounts);
    assert!(outside.is_err());
    std::fs::set_permissions(tree.live("dir"), Permissions::from_mode(0o700)).unwrap();
}
