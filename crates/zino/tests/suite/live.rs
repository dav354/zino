//! Shared sampling, the task stream and the panel, without PAM or ZFS.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::router::{Pam, request, session, text};
use crate::common::{Files, Recorder, guest, guest_metrics, journal, ok, report, stage};
use zino_core::query::{Query, Run, Runner};
use zino_core::task::{self, State};
use zino_core::zpool::ReadError;
use zino_system::accounts::Account;
use zino_system::metrics::{INTERVAL, Range, Source, unix_now};
use zino_web::live::{self, Hub, Resume};
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, HEARTBEAT, router};

/// Delays every query so concurrent requests overlap.
struct Slow(Arc<Recorder>);

impl Runner for Slow {
    async fn run(&self, query: Query) -> Run {
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.0.run(query).await
    }
}

type Live<R> = Arc<App<R, Pam>>;

fn app<R: Runner>(runner: R) -> Live<R> {
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    App::with_timeouts(runner, Pam, account, 8080, IDLE, LIFETIME)
}

fn recorder(status: Run) -> Arc<Recorder> {
    let mut recorder = guest();
    recorder.replies.insert(Query::TaskStatus, status);
    Arc::new(recorder)
}

/// An open event stream, read one SSE message at a time, and how often it said meanwhile that
/// what needs attention changed.
struct Stream(Body, usize);

#[derive(Debug)]
struct Message {
    id: Option<String>,
    event: Option<String>,
    data: Value,
}

impl Stream {
    async fn open(router: &Router, cookie: Option<&str>, last: Option<&str>) -> Self {
        Self::at(router, "/api/v1/events", cookie, last).await
    }

    async fn at(router: &Router, path: &str, cookie: Option<&str>, last: Option<&str>) -> Self {
        let mut req = request(Method::GET, path, cookie);
        if let Some(last) = last {
            req.headers_mut()
                .insert("last-event-id", last.parse().unwrap());
        }
        let reply = router.clone().oneshot(req).await.unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
        assert_eq!(reply.headers()[header::CONTENT_TYPE], "text/event-stream");
        Self(reply.into_body(), 0)
    }

    /// The next message, `None` for a comment or the end of the stream.
    async fn next(&mut self) -> Option<Message> {
        let text = self.text().await?;
        if text.starts_with(':') {
            return None;
        }
        let field = |name: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(&format!("{name}:")))
                .map(|v| v.trim_start().to_owned())
        };
        Some(Message {
            id: field("id"),
            event: field("event"),
            data: serde_json::from_str(&field("data").unwrap()).unwrap(),
        })
    }

    /// The next frame that is about tasks or keeps the connection alive.
    async fn text(&mut self) -> Option<String> {
        loop {
            let frame = self.0.frame().await?.unwrap();
            let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
            match text.contains("event: attention\n") {
                true => self.1 += 1,
                false => return Some(text),
            }
        }
    }

    async fn ended(&mut self) -> bool {
        self.text().await.is_none()
    }
}

#[tokio::test]
async fn task_routes_require_a_session_and_run_no_query_without_one() {
    let recorder = recorder(stage("scrub-running"));
    let router = router(app(recorder.clone()));
    for path in [
        "/tasks",
        "/api/v1/tasks",
        "/api/v1/events",
        "/api/v1/history",
    ] {
        let (status, body) = text(&router, path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        assert!(!body.contains("tank"));
    }
    let (status, _) = text(&router, "/history", None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let keepalive = router
        .clone()
        .oneshot(request(Method::POST, "/api/v1/keepalive", None))
        .await
        .unwrap();
    assert_eq!(keepalive.status(), StatusCode::UNAUTHORIZED);
    assert!(recorder.calls().is_empty());
}

#[tokio::test]
async fn the_task_list_reports_a_scrub_started_over_ssh() {
    let recorder = recorder(stage("scrub-running"));
    recorder.replace(Query::TaskUnits, ok(b"[]"));
    let router = router(app(recorder.clone()));
    let cookie = session(&router).await;
    let (status, body) = text(&router, "/api/v1/tasks", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_str(&body).unwrap();
    let tasks = body["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    let scrub = &tasks[0];
    assert_eq!(scrub["kind"], "scrub");
    assert_eq!(scrub["state"], "running");
    assert_eq!(scrub["pool"], "tank");
    assert_eq!(scrub["origin"], json!({"type": "external"}));
    assert!(scrub["actor"].is_null());
    assert!(body["observed_at"].is_string());
    assert!(body["error"].is_null());
    // A running scrub could belong to a unit, so units and their journal are read once.
    assert_eq!(
        recorder.calls(),
        [Query::TaskStatus, Query::TaskUnits, Query::UnitHistory]
    );
    let (_, page) = text(&router, "/pools/tank", Some(&cookie)).await;
    assert!(page.contains(r#"data-field="started"><time "#));
}

#[tokio::test]
async fn origin_follows_the_unit_and_survives_its_end() {
    let recorder = recorder(stage("timer-scrub-running"));
    recorder.replace(
        Query::TaskUnits,
        ok(br#"[{"unit":"zfs-scrub@tank.service","load":"loaded","active":"active","sub":"running","description":""}]"#),
    );
    let hub = Hub::new("e".into());
    hub.sample(&recorder).await;
    let (tasks, _, _) = hub.tasks();
    let unit = json!({"type": "unit", "unit": "zfs-scrub@tank.service"});
    assert_eq!(json!(tasks[0].origin), unit);
    // Stopped unit, paused scrub: the evidence stays with the same task.
    recorder.replace(Query::TaskStatus, stage("timer-scrub-stopped"));
    recorder.replace(Query::TaskUnits, ok(b"[]"));
    hub.sample(&recorder).await;
    recorder.replace(Query::TaskStatus, stage("timer-scrub-finished"));
    hub.sample(&recorder).await;
    let (tasks, _, _) = hub.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, State::Completed);
    assert_eq!(json!(tasks[0].origin), unit);
}

#[tokio::test]
async fn a_scrub_from_before_the_start_names_its_unit_from_the_journal() {
    let recorder = recorder(stage("timer-scrub-finished"));
    recorder.replace(Query::UnitHistory, journal(3));
    let hub = Hub::new("e".into());
    hub.sample(&recorder).await;
    hub.sample(&recorder).await;
    let (tasks, _, _) = hub.tasks();
    let unit = json!({"type": "unit", "unit": "zfs-scrub@tank.service"});
    assert_eq!(json!(tasks[0].origin), unit);
    let mut calls = recorder.calls();
    calls.retain(|query| *query == Query::UnitHistory);
    assert_eq!(calls.len(), 1);
}

#[tokio::test]
async fn history_is_denied_without_the_journal_group() {
    let recorder = recorder(stage("idle"));
    recorder.replace(Query::ZedHistory, Run::Error(ReadError::Denied));
    recorder.replace(Query::UnitHistory, Run::Error(ReadError::Denied));
    let router = router(app(recorder.clone()));
    let cookie = session(&router).await;
    let (status, body) = text(&router, "/api/v1/history", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["history"], json!({"error": "denied"}));
    let (status, page) = text(&router, "/history", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("systemd-journal group"));
    let (_, list) = text(&router, "/tasks?events=read", Some(&cookie)).await;
    assert!(list.contains("systemd-journal group"), "{list}");
    assert!(
        list.contains("No scrub, resilver or TRIM observed."),
        "{list}"
    );
    // Live tasks do not depend on the journal.
    let (_, tasks) = text(&router, "/api/v1/tasks", Some(&cookie)).await;
    assert!(tasks.contains("\"error\":null"));
    assert!(!recorder.calls().contains(&Query::TaskUnits));
}

#[tokio::test]
async fn history_lists_zed_and_unit_lines_newest_first() {
    let recorder = recorder(stage("idle"));
    recorder.replace(Query::ZedHistory, journal(2));
    recorder.replace(Query::UnitHistory, journal(3));
    let router = router(app(recorder));
    let cookie = session(&router).await;
    let (_, body) = text(&router, "/api/v1/history", Some(&cookie)).await;
    let body: Value = serde_json::from_str(&body).unwrap();
    let entries = body["history"]["data"].as_array().unwrap();
    assert!(entries.iter().any(|e| e["class"] == "scrub_finish"));
    assert!(entries.iter().all(|e| e.get("actor").is_none()));
    let (_, page) = text(&router, "/history", Some(&cookie)).await;
    let finish = page.find("class=scrub_finish").unwrap();
    let start = page.find("class=scrub_start").unwrap();
    assert!(finish < start, "newest first");
    let entry = entries
        .iter()
        .find(|e| e["class"] == "scrub_finish")
        .unwrap();
    let time = entry["time"].as_str().unwrap();
    assert!(
        page.contains(&format!(r#"<time datetime="{time}""#)),
        "{time}"
    );
}

#[tokio::test]
async fn the_stream_starts_with_a_fresh_snapshot() {
    let recorder = recorder(stage("scrub-running"));
    let router = router(app(recorder.clone()));
    let cookie = session(&router).await;
    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    let first = stream.next().await.unwrap();
    assert_eq!(first.event.as_deref(), Some("snapshot"));
    assert_eq!(first.data["tasks"][0]["state"], "running");
    assert!(first.data["observed_at"].is_string());
    let epoch = first.data["epoch"].as_str().unwrap();
    assert!(first.id.unwrap().starts_with(&format!("{epoch}-")));
    assert_eq!(recorder.calls()[0], Query::TaskStatus);
}

#[tokio::test]
async fn a_reconnect_replays_missed_events_or_falls_back_to_a_snapshot() {
    let recorder = recorder(stage("scrub-running"));
    let app = app(recorder.clone());
    let router = router(app.clone());
    let cookie = session(&router).await;
    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    let snapshot = stream.next().await.unwrap();
    let last = snapshot.id.unwrap();
    drop(stream);

    recorder.replace(Query::TaskStatus, stage("scrub-paused"));
    app.hub().sample(&recorder).await;
    let mut resumed = Stream::open(&router, Some(&cookie), Some(&last)).await;
    let missed = resumed.next().await.unwrap();
    assert_eq!(missed.event.as_deref(), Some("task"));
    assert_eq!(missed.data["state"], "paused");
    assert_eq!(missed.data["id"], snapshot.data["tasks"][0]["id"]);

    // An ID from another process, or garbage, gets a snapshot instead.
    for id in [
        "0123456789abcdef-3",
        "nonsense",
        &format!("{}-999", app.hub().epoch()),
    ] {
        let mut other = Stream::open(&router, Some(&cookie), Some(id)).await;
        let first = other.next().await.unwrap();
        assert_eq!(first.event.as_deref(), Some("snapshot"), "{id}");
    }
}

#[tokio::test]
async fn a_restarted_process_names_the_running_scrub_as_before() {
    let recorder = recorder(stage("scrub-running"));
    let before = app(recorder.clone());
    let router_before = router(before.clone());
    let cookie = session(&router_before).await;
    let mut first = Stream::open(&router_before, Some(&cookie), None).await;
    let old = first.next().await.unwrap();

    // New process: new epoch, sessions gone, same native state a bit later.
    recorder.replace(Query::TaskStatus, stage("scrub-paused"));
    let after = router(app(recorder.clone()));
    let mut stale = request(Method::GET, "/api/v1/events", Some(&cookie));
    stale
        .headers_mut()
        .insert("last-event-id", old.id.clone().unwrap().parse().unwrap());
    let refused = after.clone().oneshot(stale).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

    let cookie = session(&after).await;
    let mut clients = Vec::new();
    for _ in 0..2 {
        let mut stream = Stream::open(&after, Some(&cookie), old.id.as_deref()).await;
        clients.push(stream.next().await.unwrap());
    }
    for snapshot in clients {
        assert_eq!(snapshot.event.as_deref(), Some("snapshot"));
        assert_ne!(snapshot.data["epoch"], old.data["epoch"]);
        let tasks = snapshot.data["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 1, "no duplicate");
        assert_eq!(tasks[0]["id"], old.data["tasks"][0]["id"]);
        assert!(tasks[0]["done_bytes"].as_u64() >= old.data["tasks"][0]["done_bytes"].as_u64());
    }
}

#[tokio::test(start_paused = true)]
async fn the_stream_ends_with_the_session() {
    let recorder = recorder(stage("idle"));
    let router = router(app(recorder));
    let cookie = session(&router).await;
    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    assert!(stream.next().await.is_some());
    let logout = router
        .clone()
        .oneshot(request(Method::POST, "/logout", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::SEE_OTHER);
    assert!(stream.ended().await);
}

#[tokio::test(start_paused = true)]
async fn an_open_stream_does_not_keep_a_session_alive() {
    let recorder = recorder(stage("idle"));
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let idle = Duration::from_millis(200);
    let app = App::with_timeouts(recorder, Pam, account, 8080, idle, LIFETIME);
    let router = router(app);
    let cookie = session(&router).await;
    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    assert!(stream.next().await.is_some());
    tokio::time::advance(idle / 2).await;
    // What the page loads after an event is no activity either.
    let (status, list) = text(&router, "/tasks", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list.starts_with(r#"<span id="panel-summary">Nothing running</span>"#));
    tokio::time::advance(idle / 2).await;
    assert!(stream.ended().await);
    let (status, _) = text(&router, "/api/v1/tasks", Some(&cookie)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test(start_paused = true)]
async fn a_keepalive_extends_the_session() {
    let recorder = recorder(stage("idle"));
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let idle = Duration::from_millis(300);
    let router = router(App::with_timeouts(
        recorder, Pam, account, 8080, idle, LIFETIME,
    ));
    let cookie = session(&router).await;
    for _ in 0..3 {
        tokio::time::advance(idle / 2).await;
        let reply = router
            .clone()
            .oneshot(request(Method::POST, "/api/v1/keepalive", Some(&cookie)))
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::NO_CONTENT);
    }
    tokio::time::advance(idle).await;
    let reply = router
        .clone()
        .oneshot(request(Method::POST, "/api/v1/keepalive", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test(start_paused = true)]
async fn sampling_runs_only_while_someone_listens() {
    let recorder = recorder(stage("scrub-running"));
    let app = app(recorder.clone());
    let router = router(app.clone());
    let cookie = session(&router).await;
    let statuses = || {
        recorder
            .calls()
            .iter()
            .filter(|q| **q == Query::TaskStatus)
            .count()
    };
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(statuses(), 0, "no periodic queries without subscribers");

    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    assert!(stream.next().await.is_some());
    let opened = statuses();
    assert_eq!(opened, 1);
    // A running scrub is sampled every two seconds.
    tokio::time::sleep(live::BUSY * 5 + Duration::from_millis(100)).await;
    assert_eq!(statuses(), opened + 5);

    drop(stream);
    tokio::time::sleep(live::IDLE * 3).await;
    let stopped = statuses();
    tokio::time::sleep(live::IDLE * 3).await;
    assert_eq!(statuses(), stopped, "sampling stops without subscribers");
}

#[tokio::test(start_paused = true)]
async fn one_count_of_what_needs_attention_serves_every_open_page() {
    let recorder = recorder(stage("idle"));
    let router = router(app(recorder.clone()));
    let cookie = session(&router).await;
    let bar = async |path: &str| {
        let (_, page) = text(&router, path, Some(&cookie)).await;
        let bar = page.split("id=\"panel-attention\"").nth(1).unwrap();
        let bar = bar.split("</span").next().unwrap();
        let link = bar.split_once("<a").map(|(_, link)| link);
        link.map(|link| {
            link.split('>')
                .nth(1)
                .unwrap()
                .split('<')
                .next()
                .unwrap()
                .to_owned()
        })
    };
    // No page waits for the count, and without an open page nobody asks.
    assert_eq!(bar("/host").await, None);
    let readings = || {
        let calls = recorder.calls();
        calls
            .iter()
            .filter(|query| **query == Query::ScheduleUnits)
            .count()
    };
    let before = readings();
    let mut streams = Vec::new();
    for _ in 0..3 {
        streams.push(Stream::open(&router, Some(&cookie), None).await);
    }
    tokio::time::sleep(live::IDLE * 3).await;
    assert_eq!(readings(), before + 1, "once for three pages");
    let shown = bar("/pools/tank").await;
    assert!(shown.is_some());
    // The dashboard counts what it lists.
    let (_, page) = text(&router, "/", Some(&cookie)).await;
    let list = page.split("id=\"attention\"").nth(1).unwrap();
    let listed = list
        .split("</section")
        .next()
        .unwrap()
        .matches("<li")
        .count();
    let counts = shown.clone().unwrap();
    let counts = counts
        .split(", ")
        .map(|n| n.split(' ').next().unwrap().parse::<usize>().unwrap());
    assert_eq!(counts.sum::<usize>(), listed, "{page}");
    assert_eq!(bar("/pools/tank").await, shown);
    // The first page heard of it once; the others may have come with it.
    for (page, stream) in streams.iter_mut().enumerate() {
        while stream
            .text()
            .await
            .is_some_and(|text| !text.starts_with(':'))
        {}
        assert!(
            stream.1 == 1 || page > 0 && stream.1 == 0,
            "{page}: {}",
            stream.1
        );
    }
    drop(streams);
    tokio::time::sleep(live::IDLE * 60).await;
    assert_eq!(bar("/pools/tank").await, None, "too old to say");
}

#[tokio::test(start_paused = true)]
async fn idle_streams_receive_heartbeats() {
    let router = router(app(recorder(stage("idle"))));
    let cookie = session(&router).await;
    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    assert!(stream.next().await.is_some());
    let start = tokio::time::Instant::now();
    assert!(stream.next().await.is_none(), "a comment, not a message");
    assert!(start.elapsed() >= HEARTBEAT);
}

#[tokio::test]
async fn a_slow_subscriber_gets_a_fresh_snapshot() {
    let recorder = recorder(stage("scrub-running"));
    let app = app(recorder);
    let router = router(app.clone());
    let cookie = session(&router).await;
    let mut slow = Stream::open(&router, Some(&cookie), None).await;
    let last = slow.next().await.unwrap().id;
    let mut fast = Stream::open(&router, Some(&cookie), None).await;
    assert!(fast.next().await.is_some());
    // Flood the bounded queue while the subscriber reads nothing.
    let mut fresh = task::parse(zino_core::zpool::Capture::Success {
        stdout: report()["stages"][1]["probes"][0]["stdout"]
            .as_str()
            .unwrap()
            .as_bytes(),
        stderr: b"",
    })
    .unwrap();
    for i in 0..(live::RETAINED as u64 * 2) {
        fresh.tasks[0].done_bytes = i;
        app.hub().apply(Ok(fresh.clone()), SystemTime::now());
        let event = fast.next().await.unwrap();
        assert_eq!(event.event.as_deref(), Some("task"));
        assert_eq!(event.data["done_bytes"], i);
    }
    assert!(matches!(
        app.hub().resume(last.as_deref()),
        Resume::Snapshot
    ));
    let next = slow.next().await.unwrap();
    assert_eq!(next.event.as_deref(), Some("snapshot"));
    assert_eq!(
        next.data["tasks"][0]["done_bytes"],
        live::RETAINED as u64 * 2 - 1
    );
}

#[test]
fn vanished_work_becomes_unknown_and_replaced_work_is_removed() {
    let hub = Hub::new("e".into());
    let mut rx = hub.receiver();
    let parse = |name: &str| {
        let Run::Success { stdout, .. } = stage(name) else {
            unreachable!()
        };
        task::parse(zino_core::zpool::Capture::Success {
            stdout: &stdout,
            stderr: b"",
        })
        .unwrap()
    };
    let now = SystemTime::now();
    hub.apply(Ok(parse("scrub-cancelled")), now);
    hub.apply(Ok(parse("timer-scrub-running")), now);
    let names: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["task", "removed", "task"]);

    // The pool is exported mid-scrub: unknown, never completed.
    hub.apply(Ok(Default::default()), now);
    let (tasks, _, _) = hub.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, State::Unknown);

    // A failed reading marks what is known as stale.
    hub.apply(Err(ReadError::Denied), now);
    let (tasks, _, error) = hub.tasks();
    assert!(tasks[0].stale);
    assert_eq!(error, Some(ReadError::Denied));
    assert!(matches!(hub.resume(Some("e-1")), Resume::Replay { .. }));
    assert!(matches!(hub.resume(Some("x-1")), Resume::Snapshot));
}

#[tokio::test]
async fn concurrent_pages_share_one_inventory_reading() {
    let recorder = recorder(stage("idle"));
    let router = router(app(Slow(recorder.clone())));
    let cookie = session(&router).await;
    let pages = (0..4).map(|_| text(&router, "/", Some(&cookie)));
    for (status, _) in futures_util::future::join_all(pages).await {
        assert_eq!(status, StatusCode::OK);
    }
    let rounds = recorder
        .calls()
        .iter()
        .filter(|q| **q == Query::Version)
        .count();
    assert_eq!(rounds, 1);
    assert_eq!(
        recorder
            .calls()
            .iter()
            .filter(|q| **q == Query::TaskStatus)
            .count(),
        1
    );
}

#[tokio::test]
async fn task_names_are_escaped_in_the_panel() {
    let recorder = recorder(stage("scrub-running"));
    recorder.edit(Query::TaskStatus, |doc| {
        let pool = doc["pools"]
            .as_object_mut()
            .unwrap()
            .remove("tank")
            .unwrap();
        let name = "<script>alert(1)</script>";
        let target = &mut doc["pools"][name];
        *target = pool;
        target["name"] = json!(name);
        let mut root = target["vdevs"]
            .as_object_mut()
            .unwrap()
            .remove("tank")
            .unwrap();
        root["name"] = json!(name);
        target["vdevs"][name] = root;
    });
    let app = app(recorder);
    app.enable_writes("/nonexistent/zino.sock".into());
    let router = router(app);
    let cookie = session(&router).await;
    let (_, page) = text(&router, "/", Some(&cookie)).await;
    assert!(page.contains("alert(1)"));
    assert!(!page.contains("<script>alert(1)"));
    assert!(!page.contains("/maintenance\""));
}

#[tokio::test(start_paused = true)]
async fn shared_sampling_switches_from_idle_to_busy_and_back() {
    let recorder = recorder(stage("idle"));
    let router = router(app(recorder.clone()));
    let cookie = session(&router).await;
    let mut a = Stream::open(&router, Some(&cookie), None).await;
    let mut b = Stream::open(&router, Some(&cookie), None).await;
    assert_eq!(a.next().await.unwrap().data, b.next().await.unwrap().data);
    let calls = || {
        recorder
            .calls()
            .into_iter()
            .filter(|q| *q == Query::TaskStatus)
            .count()
    };
    assert_eq!(calls(), 1);
    recorder.replace(Query::TaskStatus, stage("scrub-running"));
    tokio::time::sleep(live::IDLE + Duration::from_millis(1)).await;
    assert_eq!(calls(), 2);
    assert_eq!(a.next().await.unwrap().data, b.next().await.unwrap().data);
    recorder.replace(Query::TaskStatus, stage("scrub-cancelled"));
    tokio::time::sleep(live::BUSY + Duration::from_millis(1)).await;
    assert_eq!(calls(), 3);
    tokio::time::sleep(live::BUSY * 2).await;
    assert_eq!(calls(), 3);
}

#[tokio::test(start_paused = true)]
async fn queued_replay_never_outlives_logout() {
    let recorder = recorder(stage("scrub-running"));
    let app = app(recorder.clone());
    let router = router(app.clone());
    let cookie = session(&router).await;
    let mut stream = Stream::open(&router, Some(&cookie), None).await;
    let last = stream.next().await.unwrap().id;
    drop(stream);
    recorder.replace(Query::TaskStatus, stage("scrub-paused"));
    app.hub().sample(&recorder).await;
    let mut replay = Stream::open(&router, Some(&cookie), last.as_deref()).await;
    router
        .oneshot(request(Method::POST, "/logout", Some(&cookie)))
        .await
        .unwrap();
    assert!(replay.ended().await);
}

#[tokio::test(start_paused = true)]
async fn visibility_extends_only_its_own_session_until_the_absolute_limit() {
    let router = router(app(recorder(stage("idle"))));
    let visible = session(&router).await;
    let hidden = session(&router).await;
    let mut hidden_stream = Stream::open(&router, Some(&hidden), None).await;
    let mut visible_stream = Stream::open(&router, Some(&visible), None).await;
    let interval = Duration::from_secs(300);
    for i in 1..=96 {
        tokio::time::advance(interval).await;
        let response = router
            .clone()
            .oneshot(request(Method::POST, "/api/v1/keepalive", Some(&visible)))
            .await
            .unwrap();
        if i == 3 {
            assert!(hidden_stream.ended().await);
        }
        if i == 96 {
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert!(visible_stream.ended().await);
        } else {
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
        }
    }
}

#[tokio::test]
async fn every_page_shows_the_task_panel() {
    let recorder = recorder(stage("scrub-paused"));
    let router = router(app(recorder));
    let cookie = session(&router).await;
    for path in ["/", "/pools/tank", "/datasets/tank", "/history"] {
        let (status, page) = text(&router, path, Some(&cookie)).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(page.contains(r#"id="panel-toggle""#), "{path}");
        assert!(
            page.contains(r#"<a href="/history">Full history</a>"#),
            "{path}"
        );
        assert!(page.contains(r#"id="task-list""#), "{path}");
        assert!(page.contains(r#"data-state="paused""#), "{path}");
        assert!(!page.contains(r#"data-field="actor""#), "{path}");
        assert!(
            page.contains(r#"<span data-field="rate">unknown</span>"#),
            "{path}"
        );
        assert!(page.contains(r#"<script src="/static/tasks.js" defer></script>"#));
    }
    let (status, script) = text(&router, "/static/tasks.js", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(script.contains("EventSource"));
}

#[tokio::test]
async fn the_csp_allows_only_own_scripts_and_connections() {
    let router = router(app(recorder(stage("idle"))));
    let reply = router
        .oneshot(request(Method::GET, "/login", None))
        .await
        .unwrap();
    let csp = reply.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("connect-src 'self'"));
    assert!(csp.contains("style-src 'self'"));
    assert!(csp.contains("img-src 'self'"));
    assert!(!csp.contains("unsafe-"));
}

fn metered(files: Arc<Files>, idle: Duration) -> Live<Arc<Recorder>> {
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let runner = recorder(stage("scrub-running"));
    let app = App::with_reader(runner, Pam, account, 8080, idle, LIFETIME, files);
    tokio::spawn(app.clone().measure());
    app
}

#[tokio::test(start_paused = true)]
async fn metrics_need_a_session_but_are_measured_without_one() {
    let files = Arc::new(Files::new(guest_metrics("idle", "before")));
    let router = router(metered(files.clone(), IDLE));
    let history = "/api/v1/metrics/history/hour";
    for path in ["/api/v1/metrics", history] {
        let (status, body) = text(&router, path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        assert!(!body.contains("arc"));
    }
    tokio::time::sleep(INTERVAL * 3).await;
    let reads = files.reads(Source::Stat);
    assert!((3..=4).contains(&reads), "{reads}");
    // The operator signs in later and still sees what was measured before.
    let cookie = session(&router).await;
    let (status, body) = text(&router, history, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_str(&body).unwrap();
    let arc = body["series"]["arc"]["average"].as_array().unwrap();
    assert_eq!(arc.len(), 120);
    assert!(arc[119].is_number() || arc[118].is_number());
    assert_eq!(arc[0], Value::Null, "nothing before the start");
    // Devices only on request: all, or those with these names.
    for (query, wanted) in [
        ("", false),
        ("?devices", true),
        ("?devices=", true),
        ("?devices=vda", true),
        ("?devices=other", false),
        ("?other=vda", false),
    ] {
        let (_, body) = text(&router, &format!("{history}{query}"), Some(&cookie)).await;
        let body: Value = serde_json::from_str(&body).unwrap();
        let series = body["series"].as_object().unwrap();
        let found = series.keys().any(|name| name.contains(':'));
        assert_eq!(found, wanted, "{query}: {:?}", series.keys());
    }
    let since = body["since"].as_u64().unwrap();
    assert!(since.abs_diff(body["end"].as_u64().unwrap()) < 60);
    for range in ["year", "Hour"] {
        let path = format!("/api/v1/metrics/history/{range}");
        let (status, _) = text(&router, &path, Some(&cookie)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
}

#[tokio::test(start_paused = true)]
async fn charts_show_what_an_earlier_process_saved() {
    let files = || Arc::new(Files::new(guest_metrics("idle", "before")));
    let file = std::env::temp_dir().join(format!("zino-charts-{}.json", std::process::id()));
    let before = metered(files(), IDLE);
    let saving = tokio::spawn({
        let (metrics, file) = (before.metrics().clone(), file.clone());
        async move { metrics.save_regularly(&file).await }
    });
    tokio::time::sleep(Duration::from_secs(599)).await;
    assert!(!file.exists());
    // Writing takes real time, which the paused clock skips.
    while !file.exists() {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    saving.abort();
    before.metrics().save(&file).await;

    let after = metered(files(), IDLE);
    after.metrics().restore(&file);
    std::fs::remove_file(&file).unwrap();
    let points = |app: &Live<Arc<Recorder>>| {
        let report = app.metrics().history();
        report.read("arc", Range::Month, unix_now())[119]
    };
    assert!(points(&after).is_some());
    assert_eq!(points(&after), points(&before));
}

#[tokio::test(start_paused = true)]
async fn dashboards_share_one_collector_that_outlives_them() {
    let files = Arc::new(Files::new(guest_metrics("idle", "before")));
    let app = metered(files.clone(), IDLE);
    let router = router(app.clone());
    let cookie = session(&router).await;
    let seq = app.hub().snapshot().seq;
    let mut one = Stream::at(&router, "/api/v1/metrics", Some(&cookie), None).await;
    let mut two = Stream::at(&router, "/api/v1/metrics", Some(&cookie), None).await;
    let first = one.next().await.unwrap();
    assert_eq!(first.event.as_deref(), Some("metrics"));
    assert_eq!(first.id, None, "no replay position");
    assert_eq!(first.data["cpu"]["data"]["busy_percent"], Value::Null);
    let same = two.next().await.unwrap();
    assert_eq!(same.data["observed_at"], first.data["observed_at"]);
    assert_eq!(files.reads(Source::Stat), 1);
    files.set(guest_metrics("idle", "after"));
    let next = one.next().await.unwrap();
    assert!(next.data["cpu"]["data"]["busy_percent"].is_number());
    assert_eq!(two.next().await.unwrap().data, next.data);
    assert_eq!(files.reads(Source::Stat), 2);
    // Metrics never enter the task replay log.
    assert_eq!(app.hub().snapshot().seq, seq);
    drop((one, two));
    let before = files.reads(Source::Stat);
    tokio::time::sleep(INTERVAL * 10).await;
    let after = files.reads(Source::Stat);
    assert!((9..=11).contains(&(after - before)), "{before} to {after}");
}

#[tokio::test(start_paused = true)]
async fn a_stalled_dashboard_gets_the_latest_sample_without_a_backlog() {
    let files = Arc::new(Files::new(guest_metrics("idle", "before")));
    let router = router(metered(files.clone(), IDLE));
    let cookie = session(&router).await;
    let mut slow = Stream::at(&router, "/api/v1/metrics", Some(&cookie), None).await;
    let mut fast = Stream::at(&router, "/api/v1/metrics", Some(&cookie), None).await;
    slow.next().await.unwrap();
    let mut last = fast.next().await.unwrap();
    for _ in 0..70 {
        last = fast.next().await.unwrap();
    }
    let caught_up = slow.next().await.unwrap();
    assert_eq!(caught_up.data["observed_at"], last.data["observed_at"]);
}

#[tokio::test(start_paused = true)]
async fn the_metrics_stream_ends_with_the_session_and_does_not_extend_it() {
    let files = Arc::new(Files::new(guest_metrics("idle", "before")));
    let idle = Duration::from_secs(5);
    let router = router(metered(files.clone(), idle));
    let cookie = session(&router).await;
    let mut stream = Stream::at(&router, "/api/v1/metrics", Some(&cookie), None).await;
    assert!(stream.next().await.is_some());
    let mut ended = false;
    for _ in 0..10 {
        if stream.0.frame().await.is_none() {
            ended = true;
            break;
        }
    }
    assert!(ended, "the stream outlived the idle timeout");
    for path in ["/api/v1/metrics", "/api/v1/metrics/history/hour"] {
        let (status, _) = text(&router, path, Some(&cookie)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn theme_choices_match_the_script_and_the_stylesheet() {
    let router = router(app(recorder(stage("idle"))));
    let cookie = session(&router).await;
    let (_, page) = text(&router, "/settings", Some(&cookie)).await;
    let (status, script) = text(&router, "/static/display.js", None).await;
    assert_eq!(status, StatusCode::OK);
    let select = page
        .split(r#"data-display="theme""#)
        .nth(1)
        .unwrap()
        .split("</select>")
        .next()
        .unwrap();
    let options: Vec<_> = select
        .split(r#"<option value=""#)
        .skip(1)
        .map(|o| o.split('"').next().unwrap())
        .collect();
    let allowed = script
        .split("theme: [")
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap();
    let allowed: Vec<_> = allowed
        .split(',')
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(options, allowed);
    assert_eq!(options.len(), 17);
    let (_, stylesheet) = text(&router, "/static/tokens.css", None).await;
    for theme in &options[3..] {
        assert!(
            stylesheet.contains(&format!(r#":root[data-theme="{theme}"] {{"#)),
            "{theme}"
        );
    }
    // The login page gets the same appearance without the controls.
    let (_, login) = text(&router, "/login", None).await;
    assert!(login.contains(r#"<script src="/static/display.js"></script>"#));
    assert!(!login.contains(r#"id="display-controls""#));
}

#[tokio::test(start_paused = true)]
async fn signing_out_ends_a_stream_that_waits_for_the_next_sample() {
    let files = Arc::new(Files::new(guest_metrics("idle", "before")));
    let router = router(metered(files, IDLE));
    let cookie = session(&router).await;
    let mut stream = Stream::at(&router, "/api/v1/metrics", Some(&cookie), None).await;
    stream.next().await.unwrap();
    let waiting = tokio::spawn(async move { stream.next().await.is_none() });
    tokio::task::yield_now().await;
    let logout = request(Method::POST, "/logout", Some(&cookie));
    router.oneshot(logout).await.unwrap();
    assert!(waiting.await.unwrap(), "no sample after signing out");
}
