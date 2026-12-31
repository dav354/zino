//! Schedules as the guests of three systems report them.

use std::collections::BTreeSet;

use futures_util::FutureExt;
use serde_json::Value as Json;

use zino_core::query::{Query, Run, Runner};
use zino_core::schedule::selftest::Members;
use zino_core::schedule::{Files, Present, Schedule, Source, State, Target, Work, observe, paths};

struct Guest(Json);

impl Runner for Guest {
    async fn run(&self, query: Query) -> Run {
        let probe = match query {
            Query::ScheduleUnits => "units",
            Query::ScheduleTimes => "times",
            Query::ScheduleProperties => "properties",
            _ => return success(""),
        };
        let probes = self.0["probes"].as_array().unwrap();
        let probe = probes.iter().find(|p| p["name"] == probe).unwrap();
        success(probe["stdout"].as_str().unwrap())
    }

    async fn schedule_files(&self) -> Files {
        let files = self.0["files"].as_array().unwrap().iter();
        let files = files.map(|file| {
            let path = paths().find(|path| file["path"] == *path).unwrap();
            (path, Ok(file["text"].as_str().unwrap().to_owned()))
        });
        files.collect()
    }
}

fn success(text: &str) -> Run {
    Run::Success {
        stdout: text.into(),
        stderr: Vec::new(),
    }
}

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn three_systems_tell_what_maintains_their_pools() {
    for report in [
        "debian-13/openzfs-2.3.9",
        "ubuntu-26.04/openzfs-2.4.1",
        "proxmox-9.3/openzfs-2.4.4",
    ] {
        let path = format!(
            "{}/../../tests/fixtures/{report}/schedules.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let guest = Guest(serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap());
        let now = guest.0["at"].as_u64().unwrap();
        let datasets = names(&["tank", "tank/media", "tank/with space", "big b"]);
        let datasets = datasets.into_iter().zip(1..).collect();
        let present = Present {
            pools: Ok(names(&["tank", "big b"])),
            datasets: Some(datasets),
            healthy: names(&["tank", "big b"]),
            members: Members::default(),
        };
        let found = observe(&guest, &present, now).now_or_never().unwrap();
        assert_eq!(found.gaps, [], "{report}");
        let find = |source: &Source, work: Work| -> Vec<&Schedule> {
            let all = found.schedules.iter();
            all.filter(|s| s.source == *source && s.work == work)
                .collect()
        };
        let timer = |name: &str, work| {
            let found = find(&Source::Timer(name.into()), work);
            assert_eq!(found.len(), 1, "{report}: {name}");
            found[0].clone()
        };

        // The drop-in of the operator counts, not the calendar of the template.
        let scrub = timer("zfs-scrub-monthly@tank.timer", Work::Scrub);
        assert_eq!(scrub.when, "*-*-15 04:00:00", "{report}");
        assert_eq!(scrub.state, State::Succeeded, "{report}");
        assert!(scrub.next.unwrap() > now && scrub.last.unwrap() <= now);
        let gone = timer("zfs-scrub-weekly@gone.timer", Work::Scrub);
        assert_eq!((gone.when.as_str(), gone.state), ("weekly", State::Failed));
        assert!(gone.missing);
        let nightly = timer("nightly.timer", Work::Trim);
        assert_eq!(nightly.target, Target::Pool("tank".into()));
        assert_eq!(nightly.state, State::Waiting, "{report}");
        assert!(
            find(
                &Source::Timer("zfs-trim-weekly@tank.timer".into()),
                Work::Trim
            )
            .is_empty()
        );

        // Cron leaves out the pool whose property says so.
        let cron = Source::File("/etc/cron.d/zfsutils-linux");
        let [scrub] = find(&cron, Work::Scrub)[..] else {
            panic!("{report}")
        };
        assert_eq!(scrub.target, Target::Pool("tank".into()));
        assert_eq!(scrub.when, "second Sunday of the month at 00:24");
        let trims = find(&cron, Work::Trim);
        let trims: Vec<_> = trims.iter().map(|s| s.when.as_str()).collect();
        let sunday = "first Sunday of the month at 00:24";
        assert_eq!(
            trims,
            [&format!("{sunday}, if every disk is NVMe"), sunday],
            "{report}"
        );

        let sanoid = find(&Source::File("/etc/sanoid/sanoid.conf"), Work::Snapshots);
        let covered = |dataset: &str| sanoid.iter().filter(|s| s.covers(dataset)).count();
        assert_eq!(sanoid.len(), 2, "{report}");
        assert!(covered("tank/media/new") == 1 && covered("tank/with space") == 1);
        assert_eq!(covered("tank/mediator"), 0);
        let when: Vec<_> = sanoid.iter().map(|s| s.when.as_str()).collect();
        let kept = ["36 hourly", "1 hourly"].map(|n| format!("keeps {n}, 90 daily, 6 monthly"));
        assert_eq!(when, kept, "{report}");
        assert!(sanoid.iter().all(|s| s.state == State::NoProof));

        let auto = find(
            &Source::File("/etc/cron.daily/zfs-auto-snapshot"),
            Work::Snapshots,
        );
        assert!(auto[0].covers("tank") && !auto[0].covers("tank/media"));
    }
}
