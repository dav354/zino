use super::*;
use crate::dataset::{DatasetKind, Property, Settable, Source};

#[test]
fn subtrees_follow_components() {
    assert!(in_subtree("tank/media", "tank/media"));
    assert!(in_subtree("tank/media/photos", "tank/media"));
    assert!(!in_subtree("tank/media-old", "tank/media"));
    assert!(!in_subtree("tank", "tank/media"));
    assert!(!in_subtree("other/media", "tank/media"));
}

#[test]
fn components_cannot_name_another_dataset_or_option() {
    for ok in ["daily", "2026-12-20_10:00", "a.b c"] {
        assert!(valid_component(ok), "{ok}");
    }
    for bad in ["", "-r", "a/b", "a@b", "a#b", "a\nb", "ä", "a\0"] {
        assert!(!valid_component(bad), "{bad:?}");
    }
}

#[test]
fn only_canonical_values_are_accepted() {
    use Setting::*;
    for (setting, ok) in [
        (Compression, &["off", "on", "lz4", "zstd"][..]),
        (Atime, &["on", "off"]),
        (Sync, &["standard", "always", "disabled"]),
        (
            Recordsize,
            &["512", "131072", "1048576", "8388608", "16777216"],
        ),
        (Quota, &["none", "1", "134217728"]),
        (Reservation, &["none", "16777216"]),
    ] {
        for value in ok {
            assert_eq!(setting.canonical(value).as_deref(), Some(*value), "{value}");
        }
    }
    for (setting, bad) in [
        (Compression, &["gzip", "zstd-19", "LZ4", "", "lz4 "][..]),
        (Atime, &["yes", "relatime"]),
        (Sync, &["on", "off", "Disabled"]),
        (
            Recordsize,
            &["256", "12345", "33554432", "32M", "100K", "-1"],
        ),
        (
            Quota,
            &["0", "-5", "1.1G", "0x10", "18446744073709551616", "inherit"],
        ),
        (Reservation, &["", "none ", "1e6"]),
    ] {
        for value in bad {
            assert_eq!(setting.canonical(value), None, "{setting:?} {value:?}");
        }
    }
    assert!(!Quota.inheritable() && !Reservation.inheritable());
    assert_eq!(Quota.native("none"), "0");
    assert_eq!(Recordsize.feature("1048576"), Some("feature@large_blocks"));
    assert_eq!(Recordsize.canonical("16M").as_deref(), Some("16777216"));
    // People may use units; a plan for the helper holds decimal bytes only.
    for (value, bytes) in [
        ("128K", "131072"),
        ("0131072", "131072"),
        ("1 MiB", "1048576"),
    ] {
        assert_eq!(Recordsize.canonical(value).as_deref(), Some(bytes));
    }
    assert_eq!(Quota.canonical("1.5T").as_deref(), Some("1649267441664"));
    let target = Row {
        name: "tank".into(),
        guid: "1".into(),
        value: "0".into(),
        source: Source::Default,
    };
    let quota = |value: &str| PropertyChange {
        dataset: "tank".into(),
        setting: Quota,
        action: PropertyAction::Set(value.into()),
        rows: vec![target.clone()],
    };
    assert!(quota("1024").well_formed());
    assert!(!quota("1K").well_formed() && !quota("01024").well_formed());
    assert_eq!(Recordsize.feature("131072"), None);
    assert_eq!(Compression.feature("on"), None);
}

fn volume(size: u64, block_size: Option<u64>) -> Create {
    Create {
        parent: Target {
            name: "tank/media".into(),
            guid: "1".into(),
        },
        name: "tank/media/disk".into(),
        volume: Some(Volume { size, block_size }),
        encrypted: false,
        mountpoint: None,
        properties: Vec::new(),
        inherited: Vec::new(),
    }
}

#[test]
fn volumes_need_whole_blocks_of_a_supported_size() {
    const KIB: u64 = 1024;
    for (size, block) in [
        (16 * KIB, None),
        (512, Some(512)),
        (LARGE_BLOCK, Some(LARGE_BLOCK)),
    ] {
        assert!(volume(size, block).well_formed(), "{size} {block:?}");
    }
    for (size, block) in [
        (0, None),
        (8 * KIB, None),
        (256, Some(256)),
        (24 * KIB, Some(24 * KIB)),
        (2 * LARGE_BLOCK, Some(2 * LARGE_BLOCK)),
    ] {
        assert!(!volume(size, block).well_formed(), "{size} {block:?}");
    }
    let encrypted = Create {
        encrypted: true,
        ..volume(16 * KIB, None)
    };
    assert!(!encrypted.well_formed());
    let repeated = Create {
        volume: None,
        properties: vec![(Setting::Atime, "off".into()); 2],
        ..volume(0, None)
    };
    assert!(!repeated.well_formed(), "one value per property");
}

#[test]
fn a_created_dataset_must_report_every_planned_value_and_source() {
    let plan = Create {
        volume: None,
        properties: vec![(Setting::Atime, "off".into())],
        inherited: vec![(Setting::Compression, "lz4".into(), Source::Default)],
        ..volume(0, None)
    };
    let listed: BTreeMap<String, Dataset> = [(
        plan.name.clone(),
        Dataset {
            guid: 7,
            used_bytes: 0,
            available_bytes: 0,
            referenced_bytes: 0,
            kind: DatasetKind::Filesystem {
                mounted: true,
                mountpoint: Property {
                    value: "/x".into(),
                    source: Source::Default,
                },
            },
        },
    )]
    .into();
    let reported = |guid, atime: (&str, Source), compression: (&str, Source)| {
        let value = |(value, source): (&str, Source)| Property {
            value: value.to_owned(),
            source,
        };
        let values = [
            (Setting::Atime, value(atime)),
            (Setting::Compression, value(compression)),
        ];
        let settable = Settable {
            guid,
            values: values.into(),
        };
        plan.verified(&listed, &[(plan.name.clone(), settable)].into())
    };
    use crate::dataset::Source::{Default, Local};
    assert!(reported(7, ("off", Local), ("lz4", Default)));
    assert!(!reported(8, ("off", Local), ("lz4", Default)), "replaced");
    assert!(!reported(7, ("on", Local), ("lz4", Default)));
    assert!(!reported(7, ("off", Default), ("lz4", Default)));
    assert!(!reported(7, ("off", Local), ("zstd", Default)));
    assert!(!reported(7, ("off", Local), ("lz4", Local)));
}

#[test]
fn a_passphrase_is_passed_on_unchanged_but_never_printed() {
    let text = "ä \\ \"example\" words";
    let secret: Passphrase = serde_json::from_value(serde_json::json!(text)).unwrap();
    assert_eq!(secret.bytes(), text.as_bytes());
    assert_eq!(format!("{secret:?}"), "Passphrase([redacted])");
}

#[test]
fn a_passphrase_survives_hex_and_anything_else_is_refused() {
    let text = "ä \\ \"example\" words";
    let secret: Passphrase = serde_json::from_value(serde_json::json!(text)).unwrap();
    let hex = secret.hex().to_string();
    assert_eq!(hex, "c3a4205c20226578616d706c652220776f726473");
    assert!(Passphrase::from_hex(&hex) == Some(secret));
    for (case, wrong) in [
        ("plain text", "example words"),
        ("odd length", "616"),
        ("sign", "+1"),
        ("not a digit", "6g"),
        ("two-byte character", "é"),
        ("not UTF-8", "ff"),
    ] {
        assert!(Passphrase::from_hex(wrong).is_none(), "{case}");
    }
}

const PHOTOS: &str = "tank/media/photos";

/// A filesystem that uses the key of `root`.
fn keyed(root: &str, status: &str, mounted: bool) -> KeyState {
    KeyState {
        guid: 1,
        root: root.into(),
        format: "passphrase".into(),
        location: "prompt".into(),
        status: status.into(),
        mount: Some(KeyMount {
            mounted,
            mountpoint: "/mnt/photos".into(),
            canmount: "on".into(),
            shared: false,
        }),
    }
}

#[test]
fn a_key_action_needs_the_matching_key_state() {
    use KeyAction::*;
    const FILE: &str = "file:///etc/zfs/photos.key";
    for (action, status, mounted, location, planned) in [
        (Load, "unavailable", false, "prompt", true),
        (Load, "unavailable", false, FILE, true),
        (Load, "available", false, "prompt", false),
        (Load, "unavailable", true, "prompt", false),
        (Unload, "available", false, "prompt", true),
        (Unload, "available", true, FILE, true),
        (Unload, "unavailable", false, "prompt", false),
        (Change, "available", true, "prompt", true),
        (Change, "unavailable", false, "prompt", false),
        (Change, "available", false, FILE, false),
    ] {
        let state = KeyState {
            location: location.into(),
            ..keyed(PHOTOS, status, mounted)
        };
        let plan = KeyPlan::inspect(&[(PHOTOS.into(), state)].into(), PHOTOS, action, "tank");
        let case = format!("{action:?} {status} mounted={mounted} {location}");
        assert_eq!(plan.is_ok(), planned, "{case}");
    }
}

#[test]
fn only_a_plain_absolute_path_is_a_key_file() {
    for (location, path) in [
        ("file:///etc/zfs/key", Some("/etc/zfs/key")),
        ("file:///my key", Some("/my key")),
        ("file://etc/zfs/key", None),
        ("file:///", None),
        ("file:///etc/../key", None),
        ("file:///etc/./key", None),
        ("file:///etc//key", None),
        ("file:///etc/key\n", None),
        ("https://example.invalid/key", None),
        ("prompt", None),
    ] {
        let state = KeyState {
            location: location.into(),
            ..keyed(PHOTOS, "unavailable", false)
        };
        let states = [(PHOTOS.into(), state)].into();
        let plan = KeyPlan::inspect(&states, PHOTOS, KeyAction::Load, "tank").ok();
        let found = plan.as_ref().and_then(KeyPlan::file);
        assert_eq!(found, path, "{location:?}");
    }
}

#[test]
fn a_key_stays_loaded_while_another_mounted_filesystem_needs_it() {
    let photos = |edit: fn(&mut KeyMount)| {
        let mut state = keyed(PHOTOS, "available", true);
        edit(state.mount.as_mut().unwrap());
        state
    };
    let mounted = || photos(|_| ());
    let unmounted = || photos(|mount| mount.mounted = false);
    let sibling = "tank/media/clone";
    let child = "tank/media/photos/2026";
    for (case, state, other, planned) in [
        ("alone and mounted", mounted(), None, true),
        ("alone and unmounted", unmounted(), None, true),
        (
            "exported while mounted",
            photos(|m| m.shared = true),
            None,
            false,
        ),
        (
            "mounted by something else",
            photos(|m| m.mountpoint = "legacy".into()),
            None,
            false,
        ),
        (
            "exported but not mounted",
            photos(|m| (m.shared, m.mounted) = (true, false)),
            None,
            true,
        ),
        (
            "a mounted clone uses the key",
            unmounted(),
            Some((sibling, keyed(PHOTOS, "available", true))),
            false,
        ),
        (
            "an unmounted clone uses the key",
            mounted(),
            Some((sibling, keyed(PHOTOS, "available", false))),
            true,
        ),
        (
            "a child with its own key would be unmounted too",
            mounted(),
            Some((child, keyed(child, "available", true))),
            false,
        ),
        (
            "nothing is unmounted, so that child stays",
            unmounted(),
            Some((child, keyed(child, "available", true))),
            true,
        ),
        (
            "an unrelated filesystem is mounted",
            mounted(),
            Some((sibling, keyed(sibling, "available", true))),
            true,
        ),
    ] {
        let mut states = BTreeMap::from([(PHOTOS.to_owned(), state)]);
        states.extend(other.map(|(name, state)| (name.to_owned(), state)));
        let plan = KeyPlan::inspect(&states, PHOTOS, KeyAction::Unload, "tank/media");
        assert_eq!(plan.is_ok(), planned, "{case}");
    }
}

#[test]
fn a_loaded_key_mounts_what_it_can_and_says_why_not() {
    let place = |guid, mountpoint: &str, canmount: &str| {
        let mut key = keyed(PHOTOS, "unavailable", false);
        key.guid = guid;
        let mount = key.mount.as_mut().unwrap();
        (mount.mountpoint, mount.canmount) = (mountpoint.into(), canmount.into());
        key
    };
    let volume = KeyState {
        mount: None,
        ..place(9, "", "")
    };
    let states = BTreeMap::from([
        (PHOTOS.to_owned(), place(1, "/mnt/photos", "noauto")),
        ("tank/media/a".into(), place(2, "/mnt/photos/z/in", "on")),
        (
            "tank/media/photos/z".into(),
            place(3, "/mnt/photos/z", "on"),
        ),
        (
            "tank/media/photos/late".into(),
            place(4, "/mnt/l", "noauto"),
        ),
        ("tank/media/photos/old".into(), place(5, "legacy", "on")),
        ("tank/media/photos/etc".into(), place(6, "/etc", "on")),
        ("tank/media/0".into(), place(7, "/mnt/photos", "on")),
        ("tank/media/photos/vm".into(), volume),
    ]);
    let plan = KeyPlan::inspect(&states, PHOTOS, KeyAction::Load, "tank").unwrap();
    let names: Vec<_> = plan.mounts().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, [PHOTOS, "tank/media/photos/z", "tank/media/a"]);
    let stays: BTreeMap<_, _> = plan
        .unlocked()
        .into_iter()
        .filter_map(|(name, mount)| Some((name, mount.err()?)))
        .collect();
    let expected = BTreeMap::from([
        ("tank/media/photos/late", Unmounted::Canmount("noauto")),
        ("tank/media/photos/old", Unmounted::NoPath("legacy")),
        ("tank/media/photos/etc", Unmounted::System("/etc")),
        ("tank/media/0", Unmounted::Hidden(PHOTOS)),
        ("tank/media/photos/vm", Unmounted::Volume),
    ]);
    assert_eq!(stays, expected);
    // Nothing is mounted for the other two.
    let mut open = states.clone();
    for key in open.values_mut() {
        key.status = "available".into();
    }
    for action in [KeyAction::Unload, KeyAction::Change] {
        let plan = KeyPlan::inspect(&open, PHOTOS, action, "tank").unwrap();
        assert!(plan.mounts().is_empty() && plan.unlocked().is_empty());
    }
}

#[test]
fn a_key_in_use_names_the_commands_that_free_it() {
    let at = |root: &str, path: &str, shared| {
        let mut key = keyed(root, "available", true);
        let mount = key.mount.as_mut().unwrap();
        (mount.mountpoint, mount.shared) = (path.into(), shared);
        key
    };
    let states = BTreeMap::from([
        (PHOTOS.to_owned(), at(PHOTOS, "/mnt/photos", true)),
        ("tank/my clone".into(), at(PHOTOS, "/mnt/photos/a", false)),
        (
            "tank/media/photos/b".into(),
            at(PHOTOS, "/mnt/photos/a/b", false),
        ),
        ("tank/media/photos/old".into(), at(PHOTOS, "legacy", false)),
    ]);
    let why = KeyPlan::inspect(&states, PHOTOS, KeyAction::Unload, "tank").unwrap_err();
    let commands = "`umount tank/media/photos/old`, `zfs unmount tank/media/photos/b`, `zfs unmount 'tank/my clone'`, `zfs unmount tank/media/photos`.";
    assert!(why.ends_with(commands), "{why}");
}

#[test]
fn only_changes_of_snapshots_leave_the_live_dataset_alone() {
    let snapshots = DestructiveAction::Snapshots {
        name: "tank/a@b".into(),
        recursive: true,
    };
    let selection = DestructiveAction::Selection("tank/a@b,c".into());
    assert!(snapshots.only_snapshots() && selection.only_snapshots());
    for live in [
        DestructiveAction::Dataset("tank/a".into()),
        DestructiveAction::Rollback("tank/a@b".into()),
    ] {
        assert!(!live.only_snapshots(), "{live:?}");
    }
}

#[test]
fn a_snapshot_name_has_the_length_that_openzfs_takes() {
    let named = |length: usize| {
        let dataset = "tank/media".to_owned();
        let targets = vec![Target {
            name: dataset.clone(),
            guid: "1".into(),
        }];
        Snapshot {
            name: "a".repeat(length - dataset.len() - 1),
            dataset,
            recursive: false,
            targets,
        }
    };
    assert!(named(MAX_NAME).well_formed() && !named(MAX_NAME + 1).well_formed());
}
