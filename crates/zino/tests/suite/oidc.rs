//! Sign-in through a provider of identities, with the service around it.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt;
use jsonwebtoken::{Algorithm, EncodingKey};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::guest;
use crate::common::helper::{Fake, Scratch, granted, media};
use crate::common::lab::Lab;
use crate::common::provider::{self, Provider, SECRET, parts};
use crate::common::router::{Pam, plan_id, post, request, session_of, text};
use zino_core::config::PERSON_FILE;
use zino_core::config::sign_in::SignIn;
use zino_core::oidc::base64url;
use zino_core::query::Query;
use zino_helper::Listen;
use zino_system::accounts::Account;
use zino_system::fetch::{Answer, Request as Fetch, Unanswered};
use zino_web::oidc::{PATIENCE, SignIns, Transport};
use zino_web::web::{App, router};

const HOME: &str = "https://id.example/realms/home";
const WORK: &str = "https://work.example";

fn settings(accounts: bool) -> SignIn {
    let provider = |name: &str, issuer: &str| {
        format!(
            "[oidc.{name}]\nname = \"At {name}\"\nissuer = \"{issuer}\"\nclient_id = \"zino\"\n\
             client_secret = \"credential:oidc\"\nadministrators = [\"admins\"]\nviewers = [\"viewers\"]\n"
        )
    };
    let text = format!(
        "[sign_in]\nlinux_accounts = {accounts}\n{}{}",
        provider("home", HOME),
        provider("work", WORK)
    );
    let found = SignIn::read(&text);
    assert_eq!(found.problems, []);
    found
}

/// Both providers behind one transport.
struct Both(Provider, Provider);

impl Transport for Both {
    fn send<'a>(&'a self, request: Fetch<'a>) -> BoxFuture<'a, Result<Answer, Unanswered>> {
        match request.address.starts_with(HOME) {
            true => self.0.send(request),
            false => self.1.send(request),
        }
    }
}

struct Site {
    lab: Lab,
    home: Provider,
    work: Provider,
    credentials: Scratch,
}

impl Site {
    /// Both providers instead of Linux accounts, or beside them.
    fn open(accounts: bool) -> Self {
        let mut root = Fake::inventory(&["idle"]);
        let homes = Scratch::new();
        for person in ["alice", "ada"] {
            std::fs::create_dir(homes.0.join(person)).unwrap();
        }
        root.homes = Some(homes);
        let mut recorder = guest();
        for query in [Query::Settable, Query::PoolFeatures] {
            let reading = root.reading(&query);
            recorder.replies.insert(query, reading);
        }
        let credentials = Scratch::new();
        std::fs::write(credentials.0.join("oidc"), format!("{SECRET}\n")).unwrap();
        let (home, work) = (Provider::new(HOME), Provider::new(WORK));
        let transport = Both(home.clone(), work.clone());
        let ways = SignIns::new(settings(accounts), transport, Some(credentials.0.clone()));
        let listen = |listen| {
            Some(Listen {
                sign_in: true,
                grants: granted(Some(&media())),
                ..listen
            })
        };
        let lab = Lab::start_with(recorder, root, listen, |app| app.sign_in_as(ways));
        Self {
            lab,
            home,
            work,
            credentials,
        }
    }

    async fn get(&self, uri: &str, cookie: Option<&str>) -> (StatusCode, HeaderMap, String) {
        self.send(request(Method::GET, uri, cookie)).await
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, HeaderMap, String) {
        let reply = self.lab.router.clone().oneshot(request).await.unwrap();
        let (status, headers) = (reply.status(), reply.headers().clone());
        let body = reply.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8(body.to_vec()).unwrap();
        for secret in [SECRET, "eyJ", "secret-access", "code-"] {
            assert!(!body.contains(secret), "{body}");
        }
        (status, headers, body)
    }

    /// Where the browser is sent, and its new cookie.
    async fn begin(&self, provider: &str) -> (String, String) {
        let (status, headers, page) = self.get(&format!("/login/{provider}"), None).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let address = headers[header::LOCATION].to_str().unwrap().to_owned();
        (address, set_cookie(&headers, "zino_login_8080").unwrap())
    }

    /// Sign in at home; `Ok` is the cookie of the session.
    async fn sign_in(&self) -> Result<String, (StatusCode, String)> {
        let (address, browser) = self.begin("home").await;
        let back = self.home.sign_in(&address);
        self.finish(&back, Some(&browser)).await
    }

    async fn finish(
        &self,
        back: &str,
        browser: Option<&str>,
    ) -> Result<String, (StatusCode, String)> {
        let (status, headers, page) = self
            .get(&format!("/login/home/callback?{back}"), browser)
            .await;
        // Good for one answer, whatever that was.
        if status != StatusCode::BAD_REQUEST {
            let cookies = headers.get_all(header::SET_COOKIE).iter();
            assert!(
                cookies
                    .map(|c| c.to_str().unwrap())
                    .any(|c| { c.starts_with("zino_login_8080=;") && c.contains("Max-Age=0") })
            );
        }
        match set_cookie(&headers, "zino_session_8080") {
            Some(session) => {
                assert_eq!(status, StatusCode::OK);
                assert!(page.contains(r#"content="0;url=/""#));
                Ok(session)
            }
            None => Err((status, page)),
        }
    }

    async fn refused(&self) -> StatusCode {
        self.sign_in().await.expect_err("no session").0
    }
}

fn set_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut all = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|c| c.to_str().unwrap());
    let found = all.find(|c| c.starts_with(&format!("{name}=")) && !c.contains("Max-Age=0"))?;
    Some(found.split(';').next().unwrap().to_owned())
}

#[tokio::test]
async fn the_groups_of_the_provider_decide_the_role() {
    let site = Site::open(false);
    let ada = site.sign_in().await.unwrap();
    let (status, page) = text(&site.lab.router, "/settings", Some(&ada)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("alice (At home)"), "{page}");
    assert!(page.contains(&format!("{HOME}#7f3")), "{page}");
    assert!(!page.contains("may only look"));

    site.home.state().claims = json!({"groups": ["viewers"]});
    let vera = site.sign_in().await.unwrap();
    let (status, page) = post(&site.lab.router, "/changes/snapshot", Some(&vera), "", None).await;
    assert_eq!(
        (status, page.as_str()),
        (StatusCode::FORBIDDEN, "Your account may only look.\n")
    );
}

#[tokio::test]
async fn an_identity_without_a_mapped_group_gets_no_session() {
    let site = Site::open(true);
    for groups in [
        json!(null),
        json!([]),
        json!(["other"]),
        json!("admins"),
        json!(["admins", 1]),
        json!({"admins": true}),
    ] {
        // The same address as an administrator is no reason either.
        site.home.state().claims = json!({"groups": groups, "sub": "stranger"});
        let (status, page) = site.sign_in().await.unwrap_err();
        assert_eq!(status, StatusCode::FORBIDDEN, "{groups}");
        assert!(page.contains("has no access to Zino"), "{page}");
    }
}

#[tokio::test]
async fn cookies_bind_one_browser_and_are_no_wider_than_needed() {
    let site = Site::open(false);
    let (_, headers, _) = site.get("/login/home", None).await;
    let cookie = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        cookie.ends_with("; Path=/login; HttpOnly; SameSite=Lax; Max-Age=600"),
        "{cookie}"
    );
    let address = headers[header::LOCATION].to_str().unwrap();
    assert!(address.starts_with(&format!("{HOME}/auth?")));
    let asked = parts(address);
    assert_eq!(
        asked["redirect_uri"],
        "http://127.0.0.1:8080/login/home/callback"
    );
    // What binds the answer differs each time, and the cookie is not in the address.
    let (again, browser) = site.begin("home").await;
    let again = parts(&again);
    for name in ["state", "nonce", "code_challenge"] {
        assert_ne!(asked[name], again[name], "{name}");
        assert!(!browser.contains(&again[name]));
    }

    let back = site.home.sign_in(address);
    let uri = format!("/login/home/callback?{back}");
    let (_, headers, _) = site
        .get(&uri, Some(cookie.split(';').next().unwrap()))
        .await;
    let session = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        session.ends_with("; Path=/; HttpOnly; SameSite=Strict"),
        "{session}"
    );
}

#[tokio::test]
async fn the_answer_counts_once_and_only_in_the_browser_that_asked() {
    let site = Site::open(false);
    let refused = |result: Result<String, (StatusCode, String)>| result.unwrap_err().0;
    // Somebody else's answer, as an attacker would plant it to sign a victim in as themselves.
    let (address, _) = site.begin("home").await;
    let (_, victim) = site.begin("home").await;
    let back = site.home.sign_in(&address);
    assert_eq!(
        refused(site.finish(&back, Some(&victim)).await),
        StatusCode::UNAUTHORIZED
    );
    let (address, _) = site.begin("home").await;
    let back = site.home.sign_in(&address);
    assert_eq!(
        refused(site.finish(&back, None).await),
        StatusCode::UNAUTHORIZED
    );

    let (address, browser) = site.begin("home").await;
    let back = site.home.sign_in(&address);
    assert!(site.finish(&back, Some(&browser)).await.is_ok());
    assert_eq!(
        refused(site.finish(&back, Some(&browser)).await),
        StatusCode::UNAUTHORIZED
    );

    // An altered state.
    let (address, browser) = site.begin("home").await;
    let back = site.home.sign_in(&address).replace("state=", "state=0");
    assert_eq!(
        refused(site.finish(&back, Some(&browser)).await),
        StatusCode::UNAUTHORIZED
    );
    for back in ["", "state=", "code=x", "state=a&state=b"] {
        assert!(site.finish(back, Some(&browser)).await.is_err(), "{back}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_that_takes_too_long_is_over() {
    let site = Site::open(false);
    let (address, browser) = site.begin("home").await;
    let back = site.home.sign_in(&address);
    tokio::time::advance(PATIENCE).await;
    let (status, page) = site.finish(&back, Some(&browser)).await.unwrap_err();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(page.contains("too old or was already used"));
}

/// The answer of one provider at the address of another (RFC 9207).
#[tokio::test]
async fn providers_are_not_mixed_up() {
    let site = Site::open(false);
    let (address, browser) = site.begin("work").await;
    let back = site.work.sign_in(&address);
    assert!(site.finish(&back, Some(&browser)).await.is_err());
    // The code went nowhere.
    assert!(
        !site
            .home
            .state()
            .asked
            .iter()
            .any(|address| address.ends_with("/token"))
    );

    let (address, browser) = site.begin("home").await;
    let back = format!(
        "{}&iss=https%3A%2F%2Fwork.example",
        site.home.sign_in(&address)
    );
    assert!(site.finish(&back, Some(&browser)).await.is_err());
    let promise = json!({"authorization_response_iss_parameter_supported": true});
    // Asked again, the provider promises to name itself, so an answer without its name is refused.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    site.home.state().description = promise;
    assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_wrong_verifier_gets_no_token() {
    let site = Site::open(false);
    let (address, browser) = site.begin("home").await;
    let challenge = parts(&address)["code_challenge"].clone();
    let back = site.home.sign_in(&address.replace(&challenge, "another"));
    let (status, _) = site.finish(&back, Some(&browser)).await.unwrap_err();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_token_with_a_wrong_claim_opens_no_session() {
    let site = Site::open(false);
    let now = zino_system::metrics::unix_now();
    for claims in [
        json!({"nonce": "another"}),
        json!({"nonce": null}),
        json!({"iss": WORK}),
        json!({"aud": "another-client"}),
        json!({"aud": ["zino", "another-client"]}),
        json!({"aud": ["zino", "another-client"], "azp": "another-client"}),
        json!({"exp": now - 90}),
        json!({"iat": now + 3600, "exp": now + 7200}),
        json!({"sub": null}),
    ] {
        site.home.state().claims = claims.clone();
        assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED, "{claims}");
    }
    site.home.state().claims = json!({"aud": ["zino", "another-client"], "azp": "zino"});
    assert!(site.sign_in().await.is_ok());
}

/// Rebuild a token with another header and signature.
fn resigned(token: &str, header: &Value, sign: impl Fn(&str) -> String) -> String {
    let claims = token.split('.').nth(1).unwrap();
    let head = base64url(header.to_string().as_bytes());
    let message = format!("{head}.{claims}");
    let signature = sign(&message);
    format!("{message}.{signature}")
}

fn shared(message: &str, secret: &[u8]) -> String {
    let secret = EncodingKey::from_secret(secret).unwrap();
    jsonwebtoken::crypto::sign(message.as_bytes(), &secret, Algorithm::HS256).unwrap()
}

#[tokio::test]
async fn a_token_that_the_key_did_not_sign_opens_no_session() {
    let site = Site::open(false);
    let forgeries: [fn(String) -> String; 7] = [
        // One changed letter of the signature, then of the claims.
        |token| {
            let (rest, signature) = token.rsplit_once('.').unwrap();
            let first = if signature.starts_with('A') { "B" } else { "A" };
            format!("{rest}.{first}{}", &signature[1..])
        },
        |token| {
            let parts: Vec<_> = token.split('.').collect();
            let claims = json!({"iss": HOME, "aud": "zino", "sub": "x", "groups": ["admins"]});
            let claims = base64url(claims.to_string().as_bytes());
            format!("{}.{claims}.{}", parts[0], parts[2])
        },
        |token| {
            resigned(&token, &json!({"alg": "none", "kid": "one"}), |_| {
                String::new()
            })
        },
        |token| {
            resigned(&token, &json!({"alg": "EdDSA", "kid": "one"}), |_| {
                String::new()
            })
        },
        // The public key as a shared secret.
        |token| {
            let public = provider::public_key(1);
            resigned(&token, &json!({"alg": "HS256", "kid": "one"}), |message| {
                shared(message, &public)
            })
        },
        // The provider also lists a shared secret, which must not become a key.
        |token| {
            resigned(
                &token,
                &json!({"alg": "HS256", "kid": "shared"}),
                |message| shared(message, &[0; 3]),
            )
        },
        |_| "no token at all".into(),
    ];
    for (number, forge) in forgeries.into_iter().enumerate() {
        site.home.state().forge = Some(forge);
        assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED, "{number}");
    }
    site.home.state().forge = None;
    // Another key under the known name.
    site.home.state().signs = (2, "one");
    assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED);
    site.home.state().signs = (1, "one");
    assert!(site.sign_in().await.is_ok());
}

fn looks(site: &Site) -> usize {
    let state = site.home.state();
    state
        .asked
        .iter()
        .filter(|address| address.ends_with("/keys"))
        .count()
}

#[tokio::test(start_paused = true)]
async fn a_new_key_is_found_but_not_searched_for_all_the_time() {
    let site = Site::open(false);
    assert!(site.sign_in().await.is_ok());
    assert!(site.sign_in().await.is_ok());
    assert_eq!(looks(&site), 1);
    // The provider changes its key.
    site.home.state().signs = (2, "two");
    site.home.state().shows = (2, "two");
    assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED);
    assert_eq!(looks(&site), 1);
    tokio::time::advance(Duration::from_secs(61)).await;
    assert!(site.sign_in().await.is_ok());
    assert_eq!(looks(&site), 2);
    // Tokens with keys that nobody has.
    site.home.state().signs = (3, "three");
    for _ in 0..5 {
        assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(looks(&site), 2);
    // A withdrawn key does not count for ever.
    site.home.state().signs = (2, "two");
    site.home.state().shows = (4, "four");
    assert!(site.sign_in().await.is_ok());
    tokio::time::advance(Duration::from_secs(3601)).await;
    assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED);
}

#[tokio::test(start_paused = true)]
async fn without_its_provider_nobody_gets_in_another_way() {
    let site = Site::open(false);
    let (_, page) = text(&site.lab.router, "/login", None).await;
    assert!(page.contains(r#"href="/login/home""#) && page.contains("Sign in with At home"));
    assert!(!page.contains("password"), "{page}");

    let (address, browser) = site.begin("home").await;
    let back = site.home.sign_in(&address);
    site.home.state().down = true;
    let (status, page) = site.finish(&back, Some(&browser)).await.unwrap_err();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{page}");
    tokio::time::advance(Duration::from_secs(61)).await;
    let (status, _, page) = site.get("/login/home", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("At home cannot be used now"), "{page}");

    // The right password of a Linux account, which the helper would accept.
    let form = "user=ada&password=correct";
    let (status, page) = post(&site.lab.router, "/login", None, form, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(page.contains("Linux accounts cannot sign in here"));
    assert!(site.lab.root.verified.lock().unwrap().is_empty());

    // Many visitors do not mean many requests, and the end of the outage shows soon.
    let before = site.home.state().asked.len();
    for _ in 0..20 {
        site.get("/login/home", None).await;
    }
    assert_eq!(site.home.state().asked.len(), before);
    site.home.state().down = false;
    tokio::time::advance(Duration::from_secs(5)).await;
    assert!(site.sign_in().await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn both_ways_work_side_by_side() {
    let site = Site::open(true);
    let (_, page) = text(&site.lab.router, "/login", None).await;
    assert!(page.contains("Sign in with At work") && page.contains(r#"name="password""#));
    let ada = session_of(&site.lab.router, "ada").await;
    let alice = site.sign_in().await.unwrap();
    assert_ne!(ada, alice);
    let (_, page) = text(&site.lab.router, "/settings", Some(&ada)).await;
    assert!(page.contains("<dd>ada</dd>"), "{page}");

    // An outage of the provider does not concern Linux accounts.
    site.home.state().down = true;
    tokio::time::advance(Duration::from_secs(61)).await;
    let (status, _, page) = site.get("/login/home", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains(r#"name="password""#), "{page}");
    assert_ne!(session_of(&site.lab.router, "ada").await, ada);
}

#[tokio::test]
async fn only_the_installed_service_has_providers() {
    let alice = Account {
        uid: 1000,
        name: "alice".into(),
    };
    for service in [false, true] {
        let scratch = Scratch::new();
        std::fs::write(scratch.0.join("oidc"), SECRET).unwrap();
        // Neither has a port of its own, as on a socket behind a tunnel.
        let app = App::new(Arc::new(guest()), Pam, alice.clone(), None);
        if service {
            app.sign_in_through(scratch.0.join("absent.sock"));
        }
        let ways = SignIns::new(
            settings(false),
            Provider::new(HOME),
            Some(scratch.0.clone()),
        );
        app.sign_in_as(ways);
        let router = router(app);
        let ask = |uri: &str| {
            let mut asked = request(Method::GET, uri, None);
            let host = "localhost:9000".parse().unwrap();
            asked.headers_mut().insert(header::HOST, host);
            router.clone().oneshot(asked)
        };
        let page = ask("/login").await.unwrap().into_body();
        let page = page.collect().await.unwrap().to_bytes();
        let page = String::from_utf8(page.to_vec()).unwrap();
        assert_eq!(page.contains("/login/home"), service);
        assert_eq!(page.contains(r#"name="password""#), !service);
        let reply = ask("/login/home").await.unwrap();
        if !service {
            assert_eq!(reply.status(), StatusCode::NOT_FOUND);
            let back = ask("/login/home/callback?state=x&code=y").await.unwrap();
            assert_eq!(back.status(), StatusCode::NOT_FOUND);
            continue;
        }
        // The cookie that binds the answer is named after the port of the browser, as the session.
        assert!(set_cookie(reply.headers(), "zino_login_9000").is_some());
        let address = reply.headers()[header::LOCATION].to_str().unwrap();
        let own = "http://localhost:9000/login/home/callback";
        assert_eq!(parts(address)["redirect_uri"], own);
    }
}

#[tokio::test]
async fn nothing_in_the_address_leads_elsewhere() {
    let site = Site::open(false);
    let elsewhere = "https%3A%2F%2Fevil.example";
    let uri = format!("/login/home?next={elsewhere}&redirect_uri={elsewhere}");
    let (_, headers, _) = site.get(&uri, None).await;
    let address = headers[header::LOCATION].to_str().unwrap();
    assert!(!address.contains("evil"), "{address}");
    let browser = set_cookie(&headers, "zino_login_8080").unwrap();
    let back = format!(
        "{}&next={elsewhere}&url=//evil.example",
        site.home.sign_in(address)
    );
    let uri = format!("/login/home/callback?{back}");
    let (status, headers, page) = site.get(&uri, Some(&browser)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!page.contains("evil") && !headers.contains_key(header::LOCATION));

    for uri in [
        "/login/other",
        "/login/..",
        "/login/https:%2F%2Fevil.example",
    ] {
        let (status, headers, page) = site.get(uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert!(!headers.contains_key(header::LOCATION) && !page.contains("evil"));
    }
    // A forged Host never becomes the address that the provider sends the code to.
    let mut forged = request(Method::GET, "/login/home", None);
    let host = "evil.example".parse().unwrap();
    forged.headers_mut().insert(header::HOST, host);
    assert_eq!(site.send(forged).await.0, StatusCode::MISDIRECTED_REQUEST);
}

#[tokio::test]
async fn a_refusal_at_the_provider_is_no_session() {
    let site = Site::open(false);
    let (address, browser) = site.begin("home").await;
    let state = parts(&address)["state"].clone();
    let back = format!("error=access_denied&error_description=%3Cb%3E&state={state}");
    let (status, page) = site.finish(&back, Some(&browser)).await.unwrap_err();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!page.contains("<b>"));
}

#[tokio::test]
async fn without_the_secret_nobody_is_sent_away() {
    let site = Site::open(false);
    std::fs::write(site.credentials.0.join("oidc"), "wrong").unwrap();
    assert_eq!(site.refused().await, StatusCode::UNAUTHORIZED);
    std::fs::remove_file(site.credentials.0.join("oidc")).unwrap();
    let (status, _, _) = site.get("/login/home", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_provider_may_want_the_secret_in_the_body() {
    let site = Site::open(false);
    let methods = json!({"token_endpoint_auth_methods_supported": ["client_secret_post"]});
    site.home.state().description = methods;
    assert!(site.sign_in().await.is_ok());
}

impl Site {
    /// Sign in with other claims and open the settings.
    async fn settings_of(&self, claims: Value) -> (String, String) {
        self.home.state().claims = claims;
        let session = self.sign_in().await.unwrap();
        let (_, page) = text(&self.lab.router, "/settings", Some(&session)).await;
        (session, page)
    }

    async fn theme(&self, session: &str, theme: &str, seen: &str) -> (StatusCode, String) {
        let form = format!("key=theme&value={theme}&seen={seen}");
        post(
            &self.lab.router,
            "/settings/change",
            Some(session),
            &form,
            None,
        )
        .await
    }

    fn files(&self) -> Vec<std::path::PathBuf> {
        let entries = std::fs::read_dir(self.lab.people()).into_iter().flatten();
        entries.map(|entry| entry.unwrap().path()).collect()
    }
}

#[tokio::test]
async fn settings_belong_to_issuer_and_subject() {
    let site = Site::open(false);
    std::fs::write(site.lab.host_file(), "[appearance]\ntheme = \"dark\"\n").unwrap();
    let ada = json!({"sub": "ada", "preferred_username": "ada", "groups": ["viewers"]});
    let (session, page) = site.settings_of(ada).await;
    assert!(page.contains(r#"data-theme="dark""#) && site.files().is_empty());
    // Whoever may only look has settings too.
    assert_eq!(
        site.theme(&session, "nord", "").await.0,
        StatusCode::SEE_OTHER
    );
    let [file] = &site.files()[..] else {
        panic!("one file")
    };
    let kept = std::fs::read_to_string(file).unwrap();
    assert_eq!(kept, "[appearance]\ntheme = \"nord\"\n");
    let (_, page) = text(&site.lab.router, "/settings", Some(&session)).await;
    assert!(page.contains(file.to_str().unwrap()), "{page}");

    // Another name and address, but the same person.
    let renamed = json!({"sub": "ada", "preferred_username": "eve", "email": "eve@example.org"});
    let (_, page) = site.settings_of(renamed).await;
    assert!(page.contains(r#"data-theme="nord""#));
    // Another person with the same name and address.
    let (_, page) = site
        .settings_of(json!({"sub": "eve", "preferred_username": "ada"}))
        .await;
    assert!(page.contains(r#"data-theme="dark""#));
    // The same subject at the other provider.
    site.work.state().claims = json!({"sub": "ada"});
    let (address, browser) = site.begin("work").await;
    let uri = format!("/login/work/callback?{}", site.work.sign_in(&address));
    let (_, headers, _) = site.get(&uri, Some(&browser)).await;
    let session = set_cookie(&headers, "zino_session_8080").unwrap();
    let (_, page) = text(&site.lab.router, "/settings", Some(&session)).await;
    assert!(page.contains(r#"data-theme="dark""#));
}

#[tokio::test]
async fn a_file_for_settings_gives_no_role_and_is_not_overwritten() {
    let site = Site::open(false);
    let viewer = json!({"groups": ["viewers"]});
    let (session, _) = site.settings_of(viewer.clone()).await;
    site.theme(&session, "nord", "").await;
    // The page of another tab knows no file yet.
    let (status, page) = site.theme(&session, "dracula", "").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("changed since this page was read"));
    let file = site.files().remove(0);
    let text_with_role = "role = \"administrator\"\n[oidc.home]\nadministrators = [\"viewers\"]\n";
    std::fs::write(&file, text_with_role).unwrap();
    let (session, page) = site.settings_of(viewer.clone()).await;
    assert!(page.contains("account may only look"));
    let (status, _) = post(
        &site.lab.router,
        "/changes/snapshot",
        Some(&session),
        "",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    std::fs::write(&file, "[appearance\n").unwrap();
    let (session, page) = site.settings_of(viewer).await;
    assert!(page.contains("line 1: This is no TOML"), "{page}");
    let seen = page.split(r#"name="seen" value=""#).nth(1).unwrap();
    let seen = seen.split('"').next().unwrap();
    let (status, page) = site.theme(&session, "nord", seen).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("without losing something in it"), "{page}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[appearance\n");
}

#[tokio::test]
async fn above_the_limit_the_defaults_of_the_host_count() {
    let site = Site::open(false);
    std::fs::create_dir(site.lab.people()).unwrap();
    for number in 0..zino_system::people::LIMIT {
        std::fs::write(site.lab.people().join(format!("{number}.toml")), "").unwrap();
    }
    let (session, page) = site.settings_of(json!({})).await;
    assert!(page.contains("all places are taken"), "{page}");
    assert!(!page.contains(r#"action="/settings/change""#));
    assert_eq!(
        site.theme(&session, "nord", "").await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(site.files().len(), zino_system::people::LIMIT);
}

/// `alice` at the provider is not the Linux account `alice`.
#[tokio::test]
async fn an_identity_never_counts_as_the_account_of_the_same_name() {
    let site = Site::open(true);
    let homes = &site.lab.root.homes.as_ref().unwrap().0;
    let file = homes.join("alice").join(PERSON_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let own = "[appearance]\ntheme = \"dracula\"\n";
    std::fs::write(&file, own).unwrap();
    // Even as subject, and as the whole name.
    for claims in [
        json!({}),
        json!({"sub": "alice", "preferred_username": "alice"}),
    ] {
        site.home.state().claims = claims;
        let session = site.sign_in().await.unwrap();
        let (_, page) = text(&site.lab.router, "/settings", Some(&session)).await;
        assert!(!page.contains(r#"data-theme="dracula""#));
        let form = "key=theme&value=nord&seen=";
        post(
            &site.lab.router,
            "/settings/change",
            Some(&session),
            form,
            None,
        )
        .await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), own);
    }
}

#[tokio::test]
async fn the_log_and_the_history_name_issuer_and_subject() {
    let site = Site::open(false);
    let session = site.sign_in().await.unwrap();
    let form = "dataset=tank%2Fmedia&property=atime&action=set&value=off";
    let (_, page) = site
        .lab
        .post("/changes/property", Some(&session), form)
        .await;
    let plan = format!("plan={}", plan_id(&page));
    site.lab.post("/changes/apply", Some(&session), &plan).await;
    let (_, tasks) = text(&site.lab.router, "/tasks", Some(&session)).await;
    let actor = format!(r#"<span data-field="actor">{HOME}#7f3</span>"#);
    assert!(tasks.contains(&actor), "{tasks}");
    let log = site.lab.log.lock().unwrap().join("\n");
    let entry = format!("person={HOME}#7f3 op=dataset.set dataset=tank/media");
    assert!(log.contains(&entry), "{log}");
}
