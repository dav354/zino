//! A provider of identities in memory, which can also lie.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::future::BoxFuture;
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, encode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zino_core::oidc::base64url;
use zino_system::fetch::{Answer, Request, Unanswered};
use zino_system::metrics::unix_now;
use zino_web::oidc::Transport;

pub const SECRET: &str = "open:sesame +&\"";

/// What a person at the provider is and how it answers.
pub struct State {
    pub issuer: &'static str,
    /// Replaces claims of the next tokens; null takes one out.
    pub claims: Value,
    /// Replaces parts of its description.
    pub description: Value,
    /// The number and the name of the key that signs, and of the key that it shows.
    pub signs: (u8, &'static str),
    pub shows: (u8, &'static str),
    /// Changes the finished token.
    pub forge: Option<fn(String) -> String>,
    pub down: bool,
    /// The addresses that were asked.
    pub asked: Vec<String>,
    /// Challenge and nonce by code.
    codes: HashMap<String, [String; 2]>,
}

#[derive(Clone)]
pub struct Provider(Arc<Mutex<State>>);

fn key(number: u8) -> EncodingKey {
    // PKCS #8 around the 32 bytes of an Ed25519 key.
    let mut der = b"\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20".to_vec();
    der.extend([number; 32]);
    EncodingKey::from_ed_der(&der)
}

pub fn public_key(number: u8) -> Vec<u8> {
    let jwk = Jwk::from_encoding_key(&key(number), Algorithm::EdDSA).unwrap();
    let key = DecodingKey::from_jwk(&jwk).unwrap();
    key.try_get_as_bytes().unwrap().to_vec()
}

/// The parts of a query or a form.
pub fn parts(text: &str) -> HashMap<String, String> {
    let query = text.split_once('?').map_or(text, |(_, query)| query);
    let decode = |text: &str| {
        let mut bytes = text.bytes();
        let mut decoded = Vec::new();
        while let Some(byte) = bytes.next() {
            decoded.push(match byte {
                b'%' => {
                    let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
                    u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap()
                }
                byte => byte,
            });
        }
        String::from_utf8(decoded).unwrap()
    };
    let pairs = query.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.into(), decode(value)))
        .collect()
}

impl Provider {
    pub fn new(issuer: &'static str) -> Self {
        Self(Arc::new(Mutex::new(State {
            issuer,
            claims: json!({}),
            description: json!({}),
            signs: (1, "one"),
            shows: (1, "one"),
            forge: None,
            down: false,
            asked: Vec::new(),
            codes: HashMap::new(),
        })))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// What a person does there: take the address that Zino sent them to and return with a query.
    pub fn sign_in(&self, address: &str) -> String {
        let asked = parts(address);
        assert_eq!(asked["response_type"], "code");
        assert_eq!(asked["code_challenge_method"], "S256");
        let code = format!("code-{}", self.state().codes.len());
        let bound = [asked["code_challenge"].clone(), asked["nonce"].clone()];
        self.state().codes.insert(code.clone(), bound);
        format!("code={code}&state={}", asked["state"])
    }

    fn answer(&self, request: &Request<'_>) -> Result<Answer, Unanswered> {
        let mut state = self.state();
        state.asked.push(request.address.into());
        if state.down {
            return Err(Unanswered::Curl(7));
        }
        let answer = |status, body: Value| {
            let body = body.to_string().into_bytes();
            Ok(Answer { status, body })
        };
        let path = request.address.strip_prefix(state.issuer).unwrap();
        let merged = |mut base: Value, change: &Value| {
            let fields = base.as_object_mut().unwrap();
            for (name, value) in change.as_object().unwrap() {
                match value {
                    Value::Null => fields.remove(name),
                    value => fields.insert(name.clone(), value.clone()),
                };
            }
            base
        };
        match (path, request.body) {
            ("/.well-known/openid-configuration", None) => {
                let at = |path: &str| format!("{}{path}", state.issuer);
                let own = json!({
                    "issuer": state.issuer,
                    "authorization_endpoint": at("/auth"),
                    "token_endpoint": at("/token"),
                    "jwks_uri": at("/keys"),
                    "code_challenge_methods_supported": ["S256"],
                });
                answer(200, merged(own, &state.description))
            }
            ("/keys", None) => {
                let mut jwk =
                    Jwk::from_encoding_key(&key(state.shows.0), Algorithm::EdDSA).unwrap();
                jwk.common.key_id = Some(state.shows.1.into());
                let shared = json!({"kty": "oct", "kid": "shared", "k": "AAAA", "alg": "HS256"});
                answer(200, json!({"keys": [shared, {"kty": "new"}, jwk]}))
            }
            ("/token", Some(body)) => {
                let sent = parts(body);
                let in_header = request
                    .user
                    .map(|[id, secret]| [id.to_owned(), secret.to_owned()]);
                let secret = match in_header {
                    Some([id, secret]) => parts(&format!("a={id}&b={secret}")),
                    None => HashMap::from([
                        ("a".into(), sent["client_id"].clone()),
                        ("b".into(), sent["client_secret"].clone()),
                    ]),
                };
                if (secret["a"].as_str(), secret["b"].as_str()) != ("zino", SECRET) {
                    return answer(401, json!({"error": "invalid_client"}));
                }
                // A code counts once.
                let bound = state.codes.remove(&sent["code"]);
                let verifier = base64url(&Sha256::digest(&sent["code_verifier"]));
                let Some([_, nonce]) = bound.filter(|[challenge, _]| *challenge == verifier) else {
                    return answer(400, json!({"error": "invalid_grant"}));
                };
                let now = unix_now();
                let own = json!({
                    "iss": state.issuer, "aud": "zino", "sub": "7f3", "nonce": nonce,
                    "iat": now, "exp": now + 300, "preferred_username": "alice",
                    "email": "shared@example.org", "groups": ["admins"],
                });
                let mut header = Header::new(Algorithm::EdDSA);
                header.kid = Some(state.signs.1.into());
                let claims = merged(own, &state.claims);
                let token = encode(&header, &claims, &key(state.signs.0)).unwrap();
                let token = state.forge.map_or(token.clone(), |forge| forge(token));
                answer(
                    200,
                    json!({"id_token": token, "access_token": "secret-access"}),
                )
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

impl Transport for Provider {
    fn send<'a>(&'a self, request: Request<'a>) -> BoxFuture<'a, Result<Answer, Unanswered>> {
        Box::pin(async move { self.answer(&request) })
    }
}
