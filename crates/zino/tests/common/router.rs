//! Router helpers: a fake PAM, requests with the expected Host and a session.

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use tower::ServiceExt;

use zino_system::accounts::Account;
use zino_system::pam::{LoginError, Password};
use zino_web::web::Verifier;

pub const HOST: &str = "127.0.0.1:8080";

/// Accepts only the password `correct`.
pub struct Pam;

impl Verifier for Pam {
    fn verify(&self, _: &Account, password: Password) -> Result<(), LoginError> {
        match password.as_bytes() {
            b"correct" => Ok(()),
            _ => Err(LoginError::Denied(7)),
        }
    }
}

pub fn request(method: Method, uri: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    let body = if uri == "/login" {
        builder = builder.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        Body::from("user=alice&password=correct")
    } else {
        Body::empty()
    };
    builder.body(body).unwrap()
}

pub async fn session(router: &Router) -> String {
    session_of(router, "alice").await
}

pub async fn session_of(router: &Router, user: &str) -> String {
    let mut login = request(Method::POST, "/login", None);
    *login.body_mut() = Body::from(format!("user={user}&password=correct"));
    let reply = router.clone().oneshot(login).await.unwrap();
    assert_eq!(reply.status(), StatusCode::SEE_OTHER);
    let cookie = reply.headers()[header::SET_COOKIE].to_str().unwrap();
    cookie.split(';').next().unwrap().to_owned()
}

pub async fn text(router: &Router, uri: &str, cookie: Option<&str>) -> (StatusCode, String) {
    let reply = router
        .clone()
        .oneshot(request(Method::GET, uri, cookie))
        .await
        .unwrap();
    let status = reply.status();
    let bytes = reply.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// A form post, optionally from another origin.
pub async fn post(
    router: &Router,
    uri: &str,
    cookie: Option<&str>,
    body: &str,
    origin: Option<&str>,
) -> (StatusCode, String) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    let reply = router
        .clone()
        .oneshot(builder.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let status = reply.status();
    let bytes = reply.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// The plan ID of the Apply form on a preview page.
pub fn plan_id(page: &str) -> String {
    let start = page.find(r#"name="plan" value=""#).expect("a plan form") + 19;
    page[start..start + 64].to_owned()
}

/// The stable code of the problem on a result page.
pub fn reason(page: &str) -> &str {
    let (_, rest) = page
        .split_once(r#"data-reason=""#)
        .unwrap_or_else(|| panic!("no problem on {page}"));
    rest.split_once('"').unwrap().0
}
