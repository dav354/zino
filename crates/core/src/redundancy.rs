//! How many disks a pool can still lose.
//!
//! The answer is for the worst case and may be too low, but never too high. A layout or
//! state that native status does not explain has no answer.

use crate::discovery::Vdev;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redundancy {
    /// How many more disks may fail, whichever they are.
    pub left: u64,
    /// The same with every disk intact; 0 for a stripe.
    pub full: u64,
}

impl Redundancy {
    /// Of one group, or of a single device.
    pub fn of(vdev: &Vdev) -> Option<Self> {
        let full = failures(vdev, true)?.saturating_sub(1);
        let left = failures(vdev, false)?.saturating_sub(1);
        // During a replacement both the old and the new disk can be intact.
        Some(Self {
            left: left.min(full),
            full,
        })
    }

    /// Of the weakest group that holds data, below the `root` of a pool.
    pub fn of_pool(root: &Vdev) -> Option<Self> {
        if unexplained_resilver(root) {
            return None;
        }
        let mut weakest: Option<Self> = None;
        for vdev in root.vdevs.values().filter(|vdev| holds_data(vdev)) {
            let group = Self::of(vdev)?;
            let found = weakest.get_or_insert(group);
            found.left = found.left.min(group.left);
            found.full = found.full.min(group.full);
        }
        weakest
    }

    /// Whether disks that should protect the data are missing.
    pub fn reduced(self) -> bool {
        self.left < self.full
    }
}

/// Losing a special or dedup device loses the pool; losing a log, cache or spare does not.
/// An unknown class counts, so that nothing is claimed too early.
pub fn holds_data(vdev: &Vdev) -> bool {
    !matches!(vdev.class.as_str(), "log" | "l2cache" | "spare")
}

/// A sequential rebuild does not say which disks are behind.
pub fn unexplained_resilver(root: &Vdev) -> bool {
    fn any_behind(vdev: &Vdev) -> bool {
        vdev.behind || vdev.vdevs.values().any(any_behind)
    }
    root.resilvering && !any_behind(root)
}

/// How many disks must fail until `vdev` is lost; 0 if it is already. `intact` asks for the
/// layout alone.
fn failures(vdev: &Vdev, intact: bool) -> Option<u64> {
    let members = || vdev.vdevs.values().map(|child| failures(child, intact));
    match vdev.vdev_type.as_str() {
        "disk" | "file" | "dspare" if vdev.vdevs.is_empty() => Some(u64::from(
            intact || (vdev.state == "ONLINE" && !vdev.behind),
        )),
        _ if vdev.vdevs.is_empty() => None,
        // The place of one disk, which two or more fill for a while.
        "replacing" | "spare" if intact => Some(1),
        "mirror" | "replacing" | "spare" => members().sum(),
        kind @ ("raidz" | "draid") => {
            let mut members = members().collect::<Option<Vec<_>>>()?;
            members.sort_unstable();
            let fatal = parity(kind, &vdev.name)? + 1;
            // The weakest members fail first.
            (members.len() >= fatal).then(|| members.iter().take(fatal).sum())
        }
        _ => None,
    }
}

/// `2` of `raidz2-0` and of `draid2:4d:11c:1s-0`.
fn parity(kind: &str, name: &str) -> Option<usize> {
    let rest = name.strip_prefix(kind)?;
    let (digit, rest) = rest.split_at_checked(1)?;
    let ends = rest.starts_with(['-', ':']);
    digit.parse().ok().filter(|n| ends && (1..=3).contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// `name state` for a disk.
    fn disk(text: &str) -> Value {
        let (name, state) = text.split_once(' ').unwrap_or((text, "ONLINE"));
        let kind = if name.starts_with("draid") {
            "dspare"
        } else {
            "disk"
        };
        json!({
            "name": name, "guid": "1", "vdev_type": kind,
            "state": state,
        })
    }

    fn group(name: &str, class: &str, members: &[Value]) -> Value {
        let kind = name.split(|c: char| !c.is_ascii_alphabetic()).next();
        let members = members.iter().enumerate();
        let members: serde_json::Map<_, _> =
            members.map(|(n, m)| (n.to_string(), m.clone())).collect();
        json!({
            "name": name, "guid": "1", "vdev_type": kind, "state": "ONLINE", "class": class,
            "vdevs": members,
        })
    }

    fn disks(names: &[&str]) -> Vec<Value> {
        names.iter().map(|name| disk(name)).collect()
    }

    fn root(groups: &[Value]) -> Vdev {
        serde_json::from_value(group("root", "", groups)).unwrap()
    }

    /// `(left, full)` of a pool with these groups.
    fn pool(groups: &[Value]) -> Option<(u64, u64)> {
        Redundancy::of_pool(&root(groups)).map(|r| (r.left, r.full))
    }

    #[test]
    fn every_layout_counts_its_worst_case() {
        let four = disks(&["a", "b", "c", "d"]);
        let lost = disks(&["a", "b FAULTED", "c", "d"]);
        for (name, whole, one_lost) in [
            ("mirror-0", 3, 2),
            ("raidz1-0", 1, 0),
            ("raidz2-0", 2, 1),
            ("raidz3-0", 3, 2),
            ("draid1:2d:4c:0s-0", 1, 0),
            ("draid2:1d:4c:1s-0", 2, 1),
        ] {
            let of = |members: &[Value]| pool(&[group(name, "normal", members)]);
            assert_eq!(of(&four), Some((whole, whole)), "{name}");
            assert_eq!(of(&lost), Some((one_lost, whole)), "{name}");
        }
    }

    #[test]
    fn a_stripe_never_had_redundancy() {
        assert_eq!(pool(&disks(&["a", "b"])), Some((0, 0)));
        let reduced = |groups: &[Value]| Redundancy::of_pool(&root(groups)).unwrap().reduced();
        assert!(!reduced(&disks(&["a"])));
        // One stripe beside a mirror spoils it.
        let mirror = group("mirror-0", "normal", &disks(&["a", "b"]));
        assert_eq!(pool(&[mirror.clone(), disk("c")]), Some((0, 0)));
        assert!(!reduced(&[mirror]));
        assert!(reduced(&[group(
            "mirror-0",
            "normal",
            &disks(&["a", "b REMOVED"])
        )]));
    }

    #[test]
    fn only_a_healthy_disk_counts() {
        for state in ["DEGRADED", "FAULTED", "OFFLINE", "REMOVED", "UNAVAIL", "?"] {
            let other = format!("b {state}");
            let members = disks(&["a", &other]);
            assert_eq!(
                pool(&[group("mirror-0", "", &members)]),
                Some((0, 1)),
                "{state}"
            );
        }
        // More disks are gone than the group can lose; there is nothing left to lose.
        let gone = disks(&["a FAULTED", "b FAULTED", "c"]);
        assert_eq!(pool(&[group("raidz1-0", "", &gone)]), Some((0, 1)));
    }

    #[test]
    fn the_weakest_group_with_data_decides() {
        let data = group("raidz2-0", "normal", &disks(&["a", "b", "c", "d"]));
        let mirror = |class| group("mirror-1", class, &disks(&["e", "f"]));
        for class in ["special", "dedup", "a later class"] {
            assert_eq!(
                pool(&[data.clone(), mirror(class)]),
                Some((1, 1)),
                "{class}"
            );
        }
        for class in ["log", "l2cache", "spare"] {
            assert_eq!(
                pool(&[data.clone(), mirror(class)]),
                Some((2, 2)),
                "{class}"
            );
        }
        // The lowest of each, although no single group has both.
        let hurt = group(
            "raidz3-2",
            "normal",
            &disks(&["a", "b F", "c F", "d F", "e"]),
        );
        assert_eq!(pool(&[data, hurt]), Some((0, 2)));
    }

    #[test]
    fn a_spare_or_a_replacement_fills_one_place() {
        let with = |name, members: &[&str]| {
            let place = group(name, "", &disks(members));
            pool(&[group("raidz1-0", "", &[place, disk("b"), disk("c")])])
        };
        assert_eq!(with("spare-0", &["a FAULTED", "s"]), Some((1, 1)));
        assert_eq!(with("spare-0", &["a FAULTED", "s FAULTED"]), Some((0, 1)));
        assert_eq!(with("replacing-0", &["a", "new"]), Some((1, 1)));
        let place = group("replacing-0", "", &disks(&["a", "new"]));
        let mirror = group("mirror-0", "", &[place, disk("b")]);
        assert_eq!(pool(&[mirror]), Some((1, 1)));
        // A distributed spare lies on the other disks, each of which still counts once.
        let place = group("spare-0", "", &disks(&["a FAULTED", "draid2-0-0"]));
        let members = [place, disk("b"), disk("c"), disk("d")];
        assert_eq!(
            pool(&[group("draid2:1d:4c:1s-0", "", &members)]),
            Some((2, 2))
        );
    }

    #[test]
    fn a_resilvering_disk_counts_only_when_it_is_done() {
        let mut mirror = root(&[group("mirror-0", "", &disks(&["a", "b"]))]);
        mirror.resilvering = true;
        assert_eq!(Redundancy::of_pool(&mirror), None, "which disk is behind?");
        let group = mirror.vdevs.get_mut("0").unwrap();
        group.vdevs.get_mut("1").unwrap().behind = true;
        let expected = Redundancy { left: 0, full: 1 };
        assert_eq!(Redundancy::of_pool(&mirror), Some(expected));
        // Deferred until another resilver ends.
        mirror.resilvering = false;
        assert_eq!(Redundancy::of_pool(&mirror), Some(expected));
    }

    #[test]
    fn an_unknown_layout_has_no_answer() {
        let good = group("mirror-0", "", &disks(&["a", "b"]));
        for (name, members) in [
            ("mirror-1", &[][..]),
            ("future-0", &["a", "b", "c"]),
            ("raidz4-0", &["a", "b", "c", "d", "e", "f"]),
            ("raidz0-0", &["a", "b", "c"]),
            ("raidz-0", &["a", "b", "c"]),
            ("raidz12-0", &["a", "b", "c"]),
            ("raidz2-0", &["a", "b"]),
            ("draid2-0", &["a", "b"]),
        ] {
            let odd = group(name, "normal", &disks(members));
            assert_eq!(pool(&[good.clone(), odd]), None, "{name}");
        }
        let mut hole = disk("a");
        hole["vdev_type"] = "indirect".into();
        assert_eq!(pool(&[good.clone(), hole.clone()]), None);
        // Also inside of a group whose other members would do.
        assert_eq!(pool(&[group("mirror-0", "", &[disk("a"), hole])]), None);
        assert_eq!(pool(&[]), None);
        // A log that Zino does not know says nothing about the data.
        assert_eq!(
            pool(&[good, group("future-0", "log", &disks(&["a"]))]),
            Some((1, 1))
        );
    }
}
