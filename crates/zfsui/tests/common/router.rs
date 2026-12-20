//! Router helpers: a fake PAM, requests with the expected Host and a session.
#![allow(dead_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use tower::ServiceExt;

use zfsui::pam::{Account, LoginError, Password};
use zfsui::web::Verifier;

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
        Body::from("password=correct")
    } else {
        Body::empty()
    };
    builder.body(body).unwrap()
}

pub async fn session(router: &Router) -> String {
    let reply = router
        .clone()
        .oneshot(request(Method::POST, "/login", None))
        .await
        .unwrap();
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
