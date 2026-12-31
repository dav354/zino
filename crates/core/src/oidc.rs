//! What OpenID Connect asks of a client, without the network and the signatures (ADR 0009).

use std::fmt::{self, Write};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::accounts::{MAX_ACCOUNT_NAME, Role, valid_account_name};
use crate::config::sign_in::{Provider, valid_address};

/// How far the clocks of both hosts may differ, in seconds.
const TOLERANCE: f64 = 60.0;

/// Why a sign-in failed. The log names the kind, never a part of a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Zino never sent this state, or it was used or is too old.
    State,
    /// Another browser began this sign-in.
    Browser,
    /// The answer comes from another provider than the one that was asked.
    Sender,
    /// The provider refused, with its own code.
    Declined(String),
    /// The provider did not give a token for the code. A wrong PKCE verifier ends here.
    Exchange(String),
    Token,
    Algorithm,
    Key,
    Signature,
    Issuer,
    Audience,
    Nonce,
    Expired,
    Early,
    Subject,
    /// The identity is known, but none of its groups has a role.
    NoRole,
    /// Too many sign-ins at once.
    Busy,
    /// The provider or its settings cannot be used now.
    Unavailable(String),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::State => "state: unknown, used or too old",
            Self::Browser => "state: another browser began this sign-in",
            Self::Sender => "issuer: the answer names another provider",
            Self::Declined(code) => return write!(f, "the provider declined: {code}"),
            Self::Exchange(code) => return write!(f, "the provider refused the code: {code}"),
            Self::Token => "token: missing, malformed or not signed",
            Self::Algorithm => "signature: the token uses an algorithm that does not fit the key",
            Self::Key => "signature: the provider has no such key",
            Self::Signature => "signature: wrong",
            Self::Issuer => "issuer: not the configured one",
            Self::Audience => "audience: the token is for another client",
            Self::Nonce => "nonce: the token belongs to another sign-in",
            Self::Expired => "expiry: the token is too old; compare the clocks of both hosts",
            Self::Early => "time: the token is from the future; compare the clocks of both hosts",
            Self::Subject => "subject: missing or too long",
            Self::NoRole => "none of the groups in the token has a role",
            Self::Busy => "too many sign-ins at once",
            Self::Unavailable(why) => why,
        };
        f.write_str(text)
    }
}

/// A code of the provider for the log. Anything else than a plain word stays out of it.
pub fn code(text: &str) -> String {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte == b'_';
    match (1..=64).contains(&text.len()) && text.bytes().all(plain) {
        true => text.into(),
        false => "without a known reason".into(),
    }
}

/// What a provider says about itself at `/.well-known/openid-configuration`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Metadata {
    issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    code_challenge_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
}

/// Where a client sends its secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretIn {
    Header,
    Body,
}

impl Metadata {
    pub fn address(issuer: &str) -> String {
        let issuer = issuer.trim_end_matches('/');
        format!("{issuer}/.well-known/openid-configuration")
    }

    pub fn read(issuer: &str, answer: &[u8]) -> Result<Self, Fault> {
        let unusable = |why: &str| Fault::Unavailable(why.into());
        let found: Self = serde_json::from_slice(answer)
            .map_err(|_| unusable("the address of the issuer describes no OpenID provider"))?;
        if found.issuer != issuer {
            return Err(unusable(
                "the provider calls itself by another issuer than the configured one",
            ));
        }
        let addresses = [
            &found.authorization_endpoint,
            &found.token_endpoint,
            &found.jwks_uri,
        ];
        if !addresses.into_iter().all(|address| valid_address(address)) {
            return Err(unusable("the provider names an address without HTTPS"));
        }
        Ok(found)
    }

    /// RFC 8414: without a list it is the header.
    pub fn secret_in(&self) -> SecretIn {
        let methods = self.token_endpoint_auth_methods_supported.as_deref();
        let has = |name: &str| methods.is_none_or(|all| all.iter().any(|method| method == name));
        match !has("client_secret_basic") && has("client_secret_post") {
            true => SecretIn::Body,
            false => SecretIn::Header,
        }
    }

    /// Whether the provider says that it checks the PKCE verifier; not all say it.
    pub fn names_pkce(&self) -> bool {
        let methods = self.code_challenge_methods_supported.as_deref();
        methods.is_some_and(|all| all.iter().any(|method| method == "S256"))
    }

    /// RFC 9207: a provider that promises to name itself in its answer has to.
    pub fn sent(&self, issuer: Option<&str>) -> Result<(), Fault> {
        let right = match issuer {
            Some(issuer) => issuer == self.issuer,
            None => !self.authorization_response_iss_parameter_supported,
        };
        right.then_some(()).ok_or(Fault::Sender)
    }
}

/// Encode the parts of a form or a query.
pub fn form(parts: &[(&str, &str)]) -> String {
    let mut form = String::new();
    for (name, value) in parts {
        if !form.is_empty() {
            form.push('&');
        }
        form += name;
        form.push('=');
        form += &encoded(value);
    }
    form
}

pub fn encoded(value: &str) -> String {
    // Growing would leave a copy of a secret behind.
    let text = String::with_capacity(3 * value.len());
    value.bytes().fold(text, |mut text, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            text.push(byte.into());
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
        text
    })
}

/// Base64 for addresses, without padding (RFC 4648, section 5).
pub fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for part in bytes.chunks(3) {
        let bits = part
            .iter()
            .fold(0, |bits, byte| bits << 8 | u32::from(*byte));
        let bits = bits << (8 * (3 - part.len()));
        for place in 0..=part.len() {
            let letter = bits >> (18 - 6 * place) & 63;
            text.push(LETTERS[letter as usize].into());
        }
    }
    text
}

/// The address that a browser opens at the provider.
pub fn ask(
    metadata: &Metadata,
    provider: &Provider,
    redirect: &str,
    [state, nonce, challenge]: [&str; 3],
) -> String {
    let scopes = provider.scopes.join(" ");
    let query = form(&[
        ("response_type", "code"),
        ("client_id", &provider.client_id),
        ("redirect_uri", redirect),
        ("scope", &scopes),
        ("state", state),
        ("nonce", nonce),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ]);
    let address = &metadata.authorization_endpoint;
    let join = if address.contains('?') { '&' } else { '?' };
    format!("{address}{join}{query}")
}

/// Who a provider says it is. Only issuer and subject identify a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub issuer: String,
    pub subject: String,
    /// For the eye only: the person can change it, and two can have the same.
    pub shown: String,
}

impl Identity {
    /// The person in plans, logs and the history. An issuer has no `#`, so no two are the same, and
    /// its `:` keeps it from ever being the name of a Linux account.
    pub fn name(&self) -> String {
        format!("{}#{}", self.issuer, self.subject)
    }
}

/// What the signature already vouches for.
pub type Claims = Map<String, Value>;

/// Whether the token is for this client, this sign-in and this moment, and whose it is.
pub fn identify(
    claims: &Claims,
    provider: &Provider,
    nonce: &str,
    now: u64,
) -> Result<Identity, Fault> {
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    let time = |name: &str| claims.get(name).and_then(Value::as_f64);
    let now = now as f64;
    if text("iss") != Some(&provider.issuer) {
        return Err(Fault::Issuer);
    }
    let own = provider.client_id.as_str();
    let audience = match claims.get("aud") {
        Some(Value::String(one)) => vec![Some(one.as_str())],
        Some(Value::Array(all)) => all.iter().map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    // Of several, only the one that asked may use the token.
    let party = match claims.get("azp") {
        Some(party) => party.as_str() == Some(own),
        None => audience.len() == 1,
    };
    if !audience.contains(&Some(own)) || !party {
        return Err(Fault::Audience);
    }
    if text("nonce") != Some(nonce) {
        return Err(Fault::Nonce);
    }
    if time("exp").is_none_or(|end| end + TOLERANCE <= now) {
        return Err(Fault::Expired);
    }
    let not_before = match claims.contains_key("nbf") {
        true => time("nbf"),
        false => Some(0.0),
    };
    let begins = [time("iat"), not_before];
    if begins
        .iter()
        .any(|begin| begin.is_none_or(|begin| begin - TOLERANCE > now))
    {
        return Err(Fault::Early);
    }
    let subject = text("sub")
        .filter(|subject| !subject.is_empty())
        .ok_or(Fault::Subject)?;
    let shown = ["preferred_username", "name"].into_iter().find_map(text);
    let shown = shown
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(subject);
    let identity = Identity {
        issuer: provider.issuer.clone(),
        subject: subject.into(),
        shown: shown.chars().filter(|c| !c.is_control()).take(64).collect(),
    };
    // The helper takes no longer name.
    match subject.len() <= MAX_ACCOUNT_NAME && valid_account_name(&identity.name()) {
        true => Ok(identity),
        false => Err(Fault::Subject),
    }
}

/// The role of the groups in a token. A claim that is missing or no list of texts has none.
pub fn role(claims: &Claims, provider: &Provider) -> Result<Role, Fault> {
    let groups = claims.get(&provider.groups_claim).and_then(Value::as_array);
    let groups: Option<Vec<_>> = groups
        .map(|all| all.iter().map(Value::as_str))
        .and_then(|all| all.collect());
    let groups = groups.unwrap_or_default();
    let member = |of: &[String]| of.iter().any(|group| groups.contains(&group.as_str()));
    if member(&provider.administrators) {
        Ok(Role::Administrator)
    } else if member(&provider.viewers) {
        Ok(Role::Viewer)
    } else {
        Err(Fault::NoRole)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ISSUER: &str = "https://id.example/realms/home";
    const NOW: u64 = 1_800_000_000;

    fn provider() -> Provider {
        Provider {
            name: "home".into(),
            label: "Home".into(),
            issuer: ISSUER.into(),
            client_id: "zino".into(),
            credential: "oidc".into(),
            scopes: vec!["openid".into(), "groups".into()],
            groups_claim: "groups".into(),
            administrators: vec!["admins".into()],
            viewers: vec!["viewers".into()],
        }
    }

    fn with(change: Value) -> Claims {
        let mut claims = json!({
            "iss": ISSUER, "aud": "zino", "sub": "7f3", "nonce": "n",
            "iat": NOW, "exp": NOW + 300, "groups": ["viewers"],
            "preferred_username": "alice", "email": "admin@example.org",
        });
        let claims = claims.as_object_mut().unwrap();
        for (key, value) in change.as_object().unwrap() {
            // Null takes the claim out.
            match value {
                Value::Null => claims.remove(key),
                value => claims.insert(key.clone(), value.clone()),
            };
        }
        claims.clone()
    }

    fn check(change: Value) -> Result<Identity, Fault> {
        identify(&with(change), &provider(), "n", NOW)
    }

    #[test]
    fn only_issuer_and_subject_identify_a_person() {
        let alice = check(json!({})).unwrap();
        assert_eq!(alice.name(), "https://id.example/realms/home#7f3");
        assert_eq!(alice.shown, "alice");
        let renamed =
            check(json!({"preferred_username": "bob", "email": "b@example.org"})).unwrap();
        assert_eq!(renamed.name(), alice.name());
        let other = check(json!({"sub": "alice"})).unwrap();
        assert_ne!(other.name(), alice.name());
        // Neither a name nor its length can break the log.
        let shown = check(json!({"preferred_username": format!("a\n{}", "b".repeat(99))}));
        assert_eq!(shown.unwrap().shown.len(), 64);
        assert_eq!(
            check(json!({"preferred_username": " "})).unwrap().shown,
            "7f3"
        );
    }

    #[test]
    fn every_claim_has_to_fit() {
        for (change, fault) in [
            (
                json!({"iss": "https://id.example/realms/home/"}),
                Fault::Issuer,
            ),
            (json!({"iss": null}), Fault::Issuer),
            (json!({"aud": "other"}), Fault::Audience),
            (json!({"aud": null}), Fault::Audience),
            (json!({"aud": []}), Fault::Audience),
            (json!({"aud": 7}), Fault::Audience),
            (json!({"aud": ["zino", "other"]}), Fault::Audience),
            (json!({"aud": ["zino", 7]}), Fault::Audience),
            (
                json!({"aud": ["zino", "other"], "azp": "other"}),
                Fault::Audience,
            ),
            (json!({"aud": ["other"], "azp": "zino"}), Fault::Audience),
            (json!({"azp": "other"}), Fault::Audience),
            (json!({"azp": 7}), Fault::Audience),
            (json!({"nonce": "m"}), Fault::Nonce),
            (json!({"nonce": null}), Fault::Nonce),
            (json!({"exp": NOW - 60}), Fault::Expired),
            (json!({"exp": null}), Fault::Expired),
            (json!({"exp": "never"}), Fault::Expired),
            (json!({"iat": NOW + 61}), Fault::Early),
            (json!({"iat": null}), Fault::Early),
            (json!({"nbf": NOW + 61}), Fault::Early),
            (json!({"nbf": "x"}), Fault::Early),
            (json!({"sub": null}), Fault::Subject),
            (json!({"sub": ""}), Fault::Subject),
            (json!({"sub": 7}), Fault::Subject),
            (json!({"sub": "a\nb"}), Fault::Subject),
            (json!({"sub": "a".repeat(MAX_ACCOUNT_NAME)}), Fault::Subject),
        ] {
            assert_eq!(check(change.clone()), Err(fault), "{change}");
        }
        for change in [
            json!({"aud": ["zino"]}),
            json!({"aud": ["zino", "other"], "azp": "zino"}),
            // Clocks that differ a little.
            json!({"exp": NOW - 59}),
            json!({"iat": NOW + 60, "nbf": NOW + 60}),
        ] {
            assert!(check(change.clone()).is_ok(), "{change}");
        }
    }

    #[test]
    fn only_a_list_of_groups_gives_a_role() {
        let role = |groups: Value| role(&with(json!({"groups": groups})), &provider());
        assert_eq!(role(json!(["viewers"])), Ok(Role::Viewer));
        assert_eq!(
            role(json!(["x", "viewers", "admins"])),
            Ok(Role::Administrator)
        );
        for groups in [
            json!(null),
            json!([]),
            json!("admins"),
            json!({"admins": true}),
            json!(["admins", 7]),
            json!([["admins"]]),
            json!(["Admins"]),
            json!(["/admins"]),
            json!(true),
        ] {
            assert_eq!(role(groups.clone()), Err(Fault::NoRole), "{groups}");
        }
    }

    fn metadata(change: Value) -> Result<Metadata, Fault> {
        let mut found = json!({
            "issuer": ISSUER,
            "authorization_endpoint": "https://id.example/auth",
            "token_endpoint": "https://id.example/token",
            "jwks_uri": "https://id.example/certs",
        });
        let fields = found.as_object_mut().unwrap();
        fields.extend(change.as_object().unwrap().clone());
        Metadata::read(ISSUER, found.to_string().as_bytes())
    }

    #[test]
    fn a_provider_describes_itself_and_only_itself() {
        let plain = metadata(json!({})).unwrap();
        assert_eq!(plain.secret_in(), SecretIn::Header);
        assert!(!plain.names_pkce());
        assert_eq!(plain.sent(None), Ok(()));
        assert_eq!(plain.sent(Some(ISSUER)), Ok(()));
        assert_eq!(plain.sent(Some("https://evil.example")), Err(Fault::Sender));
        let post = json!({
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": true,
        });
        let post = metadata(post).unwrap();
        assert_eq!(post.secret_in(), SecretIn::Body);
        assert!(post.names_pkce());
        assert_eq!(post.sent(None), Err(Fault::Sender));
        for wrong in [
            json!({"issuer": "https://evil.example"}),
            json!({"token_endpoint": "http://id.example/token"}),
            json!({"jwks_uri": "file:///etc/passwd"}),
            json!({"authorization_endpoint": "https://id.example/\nurl"}),
        ] {
            assert!(matches!(metadata(wrong), Err(Fault::Unavailable(_))));
        }
        assert!(Metadata::read(ISSUER, b"<html>").is_err());
        let address = Metadata::address("https://id.example/");
        assert_eq!(
            address,
            "https://id.example/.well-known/openid-configuration"
        );
    }

    #[test]
    fn the_question_carries_everything_that_binds_the_answer() {
        let metadata = metadata(json!({})).unwrap();
        let back = "https://nas.example/login/home/callback";
        assert_eq!(
            ask(&metadata, &provider(), back, ["s", "n", "c"]),
            "https://id.example/auth?response_type=code&client_id=zino\
             &redirect_uri=https%3A%2F%2Fnas.example%2Flogin%2Fhome%2Fcallback\
             &scope=openid%20groups&state=s&nonce=n&code_challenge=c&code_challenge_method=S256"
        );
    }

    #[test]
    fn encodings() {
        for (bytes, text) in [
            ("", ""),
            ("f", "Zg"),
            ("fo", "Zm8"),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg"),
        ] {
            assert_eq!(base64url(bytes.as_bytes()), text);
        }
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(form(&[("a", "ä&="), ("b", "~")]), "a=%C3%A4%26%3D&b=~");
        assert_eq!(code("invalid_grant"), "invalid_grant");
        assert_eq!(code("eyJ.token"), "without a known reason");
    }
}
