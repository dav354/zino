//! Verify a password for `serve`, which must not read password hashes (ADR 0049).
//!
//! The request may come from a `serve` that was taken over. It learns no more than a browser: one
//! verdict at a time, and after the same time for every refusal.

use std::time::Duration;

use tokio::sync::{Mutex, oneshot};
use tokio::time::Instant;

use super::socket::printable;
use super::{Listen, Payload, Reason, Response, Root, SignInRequest};
use zino_core::accounts::{Person, Role};
use zino_core::change::Passphrase;
use zino_system::accounts;
use zino_system::pam::{self, LoginError};

/// Every refusal takes this long, whatever its reason.
const DENIAL: Duration = Duration::from_secs(2);

/// An account of this host and what it may do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub uid: u32,
    /// As the host spells it.
    pub name: String,
    pub role: Option<Role>,
}

/// Answer one attempt, with a label for the log that never repeats what was typed.
pub(super) async fn check(
    root: &impl Root,
    listen: &Listen,
    checking: &Mutex<()>,
    request: SignInRequest,
) -> (Response, String) {
    let mut label = "op=sign_in".to_owned();
    if !listen.sign_in {
        return (Response::refused(Reason::NotAllowed), label);
    }
    if !request.well_formed() {
        return (Response::refused(Reason::BadRequest), label);
    }
    // Waiting here would let attempts use up the connections that storage requests need.
    let Ok(_turn) = checking.try_lock() else {
        return (Response::refused(Reason::Busy), label);
    };
    let answer = Instant::now() + DENIAL;
    let SignInRequest { user, password, .. } = request;
    let found = root.account(user).await;
    if let Some(found) = &found {
        label += &format!(" person={}", printable(&found.name));
    }
    // PAM may count failures, so accounts that cannot sign in here never reach it.
    let person = found
        .filter(|found| found.uid != listen.operator)
        .and_then(|Found { name, role, .. }| Some(Person { name, role: role? }));
    let verified = match &person {
        Some(person) => root.verify(person.name.clone(), password).await,
        None => Err(LoginError::Rejected),
    };
    match (person, verified) {
        (Some(person), Ok(())) => {
            label += match person.role {
                Role::Administrator => " role=administrator",
                Role::Viewer => " role=viewer",
            };
            (Response::done(Payload::Person(person)), label)
        }
        (_, refused) => {
            // Only the log tells a broken PAM from a wrong password: it shows that the account counts.
            if let Err(LoginError::Unavailable(code)) = refused {
                label += &format!(" pam_unavailable={code}");
            }
            tokio::time::sleep_until(answer).await;
            (Response::refused(Reason::SignInRefused), label)
        }
    }
}

/// Look up `name` and its groups as they are now.
pub(super) async fn account(name: String) -> Option<Found> {
    let found = apart(move || {
        let entry = accounts::named(&name)?;
        Some(Found {
            role: entry.role(),
            uid: entry.account.uid,
            name: entry.account.name,
        })
    });
    found.await.flatten()
}

pub(super) async fn verify(name: String, password: Passphrase) -> Result<(), LoginError> {
    apart(move || pam::verify(&name, (&password).into()))
        .await
        .unwrap_or(Err(LoginError::Unavailable(-1)))
}

/// Run `work` in a thread of its own. A module that hangs must not keep the helper from stopping,
/// as a thread of the runtime would.
pub(super) async fn apart<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (done, result) = oneshot::channel();
    std::thread::Builder::new()
        .name("sign-in".into())
        .spawn(move || {
            let _ = done.send(work());
        })
        .ok()?;
    result.await.ok()
}
