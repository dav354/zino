//! Test-only OIDC client for the isolated delegated-login trial. Never shipped.
//!
//! It serves a fixed synthetic view and grants it only to members of the
//! mapped group. `/login?fault=…` injects one defect so each rejection runs
//! through the real verifier. Responses and logs name a failure category,
//! never a token, code or secret.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Router, serve};
use openidconnect::core::{
    CoreAuthenticationFlow, CoreClient, CoreGenderClaim, CoreIdTokenVerifier,
    CoreJweContentEncryptionAlgorithm, CoreJwsSigningAlgorithm, CoreProviderMetadata,
};
use openidconnect::reqwest;
use openidconnect::{
    AdditionalClaims, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IdToken, IssuerUrl,
    Nonce, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use serde::{Deserialize, Serialize};

/// The only group that grants the synthetic viewer.
const VIEWER_GROUP: &str = "nas-viewers";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Groups {
    #[serde(default)]
    groups: Vec<String>,
}
impl AdditionalClaims for Groups {}

type LabIdToken =
    IdToken<Groups, CoreGenderClaim, CoreJweContentEncryptionAlgorithm, CoreJwsSigningAlgorithm>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Fault {
    State,
    Nonce,
    Pkce,
    Audience,
    Issuer,
    Signature,
    Expired,
}

struct Pending {
    verifier: PkceCodeVerifier,
    nonce: Nonce,
    fault: Option<Fault>,
}

struct Lab {
    metadata: CoreProviderMetadata,
    client_id: ClientId,
    secret: ClientSecret,
    redirect: RedirectUrl,
    http: reqwest::Client,
    session_lifetime: Duration,
    pending: Mutex<HashMap<String, Pending>>,
    sessions: Mutex<HashMap<String, Instant>>,
}

impl Lab {
    fn client(
        &self,
        client_id: ClientId,
    ) -> CoreClient<
        openidconnect::EndpointSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointMaybeSet,
        openidconnect::EndpointMaybeSet,
    > {
        CoreClient::from_provider_metadata(
            self.metadata.clone(),
            client_id,
            Some(self.secret.clone()),
        )
        .set_redirect_uri(self.redirect.clone())
    }

    fn session(&self, headers: &HeaderMap) -> bool {
        let Some(id) = cookie(headers, "lab_session") else {
            return false;
        };
        let mut sessions = self.sessions.lock().unwrap();
        match sessions.get(id) {
            Some(expiry) if Instant::now() < *expiry => true,
            Some(_) => {
                sessions.remove(id);
                false
            }
            None => false,
        }
    }
}

fn cookie<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

/// A rejection with a fixed category, safe to show and log.
fn deny(status: StatusCode, category: &str) -> Response {
    eprintln!("oidc-lab: denied: {category}");
    (status, format!("Login failed: {category}.\n")).into_response()
}

async fn index(State(lab): State<Arc<Lab>>, headers: HeaderMap) -> Response {
    if lab.session(&headers) {
        "Synthetic viewer: pool demo-media is ONLINE. No host data is read here.\n".into_response()
    } else {
        Redirect::to("/login").into_response()
    }
}

#[derive(Deserialize)]
struct LoginQuery {
    fault: Option<Fault>,
}

async fn login(State(lab): State<Arc<Lab>>, Query(q): Query<LoginQuery>) -> Response {
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let client = lab.client(lab.client_id.clone());
    let (url, state, nonce) = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("openid".into()))
        .set_pkce_challenge(challenge)
        .url();
    let (verifier, nonce) = match q.fault {
        Some(Fault::Pkce) => (PkceCodeChallenge::new_random_sha256().1, nonce),
        Some(Fault::Nonce) => (verifier, Nonce::new_random()),
        _ => (verifier, nonce),
    };
    let bound = match q.fault {
        // The browser presents a different binding than the one sent to the provider.
        Some(Fault::State) => CsrfToken::new_random().secret().clone(),
        _ => state.secret().clone(),
    };
    lab.pending.lock().unwrap().insert(
        state.secret().clone(),
        Pending {
            verifier,
            nonce,
            fault: q.fault,
        },
    );
    // Lax: the provider's redirect back is a top-level cross-site navigation.
    let cookie = format!("lab_state={bound}; HttpOnly; SameSite=Lax; Path=/callback");
    ([(header::SET_COOKIE, cookie)], Redirect::to(url.as_str())).into_response()
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
}

async fn callback(
    State(lab): State<Arc<Lab>>,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> Response {
    let (Some(code), Some(state)) = (q.code, q.state) else {
        return deny(StatusCode::BAD_REQUEST, "missing code or state");
    };
    let Some(pending) = lab.pending.lock().unwrap().remove(&state) else {
        return deny(StatusCode::UNAUTHORIZED, "unknown state");
    };
    if cookie(&headers, "lab_state") != Some(state.as_str()) {
        return deny(
            StatusCode::UNAUTHORIZED,
            "state does not match this browser",
        );
    }
    let client = lab.client(lab.client_id.clone());
    let Ok(request) = client.exchange_code(AuthorizationCode::new(code)) else {
        return deny(StatusCode::BAD_GATEWAY, "no token endpoint");
    };
    let response = match request
        .set_pkce_verifier(pending.verifier)
        .request_async(&lab.http)
        .await
    {
        Ok(response) => response,
        Err(_) => return deny(StatusCode::UNAUTHORIZED, "code exchange refused"),
    };
    let Some(raw) = response.id_token().map(ToString::to_string) else {
        return deny(StatusCode::UNAUTHORIZED, "no ID token");
    };
    let raw = match pending.fault {
        // Change one byte of the signature; the payload stays intact.
        Some(Fault::Signature) => {
            let mut bytes = raw.into_bytes();
            let last = bytes.len() - 2;
            bytes[last] = if bytes[last] == b'A' { b'B' } else { b'A' };
            String::from_utf8(bytes).expect("base64url stays ASCII")
        }
        _ => raw,
    };
    let Ok(token) = raw.parse::<LabIdToken>() else {
        return deny(StatusCode::UNAUTHORIZED, "malformed ID token");
    };
    let issuer = lab.metadata.issuer().clone();
    let jwks = lab.metadata.jwks().clone();
    let verifier: CoreIdTokenVerifier = match pending.fault {
        Some(Fault::Audience) => CoreIdTokenVerifier::new_confidential_client(
            ClientId::new("another-client".into()),
            lab.secret.clone(),
            issuer,
            jwks,
        ),
        Some(Fault::Issuer) => CoreIdTokenVerifier::new_confidential_client(
            lab.client_id.clone(),
            lab.secret.clone(),
            IssuerUrl::new("http://127.0.0.1:9/realms/elsewhere".into()).unwrap(),
            jwks,
        ),
        Some(Fault::Expired) => client
            .id_token_verifier()
            .set_time_fn(|| chrono::Utc::now() + chrono::Duration::days(1)),
        _ => client.id_token_verifier(),
    };
    let claims = match token.claims(&verifier, &pending.nonce) {
        Ok(claims) => claims,
        Err(error) => {
            // The variant names the failed check without echoing the token.
            let category = format!("{error:?}");
            let category = category.split(['(', ' ']).next().unwrap_or("verification");
            return deny(StatusCode::UNAUTHORIZED, &format!("ID token {category}"));
        }
    };
    // Grant by group membership only; email and name are never trusted.
    if !claims
        .additional_claims()
        .groups
        .iter()
        .any(|g| g == VIEWER_GROUP)
    {
        return deny(StatusCode::FORBIDDEN, "no mapped group");
    }
    let session = CsrfToken::new_random().secret().clone();
    lab.sessions
        .lock()
        .unwrap()
        .insert(session.clone(), Instant::now() + lab.session_lifetime);
    eprintln!("oidc-lab: granted synthetic viewer");
    let cookie = format!("lab_session={session}; HttpOnly; SameSite=Lax; Path=/");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
}

/// A viewer has no storage or journal authority, signed in or not.
async fn forbidden(State(lab): State<Arc<Lab>>, headers: HeaderMap) -> StatusCode {
    if lab.session(&headers) {
        StatusCode::FORBIDDEN
    } else {
        StatusCode::UNAUTHORIZED
    }
}

async fn logout(State(lab): State<Arc<Lab>>, headers: HeaderMap) -> Response {
    if let Some(id) = cookie(&headers, "lab_session") {
        lab.sessions.lock().unwrap().remove(id);
    }
    Redirect::to("/").into_response()
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"))
}

#[tokio::main]
async fn main() {
    let port: u16 = env("LAB_PORT").parse().expect("LAB_PORT");
    // Read from a file so the secret never appears in argv or the environment.
    let secret = std::fs::read_to_string(env("LAB_SECRET_FILE")).expect("LAB_SECRET_FILE");
    let http = reqwest::ClientBuilder::new()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("HTTP client");
    let issuer = IssuerUrl::new(env("LAB_ISSUER")).expect("LAB_ISSUER");
    let metadata = CoreProviderMetadata::discover_async(issuer, &http)
        .await
        .expect("provider discovery");
    let lab = Arc::new(Lab {
        metadata,
        client_id: ClientId::new(env("LAB_CLIENT_ID")),
        secret: ClientSecret::new(secret.trim().into()),
        redirect: RedirectUrl::new(format!("http://127.0.0.1:{port}/callback")).unwrap(),
        http,
        session_lifetime: Duration::from_secs(env("LAB_SESSION_SECS").parse().expect("seconds")),
        pending: Mutex::new(HashMap::new()),
        sessions: Mutex::new(HashMap::new()),
    });
    let app = Router::new()
        .route("/", get(index))
        .route("/login", get(login))
        .route("/callback", get(callback))
        .route("/api/write", post(forbidden))
        .route("/api/journal", get(forbidden))
        .route("/logout", post(logout))
        .with_state(lab);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("listen");
    eprintln!("oidc-lab: listening on 127.0.0.1:{port}");
    serve(listener, app).await.expect("serve");
}
