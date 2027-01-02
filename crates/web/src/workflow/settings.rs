//! What counts of the two files with the settings of Zino (ADR 0052).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::locked;
use crate::session::{Member, Source, hex};
use zino_core::config::{File, HOST_FILE, PERSON_FILE, PersonFile, Problem, Settings};
use zino_core::oidc::Identity;
use zino_core::reason::Reason;
use zino_helper::{self as helper, SettingsOp, SettingsRequest};
use zino_system::people;

/// How long a page waits for the home of a person. Afterwards the last known settings count.
const PATIENCE: Duration = Duration::from_millis(500);
/// A little more than the helper takes for a home that does not answer.
const SAVING: Duration = Duration::from_secs(6);

/// Where the files are.
pub(crate) enum Homes {
    /// The helper opens the home of each person.
    Helper(PathBuf),
    /// Everyone here is the account of this process, with this home.
    Own(PathBuf),
}

/// The settings of a person and what is wrong with them.
pub(crate) struct Known {
    pub(crate) settings: Settings,
    /// What does not count in the file of the host.
    pub(crate) host: Vec<Problem>,
    /// The file of the person, or why it cannot be used.
    pub(crate) person: Result<PersonFile, Reason>,
}

pub(crate) struct Store {
    host: PathBuf,
    homes: Homes,
    /// The files of people without a Linux account, if there is a place for them.
    people: Option<PathBuf>,
    /// What the last page of each person used.
    last: Mutex<HashMap<String, Settings>>,
}

impl Store {
    pub(crate) fn new(host: PathBuf, homes: Homes, people: Option<PathBuf>) -> Self {
        Self {
            host,
            homes,
            people,
            last: Mutex::default(),
        }
    }

    fn host(&self) -> File {
        match zino_system::settings::read_host(&self.host) {
            Ok(found) => File::read_host(&found.text),
            Err(error) => File::unusable(format!("Zino cannot read it: {error}.")),
        }
    }

    /// For the pages without a person.
    pub(crate) fn defaults(&self) -> Settings {
        Settings::merge(&self.host(), &File::default())
    }

    /// Without another reading.
    pub(crate) fn last(&self, person: &Member) -> Settings {
        let last = locked(&self.last).get(&person.name).cloned();
        last.unwrap_or_else(|| self.defaults())
    }

    /// The file with the settings of `person`, for the page.
    pub(crate) fn place(&self, person: &Member) -> String {
        match (&person.source, &self.people) {
            (Source::Provider { identity, .. }, Some(directory)) => {
                directory.join(file_name(identity)).display().to_string()
            }
            _ => format!("~/{PERSON_FILE}"),
        }
    }

    pub(crate) async fn read(&self, person: &Member) -> Known {
        let read = tokio::time::timeout(PATIENCE, self.ask(person, SettingsOp::Read));
        let found = read.await.unwrap_or(Err(Reason::TimedOut));
        self.know(person, found)
    }

    pub(crate) async fn save(&self, person: &Member, op: SettingsOp) -> Result<(), Reason> {
        let saved = tokio::time::timeout(SAVING, self.ask(person, op)).await;
        let saved = saved.unwrap_or(Err(Reason::TimedOut))?;
        self.know(person, Ok(saved));
        Ok(())
    }

    fn know(&self, person: &Member, found: Result<PersonFile, Reason>) -> Known {
        let host = self.host();
        let settings = match &found {
            Ok(own) => {
                let settings = Settings::merge(&host, &own.file);
                locked(&self.last).insert(person.name.clone(), settings.clone());
                settings
            }
            // A helper that starts again must not change how the pages look.
            Err(Reason::TimedOut | Reason::Busy) => self.last(person),
            Err(_) => Settings::merge(&host, &File::default()),
        };
        Known {
            settings,
            host: host.problems,
            person: found,
        }
    }

    async fn ask(&self, person: &Member, op: SettingsOp) -> Result<PersonFile, Reason> {
        match (&person.source, &self.homes) {
            // Their name may be that of a Linux account, whose home is none of their business.
            (Source::Provider { identity, .. }, _) => {
                let directory = self.people.clone().ok_or(Reason::SettingsNotKept)?;
                let name = file_name(identity);
                let work = move || kept(&directory, &name, op);
                let done = tokio::task::spawn_blocking(work).await;
                done.unwrap_or(Err(Reason::SettingsUnreachable))
            }
            (Source::Account, Homes::Helper(socket)) => {
                let request = SettingsRequest::new(&person.name, op);
                let reply = helper::call(socket, &request).await;
                let reply = reply.map_err(|_| Reason::TimedOut)?;
                reply.result?;
                reply.evidence.ok_or(Reason::SettingsUnreachable)
            }
            (Source::Account, Homes::Own(home)) => {
                let home = home.clone();
                let work = move || helper::person_settings(&home, op);
                let done = tokio::task::spawn_blocking(work).await;
                done.unwrap_or(Err(Reason::SettingsUnreachable))
            }
        }
    }
}

/// A name that only this subject of this issuer has. Name and e-mail can change and count nothing.
fn file_name(identity: &Identity) -> String {
    let mut hash = Sha256::new();
    for part in [&identity.issuer, &identity.subject] {
        // Its length in front keeps two pairs from giving the same input.
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    format!("{}.toml", hex(&hash.finalize()))
}

fn kept(directory: &Path, name: &str, op: SettingsOp) -> Result<PersonFile, Reason> {
    let found = match op {
        SettingsOp::Read => people::read(directory, name),
        SettingsOp::Save { seen, change } => {
            people::save(directory, name, seen.as_deref(), &change)
        }
    }?;
    Ok(PersonFile {
        file: File::read(&found.text),
        version: found.version,
    })
}

impl Default for Store {
    /// The place of the host, and no home until `serve` says whose.
    fn default() -> Self {
        Self::new(
            Path::new(HOST_FILE).into(),
            Homes::Own("/nonexistent".into()),
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(issuer: &str, subject: &str, shown: &str) -> String {
        file_name(&Identity {
            issuer: issuer.into(),
            subject: subject.into(),
            shown: shown.into(),
        })
    }

    #[tokio::test]
    async fn without_a_state_directory_the_defaults_of_the_host_count() {
        let identity = Identity {
            issuer: "https://id.example".into(),
            subject: "ada".into(),
            shown: "ada".into(),
        };
        let member = Member {
            name: identity.name(),
            role: zino_core::accounts::Role::Viewer,
            source: Source::Provider {
                label: "Home".into(),
                identity,
            },
        };
        let known = Store::default().read(&member).await;
        assert_eq!(known.person, Err(Reason::SettingsNotKept));
    }

    #[test]
    fn a_file_belongs_to_one_subject_of_one_issuer() {
        let ada = name("https://id.example", "ada", "Ada");
        assert_eq!(ada, name("https://id.example", "ada", "Another"));
        for other in [
            name("https://id.example", "vera", "Ada"),
            name("https://work.example", "ada", "Ada"),
            name("https://id.exampl", "eada", "Ada"),
            name("https://id.exampleada", "", "Ada"),
        ] {
            assert_ne!(ada, other);
        }
        let digits = ada.strip_suffix(".toml").unwrap();
        assert!(digits.len() == 64 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}
