//! The settings of a person, read and written with the rights of that person (ADR 0052).
//!
//! `serve` names the person. One that was taken over can therefore change these settings of any
//! account that may sign in, and nothing else in its home.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use super::{Listen, Payload, Peer, Reason, Response, Root, SettingsOp, SettingsRequest};
use super::{files, sign_in};
use zino_core::config::{File, PersonFile};
use zino_system::accounts;
use zino_system::settings::{self, Refused};

/// A home on a server that is gone answers never.
const PATIENCE: Duration = Duration::from_secs(5);

/// The accounts whose home a thread works on. One that hangs keeps only its own person waiting.
static WORKING: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

struct Turn(u32);

impl Turn {
    fn take(uid: u32) -> Option<Self> {
        let mut working = WORKING.lock().unwrap_or_else(PoisonError::into_inner);
        // Not `then_some`: dropping the unused turn would wait for this lock forever.
        working.insert(uid).then(|| Self(uid))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut working = WORKING.lock().unwrap_or_else(PoisonError::into_inner);
        working.remove(&self.0);
    }
}

pub(super) async fn answer(
    root: &impl Root,
    listen: &Listen,
    request: SettingsRequest,
) -> Response {
    // Without the service, `serve` runs as the person and needs nobody for this.
    if !listen.sign_in {
        return Response::refused(Reason::NotAllowed);
    }
    if listen.read_only && matches!(request.op, SettingsOp::Save { .. }) {
        return Response::refused(Reason::ReadOnly);
    }
    let found = root.account(request.person.clone()).await;
    let found = found.filter(|found| found.uid != listen.operator && found.role.is_some());
    let Some(found) = found else {
        return Response::refused(Reason::NotAllowed);
    };
    let settings = root.person_settings(found.name, request.op).await;
    Response::of(settings.map(Payload::Settings))
}

/// Look up the account again, for its home and its groups, and work as it.
pub(super) async fn of(name: String, op: SettingsOp) -> Result<PersonFile, Reason> {
    let work = sign_in::apart(move || {
        let entry = accounts::named(&name).ok_or(Reason::SettingsUnreachable)?;
        let _turn = Turn::take(entry.account.uid).ok_or(Reason::Busy)?;
        let peer = Peer {
            uid: entry.account.uid,
            gid: entry.group,
            groups: entry.groups(),
        };
        let done = files::as_peer(&peer, || Ok(person_settings(&entry.home, op)));
        done.unwrap_or(Err(Reason::SettingsUnreachable))
    });
    match tokio::time::timeout(PATIENCE, work).await {
        Ok(done) => done.unwrap_or(Err(Reason::SettingsUnreachable)),
        Err(_) => Err(Reason::TimedOut),
    }
}

/// Read or change the file below `home` with the rights of this thread.
pub fn person_settings(home: &Path, op: SettingsOp) -> Result<PersonFile, Reason> {
    let found = match op {
        SettingsOp::Read => settings::read(&settings::person_file(home)).map_err(Refused::Io),
        SettingsOp::Save { seen, change } => settings::save(home, seen.as_deref(), &change),
    };
    let found = found.map_err(|refused| match refused {
        Refused::Changed => Reason::Stale,
        Refused::File(_) => Reason::SettingsUnclear,
        Refused::Io(_) => Reason::SettingsUnreachable,
    })?;
    Ok(PersonFile {
        file: File::read(&found.text),
        version: found.version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_thread_for_each_person() {
        let first = Turn::take(4_000_001);
        assert!(first.is_some() && Turn::take(4_000_002).is_some());
        assert!(Turn::take(4_000_001).is_none());
        drop(first);
        assert!(Turn::take(4_000_001).is_some());
    }
}
