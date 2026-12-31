//! Debian guest only: exercise the HTTP router with real PAM and no storage access.

use std::io::stdin;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt;
use zino_core::query::{Query, Run, Runner};
use zino_system::accounts::invoking_entry;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, Pam, router};

struct NoStorage;

impl Runner for NoStorage {
    async fn run(&self, _: Query) -> Run {
        panic!("unexpected host query");
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    assert!(std::path::Path::new("/dev/virtio-ports/org.zino.report").exists());
    let case = std::env::args().nth(1).unwrap();
    let (idle, lifetime) = match case.as_str() {
        "idle" => (Duration::ZERO, LIFETIME),
        "lifetime" => (IDLE, Duration::ZERO),
        "logout" | "denied" | "unavailable" => (IDLE, LIFETIME),
        _ => panic!("unknown access scenario"),
    };
    let account = invoking_entry().unwrap().account;
    let mut form = format!("user={}&password=", account.name);
    let app = router(App::with_timeouts(
        NoStorage, Pam, account, 8080, idle, lifetime,
    ));
    let request = || Request::builder().header(header::HOST, "127.0.0.1:8080");
    // The guest generates hexadecimal passwords, already safe as form data.
    assert!(stdin().read_line(&mut form).unwrap() > 0);
    assert_eq!(form.pop(), Some('\n'));
    let login = request()
        .method("POST")
        .uri("/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(form))
        .unwrap();
    let response = app.clone().oneshot(login).await.unwrap();
    let mut read = request().uri("/api/v1/pools");
    if matches!(case.as_str(), "denied" | "unavailable") {
        let expected = if case == "denied" {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        assert_eq!(response.status(), expected);
        assert!(!response.headers().contains_key(header::SET_COOKIE));
    } else {
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert!(
            cookie.starts_with("zino_session_8080=")
                && cookie.len() == "zino_session_8080=".len() + 64
        );
        if case == "logout" {
            let logout = request()
                .method("POST")
                .uri("/logout")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(logout).await.unwrap().status(),
                StatusCode::SEE_OTHER
            );
        }
        read = read.header(header::COOKIE, cookie);
    }
    let response = app
        .oneshot(read.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    println!("ok");
}
