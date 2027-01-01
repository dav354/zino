//! Upgrades of old pools as `zpool` did them in the guests of three systems.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as Json;

use zino_core::query::Run;
use zino_core::upgrade::{
    About, Host, Lists, OWN_LISTS, Refused, SHIPPED_LISTS, UpgradePlan, enabled,
};
use zino_core::zpool::ReadError;

const SYSTEMS: [(&str, &str); 3] = [
    (
        "debian",
        include_str!("../../../tests/fixtures/debian-13/openzfs-2.3.9/upgrade.json"),
    ),
    (
        "ubuntu",
        include_str!("../../../tests/fixtures/ubuntu-26.04/openzfs-2.4.1/upgrade.json"),
    ),
    (
        "pve",
        include_str!("../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/upgrade.json"),
    ),
];

struct Guest {
    system: &'static str,
    report: Json,
}

fn guests() -> impl Iterator<Item = Guest> {
    let guest = |(system, report)| Guest {
        system,
        report: serde_json::from_str(report).unwrap(),
    };
    SYSTEMS.into_iter().map(guest)
}

fn text(value: &Json) -> String {
    value.as_str().unwrap().trim_end().to_owned()
}

fn set(names: &[String]) -> BTreeSet<&str> {
    names.iter().map(String::as_str).collect()
}

impl Guest {
    fn probe(&self, name: &str) -> &str {
        let probes = self.report["probes"].as_array().unwrap();
        let probe = probes.iter().find(|probe| probe["name"] == name).unwrap();
        probe["stdout"].as_str().unwrap()
    }

    fn features(&self, when: &str) -> Run {
        Run::Success {
            stdout: self.probe(when).into(),
            stderr: Vec::new(),
        }
    }

    fn host(&self) -> Host {
        let about = self.report["features"].as_array().unwrap().iter();
        let about = about.map(|feature| {
            let known = About {
                text: text(&feature["about"]),
                at_once: text(&feature["activate_on_enable"]) == "1",
            };
            (text(&feature["name"]), known)
        });
        let lists = |dir: &str| {
            let files = self.report["files"].as_array().unwrap().iter();
            let files = files.filter_map(|file| {
                let name = file["path"].as_str()?.strip_prefix(dir)?;
                let text = file["text"].as_str()?;
                Some((name.trim_start_matches('/').to_owned(), text.to_owned()))
            });
            files.collect::<Lists>()
        };
        let mut own = lists(OWN_LISTS);
        // The guest changed it after the pool took it, and `zpool upgrade` refused it.
        own.insert("zino-lab".into(), "async_destroy no_such_feature\n".into());
        Host {
            about: Ok(about.collect()),
            own: Ok(own),
            shipped: Ok(lists(SHIPPED_LISTS)),
            mounts: Ok(self.probe("mounts").into()),
        }
    }

    fn plan(&self, pool: &str, host: &Host) -> Result<UpgradePlan, Refused> {
        UpgradePlan::inspect(&self.features("before"), host, pool)
    }

    fn states(&self, when: &str, pool: &str) -> BTreeMap<String, String> {
        let pools: Json = serde_json::from_str(self.probe(when)).unwrap();
        let properties = pools["pools"][pool]["properties"].as_object().unwrap();
        let features = properties.iter().filter_map(|(name, property)| {
            let name = name.strip_prefix("feature@")?.to_owned();
            Some((name, text(&property["value"])))
        });
        features.collect()
    }
}

#[test]
fn a_plan_names_what_zpool_then_enables() {
    for guest in guests() {
        let host = guest.host();
        for pool in [
            "old", "limited", "early", "bpool", "rpool", "damaged", "frozen",
        ] {
            let plan = guest.plan(pool, &host).unwrap();
            let (before, after) = (guest.states("before", pool), guest.states("after", pool));
            let became = |wanted: &[&str]| -> BTreeSet<&str> {
                let new = after.iter().filter(|(name, state)| {
                    before[*name] == "disabled" && wanted.contains(&state.as_str())
                });
                new.map(|(name, _)| name.as_str()).collect()
            };
            let now = enabled(&guest.features("after"), &plan).unwrap();
            let case = (guest.system, pool);
            // It refuses a read-only pool, and Ubuntu's skips `bpool`.
            if pool == "frozen" || case == ("ubuntu", "bpool") {
                assert_eq!((&before, now.is_empty()), (&after, true), "{case:?}");
                continue;
            }
            assert_eq!(
                set(&plan.enables),
                became(&["enabled", "active"]),
                "{case:?}"
            );
            assert_eq!(now, plan.enables, "{case:?}");
            assert_eq!(set(&plan.at_once), became(&["active"]), "{case:?}");
        }
        let again = UpgradePlan::inspect(&guest.features("after"), &host, "old");
        assert_eq!(again, Err(Refused::Complete));
        assert_eq!(guest.plan("gone", &host), Err(Refused::NotImported));
        let unusable = Refused::Compatibility("zino-lab".into());
        assert_eq!(guest.plan("broken", &host), Err(unusable));
    }
}

#[test]
fn the_state_of_the_pool_is_part_of_the_plan() {
    for guest in guests() {
        let host = guest.host();
        let facts = |pool| {
            let plan = guest.plan(pool, &host).unwrap();
            (plan.health, plan.readonly, plan.checkpoint)
        };
        assert_eq!(facts("old"), ("ONLINE".into(), false, false));
        assert_eq!(facts("damaged"), ("DEGRADED".into(), false, true));
        assert_eq!(facts("frozen"), ("ONLINE".into(), true, false));
    }
}

#[test]
fn a_suspended_pool_has_no_plan_until_it_is_back() {
    for guest in guests() {
        let host = guest.host();
        let plan = |when| UpgradePlan::inspect(&guest.features(when), &host, "gone");
        assert_eq!(plan("suspended"), Err(Refused::Suspended));
        assert!(!plan("cleared").unwrap().enables.is_empty());
    }
}

#[test]
fn releases_come_from_the_files_of_the_host() {
    for guest in guests() {
        let mut host = guest.host();
        let newest = match guest.system {
            "debian" => "OpenZFS 2.3",
            _ => "OpenZFS 2.4",
        };
        let release = |host: &Host, pool| guest.plan(pool, host).unwrap().release;
        assert_eq!(release(&host, "old").as_deref(), Some(newest));
        let limited = release(&host, "limited");
        assert_eq!(limited.as_deref(), Some("OpenZFS 2.1"));
        for (feature, first) in [
            ("async_destroy", Some("ZFS on Linux 0.6.1")),
            ("encryption", Some("ZFS on Linux 0.8")),
            ("zstd_compress", Some("OpenZFS 2.0")),
            ("draid", Some("OpenZFS 2.1")),
            ("head_errlog", Some("OpenZFS 2.2")),
            ("fast_dedup", Some("OpenZFS 2.3")),
            ("no_such_feature", None),
        ] {
            assert_eq!(host.first_release([feature]).as_deref(), first, "{feature}");
        }
        // No release is made up for a feature that no file names, or without the files.
        let shipped = host.shipped.as_mut().unwrap();
        let known = |file: &String| !file.starts_with("openzfs-2.3") && file != "openzfs-2.4";
        shipped.retain(|file, _| known(file));
        assert_eq!(release(&host, "old"), None);
        host.shipped = Err(ReadError::Unavailable);
        assert_eq!(release(&host, "old"), None);
        let unread = Refused::Read(ReadError::Unavailable);
        assert_eq!(guest.plan("limited", &host), Err(unread));
    }
}

#[test]
fn a_pool_that_the_host_starts_from_is_recognized() {
    for guest in guests() {
        let mut host = guest.host();
        let mut boots = |mounts: &str| {
            host.mounts = Ok(mounts.into());
            ["bpool", "rpool", "old"].map(|pool| guest.plan(pool, &host).unwrap().boot)
        };
        // `rpool` has `bootfs`, but the boot loader reads the other pool.
        assert_eq!(boots(guest.probe("mounts")), [true, false, false]);
        let root = "rpool/system / zfs rw 0 0\n";
        assert_eq!(boots(root), [false, true, false]);
        assert_eq!(
            boots(&format!("{root}bpool /boot zfs rw 0 0\n")),
            [true, false, false]
        );
        // `bootfs` alone counts too.
        assert_eq!(boots("/dev/sda1 / ext4 rw 0 0\n"), [false, true, false]);
        assert_eq!(boots("old / zfs rw 0 0\n"), [false, false, true]);
        host.mounts = Err(ReadError::Unavailable);
        let unread = Refused::Read(ReadError::Unavailable);
        assert_eq!(guest.plan("old", &host), Err(unread));
    }
}

#[test]
fn compatibility_follows_the_rules_of_zpool() {
    let guest = guests().next().unwrap();
    let document: Json = serde_json::from_str(guest.probe("before")).unwrap();
    let plan = |host: &Host, compatibility: &str| {
        let mut document = document.clone();
        document["pools"]["old"]["properties"]["compatibility"]["value"] = compatibility.into();
        let features = Run::Success {
            stdout: serde_json::to_vec(&document).unwrap(),
            stderr: Vec::new(),
        };
        UpgradePlan::inspect(&features, host, "old").map(|plan| plan.enables)
    };
    let mut host = guest.host();
    let both = plan(&host, "openzfs-2.2,openzfs-2.3").unwrap();
    assert_eq!(both, plan(&host, "openzfs-2.2").unwrap());
    assert!(both.contains(&"head_errlog".into()) && !both.contains(&"fast_dedup".into()));
    assert_eq!(plan(&host, "legacy"), Err(Refused::Complete));
    assert_eq!(plan(&host, "openzfs-2.1-linux"), Err(Refused::Complete));
    let unusable = |file: &str| Err(Refused::Compatibility(file.into()));
    assert_eq!(plan(&host, "openzfs-2.3,gone"), unusable("gone"));

    // A file of the operator hides the one of OpenZFS, and has to be right.
    let long = format!("fast_dedup\n#{}\n", "x".repeat(16 * 1024));
    for (text, wanted) in [
        (
            "fast_dedup # head_errlog\n",
            Ok(vec!["fast_dedup".to_owned()]),
        ),
        (
            "lz4_compress,fast_dedup\tblake3\n",
            Ok(vec!["blake3".into(), "fast_dedup".into()]),
        ),
        ("fast_dedup", unusable("openzfs-2.3")),
        ("", unusable("openzfs-2.3")),
        (long.as_str(), unusable("openzfs-2.3")),
        ("fast_dedup typo\n", unusable("openzfs-2.3")),
    ] {
        host.own = Ok([("openzfs-2.3".to_owned(), text.to_owned())].into());
        assert_eq!(plan(&host, "openzfs-2.3"), wanted, "{text:.40}");
    }
    // A name that only a newer OpenZFS knows does no harm in a file of OpenZFS itself.
    host.own = Ok(Lists::new());
    let shipped = host.shipped.as_mut().unwrap();
    shipped.insert("openzfs-2.3".into(), "fast_dedup from_later\n".into());
    assert_eq!(plan(&host, "openzfs-2.3"), Ok(vec!["fast_dedup".into()]));
}
