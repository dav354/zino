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
        (Recordsize, &["512", "131072", "1048576"]),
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
        (
            Recordsize,
            &["256", "12345", "2097152", "128K", "0131072", "-1"],
        ),
        (
            Quota,
            &["0", "-5", "01", "1G", "18446744073709551616", "inherit"],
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
