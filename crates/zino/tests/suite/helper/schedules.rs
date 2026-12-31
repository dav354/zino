//! Changes of timers through the real socket of the helper.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::oneshot;

use super::*;
use crate::common::timers::{ON, Outcome, Timers};
use zino_core::calendar::Calendar;
use zino_core::schedule::timer::{
    Interval::{self, Monthly, Weekly},
    JOBS, Job, Readings, Refused, TimerPlan, Wanted, query,
};
use zino_helper::{Root, ScheduleOp, ScheduleRequest, Write};

const MONTHLY: &str = "zfs-scrub-monthly@tank.timer";

fn weekly(job: Job) -> String {
    job.timer(Weekly, "tank")
}

fn monthly(job: Job) -> String {
    job.timer(Monthly, "tank")
}

/// Without a value the cron job scrubs every pool, but trims only some.
fn to_cron(job: Job) -> &'static str {
    match job {
        Job::Scrub => "inherit",
        Job::Trim => "set",
    }
}

struct Served {
    job: Job,
    root: Arc<Fake>,
    scratch: Scratch,
    log: Arc<Mutex<Vec<String>>>,
    _stop: oneshot::Sender<()>,
}

fn at(time: &str) -> Wanted {
    Wanted::At(Calendar::parse(time).unwrap())
}

fn every(interval: Interval) -> Wanted {
    at(interval.calendar())
}

fn allowed() -> Grants {
    Grants::default().with_schedules(true)
}

fn serve(grants: Grants, read_only: bool, change: impl FnOnce(&mut Timers)) -> Served {
    serve_for(Job::Scrub, grants, read_only, change)
}

fn serve_for(
    job: Job,
    grants: Grants,
    read_only: bool,
    change: impl FnOnce(&mut Timers),
) -> Served {
    let root = Fake::new(&["idle"]);
    let mut timers = Timers::new("tank");
    change(&mut timers);
    *root.timers.lock().unwrap() = Some(timers);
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
        job,
        root,
        scratch,
        log,
        _stop: stop,
    }
}

impl Served {
    fn with<T>(&self, work: impl FnOnce(&mut Timers) -> T) -> T {
        work(self.root.timers.lock().unwrap().as_mut().unwrap())
    }

    async fn plan(&self, wanted: Wanted) -> TimerPlan {
        self.inspect(wanted).await.unwrap()
    }

    async fn inspect(&self, wanted: Wanted) -> Result<TimerPlan, Refused> {
        let readings = Readings {
            status: self.root.status().await,
            timers: self.root.read(query("tank").unwrap()).await,
            properties: self.root.read(Query::ScheduleProperties).await,
            files: self.root.schedule_files().await,
            own: JOBS.map(|job| {
                let files = self.root.timer_files().unwrap();
                Ok(files.read(&job.carrier("tank")).unwrap())
            }),
        };
        TimerPlan::inspect(&readings, self.job, "tank", wanted)
    }

    async fn apply(&self, plan: &TimerPlan) -> (Option<Reason>, Vec<String>) {
        let socket = self.scratch.listen(own_uid()).socket;
        let request = ScheduleRequest::new(ScheduleOp::Timer(Box::new(plan.clone()))).by("ada");
        let reply = helper::call(&socket, &request).await.unwrap();
        let left = match reply.evidence {
            Payload::None => Vec::new(),
            Payload::Refused(left) => left,
            other => panic!("{other:?}"),
        };
        (reply.result.err(), left)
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

    /// The timers that are on, and whether cron works on the pool.
    fn state(&self) -> (Vec<String>, bool) {
        self.with(|timers| {
            let on = timers.switches.iter().filter(|(_, switch)| **switch == ON);
            let on = on.map(|(name, _)| name.clone()).collect();
            let disabled = timers.properties.get(self.job.property());
            (on, disabled.is_none_or(|value| value != "disable"))
        })
    }

    fn verbs(&self) -> Vec<String> {
        let commands = self.root.commands().into_iter();
        commands.map(|command| command[0].clone()).collect()
    }
}

#[tokio::test]
async fn a_timer_takes_over_from_cron_and_gives_back() {
    for job in JOBS {
        let served = serve_for(job, allowed(), false, |_| {});
        let plan = served.plan(every(Monthly)).await;
        assert_eq!(served.apply(&plan).await, (None, vec![]));
        assert_eq!(served.state(), (vec![monthly(job)], false));
        // The first request again: the host is no longer as the review showed it.
        assert_eq!(served.apply(&plan).await, (Some(Reason::Stale), vec![]));

        let plan = served.plan(every(Weekly)).await;
        assert_eq!(served.apply(&plan).await, (None, vec![]));
        assert_eq!(served.state(), (vec![weekly(job)], false));

        let back = served.plan(Wanted::Cron).await;
        assert_eq!(served.apply(&back).await, (None, vec![]));
        assert_eq!(served.state(), (vec![], true));
        assert_eq!(
            served.verbs(),
            [
                "enable",
                "set",
                "enable",
                "disable",
                to_cron(job),
                "disable"
            ]
        );
        let log = served.log.lock().unwrap().join("\n");
        let line = format!(
            "person=ada op=schedules.timer pool=tank job={} wanted=at:*-*-01\\x2000:00:00 result=done",
            job.name()
        );
        assert!(log.contains(&line), "{log}");
    }
}

/// Whichever step fails, the pool keeps at least the schedule that it had.
#[tokio::test]
async fn a_failure_never_leaves_a_pool_without_a_schedule() {
    use Outcome::{Half, Nothing, Works};
    for job in JOBS {
        let set = format!("/usr/sbin/zfs set -- {}=disable tank", job.property());
        let disable = format!("/usr/bin/systemctl disable --now -- {}", weekly(job));
        let enable = format!("/usr/bin/systemctl enable --now -- {}", monthly(job));
        let (refused, unfinished) = (Reason::ScheduleRefused, Reason::ScheduleUnfinished);
        let (former, both) = (vec![weekly(job)], vec![monthly(job), weekly(job)]);
        for (outcomes, reason, left, on) in [
            (
                vec![Nothing],
                refused,
                vec![&enable, &disable, &set],
                former.clone(),
            ),
            // The timer that is half on goes off again.
            (vec![Half], refused, vec![&enable, &disable, &set], former),
            (vec![Works, Nothing], unfinished, vec![&disable, &set], both),
            (
                vec![Works, Works, Nothing],
                unfinished,
                vec![&set],
                vec![monthly(job)],
            ),
        ] {
            let served = serve_for(job, allowed(), false, |timers| {
                timers.switches.insert(weekly(job), ON);
                timers.outcomes = outcomes.clone().into();
            });
            let plan = served.plan(every(Monthly)).await;
            let left: Vec<_> = left.into_iter().cloned().collect();
            assert_eq!(served.apply(&plan).await, (Some(reason), left));
            assert_eq!(served.state(), (on, true), "{outcomes:?}");
            // The same choice finishes the rest.
            let again = served.plan(every(Monthly)).await;
            assert_eq!(served.apply(&again).await, (None, vec![]));
            assert_eq!(served.state(), (vec![monthly(job)], false));
        }

        // Back to cron: if the property does not change, the timer stays.
        let served = serve_for(job, allowed(), false, |timers| {
            timers.switches.insert(monthly(job), ON);
            timers
                .properties
                .insert(job.property().into(), "disable".into());
            timers.outcomes = vec![Nothing].into();
        });
        let plan = served.plan(Wanted::Cron).await;
        assert_eq!(served.apply(&plan).await.0, Some(refused));
        assert_eq!(served.state(), (vec![monthly(job)], false));
        assert_eq!(served.verbs(), [to_cron(job)]);
    }
}

#[tokio::test]
async fn only_a_granted_helper_that_may_write_changes_schedules() {
    let others = Grants::dataset(media())
        .with_shares(true)
        .with_parameters(true);
    for (grants, read_only, reason) in [
        (others, false, Some(Reason::SchedulesNotGranted)),
        (allowed(), true, Some(Reason::ReadOnly)),
        (allowed(), false, None),
    ] {
        let served = serve(grants, read_only, |_| {});
        let ask = json!({"version": 7, "op": "may_change"});
        assert_eq!(served.raw(&ask).await, json!(reason));
        let plan = served.plan(every(Monthly)).await;
        assert_eq!(served.apply(&plan).await.0, reason);
        assert_eq!(served.verbs().is_empty(), reason.is_some());
    }
    // The grant gives nothing else.
    let served = serve(allowed(), false, |_| {});
    for (body, reason) in [
        (
            json!({"version": 4, "op": "nfs_server"}),
            "shares_not_granted",
        ),
        (
            json!({"version": 6, "op": "may_change"}),
            "parameters_not_granted",
        ),
    ] {
        assert_eq!(served.raw(&body).await, reason);
    }
}

/// Whoever took over `serve` sends what no page would.
#[tokio::test]
async fn a_forged_request_changes_no_schedule() {
    let served = serve(allowed(), false, |_| {});
    let plan = served.plan(every(Monthly)).await;
    let good =
        serde_json::to_value(ScheduleRequest::new(ScheduleOp::Timer(Box::new(plan)))).unwrap();
    let with = |part: &str, value: serde_json::Value| {
        let mut request = good.clone();
        request["op"]["timer"][part] = value;
        request
    };
    for name in [
        "",
        "-a",
        "../x",
        "tank;reboot",
        "$(reboot)",
        "a b",
        "tank/x",
        "tank\n",
        "tank.timer x",
    ] {
        let reason = served.raw(&with("pool", json!(name))).await;
        assert_eq!(reason, "invalid_pool", "{name:?}");
    }
    let mut other = good["op"]["timer"]["found"].clone();
    other["guid"] = json!("1");
    for (part, value, reason) in [
        ("pool", json!("other"), "unknown_pool"),
        ("found", other, "stale"),
        ("wanted", json!("cron"), "stale"),
        ("wanted", json!({"every": "weekly"}), "bad_request"),
        ("job", json!("reboot"), "bad_request"),
        ("unit", json!("ssh.service"), "bad_request"),
    ] {
        assert_eq!(served.raw(&with(part, value)).await, reason, "{part}");
    }
    assert!(served.verbs().is_empty());
}

/// Cron can start again at any time, so a stopped one counts.
#[tokio::test]
async fn a_stopped_cron_does_not_come_back_to_the_pool() {
    for job in JOBS {
        for (wanted, on) in [(Wanted::Off, vec![]), (every(Monthly), vec![monthly(job)])] {
            let served = serve_for(job, allowed(), false, |timers| timers.cron_runs = false);
            let plan = served.plan(wanted).await;
            assert_eq!(served.apply(&plan).await, (None, vec![]));
            served.with(|timers| timers.cron_runs = true);
            assert_eq!(served.state(), (on, false));
            // Without cron the pool cannot go to it.
            served.with(|timers| timers.cron_runs = false);
            assert_eq!(served.inspect(Wanted::Cron).await, Err(Refused::NoCron));
        }
    }
}

#[tokio::test]
async fn a_timer_that_someone_changed_needs_a_new_review() {
    let served = serve(allowed(), false, |_| {});
    let plan = served.plan(every(Monthly)).await;
    let change = |lines: &str| {
        served.with(|timers| timers.changed.insert(MONTHLY.into(), lines.into()));
    };
    change(
        "LoadState=loaded\nFragmentPath=/usr/lib/systemd/system/x\nDropInPaths=/etc/systemd/system/x.d/a.conf\nTimersCalendar={ OnCalendar=*-*-15 04:00:00 ; next_elapse=@9 }\n",
    );
    assert_eq!(served.apply(&plan).await, (Some(Reason::Stale), vec![]));
    // It is no reason to refuse it.
    let again = served.plan(every(Monthly)).await;
    assert_eq!(again.found.monthly.when, "*-*-15 04:00:00");
    for (lines, refused, reason) in [
        ("LoadState=masked\n", Refused::Masked, Reason::TimerMasked),
        (
            "LoadState=not-found\n",
            Refused::NoTimer,
            Reason::TimerMissing,
        ),
    ] {
        change(lines);
        let inspected = served.inspect(every(Monthly)).await;
        assert_eq!(inspected, Err(refused));
        assert_eq!(served.apply(&again).await, (Some(reason), vec![]));
        assert!(served.verbs().is_empty());
    }
    served.with(|timers| timers.changed.clear());
    assert_eq!(served.apply(&plan).await, (None, vec![]));
}

const SATURDAY: &str = "Sat *-*-* 03:00:00";
const SUNDAY: &str = "Sun *-*-08..14 00:24:00";

impl Served {
    fn own(&self) -> Option<String> {
        std::fs::read_to_string(self.with(|timers| timers.units.own(&monthly(self.job)))).ok()
    }

    /// Everything that is there under `/etc/systemd/system`.
    fn leftovers(&self) -> usize {
        let dir = self.with(|timers| timers.units.dir.clone());
        std::fs::read_dir(dir).unwrap().count()
    }

    async fn set(&self, wanted: Wanted) -> (Option<Reason>, Vec<String>) {
        self.apply(&self.plan(wanted).await).await
    }
}

fn file(time: &str) -> String {
    format!(
        "# Written by Zino. It does not touch this file after a change by hand.\n[Timer]\nOnCalendar=\nOnCalendar={time}\n"
    )
}

#[tokio::test]
async fn a_time_of_its_own_comes_changes_and_goes() {
    for job in JOBS {
        let served = serve_for(job, allowed(), false, |_| {});
        assert_eq!(served.set(at(SATURDAY)).await, (None, vec![]));
        assert_eq!(served.own(), Some(file(SATURDAY)));
        assert_eq!(served.state(), (vec![monthly(job)], false));
        assert_eq!(served.set(at(SUNDAY)).await, (None, vec![]));
        assert_eq!(served.own(), Some(file(SUNDAY)));
        assert_eq!(served.set(every(Weekly)).await, (None, vec![]));
        assert_eq!(served.state().0, [weekly(job)]);
        assert_eq!(served.leftovers(), 0);
        assert_eq!(served.set(at(SATURDAY)).await, (None, vec![]));
        assert_eq!(served.set(every(Monthly)).await, (None, vec![]));
        assert_eq!((served.own(), served.state().0), (None, vec![monthly(job)]));
        assert_eq!(served.set(at(SATURDAY)).await, (None, vec![]));
        assert_eq!(served.set(Wanted::Off).await, (None, vec![]));
        assert_eq!((served.leftovers(), served.state()), (0, (vec![], false)));
        let first = ["daemon-reload", "enable", "set", "daemon-reload"];
        assert_eq!(served.verbs()[..4], first);
    }
}

/// Whichever step does not work, the former schedule stays or is named as unfinished.
#[tokio::test]
async fn a_time_that_fails_goes_back() {
    use Outcome::{Half, Nothing, Works};
    for job in JOBS {
        let (refused, unfinished) = (Reason::ScheduleRefused, Reason::ScheduleUnfinished);
        for (outcomes, reason, own, on) in [
            (vec![Nothing], refused, None, vec![weekly(job)]),
            (vec![Works, Nothing], refused, None, vec![weekly(job)]),
            (vec![Works, Half], refused, None, vec![weekly(job)]),
            (
                vec![Works, Works, Nothing],
                unfinished,
                Some(file(SATURDAY)),
                vec![monthly(job), weekly(job)],
            ),
        ] {
            let served = serve_for(job, allowed(), false, |timers| {
                timers.switches.insert(weekly(job), ON);
                timers.outcomes = outcomes.clone().into();
            });
            let (why, left) = served.set(at(SATURDAY)).await;
            assert_eq!(why, Some(reason), "{outcomes:?}");
            assert!(!left.is_empty());
            assert_eq!((served.own(), served.state().0), (own, on), "{outcomes:?}");
            assert_eq!(served.set(at(SATURDAY)).await, (None, vec![]));
            assert_eq!(served.state(), (vec![monthly(job)], false));
        }

        // Another time that systemd does not read brings the former one back.
        let served = serve_for(job, allowed(), false, |_| {});
        served.set(at(SATURDAY)).await;
        served.with(|timers| timers.outcomes = vec![Nothing].into());
        let (why, left) = served.set(at(SUNDAY)).await;
        assert_eq!(why, Some(refused));
        let path = job.own_file("tank");
        let line =
            format!("{path} with OnCalendar={SUNDAY}, then /usr/bin/systemctl daemon-reload");
        assert_eq!(left, [line]);
        assert_eq!(served.own(), Some(file(SATURDAY)));

        // Others can change the directory, so nothing starts.
        let dir = served.with(|timers| timers.units.dir.clone());
        let plan = served.plan(at(SUNDAY)).await;
        let mode = std::os::unix::fs::PermissionsExt::from_mode;
        std::fs::set_permissions(&dir, mode(0o777)).unwrap();
        assert_eq!(served.apply(&plan).await.0, Some(Reason::StatusFailed));
        assert_eq!(served.own(), Some(file(SATURDAY)));
    }
}

#[tokio::test]
async fn a_file_changed_by_hand_is_never_replaced() {
    for job in JOBS {
        let served = serve_for(job, allowed(), false, |_| {});
        served.set(at(SATURDAY)).await;
        let plan = served.plan(at(SUNDAY)).await;
        let mine = format!("{}Persistent=false\n", file(SATURDAY));
        let path = served.with(|timers| timers.units.own(&monthly(job)));
        std::fs::write(&path, &mine).unwrap();
        assert_eq!(served.apply(&plan).await.0, Some(Reason::ForeignFile));
        assert_eq!(served.inspect(at(SUNDAY)).await, Err(Refused::Foreign));
        assert_eq!(served.set(Wanted::Off).await, (None, vec![]));
        assert_eq!(served.state().0, [""; 0]);
        assert_eq!(served.set(every(Weekly)).await, (None, vec![]));
        assert_eq!(served.own(), Some(mine));
    }
}

/// The state that a killed helper leaves after each part of its work.
#[tokio::test]
async fn the_next_request_finishes_or_removes_what_a_killed_helper_left() {
    for job in JOBS {
        let left = |served: &Served, stage: usize| {
            served.with(|timers| {
                let own = timers.units.own(&monthly(job));
                std::fs::create_dir(own.parent().unwrap()).unwrap();
                if stage > 0 {
                    let name = if stage == 1 {
                        ".zino.conf.new"
                    } else {
                        "zino.conf"
                    };
                    std::fs::write(own.with_file_name(name), file(SATURDAY)).unwrap();
                }
                if stage > 2 {
                    timers.units.reload();
                }
                if stage > 3 {
                    timers.switches.insert(monthly(job), ON);
                }
            });
        };
        for stage in 0..=4 {
            for wanted in [at(SATURDAY), Wanted::Off, every(Weekly)] {
                let served = serve_for(job, allowed(), false, |_| {});
                left(&served, stage);
                assert_eq!(served.set(wanted.clone()).await, (None, vec![]), "{stage}");
                let (on, own) = match wanted == at(SATURDAY) {
                    true => (vec![monthly(job)], Some(file(SATURDAY))),
                    false if wanted == Wanted::Off => (vec![], None),
                    false => (vec![weekly(job)], None),
                };
                assert_eq!(served.state().0, on, "{stage} {wanted:?}");
                assert_eq!(served.leftovers(), usize::from(own.is_some()));
                assert_eq!(served.own(), own);
            }
        }
    }
}

/// The time is the only free text of a request.
#[tokio::test]
async fn a_hostile_time_never_reaches_a_unit() {
    let served = serve(allowed(), false, |_| {});
    let plan = served.plan(at(SATURDAY)).await;
    let request = ScheduleRequest::new(ScheduleOp::Timer(Box::new(plan)));
    let good = serde_json::to_value(request).unwrap();
    for (time, reason) in [
        ("daily\nUnit=reboot.target", "bad_request"),
        ("daily\n[Service]\nExecStart=/bin/sh", "bad_request"),
        ("daily\\", "bad_request"),
        ("%i", "bad_request"),
        ("daily;reboot", "bad_request"),
        ("$(reboot)", "bad_request"),
        ("", "bad_request"),
        ("0 3 * * 6", "bad_request"),
        (&"1".repeat(200), "bad_request"),
        // Harmless characters, but no time, no time that comes, or not the full form.
        ("--help", "calendar_refused"),
        ("/etc/shadow", "calendar_refused"),
        ("*-02-30 00:00:00", "calendar_refused"),
        ("Sat 03:00", "calendar_refused"),
        (" ", "calendar_refused"),
    ] {
        let mut request = good.clone();
        request["op"]["timer"]["wanted"] = json!({ "at": time });
        assert_eq!(served.raw(&request).await, reason, "{time:?}");
    }
    let mut request = good.clone();
    request["op"]["timer"]["found"]["own"] = json!({"time": SUNDAY});
    assert_eq!(served.raw(&request).await, "stale");
    assert_eq!((served.verbs(), served.leftovers()), (vec![], 0));
    assert_eq!(served.raw(&good).await, json!(null));
    assert_eq!(served.own(), Some(file(SATURDAY)));
}

/// After 20 seconds no further step starts, and the pool keeps a schedule.
#[tokio::test]
async fn a_slow_host_gets_no_further_step() {
    use Outcome::{Late, Works};
    for job in JOBS {
        for (outcomes, reason, on) in [
            // The second step has not begun, so the first one goes back.
            (vec![Late], Reason::ScheduleRefused, vec![weekly(job)]),
            // The former timer is off already.
            (
                vec![Works, Works, Late],
                Reason::ScheduleUnfinished,
                vec![monthly(job)],
            ),
        ] {
            let served = serve_for(job, allowed(), false, |timers| {
                timers.switches.insert(weekly(job), ON);
                timers.outcomes = outcomes.into();
            });
            let (why, left) = served.set(at(SATURDAY)).await;
            assert_eq!(why, Some(reason));
            assert_eq!(served.state(), (on, true));
            let last = format!("/usr/sbin/zfs set -- {}=disable tank", job.property());
            assert_eq!(left.last(), Some(&last));
        }
    }
}

#[tokio::test]
async fn nothing_starts_for_a_client_that_hung_up() {
    for job in JOBS {
        let served = serve_for(job, allowed(), false, |_| {});
        let plan = served.plan(at(SATURDAY)).await;
        let request = ScheduleRequest::new(ScheduleOp::Timer(Box::new(plan)));
        let line = format!("{}\n", serde_json::to_string(&request).unwrap());
        let socket = served.scratch.listen(own_uid()).socket;
        let mut stream = UnixStream::connect(socket).await.unwrap();
        stream.write_all(line.as_bytes()).await.unwrap();
        drop(stream);
        while served.log.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let log = served.log.lock().unwrap().join("\n");
        assert!(log.contains("result=not_allowed"), "{log}");
        assert_eq!((served.verbs(), served.leftovers()), (vec![], 0));
    }
}
