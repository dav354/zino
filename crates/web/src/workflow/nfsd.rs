//! Settings of the NFS server through a draft of their own. A review plans the whole draft with
//! the restart that brings it into use.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use super::shares::nfs_server;
use super::{Access, Problem};
use crate::locked;
use crate::preview::{Refused, read_failed, refuse};
use zino_core::query::Runner;
use zino_core::share::{
    self, Configured, Files, NFS_CONF_DIR, NfsServer, NfsSettings, NfsSettingsPlan, NfsVersion,
    OWN_NFS_CONF,
};

/// One setting of the server with a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Threads(u32),
    Version(NfsVersion, bool),
}

impl Setting {
    /// Each setting as `settings` has it, in the order of a page.
    pub(crate) fn all(settings: &NfsSettings) -> Vec<Self> {
        let version = |version| Self::Version(version, settings.versions.contains(&version));
        let versions = NfsVersion::ALL.into_iter().map(version);
        std::iter::once(Self::Threads(settings.threads))
            .chain(versions)
            .collect()
    }

    /// Its name in `nfs.conf`.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Threads(_) => "threads",
            Self::Version(version, _) => version.key(),
        }
    }

    /// The same setting with what a form says.
    pub(crate) fn entered(self, value: &str) -> Self {
        match self {
            // Zero is refused with the range that is possible.
            Self::Threads(_) => Self::Threads(value.trim().parse().unwrap_or(0)),
            Self::Version(version, _) => Self::Version(version, value == "on"),
        }
    }

    fn put(self, settings: &mut NfsSettings) {
        match self {
            Self::Threads(threads) => settings.threads = threads,
            Self::Version(version, true) => _ = settings.versions.insert(version),
            Self::Version(version, false) => _ = settings.versions.remove(&version),
        }
    }
}

/// Wanted settings by their names in `nfs.conf`.
pub(crate) type Changes = BTreeMap<&'static str, Setting>;

/// Wanted settings that nobody applied yet. They end with `serve`.
#[derive(Default)]
pub(crate) struct Draft(Mutex<Changes>);

impl Draft {
    pub(crate) fn len(&self) -> usize {
        locked(&self.0).len()
    }

    pub(crate) fn wanted(&self) -> Changes {
        locked(&self.0).clone()
    }

    pub(crate) fn remove(&self, key: &str) {
        locked(&self.0).remove(key);
    }

    pub(crate) fn clear(&self) {
        locked(&self.0).clear();
    }

    /// Forget what was applied, but not what someone changed again meanwhile.
    pub(crate) fn applied(&self, done: &Changes) {
        locked(&self.0).retain(|key, setting| done.get(key) != Some(setting));
    }
}

/// How the server runs and what its files say.
pub(crate) struct Host {
    pub(crate) server: NfsServer,
    pub(crate) files: Files,
}

impl Host {
    pub(crate) async fn read(runner: &impl Runner, socket: Option<&Path>) -> Result<Self, Access> {
        let server = nfs_server(socket).await?;
        let files = runner.share_files().await;
        Ok(Self { server, files })
    }

    pub(crate) fn configured(&self) -> Configured {
        Configured::read(self.files.nfs_conf.iter().flatten())
    }

    /// What counts after the next restart.
    pub(crate) fn next(&self) -> NfsSettings {
        self.server.settings.clone().with(&self.configured())
    }

    /// The setting with this name as it counts next.
    pub(crate) fn setting(&self, key: &str) -> Option<Setting> {
        let mut all = Setting::all(&self.next()).into_iter();
        all.find(|setting| setting.key() == key)
    }

    fn inspect(&self, wanted: NfsSettings) -> Result<NfsSettingsPlan, share::Refused> {
        NfsSettingsPlan::inspect(&self.files, &self.server.settings, wanted)
    }

    pub(crate) fn plan(&self, wanted: NfsSettings) -> Result<NfsSettingsPlan, Problem> {
        self.inspect(wanted).map_err(refusal)
    }

    /// The settings with every change in `changes`.
    pub(crate) fn with(&self, changes: &Changes) -> NfsSettings {
        let mut settings = self.next();
        for setting in changes.values() {
            setting.put(&mut settings);
        }
        settings
    }

    /// Put one setting into the draft if the whole draft could be applied. One that changes
    /// nothing leaves the draft.
    pub(crate) fn save(&self, draft: &Draft, setting: Setting) -> Result<(), Problem> {
        let mut wanted = draft.wanted();
        wanted.insert(setting.key(), setting);
        match self.inspect(self.with(&wanted)) {
            Ok(_) | Err(share::Refused::Unchanged) => {}
            Err(refused) => return Err(refusal(refused)),
        }
        let same = |settings| Setting::all(settings).contains(&setting);
        if same(&self.server.settings) && same(&self.next()) {
            draft.remove(setting.key());
        } else {
            locked(&draft.0).insert(setting.key(), setting);
        }
        Ok(())
    }
}

fn refusal(refused: share::Refused) -> Problem {
    Problem::Planning(match refused {
        share::Refused::Read(error) => read_failed("the settings of the NFS server", error),
        share::Refused::Foreign => refuse(
            Refused::Conflict,
            format!(
                "{OWN_NFS_CONF} was changed by hand, so Zino leaves it alone. Move its lines to another file in {NFS_CONF_DIR} first. Nothing was planned."
            ),
        ),
        share::Refused::Wanted(why) => {
            refuse(Refused::Invalid, format!("{why} Nothing was planned."))
        }
        share::Refused::Unchanged | share::Refused::NotIncluded => refuse(
            Refused::Invalid,
            "The NFS server already runs like this. Nothing was planned.".into(),
        ),
    })
}
