//! The sign-in of the installed service: verified by the helper, with the roles kept by `serve`.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::time::Instant;

use crate::common::guest;
use crate::common::helper::{Fake, Scratch, granted, media};
use crate::common::lab::Lab;
use crate::common::nas::{self, Nas};
use crate::common::router::{Pam, plan_id, post, session_of, text};
use zino_core::accounts::{Person, Role};
use zino_core::query::Query;
use zino_core::reason::Reason;
use zino_helper::{self as helper, Grants, Listen, Request, Response, SignInRequest};
use zino_web::server::{self, CONNECTIONS};

fn lab(root: Fake, listen: impl FnOnce(Listen) -> Listen) -> Lab {
    Lab::start(guest(), root, |default| {
        Some(listen(Listen {
            sign_in: true,
            ..default
        }))
    })
}

fn root() -> Fake {
    Fake::inventory(&["idle"])
}

fn attempt(user: &str, password: &str) -> SignInRequest {
    SignInRequest::new(user.into(), password.to_owned().into())
}

async fn verdict(lab: &Lab, user: &str, password: &str) -> Result<Person, Reason> {
    let reply = helper::call(&lab.socket(), &attempt(user, password)).await;
    let reply = reply.unwrap();
    reply.result.map(|()| reply.evidence.unwrap())
}

#[tokio::test(start_paused = true)]
async fn the_groups_decide_who_gets_which_role() {
    let lab = lab(root(), |listen| listen);
    for (user, role) in [
        ("root", Role::Administrator),
        ("ada", Role::Administrator),
        ("vera", Role::Viewer),
    ] {
        let name = user.to_owned();
        assert_eq!(
            verdict(&lab, user, "correct").await,
            Ok(Person { name, role })
        );
    }
    let log = lab.log.lock().unwrap().join("\n");
    assert!(log.contains("op=sign_in person=ada role=administrator result=done"));
    assert!(log.contains("op=sign_in person=vera role=viewer result=done"));
}

/// Neither the answer nor its time tells whether the name, the password, the account or the
/// groups are wrong. PAM never hears of those that could not sign in anyway.
#[tokio::test(start_paused = true)]
async fn every_refusal_looks_the_same() {
    let mut fake = root();
    fake.verify_time = Duration::from_millis(300);
    let lab = lab(fake, |listen| listen);
    for (user, password) in [
        ("ada", "wrong"),
        ("ada", "broken-pam"),
        ("vera", "wrong"),
        ("locked", "correct"),
        ("expired", "correct"),
        ("oscar", "correct"),
        ("zino", "correct"),
        ("nobody-here", "correct"),
        ("nobody here", "correct"),
    ] {
        let started = Instant::now();
        let refused = verdict(&lab, user, password).await;
        assert_eq!(refused, Err(Reason::SignInRefused), "{user}");
        assert_eq!(started.elapsed().as_secs(), 2, "{user}");
    }
    let asked = lab.root.verified.lock().unwrap().clone();
    assert_eq!(asked, ["ada", "ada", "vera", "locked", "expired"]);

    let log = lab.log.lock().unwrap().join("\n");
    assert!(log.contains("person=oscar result=sign_in_refused"));
    assert!(log.contains("person=ada pam_unavailable=19 result=sign_in_refused"));
    // Someone may have typed a password there.
    assert!(!log.contains("nobody"), "{log}");
    assert!(!log.contains("wrong") && !log.contains("correct"), "{log}");
}

#[tokio::test(start_paused = true)]
async fn one_attempt_at_a_time_holds_up_nothing_else() {
    let mut fake = root();
    fake.verify_time = Duration::from_secs(5);
    let lab = lab(fake, |listen| listen);
    let socket = lab.socket();
    let first = tokio::spawn({
        let socket = socket.clone();
        async move { helper::call(&socket, &attempt("ada", "correct")).await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;

    let started = Instant::now();
    assert_eq!(verdict(&lab, "vera", "correct").await, Err(Reason::Busy));
    let hello = helper::call(&socket, &Request::hello()).await.unwrap();
    assert_eq!(hello.result, Ok(()));
    assert!(started.elapsed() < Duration::from_secs(1));
    // A browser hears that it should try again, not that the password is wrong.
    let form = "user=vera&password=correct";
    let (status, page) = post(&lab.router, "/login", None, form, None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{page}");

    assert!(first.await.unwrap().unwrap().result.is_ok());
    assert!(verdict(&lab, "vera", "correct").await.is_ok());
}

/// Waiting sign-ins must not take the connections of those who are signed in.
#[tokio::test]
async fn a_flood_of_sign_ins_leaves_room_for_those_who_are_signed_in() {
    let mut fake = root();
    fake.verify_time = Duration::from_secs(60);
    let lab = lab(fake, |listen| listen);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let serving = server::serve(listener, lab.router.clone(), std::future::pending());
    tokio::spawn(serving);
    let send = async |request: String| {
        let mut client = TcpStream::connect(address).await.unwrap();
        client.write_all(request.as_bytes()).await.unwrap();
        client
    };
    let form = "user=ada&password=correct";
    let sign_in = format!(
        "POST /login HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    );
    // One is checked and four wait, so the others are answered at once.
    let mut waiting = Vec::new();
    for _ in 0..CONNECTIONS {
        waiting.push(send(sign_in.clone()).await);
    }
    let answers = async {
        let mut busy = 0;
        for client in &mut waiting {
            let mut answer = String::new();
            // Ends only if the server closes the connection.
            let whole = client.read_to_string(&mut answer);
            if tokio::time::timeout(Duration::from_millis(500), whole)
                .await
                .is_ok()
            {
                assert!(answer.starts_with("HTTP/1.1 429 "), "{answer}");
                assert!(answer.contains("Another sign-in is still being checked"));
                busy += 1;
            }
        }
        busy
    };
    assert_eq!(answers.await, CONNECTIONS - 5);
    let page = "GET /login HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nConnection: close\r\n\r\n";
    let mut answer = String::new();
    let mut client = send(page.into()).await;
    let whole = client.read_to_string(&mut answer);
    let read = tokio::time::timeout(Duration::from_secs(5), whole).await;
    assert!(
        read.is_ok() && answer.starts_with("HTTP/1.1 200 "),
        "{answer}"
    );
}

/// Someone who runs `serve` themselves must not try the passwords of others through it.
#[tokio::test(start_paused = true)]
async fn only_the_helper_of_a_service_verifies() {
    let lab = Lab::start(guest(), root(), Some);
    for (user, password) in [("ada", "correct"), ("ada", "wrong"), ("nobody", "x")] {
        let started = Instant::now();
        let refused = verdict(&lab, user, password).await;
        assert_eq!(refused, Err(Reason::NotAllowed));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    assert!(lab.root.verified.lock().unwrap().is_empty());
}

/// A failed pool must not keep people out of Zino.
#[tokio::test(start_paused = true)]
async fn a_missing_grant_keeps_nobody_out() {
    let fake = root();
    let complete = fake.reading(&Query::DatasetList);
    fake.edit(Query::DatasetList, |doc| {
        doc["datasets"]
            .as_object_mut()
            .unwrap()
            .remove("tank/media");
    });
    let lab = lab(fake, |listen| Listen {
        grants: Grants::new(&["tank/media".into()]),
        ..listen
    });
    let cookie = session_of(&lab.router, "ada").await;
    let page = async |name| text(&lab.router, name, Some(&cookie)).await.1;

    let missing = page("/datasets/tank/media").await;
    assert!(missing.contains("but it is missing"), "{missing}");
    assert!(!missing.contains("/changes/snapshot"));
    let outside = page("/datasets/tank").await;
    assert!(outside.contains("changes only in tank/media"), "{outside}");

    lab.root.set(Query::DatasetList, complete);
    for _ in 0..2 {
        assert!(
            page("/datasets/tank/media")
                .await
                .contains("/changes/snapshot")
        );
    }
    let log = lab.log.lock().unwrap().join("\n");
    let bound = format!(" granted=tank/media guid={} result=done", media().guid);
    assert_eq!(log.matches(&bound).count(), 1, "{log}");
}

async fn raw(lab: &Lab, body: &serde_json::Value) -> Response {
    let mut stream = UnixStream::connect(lab.socket()).await.unwrap();
    stream
        .write_all(format!("{body}\n").as_bytes())
        .await
        .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    serde_json::from_slice(&answer).unwrap()
}

#[tokio::test(start_paused = true)]
async fn an_oversized_or_strange_attempt_never_reaches_pam() {
    let lab = lab(root(), |listen| listen);
    let correct = "636f7272656374";
    for (user, password_hex) in [
        (String::new(), correct.to_owned()),
        ("a".repeat(257), correct.into()),
        ("ada\n".into(), correct.into()),
        ("ada\0".into(), correct.into()),
        ("ada".into(), String::new()),
        ("ada".into(), "00".into()),
        ("ada".into(), format!("{correct}00")),
        ("ada".into(), "61".repeat(513)),
        ("ada".into(), "6".into()),
        ("ada".into(), "zz".into()),
    ] {
        let request = json!({"version": 5, "user": user, "password_hex": password_hex});
        let answer = raw(&lab, &request).await;
        assert_eq!(answer.reason, Some(Reason::BadRequest), "{request}");
    }
    for more in [("service", "sshd"), ("tty", "x"), ("op", "chauthtok")] {
        let mut request = json!({"version": 5, "user": "ada", "password_hex": correct});
        request[more.0] = more.1.into();
        let answer = raw(&lab, &request).await;
        assert_eq!(answer.reason, Some(Reason::BadRequest), "{more:?}");
    }
    assert!(lab.root.verified.lock().unwrap().is_empty());
    // Only the longest possible password and name are asked about.
    let refused = verdict(&lab, "ada", &"a".repeat(512)).await;
    assert_eq!(refused, Err(Reason::SignInRefused));
    assert_eq!(lab.root.verified.lock().unwrap().len(), 1);
}

#[test]
fn the_password_is_in_no_debug_output() {
    let shown = format!("{:?}", attempt("ada", "opensesame"));
    assert!(shown.contains("ada"));
    assert!(!shown.contains("opensesame") && !shown.contains("6f70656e"));
}

#[tokio::test(start_paused = true)]
async fn a_read_only_helper_still_verifies_and_none_at_all_is_no_wrong_password() {
    let mut lab = lab(root(), |listen| Listen {
        read_only: true,
        ..listen
    });
    let cookie = session_of(&lab.router, "ada").await;
    let (_, page) = text(&lab.router, "/settings", Some(&cookie)).await;
    assert!(page.contains("<dd>ada</dd>"));

    let form = "user=ada&password=wrong";
    let (status, page) = post(&lab.router, "/login", None, form, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(page.contains("Sign-in failed.") && page.contains("zino-viewer"));

    lab.stop_helper().await;
    let form = "user=ada&password=correct";
    let (status, page) = post(&lab.router, "/login", None, form, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("Sign-in is unavailable"));
}

/// The own account of the service is not special, and its verifier is never asked.
#[tokio::test(start_paused = true)]
async fn the_account_of_the_service_cannot_sign_in() {
    let lab = lab(root(), |listen| listen);
    for user in ["alice", "zino"] {
        let form = format!("user={user}&password=correct");
        let (status, _) = post(&lab.router, "/login", None, &form, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{user}");
    }
}

struct Service {
    router: Router,
    nas: Arc<Nas>,
    _scratch: Scratch,
}

impl Service {
    async fn open() -> Self {
        let scratch = Scratch::new();
        let nas = Arc::new(Nas::default());
        let router =
            nas::open_service(nas.clone(), Pam, &scratch.0.join("nas"), 8080, |_| {}).await;
        Self {
            router,
            nas,
            _scratch: scratch,
        }
    }
}

const PAGES: &[&str] = &[
    "/",
    "/settings",
    "/shares",
    "/shares/nfs",
    "/accounts",
    "/schedules",
    "/host",
    "/history",
    "/schedules",
    "/tasks",
    "/pools/demo-media",
    "/datasets/demo-media",
    "/datasets/demo-media/photos",
    "/datasets/demo-media/photos?tab=snapshots",
    "/datasets/demo-media/photos?tab=sharing",
    "/datasets/demo-media/vm",
    "/snapshots/demo-media/photos@daily",
];

/// Where a person changes the settings of Zino that count only for them.
const OWN: [&str; 2] = ["/settings/change", "/host/favorite"];

/// Every link and form that leads to a change.
fn controls(page: &str) -> Vec<&str> {
    let starts = [
        r#" action=""#,
        r#"href="/changes/"#,
        r#"href="/shares/nfs/change"#,
        r#"href="/shares/export"#,
        r#"href="/shares/smb"#,
        r#"href="/shares/add"#,
        r#"href="/host/change"#,
        r#"href="/shares/directory"#,
        r#"href="/accounts/change"#,
        r#"href="/schedules/timer"#,
        r#"href="/schedules/self-tests"#,
    ];
    let found = starts.iter().flat_map(|start| page.match_indices(start));
    found
        .map(|(at, _)| page[at..].split('>').next().unwrap())
        .filter(|control| !control.starts_with(r#" action="/logout""#))
        .filter(|control| !control.contains(r#"role="search""#))
        // How Zino looks is up to each person.
        .filter(|control| !OWN.iter().any(|uri| control.contains(uri)))
        .collect()
}

#[tokio::test]
async fn a_viewer_sees_every_page_and_no_way_to_change_something() {
    let service = Service::open().await;
    let ada = session_of(&service.router, "ada").await;
    let vera = session_of(&service.router, "vera").await;
    // A draft of someone else is no business of a viewer either.
    let form = "dataset=demo-media%2Fphotos&read=*";
    let (status, page) = post(&service.router, "/shares/export", Some(&ada), form, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let mut offered = 0;
    for uri in PAGES {
        let (status, page) = text(&service.router, uri, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        offered += controls(&page).len();
        let (status, page) = text(&service.router, uri, Some(&vera)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(controls(&page), [""; 0], "{uri}");
        if !["/tasks"].contains(uri) {
            assert!(page.contains(r#"<span class="mode">read-only</span>"#));
        }
    }
    assert!(offered > 30, "only {offered} controls for an administrator");
    let (_, page) = text(&service.router, "/settings", Some(&vera)).await;
    let page = page.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(page.contains("because your account may only look"));
}

/// The paths of `web.rs` that take a method, so that a new route cannot be forgotten here.
fn routes(method: &str) -> Vec<String> {
    let source = include_str!("../../../web/src/web.rs");
    let routes = source.split(".route(").skip(1).filter(|route| {
        let route = route.split("\n        .").next().unwrap();
        route.contains(&format!("{method}(")) || route.contains(&format!(".{method}("))
    });
    routes
        .map(|route| {
            route
                .split('"')
                .nth(1)
                .unwrap()
                .replace("{name}", "demo-media")
        })
        .collect()
}

#[tokio::test]
async fn every_route_that_changes_something_refuses_a_viewer() {
    let service = Service::open().await;
    let vera = session_of(&service.router, "vera").await;
    let mut refused = 0;
    for uri in routes("post") {
        // These change only the own session or the own settings.
        let session = ["/login", "/logout", "/api/v1/keepalive"];
        if session.contains(&uri.as_str()) || OWN.contains(&uri.as_str()) {
            continue;
        }
        for body in ["", "plan=x", "dataset=demo-media%2Fphotos&name=forged"] {
            let (status, page) = post(&service.router, &uri, Some(&vera), body, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
            assert_eq!(page, "Your account may only look.\n", "{uri}");
            let (status, _) = post(&service.router, &uri, None, body, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        }
        refused += 1;
    }
    assert!(refused > 25, "found only {refused} routes");
    // The forms before them too.
    for uri in [
        "/host/change?name=zfs_txg_timeout",
        "/host/change?name=zfs_arc_max&arc=on",
        "/schedules/timer?pool=demo-media&work=scrub",
        "/schedules/self-tests?pool=demo-media&work=short",
        "/schedules/self-tests?disk=ata-X&work=long",
        "/schedules/self-tests?work=long",
        "/changes/create?dataset=demo-media",
        "/changes/property?dataset=demo-media&property=atime",
        "/shares/nfs/change?name=threads",
        "/accounts/change?action=create_account",
    ] {
        let (status, _) = text(&service.router, uri, Some(&vera)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(service.nas.ran().is_empty());
}

/// A plan belongs to its session, whoever sees its ID.
#[tokio::test]
async fn a_viewer_cannot_apply_the_plan_of_an_administrator() {
    let service = Service::open().await;
    let ada = session_of(&service.router, "ada").await;
    let vera = session_of(&service.router, "vera").await;
    let form = "dataset=demo-media%2Fphotos&name=taken";
    let (_, page) = post(&service.router, "/changes/snapshot", Some(&ada), form, None).await;
    let plan = format!("plan={}", plan_id(&page));
    let (status, _) = post(&service.router, "/changes/apply", Some(&vera), &plan, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(service.nas.ran().is_empty());
    let (status, _) = post(&service.router, "/changes/apply", Some(&ada), &plan, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(service.nas.ran(), ["snapshot -- demo-media/photos@taken"]);
}

#[tokio::test]
async fn the_history_and_the_log_name_who_did_it() {
    let mut recorder = guest();
    let root = root();
    for query in [Query::Settable, Query::PoolFeatures] {
        let reading = root.reading(&query);
        recorder.replies.insert(query, reading);
    }
    let lab = Lab::start(recorder, root, |listen| {
        Some(Listen {
            sign_in: true,
            grants: granted(Some(&media())),
            ..listen
        })
    });
    for (user, property) in [("ada", "atime"), ("root", "sync")] {
        let cookie = session_of(&lab.router, user).await;
        let value = if property == "atime" { "off" } else { "always" };
        let form = format!("dataset=tank%2Fmedia&property={property}&action=set&value={value}");
        let (_, page) = lab.post("/changes/property", Some(&cookie), &form).await;
        let plan = format!("plan={}", plan_id(&page));
        lab.post("/changes/apply", Some(&cookie), &plan).await;
        let (_, tasks) = text(&lab.router, "/tasks", Some(&cookie)).await;
        let actor = format!(r#"<span data-field="actor">{user}</span>"#);
        assert!(tasks.contains(&actor), "{tasks}");
        let log = lab.log.lock().unwrap().join("\n");
        let entry = format!("person={user} op=dataset.set dataset=tank/media property={property}");
        assert!(log.contains(&entry), "{log}");
    }
}

/// Work on files outlives a request, so the helper keeps the name.
#[tokio::test]
async fn work_on_files_names_who_started_it() {
    let service = Service::open().await;
    let ada = session_of(&service.router, "ada").await;
    let form = "dataset=demo-media%2Fphotos";
    let (_, page) = post(&service.router, "/changes/rewrite", Some(&ada), form, None).await;
    let plan = format!("plan={}", plan_id(&page));
    let (status, page) = post(&service.router, "/changes/apply", Some(&ada), &plan, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let (_, tasks) = text(&service.router, "/tasks", Some(&ada)).await;
    let actor = r#"<span data-field="actor">ada</span>"#;
    assert!(tasks.contains(actor), "{tasks}");
}

/// The name is for the log alone, so it must not look like another field or line there.
#[tokio::test]
async fn a_forged_name_of_a_person_changes_only_its_own_field() {
    let lab = lab(root(), |listen| listen);
    let hello = |person: &str| json!({"version": 1, "op": "hello", "person": person});
    assert!(raw(&lab, &hello("eve result=done")).await.ok());
    let answer = raw(&lab, &hello("eve\nuid=0")).await;
    assert_eq!(answer.reason, Some(Reason::BadRequest));
    let log = lab.log.lock().unwrap().join("\n");
    assert!(log.contains(r"person=eve\x20result=done op=hello"), "{log}");
    assert!(!log.contains("uid=0"), "{log}");
}

/// A person cannot start the helper of a service in a terminal.
#[tokio::test]
async fn a_service_names_its_unit_and_the_file_of_its_options() {
    let lab = lab(root(), |listen| listen);
    let cookie = session_of(&lab.router, "ada").await;
    let (_, page) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
    assert!(
        page.contains(
            "HELPER_OPTIONS in /etc/default/zino needs <code>--datasets tank/media</code>"
        )
    );
    assert!(page.contains("systemctl restart zino-helper"));
    let (_, accounts) = text(&lab.router, "/accounts", Some(&cookie)).await;
    assert!(!page.contains("sudo zino") && !accounts.contains("sudo zino"));
}
