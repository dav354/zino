//! What counts of the two files with the settings of Zino (ADR 0052).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::locked;
use crate::session::{Member, Source};
use zino_core::config::{File, HOST_FILE, PersonFile, Problem, Settings};
use zino_core::reason::Reason;
use zino_helper::{self as helper, SettingsOp, SettingsRequest};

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
    /// What the last page of each person used.
    last: Mutex<HashMap<String, Settings>>,
}

impl Store {
    pub(crate) fn new(host: PathBuf, homes: Homes) -> Self {
        Self {
            host,
            homes,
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
            (Source::Provider { .. }, _) => Err(Reason::SettingsNotKept),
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

impl Default for Store {
    /// The place of the host, and no home until `serve` says whose.
    fn default() -> Self {
        Self::new(
            Path::new(HOST_FILE).into(),
            Homes::Own("/nonexistent".into()),
        )
    }
}
