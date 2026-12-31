//! Changes of module parameters through the real socket of the helper.

use std::os::unix::fs::{MetadataExt, symlink};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::oneshot;

use super::*;
use crate::common::module::{Module, OWN};
use zino_core::parameter::change::{ARC_MAX, ARC_MIN, Changes, FIXED, ParameterPlan};
use zino_core::parameter::module;
use zino_helper::{ParameterOp, ParameterRequest, Write, WriteLock};

const TIMEOUT: &str = "zfs_txg_timeout";
const IMPL: &str = "zfs_sha256_impl";
const RAIDZ: &str = "zfs_vdev_raidz_impl";
const TASKQ: &str = "zio_taskq_read";
const LOADED: &str = "zfs_arc_average_blocksize";

/// A helper on its socket, with everything it logs.
struct Served {
    root: Arc<Fake>,
    scratch: Scratch,
    log: Arc<Mutex<Vec<String>>>,
    _stop: oneshot::Sender<()>,
}

fn host() -> Fake {
    let root = Fake::new(&["idle"]);
    let parameters = [
        (TIMEOUT, "5", 0o644),
        (IMPL, "cycle [fastest] generic x64", 0o644),
        (RAIDZ, "cycle fastest original scalar [sse2] avx2", 0o644),
        (TASKQ, "fixed,1,8 null scale null", 0o644),
        (LOADED, "9", 0o444),
        ("zfs_fixed_text", "words", 0o444),
        (FIXED, "/etc/zfs/zpool.cache", 0o644),
        (ARC_MAX, "0", 0o644),
        (ARC_MIN, "0", 0o644),
    ];
    *root.module.lock().unwrap() = Some(Module::new(&parameters));
    root
}

fn allowed() -> Grants {
    Grants::default().with_parameters(true)
}

fn serve(root: Fake, grants: Grants, read_only: bool) -> Served {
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

impl Served {
    fn with<T>(&self, work: impl FnOnce(&mut Module) -> T) -> T {
        work(self.root.module.lock().unwrap().as_mut().unwrap())
    }

    fn socket(&self) -> std::path::PathBuf {
        self.scratch.listen(own_uid()).socket
    }

    fn plan(&self, changes: &[(&str, Option<&str>)]) -> ParameterPlan {
        let changes = changes
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.map(str::to_owned)));
        let changes: Changes = changes.collect();
        self.with(|host| {
            let files = zino_core::parameter::ModuleFiles {
                values: Ok(host.values()),
                ..host.files()
            };
            let read = |query| host.read(&query);
            let module = module(
                files,
                &read(Query::ParameterMeanings),
                &read(Query::ParameterOptions),
            );
            ParameterPlan::inspect(&module, &changes).unwrap()
        })
    }

    async fn apply(&self, plan: &ParameterPlan) -> (Option<Reason>, Vec<String>) {
        let request = ParameterRequest::new(ParameterOp::Change(plan.clone())).by("ada lo");
        let reply = helper::call(&self.socket(), &request).await.unwrap();
        let refused = match reply.evidence {
            Payload::None => Vec::new(),
            Payload::Refused(refused) => refused,
            other => panic!("{other:?}"),
        };
        (reply.result.err(), refused)
    }

    /// Send any JSON and return the reason of the answer.
    async fn raw(&self, body: serde_json::Value) -> serde_json::Value {
        let mut stream = UnixStream::connect(self.socket()).await.unwrap();
        stream
            .write_all(format!("{body}\n").as_bytes())
            .await
            .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        serde_json::from_str::<serde_json::Value>(&answer).unwrap()["reason"].clone()
    }

    fn written(&self) -> Vec<String> {
        let commands = self.root.commands().into_iter();
        commands.map(|command| command[1..].join("=")).collect()
    }

    fn state(&self) -> (Vec<String>, Option<String>, [u64; 3]) {
        self.with(|host| {
            let names = [TIMEOUT, IMPL, TASKQ, ARC_MAX, ARC_MIN];
            let running = names.map(|name| host.running(name)).into();
            (running, host.own(), host.limits)
        })
    }
}

fn body(plan: &ParameterPlan) -> serde_json::Value {
    let op = ParameterOp::Change(plan.clone());
    serde_json::to_value(ParameterRequest::new(op)).unwrap()
}

#[tokio::test]
async fn values_run_at_once_and_are_saved() {
    let served = serve(host(), allowed(), false);
    let plan = served.plan(&[
        (TIMEOUT, Some("10")),
        (IMPL, Some("generic")),
        (TASKQ, Some("fixed,1,6 null scale null")),
        (LOADED, Some("8")),
    ]);
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    let own = served.with(|host| host.own()).unwrap();
    assert!(own.ends_with(
        "options zfs zfs_arc_average_blocksize=8\noptions zfs zfs_sha256_impl=generic\noptions zfs zfs_txg_timeout=10\noptions zfs zio_taskq_read=\"fixed,1,6 null scale null\"\n"
    ));
    let mode = served.with(|host| std::fs::metadata(host.configuration(OWN)).unwrap().mode());
    assert_eq!(mode & 0o7777, 0o644);
    served.with(|host| {
        assert_eq!(host.running(TIMEOUT), "10");
        assert_eq!(host.running(IMPL), "cycle fastest [generic] x64");
        assert_eq!(host.running(TASKQ), "fixed,1,6 null scale null");
        assert_eq!(host.running(LOADED), "9", "not while the module is loaded");
    });
    let log = served.log.lock().unwrap().join("\n");
    let uid = own_uid();
    let expected = format!(
        "uid={uid} person=ada\\x20lo op=parameters.change zfs_arc_average_blocksize=9->8 zfs_sha256_impl=fastest->generic zfs_txg_timeout=5->10 zio_taskq_read=fixed,1,8\\x20null\\x20scale\\x20null->fixed,1,6\\x20null\\x20scale\\x20null result=done"
    );
    assert_eq!(log, expected);

    // A reset leaves the running value, and the last one removes the file.
    let reset = [TIMEOUT, IMPL, TASKQ, LOADED].map(|name| (name, None));
    assert_eq!(served.apply(&served.plan(&reset)).await, (None, vec![]));
    assert_eq!(served.with(|host| host.own()), None);
    assert_eq!(served.with(|host| host.running(TIMEOUT)), "10");
    let log = served.log.lock().unwrap().join("\n");
    assert!(log.contains("zfs_txg_timeout=10->reset"), "{log}");
}

#[tokio::test]
async fn only_a_granted_helper_that_may_write_changes_parameters() {
    let shares = Grants::dataset(media()).with_shares(true).with_people(true);
    for (grants, read_only, reason) in [
        (shares, false, Some(Reason::ParametersNotGranted)),
        (allowed(), true, Some(Reason::ReadOnly)),
        (allowed(), false, None),
    ] {
        let served = serve(host(), grants, read_only);
        let ask = ParameterRequest::new(ParameterOp::MayChange);
        let reply = helper::call(&served.socket(), &ask).await.unwrap();
        assert_eq!(reply.result.err(), reason);
        let plan = served.plan(&[(TIMEOUT, Some("10"))]);
        assert_eq!(served.apply(&plan).await.0, reason);
        assert_eq!(served.written().is_empty(), reason.is_some());
    }
    // The grant gives nothing else.
    let served = serve(host(), allowed(), false);
    let shares = json!({"version": 4, "op": "nfs_server"});
    assert_eq!(served.raw(shares).await, "shares_not_granted");
}

/// Whoever took over `serve` sends what no page would.
#[tokio::test]
async fn a_forged_request_changes_nothing() {
    let served = serve(host(), allowed(), false);
    let before = served.state();
    let good = body(&served.plan(&[(TIMEOUT, Some("10"))]));
    let step = |name: &str, value: serde_json::Value| {
        let mut request = good.clone();
        let plan = &mut request["op"]["change"];
        plan["steps"][0]["name"] = json!(name);
        plan["steps"][0]["value"] = value.clone();
        if value.is_null() {
            plan["after"] = json!({});
        } else {
            plan["after"] = json!({name: value});
        }
        request
    };
    for (name, value) in [
        (FIXED, "/etc/cron.d/x"),
        ("zfs_fixed_text", "other"),
        ("../../../../etc/passwd", "1"),
        ("no_such_parameter", "1"),
        ("", "1"),
        (TIMEOUT, "010"),
        (TIMEOUT, "0x10"),
        (TIMEOUT, "+10"),
        (TIMEOUT, "-10"),
        (TIMEOUT, "10\noptions zfs a=1"),
        (TIMEOUT, "abc"),
        (IMPL, "[generic]"),
        (IMPL, "avx512"),
        // The running module takes it, but does not load with it.
        (RAIDZ, "avx2"),
        (TASKQ, "a\"b"),
        (TASKQ, "a\\"),
        (TASKQ, " a"),
        (TASKQ, "a#"),
        (TASKQ, "\u{e4}"),
        (TASKQ, "a\ninstall zfs /bin/sh"),
        (TASKQ, &"x".repeat(1025)),
    ] {
        let request = step(name, json!(value));
        assert_eq!(served.raw(request).await, "not_allowed", "{name}={value}");
    }
    let reset = served.raw(step(FIXED, json!(null))).await;
    assert_eq!(reset, "not_allowed");

    let mut twice = good.clone();
    let steps = twice["op"]["change"]["steps"].as_array_mut().unwrap();
    steps.push(steps[0].clone());
    assert_eq!(served.raw(twice).await, "bad_request");
    let mut none = good.clone();
    none["op"]["change"]["steps"] = json!([]);
    assert_eq!(served.raw(none).await, "bad_request");
    let mut many = good.clone();
    let one = &good["op"]["change"]["steps"][0];
    let steps = (0..65).map(|n| {
        let mut step = one.clone();
        step["name"] = json!(format!("p{n}"));
        step
    });
    many["op"]["change"]["steps"] = steps.collect();
    assert_eq!(served.raw(many).await, "bad_request");
    let mut more = good.clone();
    more["op"]["change"]["shell"] = json!("sh");
    assert_eq!(served.raw(more).await, "bad_request");

    // Something that the review did not show.
    for (part, value) in [
        ("after", json!({TIMEOUT: "10", TASKQ: "x"})),
        ("before", json!({TIMEOUT: "9"})),
        ("limits", json!({"min": 1, "max": 2, "memory": null})),
    ] {
        let mut request = good.clone();
        request["op"]["change"][part] = value;
        assert_eq!(served.raw(request).await, "stale", "{part}");
    }
    assert_eq!(served.state(), before);
    assert!(served.written().is_empty());
}

#[tokio::test]
async fn a_host_that_differs_from_the_review_stays_as_it_is() {
    let served = serve(host(), allowed(), false);
    let plan = served.plan(&[(TIMEOUT, Some("10"))]);
    let refused = async |reason: Reason| {
        assert_eq!(served.apply(&plan).await, (Some(reason), vec![]));
        assert!(served.written().is_empty());
    };
    served.with(|host| std::fs::write(host.parameter(TIMEOUT), "6\n").unwrap());
    refused(Reason::Stale).await;
    served.with(|host| std::fs::write(host.parameter(TIMEOUT), "5\n").unwrap());

    let zz = served.with(|host| host.configuration("zz.conf"));
    std::fs::write(&zz, "options zfs zfs_txg_timeout=7\n").unwrap();
    refused(Reason::Stale).await;
    std::fs::remove_file(zz).unwrap();
    served.with(|host| host.command_line = "zfs.zfs_txg_timeout=3".into());
    refused(Reason::Stale).await;
    served.with(|host| host.command_line = "quiet\n".into());

    for (mounts, reason) in [
        (Ok("rpool/ROOT / zfs rw 0 0\n".into()), Reason::BootsFromZfs),
        (Ok("tank /tank zfs rw 0 0\n".into()), Reason::StatusFailed),
        (Err(ReadError::Denied), Reason::StatusFailed),
    ] {
        let former = served.with(|host| std::mem::replace(&mut host.mounts, mounts));
        refused(reason).await;
        served.with(|host| host.mounts = former);
    }
    served.with(|host| host.modprobe = Some(Run::Error(ReadError::TimedOut)));
    refused(Reason::StatusFailed).await;
    served.with(|host| host.modprobe = None);

    // Zino's file by hand, as a link or a directory, and a directory open to others.
    let own = served.with(|host| host.configuration(OWN));
    std::fs::write(&own, "options zfs zfs_txg_timeout=7\n").unwrap();
    refused(Reason::ForeignFile).await;
    std::fs::remove_file(&own).unwrap();
    symlink("/dev/null", &own).unwrap();
    refused(Reason::ForeignFile).await;
    std::fs::remove_file(&own).unwrap();
    std::fs::create_dir(&own).unwrap();
    refused(Reason::ForeignFile).await;
    std::fs::remove_dir(&own).unwrap();
    let folder = own.parent().unwrap();
    for mode in [0o775, 0o757] {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        refused(Reason::UnsafeConfiguration).await;
    }
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(served.apply(&plan).await, (None, vec![]));
}

#[tokio::test]
async fn a_name_that_leads_elsewhere_is_never_written() {
    let served = serve(host(), allowed(), false);
    let target = served.with(|host| {
        let target = host.configuration("target");
        std::fs::write(&target, "5\n").unwrap();
        std::fs::remove_file(host.parameter(TIMEOUT)).unwrap();
        symlink(&target, host.parameter(TIMEOUT)).unwrap();
        target
    });
    let plan = served.plan(&[(TASKQ, Some("x"))]);
    let mut request = body(&plan);
    let step = &mut request["op"]["change"]["steps"][0];
    step["name"] = json!(TIMEOUT);
    step["value"] = json!("10");
    step["running"] = json!("5");
    assert_eq!(served.raw(request).await, "not_allowed");
    assert_eq!(std::fs::read_to_string(target).unwrap(), "5\n");
    assert!(served.written().is_empty());
}

#[tokio::test]
async fn a_refused_value_brings_everything_back() {
    let served = serve(host(), allowed(), false);
    served.with(|host| host.refused = vec![(TASKQ, "nonsense")]);
    let before = served.state();
    let limit = (500u64 << 20).to_string();
    let plan = served.plan(&[
        (ARC_MAX, Some(&limit)),
        (TIMEOUT, Some("10")),
        (IMPL, Some("generic")),
        (TASKQ, Some("nonsense")),
    ]);
    let refused = vec!["zio_taskq_read=nonsense".to_owned()];
    let answer = served.apply(&plan).await;
    assert_eq!(answer, (Some(Reason::ParametersRefused), refused.clone()));
    assert_eq!(served.state(), before);
    let maximum = (1000u64 << 20).to_string();
    assert_eq!(
        served.written()[4..],
        [
            "zio_taskq_read=fixed,1,8 null scale null".to_owned(),
            "zfs_txg_timeout=5".into(),
            "zfs_sha256_impl=fastest".into(),
            format!("zfs_arc_max={maximum}"),
            "zfs_arc_max=0".into(),
        ]
    );

    // The way back fails as well.
    served.with(|host| host.refused = vec![(TASKQ, "nonsense"), (TIMEOUT, "5")]);
    let answer = served.apply(&plan).await;
    assert_eq!(answer, (Some(Reason::ParametersNotRestored), refused));
    assert_eq!(served.with(|host| host.own()), None);
}

#[tokio::test]
async fn only_a_value_that_the_module_shows_counts_as_taken() {
    let served = serve(host(), allowed(), false);
    served.with(|host| host.deaf = vec![TIMEOUT]);
    let plan = served.plan(&[(TIMEOUT, Some("10"))]);
    let refused = vec!["zfs_txg_timeout=10".to_owned()];
    let answer = served.apply(&plan).await;
    assert_eq!(answer, (Some(Reason::ParametersRefused), refused.clone()));
    assert_eq!(served.with(|host| host.own()), None);

    // Its file is not touched on the way, so `modprobe` answers only before and at the end.
    served.with(|host| *host.fails.borrow_mut() = [false, true].into());
    let answer = served.apply(&plan).await;
    assert_eq!(answer, (Some(Reason::ParametersNotRestored), refused));
}

#[tokio::test]
async fn a_running_word_that_cannot_be_saved_still_returns() {
    let served = serve(host(), allowed(), false);
    served.with(|host| host.refused = vec![(TASKQ, "nonsense")]);
    let running = |served: &Served| served.with(|host| host.running(RAIDZ));
    let plan = served.plan(&[(RAIDZ, Some("scalar")), (TASKQ, Some("nonsense"))]);
    let (reason, _) = served.apply(&plan).await;
    assert_eq!(reason, Some(Reason::ParametersRefused));
    assert!(served.written().contains(&format!("{RAIDZ}=sse2")));
    assert_eq!(
        running(&served),
        "cycle fastest original scalar [sse2] avx2"
    );
    let plan = served.plan(&[(RAIDZ, Some("scalar"))]);
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert_eq!(
        running(&served),
        "cycle fastest original [scalar] sse2 avx2"
    );
}

#[tokio::test]
async fn a_pair_of_limits_changes_and_returns_in_both_directions() {
    for (max, min) in [(3000, 2000), (90, 70), (500, 200)] {
        let size = |mib: u64| (mib << 20).to_string();
        let (max, min) = (size(max), size(min));
        let served = serve(host(), allowed(), false);
        let before = served.state();
        let pair = [(ARC_MAX, Some(max.as_str())), (ARC_MIN, Some(min.as_str()))];
        let mut wanted = pair.to_vec();
        wanted.push((TASKQ, Some("nonsense")));
        served.with(|host| host.refused = vec![(TASKQ, "nonsense")]);
        let (reason, _) = served.apply(&served.plan(&wanted)).await;
        assert_eq!(reason, Some(Reason::ParametersRefused), "{max} {min}");
        assert_eq!(served.state(), before);
        assert_eq!(served.apply(&served.plan(&pair)).await, (None, vec![]));
        let limits = served.with(|host| host.limits);
        assert_eq!([limits[1], limits[0]].map(|l| l.to_string()), [max, min]);
    }
}

#[tokio::test]
async fn an_ignored_limit_is_saved_and_returns() {
    let served = serve(host(), allowed(), false);
    let limits = served.with(|host| host.limits);
    let plan = served.plan(&[(ARC_MAX, Some("1000"))]);
    assert!(plan.ignored(&plan.steps[0]));
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert_eq!(served.with(|host| host.limits), limits);
    assert!(
        served
            .with(|host| host.own())
            .unwrap()
            .contains("zfs_arc_max=1000\n")
    );
}

#[tokio::test]
async fn a_file_that_does_not_count_is_taken_back() {
    let served = serve(host(), allowed(), false);
    let before = served.state();
    let plan = served.plan(&[(TIMEOUT, Some("10"))]);
    // It reads the file differently than Zino.
    let line = "insmod /lib/modules/x/zfs.ko\n";
    served.with(|host| host.modprobe = Some(common::ok(line.as_bytes())));
    let refused = vec!["zfs_txg_timeout, because modprobe reads another value".to_owned()];
    let answer = served.apply(&plan).await;
    assert_eq!(answer, (Some(Reason::ParametersRefused), refused));
    assert_eq!(served.state(), before);
    served.with(|host| host.modprobe = None);

    // A later file that wins is what the review said.
    let zz = served.with(|host| host.configuration("zz.conf"));
    std::fs::write(&zz, "options zfs zfs_txg_timeout=7\n").unwrap();
    let plan = served.plan(&[(TIMEOUT, Some("10"))]);
    assert!(plan.steps[0].overridden().is_some());
    assert_eq!(served.apply(&plan).await, (None, vec![]));
}

#[tokio::test]
async fn without_an_answer_of_modprobe_nothing_is_done_or_restored() {
    // A reset, after which nothing would set the parameter, and one that nothing set before.
    for (saved, value) in [(true, None), (false, Some("10"))] {
        let served = serve(host(), allowed(), false);
        if saved {
            let plan = served.plan(&[(TIMEOUT, Some("5")), (LOADED, Some("8"))]);
            assert_eq!(served.apply(&plan).await, (None, vec![]));
        }
        let before = served.state();
        let plan = served.plan(&[(TIMEOUT, value)]);
        assert!(plan.steps[0].next.is_none() || plan.steps[0].saved.is_none());
        let refused =
            vec!["zfs_txg_timeout, because modprobe does not say what counts now".to_owned()];
        for (fails, reason) in [
            ([false, true, false], Reason::ParametersRefused),
            ([false, true, true], Reason::ParametersNotRestored),
        ] {
            served.with(|host| *host.fails.borrow_mut() = fails.into());
            let answer = served.apply(&plan).await;
            assert_eq!(answer, (Some(reason), refused.clone()));
            assert!(served.with(|host| host.fails.borrow().is_empty()));
            assert_eq!(served.state(), before);
        }
        assert_eq!(served.apply(&plan).await, (None, vec![]));
    }
}

#[tokio::test]
async fn what_a_killed_helper_leaves_behind_is_no_obstacle() {
    let served = serve(host(), allowed(), false);
    let left = served.with(|host| host.configuration(".zino.conf.new"));
    symlink("/dev/null", &left).unwrap();
    // Values ran, but the file was not written: both show as they are.
    served.with(|host| std::fs::write(host.parameter(TIMEOUT), "10\n").unwrap());
    let plan = served.plan(&[(TIMEOUT, Some("11"))]);
    assert_eq!(plan.steps[0].running, "10");
    assert_eq!(served.apply(&plan).await, (None, vec![]));
    assert!(std::fs::symlink_metadata(&left).is_err());
    assert!(std::fs::metadata("/dev/null").unwrap().len() == 0);
    // The lock ends with its holder.
    let lock = WriteLock::beside(&served.socket());
    drop(lock.acquire().ok().unwrap());
    assert!(lock.acquire().is_ok());
}

/// Longer than the budget: nothing new starts, and the values return within the minute that a
/// stopped helper has left.
#[tokio::test(start_paused = true)]
async fn a_module_that_answers_late_is_left_as_it_was() {
    let served = serve(host(), allowed(), false);
    let before = served.state();
    served.with(|host| host.late.insert(TIMEOUT.into(), Duration::from_secs(21)));
    let plan = served.plan(&[(TIMEOUT, Some("10")), (TASKQ, Some("x"))]);
    let started = tokio::time::Instant::now();
    let (reason, refused) = served.apply(&plan).await;
    assert_eq!(reason, Some(Reason::ParametersRefused));
    assert_eq!(
        refused,
        ["all, because the module took longer than 20 seconds"]
    );
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(
        served.written(),
        ["zfs_txg_timeout=10", "zfs_txg_timeout=5"]
    );
    assert_eq!(served.state(), before);
    // Just in time is in time.
    served.with(|host| host.late.insert(TIMEOUT.into(), Duration::from_secs(19)));
    let plan = served.plan(&[(TIMEOUT, Some("10"))]);
    assert_eq!(served.apply(&plan).await, (None, vec![]));
}

/// A client that hangs up and a stop in the middle end in the whole change.
#[tokio::test(start_paused = true)]
async fn a_change_that_began_is_finished() {
    let mut served = serve(host(), allowed(), false);
    served.with(|host| host.late.insert(TIMEOUT.into(), Duration::from_secs(10)));
    let request = body(&served.plan(&[(TIMEOUT, Some("10"))]));
    let mut stream = UnixStream::connect(served.socket()).await.unwrap();
    stream
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    while served.written().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Meanwhile nobody else gets the lock.
    let lock = WriteLock::beside(&served.socket());
    assert_eq!(lock.acquire().err(), Some(Reason::Busy));
    drop(stream);
    let (unused, _) = oneshot::channel();
    drop(std::mem::replace(&mut served._stop, unused));
    while served.log.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    served.with(|host| {
        assert_eq!(host.running(TIMEOUT), "10");
        assert!(host.own().unwrap().contains("zfs_txg_timeout=10\n"));
    });
    assert!(lock.acquire().is_ok());
}
