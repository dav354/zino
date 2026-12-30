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
    self, DATES, Members, Readings, Refused, SelfTestPlan, State, Times, UNITS, Whose, instances,
};
use zino_core::schedule::timer;
use zino_helper::{Root, ScheduleOp, ScheduleRequest, Write};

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
        let write = |line| lines.lock().unwrap().push(line);
        helper::serve(&*serving, &listen, listener, stopped, write).await;
    });
    Served {
        root,
        scratch,
        log,
        _stop: stop,
    }
}

fn times(short: &str, long: &str) -> Option<Times> {
    Some([short, long].map(|time| Calendar::parse(time).unwrap()))
}

/// The dates of Zino's unit files, or off.
fn wanted(on: bool) -> Option<Times> {
    times(DATES[0], DATES[1]).filter(|_| on)
}

fn pool(name: &str) -> Whose {
    Whose::Pool(name.into())
}

impl Served {
    fn with<T>(&self, work: impl FnOnce(&mut SelfTests) -> T) -> T {
        work(&mut self.root.self_tests.lock().unwrap())
    }

    async fn state(&self) -> State {
        let members = Members::read(&self.root.read(Query::PoolStatus).await);
        let host = self.root.self_tests(members.paths()).await;
        let units = self.root.read(selftest::query(&members, &host)).await;
        let readings = Readings {
            members,
            host,
            units,
        };
        readings.state().unwrap()
    }

    /// For every disk of the pool.
    async fn inspect(&self, whose: &Whose, times: Option<Times>) -> Result<SelfTestPlan, Refused> {
        let state = self.state().await;
        let disks = match whose {
            Whose::Pool(name) if times.is_some() => state.pools[name].clone(),
            _ => Vec::new(),
        };
        let members: Vec<_> = disks.into_iter().flat_map(|disk| disk.guids).collect();
        SelfTestPlan::inspect(&state, whose, times, &members)
    }

    async fn plan(&self, name: &str, on: bool) -> SelfTestPlan {
        self.inspect(&pool(name), wanted(on)).await.unwrap()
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

    async fn switch(&self, name: &str, on: bool) {
        let plan = self.plan(name, on).await;
        assert_eq!(self.apply(&plan).await, (None, vec![]));
    }

    async fn set(&self, name: &str, times: Option<Times>) -> (Option<Reason>, Vec<String>) {
        let plan = self.inspect(&pool(name), times).await.unwrap();
        self.apply(&plan).await
    }

    /// The times that systemd has for a disk.
    async fn runs(&self, name: &str) -> [String; 2] {
        let state = self.state().await;
        let disk = state.disks().find(|disk| disk.name == name).unwrap();
        disk.timers.each_ref().map(|timer| timer.when.clone())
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

    /// The disks whose two timers are on, and how many unit files there are.
    async fn on(&self) -> (BTreeSet<String>, usize) {
        let state = self.state().await;
        let on = state.disks().filter(|disk| disk.on());
        let on = on.map(|disk| disk.name.clone()).collect();
        (on, self.with(|tests| tests.files.len()))
    }

    fn verbs(&self) -> Vec<String> {
        let commands = self.root.commands().into_iter();
        commands.map(|command| command[0].clone()).collect()
    }
}

fn these(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[tokio::test]
async fn self_tests_go_on_and_off_for_one_pool() {
    let served = serve(allowed(), false);
    let plan = served.plan("archive", true).await;
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert_eq!(served.on().await, (these(&[RED, BLUE]), 4));
    served.with(|tests| {
        for unit in &UNITS {
            assert_eq!(tests.files[unit.name], unit.texts[0]);
        }
    });
    // The first request again: the host is no longer as the review showed it.
    assert_eq!(served.apply(&plan).await, (Some(Reason::Stale), vec![]));

    served.switch("tank", true).await;
    // One disk ran into an error, and its schedule ends without a trace.
    let [service, _] = instances(RED, "service");
    served.with(|tests| tests.failed.insert(service));
    served.switch("archive", false).await;
    assert_eq!(served.on().await, (these(&[OTHER]), 4));
    assert!(served.with(|tests| tests.failed.is_empty()));
    served.switch("tank", false).await;
    assert_eq!(served.on().await, (these(&[]), 0));
    assert!(served.with(|tests| tests.loaded.is_empty()));
    let on = ["daemon-reload", "enable"];
    let off = ["disable", "reset-failed"];
    let verbs = [&on[..], &on, &off, &off, &["daemon-reload"]].concat();
    assert_eq!(served.verbs(), verbs);

    let log = served.log.lock().unwrap().join("\n");
    for line in [
        "person=ada op=schedules.self_tests pool=archive short=Mon\\x20*-*-01..14,18..31\\x2000:00:00 long=*-*-15\\x2000:00:00 result=done",
        "person=ada op=schedules.self_tests pool=tank wanted=off result=done",
    ] {
        assert!(log.contains(line), "{log}");
    }
}

/// The helper dies after each of its changes. The next reading shows it, and the same choice ends
/// it, also with the opposite one.
#[tokio::test]
async fn a_killed_helper_leaves_nothing_that_the_next_request_does_not_end() {
    for on in [true, false] {
        for again in [true, false] {
            for steps in 0..8 {
                let served = serve(allowed(), false);
                if !on {
                    served.switch("archive", true).await;
                    let [service, _] = instances(RED, "service");
                    served.with(|tests| tests.failed.insert(service));
                }
                let plan = served.plan("archive", on).await;
                served.with(|tests| tests.dies_after = Some(steps));
                served.apply(&plan).await;
                served.with(|tests| tests.dies_after = None);

                match served.inspect(&pool("archive"), wanted(again)).await {
                    Ok(rest) => assert_eq!(served.apply(&rest).await, (None, vec![])),
                    Err(refused) => assert_eq!(refused, Refused::Unchanged),
                }
                let expected = match again {
                    true => (these(&[RED, BLUE]), 4),
                    false => (these(&[]), 0),
                };
                let case = format!("{on} {steps} {again}");
                assert_eq!(served.on().await, expected, "{case}");
                let failed = served.with(|tests| tests.failed.len());
                assert!(again || failed == 0, "{case}");
            }
        }
    }
}

#[tokio::test]
async fn only_the_disk_that_failed_goes_back() {
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(BLUE.into()));
    let plan = served.plan("archive", true).await;
    let left = (Some(Reason::ScheduleUnfinished), vec![BLUE.to_owned()]);
    assert_eq!(served.apply(&plan).await, left);
    assert_eq!(served.on().await, (these(&[RED]), 4));
    let state = served.state().await;
    assert!(state.disks().find(|disk| disk.name == BLUE).unwrap().off());
    // The same choice then plans only this one.
    served.with(|tests| tests.broken.clear());
    let rest = served.plan("archive", true).await;
    assert_eq!((rest.disks.len(), rest.writes()), (1, vec![]));
    assert_eq!(served.apply(&rest).await, (None, vec![]));

    // If no disk works, the files go again, and systemd reads that too.
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(OTHER.into()));
    let plan = served.plan("tank", true).await;
    let left = (Some(Reason::ScheduleRefused), vec![OTHER.to_owned()]);
    assert_eq!(served.apply(&plan).await, left);
    assert_eq!(served.on().await, (these(&[]), 0));
    assert!(served.with(|tests| tests.loaded.is_empty()));
    let undo = ["daemon-reload", "enable", "disable", "daemon-reload"];
    assert_eq!(served.verbs(), undo);
}

#[tokio::test]
async fn a_refused_reload_takes_the_files_back() {
    let served = serve(allowed(), false);
    served.with(|tests| tests.reloads_fail = 1);
    let plan = served.plan("archive", true).await;
    let (reason, left) = served.apply(&plan).await;
    assert_eq!(
        (reason, left),
        (Some(Reason::ScheduleRefused), plan.lines())
    );
    assert_eq!(served.on().await, (these(&[]), 0));
    assert_eq!(served.verbs(), ["daemon-reload"; 2]);
}

/// The timers alone would look right, because systemd does not say that a service is missing.
#[tokio::test]
async fn a_file_that_cannot_be_written_stops_the_change() {
    for unit in &UNITS {
        let served = serve(allowed(), false);
        let plan = served.plan("tank", true).await;
        served.with(|tests| tests.full = Some(unit.name));
        assert_eq!(served.apply(&plan).await.0, Some(Reason::ScheduleRefused));
        assert_eq!(served.on().await, (these(&[]), 0), "{}", unit.name);
        assert_eq!(served.verbs(), ["daemon-reload"]);
    }
}

#[tokio::test]
async fn a_file_changed_by_hand_is_never_replaced() {
    let served = serve(allowed(), false);
    let plan = served.plan("archive", true).await;
    let mine = "[Service]\nExecStart=/bin/true\n";
    let name = UNITS[1].name;
    served.with(|tests| tests.files.insert(name, mine.into()));
    let foreign = (Some(Reason::ForeignFile), vec![]);
    assert_eq!(served.apply(&plan).await, foreign);
    assert!(served.verbs().is_empty());

    // The timers can still go off, and the file stays.
    served.with(|tests| tests.files.clear());
    served.switch("archive", true).await;
    served.with(|tests| tests.files.insert(name, mine.into()));
    served.switch("archive", false).await;
    let files = served.with(|tests| tests.files.clone());
    assert_eq!(files.into_iter().collect::<Vec<_>>(), [(name, mine.into())]);
}

#[tokio::test]
async fn a_disk_that_left_its_pool_can_only_go_off() {
    let served = serve(allowed(), false);
    served.switch("archive", true).await;
    served.with(|tests| {
        tests.nodes.remove("/dev/vdd1");
        tests.names.remove(BLUE);
    });
    let state = served.state().await;
    let (gone, there) = &state.former[0];
    assert_eq!((gone.name.as_str(), *there), (BLUE, false));
    let former = Whose::Former(BLUE.into());
    assert_eq!(
        served.inspect(&former, wanted(true)).await,
        Err(Refused::Unknown)
    );
    let plan = served.inspect(&former, None).await.unwrap();
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert_eq!(served.on().await, (these(&[RED]), 4));
    let log = served.log.lock().unwrap().join("\n");
    let line = format!("op=schedules.self_tests disk={BLUE} wanted=off result=done");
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
        let plan = served.plan("archive", true).await;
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
    let plan = served.plan("archive", true).await;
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
        ("/whose", json!({"pool": "tank"}), "stale"),
        ("/whose", json!({"pool": "-a"}), "stale"),
        ("/whose", json!({"pool": "tank;reboot"}), "stale"),
        ("/whose", json!({"former": "../../sda"}), "stale"),
        ("/whose", json!({"former": RED}), "stale"),
        ("/whose", json!({"device": "/dev/sda"}), "bad_request"),
        ("/times", json!(null), "stale"),
        ("/times", json!([DATES[0]]), "bad_request"),
        ("/times", json!("daily"), "bad_request"),
        ("/times/1", json!("daily"), "calendar_refused"),
        ("/times/1", json!("*-02-30 00:00:00"), "calendar_refused"),
        (
            "/times/0",
            json!("daily\nUnit=reboot.target"),
            "bad_request",
        ),
        ("/times/0", json!("%i"), "bad_request"),
        ("/disks/0/timers/0/when", json!("daily"), "stale"),
        ("/disks/0/timers/0/own", json!("foreign"), "stale"),
        (
            "/disks/0/timers/0/own",
            json!({"time": "a\nb"}),
            "bad_request",
        ),
        ("/disks/0/timers/0/files", json!(["/etc/shadow"]), "stale"),
        ("/disks", json!([]), "stale"),
        ("/disks/0/name", json!("x y; reboot"), "stale"),
        ("/disks/0/name", json!("../../etc/shadow"), "stale"),
        ("/disks/0/guids", json!(["1"]), "stale"),
        ("/disks/0/guids", json!([]), "stale"),
        ("/disks/0/timers/0/enabled", json!(true), "stale"),
        ("/disks/0/timers", json!([]), "bad_request"),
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
    let plan = served.plan("archive", true).await;
    let failed = Run::Error(ReadError::TimedOut);
    served.root.set(Query::PoolStatus, failed);
    let (reason, _) = served.apply(&plan).await;
    assert_eq!(reason, Some(Reason::StatusFailed));
    assert!(served.verbs().is_empty());
}

/// No further step starts after 20 seconds, but what began is taken back or reported.
#[tokio::test(start_paused = true)]
async fn a_slow_host_gets_no_further_step() {
    let served = slow(allowed(), false, Duration::from_secs(10));
    let plan = served.plan("tank", true).await;
    assert_eq!(served.apply(&plan).await.0, Some(Reason::ScheduleRefused));
    assert_eq!(served.on().await, (these(&[]), 0));
    assert_eq!(served.verbs(), ["daemon-reload"; 2]);
}

const SAT: &str = "Sat *-*-* 03:00:00";
const EIGHTH: &str = "*-*-08 00:00:00";

#[tokio::test]
async fn two_pools_have_their_own_times() {
    let served = serve(allowed(), false);
    let done = (None, vec![]);
    assert_eq!(served.set("archive", times(DATES[0], SAT)).await, done);
    assert_eq!(served.set("tank", times(EIGHTH, DATES[1])).await, done);
    for disk in [RED, BLUE] {
        assert_eq!(served.runs(disk).await, [DATES[0], SAT]);
    }
    assert_eq!(served.runs(OTHER).await, [EIGHTH, DATES[1]]);
    // One file for each time that is not the one of the unit file.
    assert_eq!(served.left(), (3, 3));
    let [_, long] = instances(RED, "timer");
    let own = served.with(|tests| tests.units.own(&long));
    let time = Calendar::parse(SAT).unwrap();
    assert_eq!(std::fs::read_to_string(own).unwrap(), timer::write(&time));

    // Timers that are on get another time without a switch.
    let before = served.verbs().len();
    assert_eq!(served.set("archive", times(EIGHTH, SAT)).await, done);
    assert_eq!(served.verbs()[before..], ["daemon-reload"]);
    assert_eq!(served.runs(BLUE).await, [EIGHTH, SAT]);
    // The packaged dates need no file.
    assert_eq!(served.set("archive", wanted(true)).await, done);
    assert_eq!(served.runs(RED).await, DATES);
    assert_eq!(served.left(), (1, 1));
    served.switch("archive", false).await;
    assert_eq!(served.runs(OTHER).await, [EIGHTH, DATES[1]]);
    served.switch("tank", false).await;
    assert_eq!(
        (served.on().await, served.left()),
        ((these(&[]), 0), (0, 0))
    );
}

#[tokio::test]
async fn a_time_that_systemd_refuses_starts_nothing() {
    let served = serve(allowed(), false);
    for time in ["*-02-30 00:00:00", "Sat 03:00", "weekly", "soon"] {
        for times in [times(time, SAT), times(EIGHTH, time)] {
            let refused = (Some(Reason::CalendarRefused), vec![]);
            assert_eq!(served.set("archive", times).await, refused, "{time}");
        }
    }
    assert!(served.verbs().is_empty() && served.left() == (0, 0));
}

/// Like the test above for the dates of the unit files, but each disk also gets, changes or loses
/// files with a time.
#[tokio::test]
async fn a_helper_killed_around_a_time_leaves_nothing_that_the_next_request_does_not_end() {
    let states = [None, times(DATES[0], SAT), times(EIGHTH, DATES[1])];
    for (from, to, then) in [
        (0, 1, 1),
        (0, 1, 0),
        (1, 2, 2),
        (1, 2, 1),
        (1, 0, 0),
        (1, 0, 2),
    ] {
        for steps in 0..9 {
            let case = format!("{from} {to} {then} {steps}");
            let served = serve(allowed(), false);
            let [from, to, then] = [from, to, then].map(|state: usize| states[state].clone());
            if from.is_some() {
                assert_eq!(served.set("archive", from).await, (None, vec![]));
            }
            let plan = served.inspect(&pool("archive"), to).await.unwrap();
            served.with(|tests| tests.dies_after = Some(steps));
            served.apply(&plan).await;
            served.with(|tests| tests.dies_after = None);
            match served.inspect(&pool("archive"), then.clone()).await {
                Ok(rest) => assert_eq!(served.apply(&rest).await, (None, vec![]), "{case}"),
                Err(refused) => assert_eq!(refused, Refused::Unchanged, "{case}"),
            }
            match then {
                Some(times) => {
                    assert_eq!(served.on().await, (these(&[RED, BLUE]), 4), "{case}");
                    assert_eq!(served.runs(RED).await, times.map(String::from), "{case}");
                    assert_eq!(served.left(), (2, 2), "{case}");
                }
                None => {
                    let left = (served.on().await, served.left());
                    assert_eq!(left, ((these(&[]), 0), (0, 0)), "{case}");
                }
            }
        }
    }
}

/// It was killed while it wrote the first of two files.
#[tokio::test]
async fn an_unfinished_file_goes_with_the_next_change() {
    for times in [wanted(true), times(DATES[0], SAT)] {
        let served = serve(allowed(), false);
        let [short, long] = instances(OTHER, "timer").map(|timer| {
            let own = served.with(|tests| tests.units.own(&timer));
            std::fs::create_dir(own.parent().unwrap()).unwrap();
            own
        });
        std::fs::write(short.with_file_name(".zino.conf.new"), "half").unwrap();
        let files = usize::from(times != wanted(true));
        assert_eq!(served.set("tank", times).await, (None, vec![]));
        assert_eq!(served.left(), (files, files));
        assert_eq!(long.exists(), files == 1);
        served.switch("tank", false).await;
        assert_eq!(served.left(), (0, 0));
    }
}

#[tokio::test]
async fn a_failed_step_brings_the_former_time_back() {
    let served = serve(allowed(), false);
    let done = (None, vec![]);
    assert_eq!(served.set("archive", times(DATES[0], SAT)).await, done);
    let whose = pool("archive");
    let plan = served
        .inspect(&whose, times(EIGHTH, DATES[1]))
        .await
        .unwrap();
    served.with(|tests| tests.reloads_fail = 1);
    let back = (Some(Reason::ScheduleRefused), plan.lines());
    assert_eq!(served.apply(&plan).await, back);
    assert_eq!(served.runs(RED).await, [DATES[0], SAT]);
    assert_eq!(
        (served.on().await.0, served.left()),
        (these(&[RED, BLUE]), (2, 2))
    );

    // A disk that does not start loses only its own files.
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(BLUE.into()));
    let (reason, left) = served.set("archive", times(EIGHTH, SAT)).await;
    assert_eq!(reason, Some(Reason::ScheduleUnfinished));
    assert_eq!((left, served.left()), (vec![BLUE.to_owned()], (2, 2)));
    assert_eq!(served.runs(RED).await, [EIGHTH, SAT]);
    assert_eq!(served.runs(BLUE).await, DATES);
    // If no disk works, nothing is left.
    let served = serve(allowed(), false);
    served.with(|tests| tests.broken.insert(OTHER.into()));
    let (reason, _) = served.set("tank", times(EIGHTH, SAT)).await;
    assert_eq!(reason, Some(Reason::ScheduleRefused));
    assert_eq!(
        (served.on().await, served.left()),
        ((these(&[]), 0), (0, 0))
    );
}

#[tokio::test]
async fn a_drop_in_of_someone_else_is_never_touched() {
    let served = serve(allowed(), false);
    // systemd shows a drop-in only once the template is there.
    served.switch("archive", true).await;
    let [_, long] = instances(OTHER, "timer");
    let own = served.with(|tests| tests.units.own(&long));
    let theirs = own.with_file_name("override.conf");
    let mine = "[Timer]\nOnCalendar=\nOnCalendar=Sat *-*-* 03:00:00\n";
    std::fs::create_dir(own.parent().unwrap()).unwrap();
    std::fs::write(&theirs, mine).unwrap();
    let shown = (theirs.to_str().unwrap().to_owned(), SAT.to_owned());
    served.with(|tests| tests.overrides.insert(long.clone(), shown));

    // Their time needs no file. Another one goes beside theirs.
    let done = (None, vec![]);
    assert_eq!(served.set("tank", times(DATES[0], SAT)).await, done);
    assert!(!own.exists());
    assert_eq!(served.set("tank", wanted(true)).await, done);
    assert_eq!(
        (served.runs(OTHER).await[1].as_str(), own.exists()),
        (DATES[1], true)
    );
    served.switch("tank", false).await;
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), mine);
    assert!(!own.exists());

    // Zino's file, changed by hand between the review and Apply.
    let whose = pool("tank");
    let plan = served
        .inspect(&whose, times(DATES[0], EIGHTH))
        .await
        .unwrap();
    std::fs::write(&own, mine).unwrap();
    let before = served.verbs().len();
    let foreign = (Some(Reason::ForeignFile), vec![]);
    assert_eq!(served.apply(&plan).await, foreign);
    assert_eq!(served.verbs().len(), before);
    assert_eq!(std::fs::read_to_string(&own).unwrap(), mine);
}

/// Every disk gets two files, and a reading takes as long as in the guest or longer.
#[tokio::test(start_paused = true)]
async fn a_slow_reload_takes_the_times_back() {
    let served = slow(allowed(), false, Duration::from_secs(10));
    let plan = served.inspect(&pool("tank"), times(EIGHTH, SAT)).await;
    let plan = plan.unwrap();
    assert_eq!(served.apply(&plan).await.0, Some(Reason::ScheduleRefused));
    assert_eq!(
        (served.on().await, served.left()),
        ((these(&[]), 0), (0, 0))
    );
}
