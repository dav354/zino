//! Self-tests of disks through the real socket of the helper.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::oneshot;

use super::*;
use crate::common::guest;
use crate::common::selftests::SelfTests;
use zino_core::calendar::Calendar;
use zino_core::schedule::selftest::{
    self, Members, Readings, Refused, SelfTestPlan, State, TESTS, Test, Whose,
};
use zino_core::schedule::timer;
use zino_helper::{Root, ScheduleOp, ScheduleRequest, Write};

use Test::{Long, Short};

const RED: &str = "ata-RED_1-x";
const BLUE: &str = "ata-BLUE.2:x";
const OTHER: &str = "wwn-0x5000";

struct Served {
    root: Arc<Fake>,
    scratch: Scratch,
    log: Arc<Mutex<Vec<String>>>,
    _stop: oneshot::Sender<()>,
}

fn allowed() -> Grants {
    Grants::default().with_schedules(true)
}

/// `archive` has RED and BLUE, `tank` has OTHER.
fn serve(grants: Grants, read_only: bool) -> Served {
    slow(grants, read_only, Duration::ZERO)
}

/// Every command that reads takes this long.
fn slow(grants: Grants, read_only: bool, read_time: Duration) -> Served {
    let root = Fake {
        read_time,
        ..Fake::new(&["idle"])
    };
    let status = guest().replies[&Query::PoolStatus].clone();
    root.set(Query::PoolStatus, status);
    // One disk of `archive` had faulted when this was recorded.
    let mirror = "/pools/archive/vdevs/archive/vdevs/mirror-0/vdevs/vdd/state";
    root.edit(Query::PoolStatus, |doc| {
        *doc.pointer_mut(mirror).unwrap() = json!("ONLINE");
    });
    {
        let mut tests = root.self_tests.lock().unwrap();
        for (name, disk) in [(RED, "vdc"), (BLUE, "vdd"), (OTHER, "vdb")] {
            tests.names.insert(name.into(), disk.into());
            tests.nodes.insert(format!("/dev/{disk}1"), disk.into());
        }
    }
    let scratch = Scratch::new();
    let listen = Listen {
        grants,
        read_only,
        ..scratch.listen(own_uid())
    };
    let listener = helper::bind(&listen).unwrap();
    let (root, log) = (Arc::new(root), Arc::new(Mutex::new(Vec::new())));
    let (stop, stopped) = oneshot::channel::<()>();
    let (serving, lines) = (root.clone(), log.clone());
    tokio::spawn(async move {
        let stopped = async {
            let _ = stopped.await;
        };
        let write = |line: helper::Entry| lines.lock().unwrap().push(line.to_string());
        helper::serve(&*serving, &listen, listener, stopped, write).await;
    });
    Served {
        root,
        scratch,
        log,
        _stop: stop,
    }
}

fn time(text: &str) -> Option<Calendar> {
    Some(Calendar::parse(text).unwrap())
}

/// The date of Zino's unit file, or off.
fn wanted(test: Test, on: bool) -> Option<Calendar> {
    time(test.date()).filter(|_| on)
}

fn pool(name: &str) -> Whose {
    Whose::Pool(name.into())
}

impl Served {
    fn with<T>(&self, work: impl FnOnce(&mut SelfTests) -> T) -> T {
        work(&mut self.root.self_tests.lock().unwrap())
    }

    async fn state(&self, test: Test) -> State {
        let members = Members::read(&self.root.read(Query::PoolStatus).await);
        let host = self.root.self_tests(members.paths()).await;
        let units = self.root.read(selftest::query(&members, &host)).await;
        let readings = Readings {
            members,
            host,
            units,
        };
        readings.state(test).unwrap()
    }

    /// For every disk of the pool.
    async fn inspect(
        &self,
        test: Test,
        whose: &Whose,
        time: Option<Calendar>,
    ) -> Result<SelfTestPlan, Refused> {
        let state = self.state(test).await;
        let disks = match whose {
            Whose::Pool(name) if time.is_some() => state.pools[name].clone(),
            _ => Vec::new(),
        };
        let members: Vec<_> = disks.into_iter().flat_map(|disk| disk.guids).collect();
        SelfTestPlan::inspect(&state, whose, time, &members)
    }

    async fn plan(&self, test: Test, name: &str, on: bool) -> SelfTestPlan {
        let plan = self.inspect(test, &pool(name), wanted(test, on)).await;
        plan.unwrap()
    }

    async fn apply(&self, plan: &SelfTestPlan) -> (Option<Reason>, Vec<String>) {
        let socket = self.scratch.listen(own_uid()).socket;
        let op = ScheduleOp::SelfTests(Box::new(plan.clone()));
        let request = ScheduleRequest::new(op).by("ada");
        let reply = helper::call(&socket, &request).await.unwrap();
        let left = match reply.evidence {
            Payload::None => Vec::new(),
            Payload::Refused(left) if !left.is_empty() => left,
            other => panic!("{other:?}"),
        };
        (reply.result.err(), left)
    }

    async fn switch(&self, test: Test, name: &str, on: bool) {
        let plan = self.plan(test, name, on).await;
        assert_eq!(self.apply(&plan).await, (None, vec![]));
    }

    async fn set(&self, test: Test, name: &str, text: &str) -> (Option<Reason>, Vec<String>) {
        let plan = self.inspect(test, &pool(name), time(text)).await.unwrap();
        self.apply(&plan).await
    }

    /// The time that systemd has for a disk.
    async fn runs(&self, test: Test, name: &str) -> String {
        let state = self.state(test).await;
        let mut disks = state.disks();
        let disk = disks.find(|disk| disk.name == name).unwrap();
        disk.timer.when.clone()
    }

    /// How many files with a time there are, and what is in their directories.
    fn left(&self) -> (usize, usize) {
        let dir = self.with(|tests| tests.units.dir.clone());
        let entries = |dir: &Path| std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
        let all: Vec<_> = entries(&dir).collect();
        let files = all.iter().filter(|dir| dir.join("zino.conf").exists());
        (files.count(), all.len())
    }

    async fn raw(&self, body: &serde_json::Value) -> serde_json::Value {
        let socket = self.scratch.listen(own_uid()).socket;
        let mut stream = UnixStream::connect(socket).await.unwrap();
        let line = format!("{body}\n");
        stream.write_all(line.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        serde_json::from_str::<serde_json::Value>(&answer).unwrap()["reason"].clone()
    }

    /// The disks that run this test, and how many unit files it has.
    async fn on(&self, test: Test) -> (BTreeSet<String>, usize) {
        let state = self.state(test).await;
        let on = state.disks().filter(|disk| disk.on());
        let on = on.map(|disk| disk.name.clone()).collect();
        let files = test.units().iter();
        let files = self.with(|tests| {
            files
                .filter(|unit| tests.files.contains_key(unit.name))
                .count()
        });
        (on, files)
    }

    fn verbs(&self) -> Vec<String> {
        let commands = self.root.commands().into_iter();
        commands.map(|command| command[0].clone()).collect()
    }
}

fn these(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Both tests on for the same disks, as Zino once switched them on together.
#[tokio::test]
async fn each_test_goes_on_and_off_by_itself() {
    let served = serve(allowed(), false);
    let plan = served.plan(Short, "archive", true).await;
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert_eq!(served.on(Short).await, (these(&[RED, BLUE]), 2));
    assert_eq!(served.on(Long).await, (these(&[]), 0));
    served.with(|tests| {
        for unit in Short.units() {
            assert_eq!(tests.files[unit.name], unit.texts[0]);
        }
    });
    // The first request again: the host is no longer as the review showed it.
    assert_eq!(served.apply(&plan).await, (Some(Reason::Stale), vec![]));

    served.switch(Long, "archive", true).await;
    served.switch(Short, "tank", true).await;
    // One disk ran into errors, and only the schedule that ends forgets its own.
    let failed = TESTS.map(|test| test.unit(RED, "service"));
    served.with(|tests| tests.failed.extend(failed.clone()));
    served.switch(Short, "archive", false).await;
    assert_eq!(served.on(Short).await, (these(&[OTHER]), 2));
    assert_eq!(served.on(Long).await, (these(&[RED, BLUE]), 2));
    let left = served.with(|tests| tests.failed.clone());
    assert_eq!(left, [failed[1].clone()].into());
    served.switch(Short, "tank", false).await;
    assert_eq!(served.on(Short).await, (these(&[]), 0));
    assert_eq!(served.on(Long).await, (these(&[RED, BLUE]), 2));
    served.switch(Long, "archive", false).await;
    assert!(served.with(|tests| tests.loaded.is_empty() && tests.failed.is_empty()));
    let on = ["daemon-reload", "enable"];
    let off = ["disable", "reset-failed"];
    let last = ["disable", "reset-failed", "daemon-reload"];
    let verbs = [&on[..], &on, &on, &off, &last, &last].concat();
    assert_eq!(served.verbs(), verbs);

    let log = served.log.lock().unwrap().join("\n");
    for line in [
        "person=ada op=schedules.self_tests pool=archive test=short wanted=at:Mon\\x20*-*-01..14,18..31\\x2000:00:00 result=done",
        "person=ada op=schedules.self_tests pool=archive test=long wanted=at:*-*-15\\x2000:00:00 result=done",
        "person=ada op=schedules.self_tests pool=tank test=short wanted=off result=done",
    ] {
        assert!(log.contains(line), "{log}");
    }
}

/// The helper dies after each of its changes. The next reading shows it, and the same choice ends
/// it, also with another one. The other test of these disks stays as it is.
#[tokio::test]
async fn a_killed_helper_leaves_nothing_that_the_next_request_does_not_end() {
    let states = [None, time(Long.date()), time(SAT), time(EIGHTH)];
    for (from, to, then) in [
        (0, 1, 1),
        (0, 1, 0),
        (1, 0, 0),
        (1, 0, 1),
        (0, 2, 2),
        (0, 2, 0),
        (0, 2, 1),
        (1, 2, 2),
        (2, 3, 3),
        (2, 3, 2),
        (2, 1, 1),
        (2, 0, 0),
        (2, 0, 3),
    ] {
        for steps in 0..8 {
            let case = format!("{from} {to} {then} {steps}");
            let served = serve(allowed(), false);
            assert_eq!(served.set(Short, "archive", EIGHTH).await, (None, vec![]));
            let [from, to, then] = [from, to, then].map(|state: usize| states[state].clone());
            if let Some(from) = &from {
                let set = served.set(Long, "archive", from.as_str()).await;
                assert_eq!(set, (None, vec![]));
                let service = Long.unit(RED, "service");
                served.with(|tests| tests.failed.insert(service));
            }
            let whose = pool("archive");
            let plan = served.inspect(Long, &whose, to).await.unwrap();
            served.with(|tests| tests.dies_after = Some(steps));
            served.apply(&plan).await;
            served.with(|tests| tests.dies_after = None);
            match served.inspect(Long, &whose, then.clone()).await {
                Ok(rest) => assert_eq!(served.apply(&rest).await, (None, vec![]), "{case}"),
                Err(refused) => assert_eq!(refused, Refused::Unchanged, "{case}"),
            }
            let on = served.on(Long).await;
            // The short test has two files of its own.
            let own = match &then {
                Some(time) => {
                    assert_eq!(on, (these(&[RED, BLUE]), 2), "{case}");
                    assert_eq!(served.runs(Long, RED).await, time.as_str(), "{case}");
                    2 * usize::from(time.as_str() != Long.date())
                }
                None => {
                    assert_eq!(on, (these(&[]), 0), "{case}");
                    assert!(served.with(|tests| tests.failed.is_empty()), "{case}");
                    0
                }
            };
            assert_eq!(served.left(), (2 + own, 2 + own), "{case}");
            assert_eq!(served.on(Short).await, (these(&[RED, BLUE]), 2), "{case}");
            assert_eq!(served.runs(Short, RED).await, EIGHTH, "{case}");
        }
    }
}

#[tokio::test]
async fn only_the_disk_that_failed_goes_back() {
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(BLUE.into()));
    let plan = served.plan(Long, "archive", true).await;
    let left = (Some(Reason::ScheduleUnfinished), vec![BLUE.to_owned()]);
    assert_eq!(served.apply(&plan).await, left);
    assert_eq!(served.on(Long).await, (these(&[RED]), 2));
    let state = served.state(Long).await;
    assert!(state.disks().find(|disk| disk.name == BLUE).unwrap().off());
    // The same choice then plans only this one.
    served.with(|tests| tests.broken.clear());
    let rest = served.plan(Long, "archive", true).await;
    assert_eq!((rest.disks.len(), rest.writes()), (1, vec![]));
    assert_eq!(served.apply(&rest).await, (None, vec![]));

    // If no disk works, the files go again, and systemd reads that too.
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(OTHER.into()));
    let plan = served.plan(Long, "tank", true).await;
    let left = (Some(Reason::ScheduleRefused), vec![OTHER.to_owned()]);
    assert_eq!(served.apply(&plan).await, left);
    assert_eq!(served.on(Long).await, (these(&[]), 0));
    assert!(served.with(|tests| tests.loaded.is_empty()));
    let undo = ["daemon-reload", "enable", "disable", "daemon-reload"];
    assert_eq!(served.verbs(), undo);
}

#[tokio::test]
async fn a_refused_reload_takes_the_files_back() {
    let served = serve(allowed(), false);
    served.with(|tests| tests.reloads_fail = 1);
    let plan = served.plan(Short, "archive", true).await;
    let (reason, left) = served.apply(&plan).await;
    assert_eq!(
        (reason, left),
        (Some(Reason::ScheduleRefused), plan.lines())
    );
    assert_eq!(served.on(Short).await, (these(&[]), 0));
    assert_eq!(served.verbs(), ["daemon-reload"; 2]);
}

/// The timers alone would look right, because systemd does not say that a service is missing.
#[tokio::test]
async fn a_file_that_cannot_be_written_stops_the_change() {
    for test in TESTS {
        for unit in test.units() {
            let served = serve(allowed(), false);
            let plan = served.plan(test, "tank", true).await;
            served.with(|tests| tests.full = Some(unit.name));
            assert_eq!(served.apply(&plan).await.0, Some(Reason::ScheduleRefused));
            assert_eq!(served.on(test).await, (these(&[]), 0), "{}", unit.name);
            assert_eq!(served.verbs(), ["daemon-reload"]);
        }
    }
}

#[tokio::test]
async fn a_file_changed_by_hand_is_never_replaced() {
    let served = serve(allowed(), false);
    let plan = served.plan(Long, "archive", true).await;
    let mine = "[Service]\nExecStart=/bin/true\n";
    let [service, _] = Long.units();
    served.with(|tests| tests.files.insert(service.name, mine.into()));
    let foreign = (Some(Reason::ForeignFile), vec![]);
    assert_eq!(served.apply(&plan).await, foreign);
    assert!(served.verbs().is_empty());
    // The other test does not need it.
    served.switch(Short, "archive", true).await;
    served.switch(Short, "archive", false).await;

    // The timers can still go off, and the file stays.
    served.with(|tests| tests.files.clear());
    served.switch(Long, "archive", true).await;
    served.with(|tests| tests.files.insert(service.name, mine.into()));
    served.switch(Long, "archive", false).await;
    let files = served.with(|tests| tests.files.clone());
    assert_eq!(files, [(service.name, mine.into())].into());
}

#[tokio::test]
async fn a_disk_that_left_its_pool_can_only_go_off() {
    let served = serve(allowed(), false);
    for test in TESTS {
        served.switch(test, "archive", true).await;
    }
    served.with(|tests| {
        tests.nodes.remove("/dev/vdd1");
        tests.names.remove(BLUE);
    });
    let state = served.state(Long).await;
    let (gone, there) = &state.former[0];
    assert_eq!((gone.name.as_str(), *there), (BLUE, false));
    let former = Whose::Former(BLUE.into());
    assert_eq!(
        served.inspect(Long, &former, wanted(Long, true)).await,
        Err(Refused::Unknown)
    );
    let plan = served.inspect(Long, &former, None).await.unwrap();
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert_eq!(served.on(Long).await, (these(&[RED]), 2));
    assert_eq!(served.on(Short).await, (these(&[RED, BLUE]), 2));
    let log = served.log.lock().unwrap().join("\n");
    let line = format!("op=schedules.self_tests disk={BLUE} test=long wanted=off result=done");
    assert!(log.contains(&line), "{log}");
}

#[tokio::test]
async fn only_a_granted_helper_that_may_write_changes_self_tests() {
    let others = Grants::dataset(media())
        .with_shares(true)
        .with_parameters(true);
    for (grants, read_only, reason) in [
        (others, false, Some(Reason::SchedulesNotGranted)),
        (allowed(), true, Some(Reason::ReadOnly)),
        (allowed(), false, None),
    ] {
        let served = serve(grants, read_only);
        let plan = served.plan(Long, "archive", true).await;
        assert_eq!(served.apply(&plan).await.0, reason);
        assert_eq!(served.verbs().is_empty(), reason.is_some());
        let files = served.with(|tests| tests.files.len());
        assert_eq!(files == 0, reason.is_some());
    }
}

/// Whoever took over `serve` sends what no page would.
#[tokio::test]
async fn a_forged_request_changes_nothing() {
    let served = serve(allowed(), false);
    let plan = served.plan(Long, "archive", true).await;
    let op = ScheduleOp::SelfTests(Box::new(plan));
    let good = serde_json::to_value(ScheduleRequest::new(op)).unwrap();
    let with = |pointer: &str, value: serde_json::Value| {
        let mut request = good.clone();
        *request
            .pointer_mut(&format!("/op/self_tests{pointer}"))
            .unwrap() = value;
        request
    };
    let mut extra = good.clone();
    extra["op"]["self_tests"]["unit"] = json!("ssh.service");
    assert_eq!(served.raw(&extra).await, "bad_request");
    for (pointer, value, reason) in [
        ("/test", json!("offline"), "bad_request"),
        ("/test", json!("../../x"), "bad_request"),
        ("/whose", json!({"pool": "tank"}), "stale"),
        ("/whose", json!({"pool": "-a"}), "stale"),
        ("/whose", json!({"pool": "tank;reboot"}), "stale"),
        ("/whose", json!({"former": "../../sda"}), "stale"),
        ("/whose", json!({"former": RED}), "stale"),
        ("/whose", json!({"device": "/dev/sda"}), "bad_request"),
        ("/time", json!(null), "stale"),
        ("/time", json!([Long.date()]), "bad_request"),
        ("/time", json!("daily"), "calendar_refused"),
        ("/time", json!("*-02-30 00:00:00"), "calendar_refused"),
        ("/time", json!("daily\nUnit=reboot.target"), "bad_request"),
        ("/time", json!("%i"), "bad_request"),
        ("/disks/0/timer/when", json!("daily"), "stale"),
        ("/disks/0/timer/own", json!("foreign"), "stale"),
        ("/disks/0/timer/own", json!({"time": "a\nb"}), "bad_request"),
        ("/disks/0/timer/files", json!(["/etc/shadow"]), "stale"),
        ("/disks", json!([]), "stale"),
        ("/disks/0/name", json!("x y; reboot"), "stale"),
        ("/disks/0/name", json!("../../etc/shadow"), "stale"),
        ("/disks/0/guids", json!(["1"]), "stale"),
        ("/disks/0/guids", json!([]), "stale"),
        ("/disks/0/timer/enabled", json!(true), "stale"),
        ("/disks/0/timer", json!([]), "bad_request"),
        ("/files/0", json!("current"), "stale"),
        ("/files/0", json!({"former": 99}), "stale"),
        ("/files/0", json!("[Service]"), "bad_request"),
        ("/files", json!(["absent"]), "bad_request"),
        ("/last", json!(true), "stale"),
    ] {
        let found = served.raw(&with(pointer, value.clone())).await;
        assert_eq!(found, reason, "{pointer} {value}");
    }
    assert!(served.verbs().is_empty() && served.with(|tests| tests.files.is_empty()));
}

#[tokio::test]
async fn a_failed_reading_changes_nothing() {
    let served = serve(allowed(), false);
    let plan = served.plan(Long, "archive", true).await;
    let failed = Run::Error(ReadError::TimedOut);
    served.root.set(Query::PoolStatus, failed);
    let (reason, _) = served.apply(&plan).await;
    assert_eq!(reason, Some(Reason::StatusFailed));
    assert!(served.verbs().is_empty());
}

/// No further step starts after 20 seconds, but what began is taken back or reported.
#[tokio::test(start_paused = true)]
async fn a_slow_host_gets_no_further_step() {
    for time in [Long.date(), SAT] {
        let served = slow(allowed(), false, Duration::from_secs(10));
        let refused = served.set(Long, "tank", time).await.0;
        assert_eq!(refused, Some(Reason::ScheduleRefused));
        assert_eq!(served.on(Long).await, (these(&[]), 0));
        assert_eq!(served.left(), (0, 0));
        assert_eq!(served.verbs(), ["daemon-reload"; 2]);
    }
}

const SAT: &str = "Sat *-*-* 03:00:00";
const EIGHTH: &str = "*-*-08 00:00:00";

#[tokio::test]
async fn two_pools_have_their_own_times() {
    let served = serve(allowed(), false);
    let done = (None, vec![]);
    assert_eq!(served.set(Long, "archive", SAT).await, done);
    assert_eq!(served.set(Long, "tank", EIGHTH).await, done);
    assert_eq!(served.set(Short, "tank", SAT).await, done);
    for disk in [RED, BLUE] {
        assert_eq!(served.runs(Long, disk).await, SAT);
    }
    assert_eq!(served.runs(Long, OTHER).await, EIGHTH);
    // One file for each time that is not the one of the unit file.
    assert_eq!(served.left(), (4, 4));
    let own = served.with(|tests| tests.units.own(&Long.unit(RED, "timer")));
    let time = Calendar::parse(SAT).unwrap();
    assert_eq!(std::fs::read_to_string(own).unwrap(), timer::write(&time));

    // Timers that are on get another time without a switch.
    let before = served.verbs().len();
    assert_eq!(served.set(Long, "archive", EIGHTH).await, done);
    assert_eq!(served.verbs()[before..], ["daemon-reload"]);
    assert_eq!(served.runs(Long, BLUE).await, EIGHTH);
    // The packaged date needs no file.
    assert_eq!(served.set(Long, "archive", Long.date()).await, done);
    assert_eq!(served.runs(Long, RED).await, Long.date());
    assert_eq!(served.left(), (2, 2));
    served.switch(Long, "archive", false).await;
    assert_eq!(served.runs(Long, OTHER).await, EIGHTH);
    served.switch(Long, "tank", false).await;
    assert_eq!((served.on(Long).await.1, served.left()), (0, (1, 1)));
    assert_eq!(served.runs(Short, OTHER).await, SAT);
    served.switch(Short, "tank", false).await;
    assert_eq!((served.on(Short).await.1, served.left()), (0, (0, 0)));
}

#[tokio::test]
async fn a_time_that_systemd_refuses_starts_nothing() {
    let served = serve(allowed(), false);
    for time in ["*-02-30 00:00:00", "Sat 03:00", "weekly", "soon"] {
        for test in TESTS {
            let refused = (Some(Reason::CalendarRefused), vec![]);
            assert_eq!(served.set(test, "archive", time).await, refused, "{time}");
        }
    }
    assert!(served.verbs().is_empty() && served.left() == (0, 0));
}

/// It was killed while it wrote the file.
#[tokio::test]
async fn an_unfinished_file_goes_with_the_next_change() {
    for (time, files) in [(Long.date(), 0), (SAT, 1)] {
        let served = serve(allowed(), false);
        let own = served.with(|tests| tests.units.own(&Long.unit(OTHER, "timer")));
        std::fs::create_dir(own.parent().unwrap()).unwrap();
        std::fs::write(own.with_file_name(".zino.conf.new"), "half").unwrap();
        assert_eq!(served.set(Long, "tank", time).await, (None, vec![]));
        assert_eq!(served.left(), (files, files));
        served.switch(Long, "tank", false).await;
        assert_eq!(served.left(), (0, 0));
    }
}

#[tokio::test]
async fn a_failed_step_brings_the_former_time_back() {
    let served = serve(allowed(), false);
    assert_eq!(served.set(Long, "archive", SAT).await, (None, vec![]));
    let whose = pool("archive");
    let plan = served.inspect(Long, &whose, time(EIGHTH)).await.unwrap();
    served.with(|tests| tests.reloads_fail = 1);
    let back = (Some(Reason::ScheduleRefused), plan.lines());
    assert_eq!(served.apply(&plan).await, back);
    assert_eq!(served.runs(Long, RED).await, SAT);
    assert_eq!(
        (served.on(Long).await.0, served.left()),
        (these(&[RED, BLUE]), (2, 2))
    );

    // A disk that does not start loses only its own file.
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(BLUE.into()));
    let (reason, left) = served.set(Long, "archive", SAT).await;
    assert_eq!(reason, Some(Reason::ScheduleUnfinished));
    assert_eq!((left, served.left()), (vec![BLUE.to_owned()], (1, 1)));
    assert_eq!(served.runs(Long, RED).await, SAT);
    assert_eq!(served.runs(Long, BLUE).await, Long.date());
    // If no disk works, nothing is left.
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(OTHER.into()));
    let (reason, _) = served.set(Long, "tank", SAT).await;
    assert_eq!(reason, Some(Reason::ScheduleRefused));
    assert_eq!((served.on(Long).await.1, served.left()), (0, (0, 0)));
}

#[tokio::test]
async fn a_drop_in_of_someone_else_is_never_touched() {
    let served = serve(allowed(), false);
    // systemd shows a drop-in only once the template is there.
    served.switch(Long, "archive", true).await;
    let long = Long.unit(OTHER, "timer");
    let own = served.with(|tests| tests.units.own(&long));
    let theirs = own.with_file_name("override.conf");
    let mine = "[Timer]\nOnCalendar=\nOnCalendar=Sat *-*-* 03:00:00\n";
    std::fs::create_dir(own.parent().unwrap()).unwrap();
    std::fs::write(&theirs, mine).unwrap();
    let shown = (theirs.to_str().unwrap().to_owned(), SAT.to_owned());
    served.with(|tests| tests.overrides.insert(long, shown));

    // Their time needs no file. Another one goes beside theirs.
    let done = (None, vec![]);
    assert_eq!(served.set(Long, "tank", SAT).await, done);
    assert!(!own.exists());
    assert_eq!(served.set(Long, "tank", Long.date()).await, done);
    assert_eq!(served.runs(Long, OTHER).await, Long.date());
    assert!(own.exists());
    served.switch(Long, "tank", false).await;
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), mine);
    assert!(!own.exists());

    // Zino's file, changed by hand between the review and Apply.
    let whose = pool("tank");
    let plan = served.inspect(Long, &whose, time(EIGHTH)).await.unwrap();
    std::fs::write(&own, mine).unwrap();
    let before = served.verbs().len();
    let foreign = (Some(Reason::ForeignFile), vec![]);
    assert_eq!(served.apply(&plan).await, foreign);
    assert_eq!(served.verbs().len(), before);
    assert_eq!(std::fs::read_to_string(&own).unwrap(), mine);
}
