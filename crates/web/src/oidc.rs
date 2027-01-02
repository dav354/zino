//! Sign-in through providers of identities: authorization code flow with PKCE (ADR 0009).
//!
//! `zino_core::oidc` checks what a token says, this module who signed it and which browser asked.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use futures_util::future::BoxFuture;
use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::{AlgorithmParameters, EllipticCurve, Jwk, KeyAlgorithm, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::locked;
use crate::session::{Member, Source, random_token};
use zino_core::config::sign_in::{Provider, SignIn};
use zino_core::oidc::{self, Claims, Fault, Metadata, SecretIn};
use zino_core::secret::Wiped;
use zino_system::credential;
use zino_system::fetch::{Answer, Request, Unanswered, fetch};
use zino_system::metrics::unix_now;

/// How long a person may take at the provider, also with a second factor.
pub const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// How long a provider counts as reachable, and its description as current.
const FRESH: Duration = Duration::from_secs(60);
/// How long the same failure answers everybody.
const FAILED: Duration = Duration::from_secs(5);
/// How long a key counts without another look. A provider may have withdrawn it.
const KEYS: Duration = Duration::from_secs(60 * 60);
/// How often a token with an unknown key may cause another look.
const ROTATION: Duration = Duration::from_secs(60);
/// Sign-ins that wait for their answer. Beyond this the oldest is forgotten.
const MOST_PENDING: usize = 10_000;
/// Codes that are exchanged at the same time, each by a process of its own.
const EXCHANGES: usize = 4;
/// The shortest modulus of an RSA key, 2048 bits, in Base64.
const RSA_LENGTH: usize = 342;

/// How requests reach a provider.
pub trait Transport: Send + Sync + 'static {
    fn send<'a>(&'a self, request: Request<'a>) -> BoxFuture<'a, Result<Answer, Unanswered>>;
}

/// Through this program.
pub struct Curl(pub PathBuf);

impl Transport for Curl {
    fn send<'a>(&'a self, request: Request<'a>) -> BoxFuture<'a, Result<Answer, Unanswered>> {
        Box::pin(async move { fetch(&self.0, &request).await })
    }
}

/// How people sign in to the installed service.
pub struct SignIns {
    pub(crate) linux_accounts: bool,
    providers: Vec<Known>,
    transport: Box<dyn Transport>,
    /// Where systemd puts the client secrets.
    credentials: Option<PathBuf>,
    pending: Mutex<HashMap<String, Pending>>,
    exchanges: Semaphore,
}

struct Known {
    provider: Provider,
    /// Held during a request, so that a flood of sign-ins asks once.
    description: tokio::sync::Mutex<Option<(Instant, Result<Metadata, Fault>)>>,
    keys: tokio::sync::Mutex<Option<(Instant, Vec<Key>)>>,
}

/// One sign-in between the two visits of a browser.
struct Pending {
    began: Instant,
    provider: String,
    /// The value of the cookie in the browser that began.
    browser: String,
    nonce: String,
    verifier: String,
    redirect: String,
    metadata: Metadata,
}

/// Where the browser goes, and the cookie that binds it to the answer.
pub(crate) struct Begun {
    pub(crate) address: String,
    pub(crate) browser: String,
}

/// What the provider sends back through the browser.
#[derive(Default, Deserialize)]
pub(crate) struct Returned {
    #[serde(default)]
    pub(crate) state: String,
    code: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}

/// A public key with the one algorithm it may be used with.
struct Key {
    id: Option<String>,
    algorithm: Algorithm,
    key: DecodingKey,
}

impl Key {
    /// `None` for a key that signs nothing Zino accepts, above all one with a shared secret.
    fn of(described: &Value) -> Option<Self> {
        let jwk: Jwk = serde_json::from_value(described.clone()).ok()?;
        if !matches!(
            jwk.common.public_key_use,
            None | Some(PublicKeyUse::Signature)
        ) {
            return None;
        }
        let named = jwk.common.key_algorithm;
        let algorithm = match &jwk.algorithm {
            AlgorithmParameters::RSA(key) if key.n.len() >= RSA_LENGTH => match named {
                None | Some(KeyAlgorithm::RS256) => Algorithm::RS256,
                Some(KeyAlgorithm::RS384) => Algorithm::RS384,
                Some(KeyAlgorithm::RS512) => Algorithm::RS512,
                Some(KeyAlgorithm::PS256) => Algorithm::PS256,
                Some(KeyAlgorithm::PS384) => Algorithm::PS384,
                Some(KeyAlgorithm::PS512) => Algorithm::PS512,
                Some(_) => return None,
            },
            AlgorithmParameters::EllipticCurve(key) => match (&key.curve, named) {
                (EllipticCurve::P256, None | Some(KeyAlgorithm::ES256)) => Algorithm::ES256,
                (EllipticCurve::P384, None | Some(KeyAlgorithm::ES384)) => Algorithm::ES384,
                _ => return None,
            },
            AlgorithmParameters::OctetKeyPair(key) => match (&key.curve, named) {
                (EllipticCurve::Ed25519, None | Some(KeyAlgorithm::EdDSA)) => Algorithm::EdDSA,
                _ => return None,
            },
            _ => return None,
        };
        Some(Self {
            key: DecodingKey::from_jwk(&jwk).ok()?,
            id: jwk.common.key_id,
            algorithm,
        })
    }

    fn all(answer: &[u8]) -> Option<Vec<Self>> {
        #[derive(Deserialize)]
        struct Set {
            keys: Vec<Value>,
        }
        let set: Set = serde_json::from_slice(answer).ok()?;
        // One key that Zino does not know must not spoil the others.
        Some(set.keys.iter().filter_map(Self::of).collect())
    }

    /// The claims, if this key signed the token. The token has no say in the algorithm.
    fn verify(&self, token: &str) -> Result<Claims, Fault> {
        let mut only_the_signature = Validation::new(self.algorithm);
        // `oidc::identify` checks the claims and says which one is wrong.
        only_the_signature.required_spec_claims.clear();
        only_the_signature.validate_exp = false;
        only_the_signature.validate_aud = false;
        let verified = decode::<Claims>(token, &self.key, &only_the_signature);
        let verified = verified.map_err(|error| match error.kind() {
            ErrorKind::InvalidAlgorithm => Fault::Algorithm,
            ErrorKind::InvalidSignature => Fault::Signature,
            _ => Fault::Token,
        });
        Ok(verified?.claims)
    }
}

/// The key that the token names. Without a name there may be only one.
fn choose<'a>(keys: &'a [Key], id: Option<&str>) -> Option<&'a Key> {
    match (id, keys) {
        (Some(_), _) => keys.iter().find(|key| key.id.as_deref() == id),
        (None, [only]) => Some(only),
        (None, _) => None,
    }
}

impl SignIns {
    pub fn new(settings: SignIn, transport: impl Transport, credentials: Option<PathBuf>) -> Self {
        let known = |provider| Known {
            provider,
            description: tokio::sync::Mutex::default(),
            keys: tokio::sync::Mutex::default(),
        };
        Self {
            linux_accounts: settings.linux_accounts,
            providers: settings.providers.into_iter().map(known).collect(),
            transport: Box::new(transport),
            credentials,
            pending: Mutex::default(),
            exchanges: Semaphore::new(EXCHANGES),
        }
    }

    pub fn providers(&self) -> impl Iterator<Item = &Provider> {
        self.providers.iter().map(|known| &known.provider)
    }

    fn known(&self, name: &str) -> Option<&Known> {
        self.providers
            .iter()
            .find(|known| known.provider.name == name)
    }

    async fn get(&self, address: &str) -> Result<Vec<u8>, Fault> {
        let request = Request {
            address,
            ..Request::default()
        };
        match self.transport.send(request).await {
            Ok(Answer { status: 200, body }) => Ok(body),
            Ok(Answer { status, .. }) => Err(Fault::Unavailable(format!(
                "it answers with status {status}"
            ))),
            Err(why) => Err(Fault::Unavailable(why.to_string())),
        }
    }

    /// What the provider says about itself, asked again after a while so that an outage shows.
    async fn describe(&self, known: &Known) -> Result<Metadata, Fault> {
        let mut last = known.description.lock().await;
        if let Some((at, found)) = last.as_ref()
            && at.elapsed() < if found.is_ok() { FRESH } else { FAILED }
        {
            return found.clone();
        }
        let issuer = &known.provider.issuer;
        let found = self.get(&Metadata::address(issuer)).await;
        let found = found.and_then(|answer| Metadata::read(issuer, &answer));
        *last = Some((Instant::now(), found.clone()));
        found
    }

    /// Send a browser to the provider, which sends it back to a page below `own`.
    pub(crate) async fn begin(&self, name: &str, own: &str) -> Result<Begun, Fault> {
        let known = self.known(name).ok_or(Fault::State)?;
        // Without its secret the way back would fail after the person has typed a password.
        self.secret(&known.provider)?;
        let metadata = self.describe(known).await?;
        let random = || random_token().map_err(|error| Fault::Unavailable(error.to_string()));
        let (state, nonce, verifier, browser) = (random()?, random()?, random()?, random()?);
        let challenge = oidc::base64url(&Sha256::digest(&verifier));
        let redirect = format!("{own}/login/{name}/callback");
        let bound = [state.as_str(), &nonce, &challenge];
        let address = oidc::ask(&metadata, &known.provider, &redirect, bound);
        let begun = Pending {
            began: Instant::now(),
            provider: name.into(),
            browser: browser.clone(),
            nonce,
            verifier,
            redirect,
            metadata,
        };
        let mut pending = locked(&self.pending);
        pending.retain(|_, one| one.began.elapsed() < PATIENCE);
        if pending.len() >= MOST_PENDING {
            let oldest = pending.iter().min_by_key(|(_, one)| one.began);
            if let Some(oldest) = oldest.map(|(state, _)| state.clone()) {
                pending.remove(&oldest);
            }
        }
        pending.insert(state, begun);
        Ok(Begun { address, browser })
    }

    /// Who comes back from the provider `name`, in the browser with the cookie `browser`.
    pub(crate) async fn finish(
        &self,
        name: &str,
        browser: Option<&str>,
        returned: Returned,
    ) -> Result<Member, Fault> {
        // Whatever follows, nobody can use the same answer again.
        let pending = locked(&self.pending).remove(&returned.state);
        let pending = pending.filter(|one| one.began.elapsed() < PATIENCE);
        let pending = pending.ok_or(Fault::State)?;
        if browser != Some(&pending.browser) {
            return Err(Fault::Browser);
        }
        // Another provider must not get the code of this one.
        if pending.provider != name {
            return Err(Fault::Sender);
        }
        pending.metadata.sent(returned.iss.as_deref())?;
        if let Some(error) = returned.error {
            return Err(Fault::Declined(oidc::code(&error)));
        }
        let code = returned.code.ok_or(Fault::Declined("no code".into()))?;
        let known = self.known(name).ok_or(Fault::State)?;
        let token = {
            let _place = self.exchanges.try_acquire().map_err(|_| Fault::Busy)?;
            self.exchange(&known.provider, &pending, &code).await?
        };
        let claims = self.verify(known, &pending.metadata, &token).await?;
        let provider = &known.provider;
        let identity = oidc::identify(&claims, provider, &pending.nonce, unix_now())?;
        Ok(Member {
            role: oidc::role(&claims, provider)?,
            name: identity.name(),
            source: Source::Provider {
                label: provider.label.clone(),
                identity,
            },
        })
    }

    fn secret(&self, provider: &Provider) -> Result<Wiped, Fault> {
        let name = &provider.credential;
        let missing = |why: &dyn std::fmt::Display| {
            Fault::Unavailable(format!("the credential “{name}” cannot be read: {why}"))
        };
        let directory = self.credentials.as_deref();
        let directory = directory.ok_or_else(|| missing(&"systemd passed none"))?;
        let secret = credential::read(directory, name).map_err(|error| missing(&error))?;
        let secret = std::str::from_utf8(&secret.0).map_err(|_| missing(&"it is no text"))?;
        // As both ways to send it need it.
        Ok(Wiped(oidc::encoded(secret).into_bytes()))
    }

    /// Get the ID token for a code, or the refusal of the provider.
    async fn exchange(
        &self,
        provider: &Provider,
        pending: &Pending,
        code: &str,
    ) -> Result<String, Fault> {
        #[derive(Deserialize)]
        struct Reply {
            id_token: Option<String>,
            error: Option<String>,
        }
        let secret = self.secret(provider)?;
        let secret = std::str::from_utf8(&secret.0).unwrap_or_default();
        let mut body = oidc::form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &pending.redirect),
            ("code_verifier", &pending.verifier),
        ]);
        let client = oidc::encoded(&provider.client_id);
        let user = match pending.metadata.secret_in() {
            SecretIn::Header => Some([client.as_str(), secret]),
            SecretIn::Body => {
                body.reserve_exact(client.len() + secret.len() + 32);
                body.push_str("&client_id=");
                body.push_str(&client);
                body.push_str("&client_secret=");
                body.push_str(secret);
                None
            }
        };
        let body = Wiped(body.into_bytes());
        let request = Request {
            address: &pending.metadata.token_endpoint,
            user,
            body: std::str::from_utf8(&body.0).ok(),
        };
        let answer = self.transport.send(request).await;
        let answer = answer.map_err(|why| Fault::Unavailable(why.to_string()))?;
        let reply = serde_json::from_slice::<Reply>(&answer.body).ok();
        match (answer.status, reply) {
            (200, Some(reply)) => reply.id_token.ok_or(Fault::Token),
            (
                _,
                Some(Reply {
                    error: Some(error), ..
                }),
            ) => Err(Fault::Exchange(oidc::code(&error))),
            (status, _) => Err(Fault::Exchange(format!("status {status}"))),
        }
    }

    async fn verify(
        &self,
        known: &Known,
        metadata: &Metadata,
        token: &str,
    ) -> Result<Claims, Fault> {
        // Fails for `none` and every other unknown algorithm.
        let id = decode_header(token).map_err(|_| Fault::Token)?.kid;
        let mut last = known.keys.lock().await;
        if let Some((read, keys)) = last.as_ref() {
            let age = read.elapsed();
            if age < KEYS
                && let Some(key) = choose(keys, id.as_deref())
            {
                return key.verify(token);
            }
            if age < ROTATION {
                return Err(Fault::Key);
            }
        }
        let keys = Key::all(&self.get(&metadata.jwks_uri).await?);
        let keys = keys.ok_or(Fault::Unavailable("it lists no keys".into()))?;
        let (_, keys) = last.insert((Instant::now(), keys));
        choose(keys, id.as_deref()).ok_or(Fault::Key)?.verify(token)
    }

    /// Try everything about a provider that needs no person, for `zino auth test`.
    pub async fn test(&self, name: &str) -> Vec<(&'static str, Result<String, String>)> {
        let Some(known) = self.known(name) else {
            return Vec::new();
        };
        let text = |fault: Fault| fault.to_string();
        let provider = &known.provider;
        let metadata = match self.describe(known).await {
            Ok(metadata) => metadata,
            Err(fault) => return vec![("Provider", Err(text(fault)))],
        };
        let mut found = vec![("Provider", Ok(provider.issuer.clone()))];
        found.push((
            "PKCE",
            Ok(match metadata.names_pkce() {
                true => "S256".into(),
                false => "sent, but the provider does not say that it checks it".into(),
            }),
        ));
        let keys = self.get(&metadata.jwks_uri).await.map_err(text);
        let keys = keys.and_then(|answer| match Key::all(&answer) {
            Some(keys) if !keys.is_empty() => Ok(format!("{} to check signatures", keys.len())),
            _ => Err("none that Zino can check signatures with".into()),
        });
        found.push(("Keys", keys));
        // A code that never existed: the provider looks at the client first.
        let invented = Pending {
            began: Instant::now(),
            provider: name.into(),
            browser: String::new(),
            nonce: String::new(),
            verifier: "0".repeat(64),
            redirect: "http://127.0.0.1/".into(),
            metadata,
        };
        let secret = match self.exchange(provider, &invented, "zino-test").await {
            Err(Fault::Exchange(code)) if code == "invalid_grant" => Ok("accepted".into()),
            Err(fault) => Err(text(fault)),
            Ok(_) => Err("the provider accepts any code".into()),
        };
        found.push(("Secret", secret));
        found
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Signed once by keys that nobody has any more.
    const MODULUS: &str = "jOANfwMV3jHCcS8aCXg_PiLDOtNTtH6F2VQxFfl7vgxnlsgoCNG5MwEk42jsPXBmWUZlGffAtHKLA9GG6Di9KsdW8HeMC0FdPLjXhAAnyxQzy6BGUWMuPFSYzNNc6Z4anLcvR1H5aNV1bz0hLl7yXjADiHzQQkCgHMaVWg0aO7OvP7C6vLBk_93jvgb7R-MAhPOJIGjKdP_L4MDfgR8t943rgVZBMEU257gmsmMYZdfrd0BzHwkJYt4DAjSu934wYYzQM2MmNoVILaIUmXgRorzXSejmR1J7K8qtTcs7O9eLYgH9FPPGp2J-hlZPqZyyzNyIoLsI8FGjZrXSQhQX4Q";
    const SHORT: &str = "ux8YytCLu15cGXLmKH12hkvwYzpuh8HEcjUb_-toBzChgomvP3sBr6H02MFk1kp8v5O5UVNNfgKV6WTl_Yd-ETId6HkQfbPD8k8xcodv9iZRDX9A-lQK95PIJ3caeKFWr2gzfEs5pKts1ncR_ifzjfVmczMPbgK4Ic65QfajwB0";
    const RS256: &str = "eyJhbGciOiJSUzI1NiIsImtpZCI6ImsifQ.eyJzdWIiOiI3ZjMifQ.IdxQz4pcjoXnDY_IzwOjRuIzV9gmtM80mxGtuXDyUAxdKoFmTYtvTtO3HNsdKH5w5vWKIIDyl6WeakhlPJAmW7yE8IZrDKWKPQh9ZGPb6o1wqp0ydEn0WYVWl9Ht5Polze9HAJRUJwSo-Aorb58I7g_gfCzNOKJBDSSZH-8CzlVRDk5FOaOKqgQQzl4BmhLZFtw04e9Y-mo_4X9pfCISsuAg4y7P0Ie_E6kCk3ciWnxJ9V1y3-BCzebugUypU0ml5HBb1KlQ11oBa1beQtQoPBUEko_26EvguqkkphJ_NzU-zDl1RCfjKCPvrSPa-PP7xJ2Xcc0SDPaZj4Pr44w3zg";
    const PS256: &str = "eyJhbGciOiJQUzI1NiIsImtpZCI6ImsifQ.eyJzdWIiOiI3ZjMifQ.Pzx7gfMijxwFvV26emgJGrvPMvFgdlm7KdzxsSVm2w74AFcyCCY5juG5wz8IBLLNtquntIz-GBmV1zqRZRqVj5BmVsxTbbHyQDYUyf734ZhreA-By_Wkfj9eAHXTX6pciL3kgWq-AcVFUy0kfIQddOk2FwHzQGPfNHgfvUS2vuYNARpp2E_BnNrhTtc_JbgI-xi7Gxz-yrSgcwRQmtVXhWEGIgBLcaZy7zSW0G0W0rVPLwv0Lw0Zox8ZM3GwY2Kf_63wOqr0xls6Th5fsaMId0jguJvIHZ-mCTxxW0ylE07YD1KIlct6pwab-0RnCUFxi98vXEMs7w624RUccX2Mvw";

    fn rsa(modulus: &str, more: Value) -> Option<Key> {
        let mut jwk = json!({"kty": "RSA", "kid": "k", "e": "AQAB", "n": modulus});
        let fields = jwk.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        Key::of(&jwk)
    }

    #[test]
    fn a_key_works_with_its_one_algorithm() {
        let plain = rsa(MODULUS, json!({"use": "sig"})).unwrap();
        assert_eq!(plain.verify(RS256).unwrap()["sub"], "7f3");
        assert_eq!(plain.verify(PS256), Err(Fault::Algorithm));
        let pss = rsa(MODULUS, json!({"alg": "PS256"})).unwrap();
        assert_eq!(pss.verify(PS256).unwrap()["sub"], "7f3");
        assert_eq!(pss.verify(RS256), Err(Fault::Algorithm));
        let altered = RS256.replacen(".Idx", ".Jdx", 1);
        assert_eq!(plain.verify(&altered), Err(Fault::Signature));
        assert_eq!(plain.verify("a.b"), Err(Fault::Token));
    }

    #[test]
    fn a_key_that_should_not_sign_tokens_is_none() {
        // Others could find the private key of one this short.
        assert!(rsa(SHORT, json!({})).is_none());
        for more in [
            json!({"use": "enc"}),
            json!({"alg": "RSA-OAEP"}),
            json!({"alg": "HS256"}),
            json!({"alg": "ES256"}),
            json!({"alg": "none"}),
        ] {
            assert!(rsa(MODULUS, more.clone()).is_none(), "{more}");
        }
        let point = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        for jwk in [
            json!({"kty": "oct", "k": "AAAA"}),
            json!({"kty": "oct", "k": "AAAA", "alg": "RS256"}),
            json!({"kty": "EC", "crv": "P-521", "x": point, "y": point}),
            json!({"kty": "EC", "crv": "P-256", "x": point, "y": point, "alg": "ES384"}),
            json!({"kty": "OKP", "crv": "Ed25519", "x": point, "alg": "HS256"}),
            json!({"kty": "OKP", "crv": "X25519", "x": point}),
            json!({}),
        ] {
            assert!(Key::of(&jwk).is_none(), "{jwk}");
        }
        let curve = json!({"kty": "EC", "crv": "P-256", "x": point, "y": point});
        assert_eq!(Key::of(&curve).unwrap().algorithm, Algorithm::ES256);
    }

    #[test]
    fn a_token_without_the_name_of_a_key_needs_a_single_one() {
        let key = |id: &str| rsa(MODULUS, json!({"kid": id})).unwrap();
        let (one, two) = ([key("a")], [key("a"), key("b")]);
        assert!(choose(&one, None).is_some() && choose(&two, None).is_none());
        assert_eq!(choose(&two, Some("b")).unwrap().id.as_deref(), Some("b"));
        assert!(choose(&one, Some("b")).is_none());
    }
}
