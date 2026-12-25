//! How many disks may still fail, in words.

use super::nav::{State, health};
use zino_core::discovery::Vdev;
use zino_core::format::plural;
use zino_core::redundancy::{Redundancy, holds_data, unexplained_resilver};

fn state(found: Option<Redundancy>, text: impl FnOnce(Redundancy) -> String) -> State {
    match found {
        None => State {
            text: "unknown".into(),
            class: "",
        },
        Some(found) => State {
            text: text(found),
            class: if found.reduced() { "warn" } else { "" },
        },
    }
}

/// For a table, such as `2 disks per raidz2`.
pub(super) fn brief(root: &Vdev) -> State {
    state(Redundancy::of_pool(root), |found| {
        match (found.left, found.full) {
            (0, 0) => "none".into(),
            (0, _) => "none left".into(),
            (left, _) => format!("{}{}", plural(left, "disk"), per(root)),
        }
    })
}

/// For a sentence of its own, such as `1 disk per mirror may fail`.
pub(super) fn sentence(root: &Vdev) -> State {
    state(Redundancy::of_pool(root), |found| {
        may_fail(found, &per(root))
    })
}

/// Of one group with several members.
pub(super) fn group(root: &Vdev, group: &Vdev) -> State {
    let found = Redundancy::of(group).filter(|_| !unexplained_resilver(root));
    state(found, |found| may_fail(found, ""))
}

fn may_fail(found: Redundancy, per: &str) -> String {
    match found.left {
        0 => "no disk may fail".into(),
        left => format!("{}{per} may fail", plural(left, "disk")),
    }
}

/// ` per mirror` if there are several, as each of them can lose that many.
fn per(root: &Vdev) -> String {
    let groups = root.vdevs.values().filter(|vdev| holds_data(vdev));
    let mut kinds: Vec<_> = groups
        .map(|vdev| match vdev.vdev_type.as_str() {
            "mirror" | "raidz" => vdev.name.split('-').next().unwrap_or_default(),
            _ => "group",
        })
        .collect();
    let several = kinds.len() > 1;
    kinds.dedup();
    match kinds[..] {
        _ if !several => String::new(),
        [kind] => format!(" per {kind}"),
        _ => " per group".into(),
    }
}

/// What the loss of disks means for each group that holds data and still works.
pub(super) fn consequences(root: &Vdev) -> Vec<String> {
    let groups = root.vdevs.values().filter(|vdev| holds_data(vdev));
    let hurt = groups.filter(|vdev| health(&vdev.state) != "bad" && !unexplained_resilver(root));
    let hurt = hurt.filter_map(|vdev| {
        let found = Redundancy::of(vdev).filter(|found| found.reduced())?;
        Some(match found.left {
            0 => format!(
                "{} has no redundancy left: one more failed disk loses the pool.",
                vdev.name
            ),
            left => format!(
                "{} survives {left} more failed {}.",
                vdev.name,
                if left == 1 { "disk" } else { "disks" }
            ),
        })
    });
    hurt.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Groups by name, class and the states of their disks.
    fn pool(groups: &[(&str, &str, &str, &[&str])]) -> Vdev {
        let groups = groups.iter().map(|(name, class, state, disks)| {
            let leaf = |n: usize, state: &str| {
                let name = format!("{name}-{n}");
                let node = json!({"name": name, "guid": "1", "vdev_type": "disk", "state": state});
                (name, node)
            };
            let kind = name.split(|c: char| !c.is_ascii_alphabetic()).next();
            let disks = disks.iter().enumerate().map(|(n, state)| leaf(n, state));
            let node = json!({
                "name": name, "guid": "1", "vdev_type": kind, "state": state, "class": class,
                "vdevs": disks.collect::<serde_json::Map<_, _>>(),
            });
            ((*name).to_owned(), node)
        });
        let groups: serde_json::Map<_, _> = groups.collect();
        let root = json!({
            "name": "tank", "guid": "1", "vdev_type": "root", "state": "ONLINE", "vdevs": groups,
        });
        serde_json::from_value(root).unwrap()
    }

    const TWO: &[&str] = &["ONLINE", "ONLINE"];
    const THREE: &[&str] = &["ONLINE", "ONLINE", "ONLINE"];
    const FOUR: &[&str] = &["ONLINE", "ONLINE", "ONLINE", "ONLINE"];

    #[test]
    fn several_groups_can_each_lose_that_many() {
        for (groups, text) in [
            (&[("mirror-0", "normal", "ONLINE", TWO)][..], "1 disk"),
            (
                &[
                    ("mirror-0", "normal", "ONLINE", TWO),
                    ("mirror-1", "special", "ONLINE", TWO),
                    ("mirror-2", "log", "ONLINE", TWO),
                ],
                "1 disk per mirror",
            ),
            (
                &[
                    ("raidz2-0", "normal", "ONLINE", FOUR),
                    ("raidz2-1", "normal", "ONLINE", FOUR),
                ],
                "2 disks per raidz2",
            ),
            (
                &[
                    ("raidz1-0", "normal", "ONLINE", THREE),
                    ("raidz2-1", "normal", "ONLINE", FOUR),
                ],
                "1 disk per group",
            ),
            (
                &[
                    ("draid1:2d:4c:0s-0", "normal", "ONLINE", FOUR),
                    ("draid1:2d:4c:0s-1", "normal", "ONLINE", FOUR),
                ],
                "1 disk per group",
            ),
        ] {
            let root = pool(groups);
            assert_eq!(brief(&root).text, text);
            assert_eq!(brief(&root).class, "");
            assert_eq!(sentence(&root).text, format!("{text} may fail"));
        }
    }

    #[test]
    fn a_lost_disk_is_told_with_its_consequence() {
        let raidz2 = |state, disks| ("raidz2-0", "normal", state, disks);
        let one = pool(&[raidz2(
            "DEGRADED",
            &["ONLINE", "ONLINE", "ONLINE", "FAULTED"][..],
        )]);
        assert_eq!(
            (brief(&one).text.as_str(), brief(&one).class),
            ("1 disk", "warn")
        );
        assert_eq!(
            consequences(&one),
            ["raidz2-0 survives 1 more failed disk."]
        );
        let lost: &[_] = &["ONLINE", "ONLINE", "REMOVED", "FAULTED"];
        let two = pool(&[
            raidz2("DEGRADED", lost),
            ("mirror-1", "log", "DEGRADED", &["FAULTED"]),
        ]);
        assert_eq!(brief(&two).text, "none left");
        assert_eq!(sentence(&two).text, "no disk may fail");
        let group = group(&two, &two.vdevs["raidz2-0"]);
        assert_eq!(
            (group.text.as_str(), group.class),
            ("no disk may fail", "warn")
        );
        let text = "raidz2-0 has no redundancy left: one more failed disk loses the pool.";
        assert_eq!(consequences(&two), [text]);
        // The group is gone already, and its state says so.
        assert!(consequences(&pool(&[raidz2("UNAVAIL", lost)])).is_empty());
    }

    #[test]
    fn nothing_is_claimed_about_a_stripe_or_an_unknown_state() {
        let mut root = pool(&[("mirror-0", "normal", "ONLINE", &["ONLINE"])]);
        assert_eq!(
            (brief(&root).text.as_str(), brief(&root).class),
            ("none", "")
        );
        assert!(consequences(&root).is_empty());
        root = pool(&[("mirror-0", "normal", "DEGRADED", &["ONLINE", "FAULTED"])]);
        root.resilvering = true;
        let group = group(&root, &root.vdevs["mirror-0"]);
        for state in [brief(&root), sentence(&root), group] {
            assert_eq!((state.text.as_str(), state.class), ("unknown", ""));
        }
        assert!(consequences(&root).is_empty());
    }
}
