use super::*;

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
