//! Property tests: input validators and native output parsers against generated data.

use std::collections::BTreeSet;

use proptest::prelude::*;

use crate::change::in_subtree;
use crate::dataset::{self, Compare, DatasetName, RestoreInput, SnapshotName, compare};
use crate::format::misleading;
use crate::zpool::Capture;

const FIXTURES: [&[u8]; 6] = [
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-list.json"),
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-datasets.json"),
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-properties.json"),
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-features.json"),
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-status.json"),
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/healthy-list.json"),
];

fn success(stdout: &[u8]) -> Capture<'_> {
    Capture::Success {
        stdout,
        stderr: b"",
    }
}

/// Names near the allowed syntax, so that both sides of each rule are generated.
fn nearly_a_name() -> impl Strategy<Value = String> {
    r"[a-z]{0,2}([a-zA-Z0-9_.: /@%\\\n-]|\.\.|é|\u{202e}){0,12}"
}

fn dataset_name() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.:-]{0,8}(/[a-zA-Z0-9][a-zA-Z0-9_.: -]{0,8}){0,3}"
}

/// `zfs diff` prints every byte outside visible ASCII, and the backslash, as `\` and four octal digits.
fn escaped(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'!'..=b'~' if b != b'\\' => char::from(b).to_string(),
            _ => format!("\\{b:04o}"),
        })
        .collect()
}

/// Try every parser. Results are free to be errors; panics are not.
fn parse_everything(stdout: &[u8]) {
    let output = || success(stdout);
    if let Ok(pools) = crate::zpool::parse_pools(output(), Some(output())) {
        let guids: BTreeSet<_> = pools.iter().map(|p| p.guid).collect();
        assert_eq!(guids.len(), pools.len());
    }
    if let Ok(listed) = dataset::list(output()) {
        assert!(listed.keys().all(|name| dataset::valid_name(name)));
        let _ = dataset::properties(output(), Some(&listed));
    }
    if let Ok(keys) = dataset::keys(output(), "tank") {
        assert!(keys.keys().all(|name| in_subtree(name, "tank")));
    }
    let _ = dataset::properties(output(), None);
    let _ = dataset::settable(output());
    let _ = dataset::origin(output(), "tank", 1);
    let _ = dataset::volume_block_size(output(), "tank", 1);
    let _ = dataset::bookmarks(output(), "tank");
    for recursive in [false, true] {
        let _ = dataset::snapshots(output(), "tank", recursive);
        let _ = dataset::snapshot_state(output(), "tank", recursive);
    }
    let _ = crate::discovery::pool_features(output(), None);
    let _ = crate::discovery::versions(output());
    let _ = crate::task::parse(output());
    let _ = compare::parse(output(), "/mnt/tank");
}

proptest! {
    #[test]
    fn an_accepted_dataset_name_is_a_plain_path(name in nearly_a_name()) {
        if let Some(parsed) = DatasetName::parse(&name) {
            prop_assert_eq!(parsed.as_str(), &name);
            prop_assert!(name.len() <= 255 && !name.starts_with('-'));
            prop_assert!(!name.contains(['@', '%', '\\', '\n']) && name.is_ascii());
            prop_assert!(name.split('/').all(|part| !matches!(part, "" | "." | "..")));
        }
    }

    #[test]
    fn an_accepted_snapshot_name_splits_into_its_parts(name in nearly_a_name()) {
        if let Some(parsed) = SnapshotName::parse(&name) {
            let (dataset, component) = (parsed.dataset().as_str(), parsed.component());
            prop_assert_eq!(&format!("{dataset}@{component}"), &name);
            prop_assert!(DatasetName::parse(dataset).is_some());
            prop_assert!(!component.contains(['/', '@']) && !component.is_empty());
        }
    }

    #[test]
    fn a_grant_covers_descendants_and_never_siblings(
        root in dataset_name(),
        child in "[a-z0-9]{1,8}",
    ) {
        let root = DatasetName::parse(&root).expect("generated names are valid").as_str();
        let descendant = format!("{root}/{child}");
        let sibling = format!("{root}{child}");
        prop_assert!(DatasetName::parse(&descendant).unwrap().within(root));
        prop_assert!(!DatasetName::parse(&sibling).unwrap().within(root));
        prop_assert!(!DatasetName::parse(root).unwrap().within(&descendant));
    }

    #[test]
    fn an_accepted_restore_stays_below_the_snapshot(
        path in nearly_a_name(),
        name in nearly_a_name(),
    ) {
        let input = RestoreInput { snapshot: "tank/media@daily".into(), path, name };
        if let Some(names) = input.names() {
            let joined = match names.directory {
                "." => names.source.to_owned(),
                directory => format!("{directory}/{}", names.source),
            };
            prop_assert_eq!(&joined, &input.path);
            for part in joined.split('/').chain([names.target]) {
                prop_assert!(!matches!(part, "" | "." | ".." | ".zfs"));
                prop_assert!(!part.contains('/') && !part.chars().any(misleading));
            }
        }
    }

    #[test]
    fn a_comparison_never_spans_datasets(from in nearly_a_name(), to in nearly_a_name()) {
        let input = Compare { from: from.clone(), to: Some(to.clone()) };
        if let Some(dataset) = input.dataset() {
            prop_assert_ne!(&from, &to);
            for name in [&from, &to] {
                prop_assert_eq!(SnapshotName::parse(name).unwrap().dataset().as_str(), dataset);
            }
        }
    }

    #[test]
    fn compared_paths_survive_the_native_escaping(
        path in "[^/\\\\\\pC]{1,8}(/[^/\\\\\\pC]{1,8}){0,3}",
        mountpoint in prop_oneof![Just("/"), Just("/mnt/my media")],
    ) {
        prop_assume!(!path.chars().any(misleading));
        prop_assume!(path.split('/').all(|part| !matches!(part, "." | "..")));
        let full = format!("{}/{path}", mountpoint.trim_end_matches('/'));
        let output = format!("+\t{}\n", escaped(&full));
        let found = compare::parse(success(output.as_bytes()), mountpoint).unwrap();
        prop_assert_eq!(found.entries, [compare::Entry::Added(path)]);
    }

    #[test]
    fn compared_paths_are_always_safe_to_show(rows in "([MR+-]\t/mnt/tank[ -~\\\\é\t]{0,12}\n){0,4}") {
        if let Ok(found) = compare::parse(success(rows.as_bytes()), "/mnt/tank") {
            prop_assert!(found.valid());
            prop_assert_eq!(found.total, rows.lines().count());
        }
    }

    #[test]
    fn parsers_survive_arbitrary_bytes(stdout in proptest::collection::vec(any::<u8>(), 0..200)) {
        parse_everything(&stdout);
    }

    #[test]
    fn parsers_survive_damaged_native_output(
        which in 0..FIXTURES.len(),
        at in any::<prop::sample::Index>(),
        length in 0..12_usize,
        patch in r#"["{}\[\]:,a-z0-9@/-]{0,6}"#,
    ) {
        let mut stdout = FIXTURES[which].to_vec();
        let start = at.index(stdout.len());
        let end = (start + length).min(stdout.len());
        stdout.splice(start..end, patch.bytes());
        parse_everything(&stdout);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn a_displayed_command_means_the_same_in_a_shell(
        args in proptest::collection::vec("[ -~é\n]{0,10}", 1..20),
    ) {
        let quoted: Vec<_> = args.iter().map(|arg| crate::preview::quote(arg)).collect();
        let output = std::process::Command::new("sh")
            .args(["-c", &format!(r"printf '%s\0' {}", quoted.join(" "))])
            .output()
            .unwrap();
        let expected: String = args.iter().map(|arg| format!("{arg}\0")).collect();
        prop_assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}
