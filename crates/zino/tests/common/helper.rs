//! A fake root for the write helper and scratch directories for its socket.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

use super::exports::Exports;
use super::module::Module;
use super::samba::{INCLUDING, Samba};
use super::selftests::SelfTests;
use super::snapshots::Snapshots;
use super::timers::{Outcome, Timers};
use super::{ok, stage};
use zino_core::acl::Permissions;
use zino_core::change::{Owner, Passphrase};
use zino_core::config::PersonFile;
use zino_core::dataset::{FileFacts, RestoreInput};
use zino_core::native::{NativeText, Wrote};
use zino_core::parameter::ModuleFiles;
use zino_core::query::{Query, Run};
use zino_core::reason::Reason;
use zino_core::schedule::selftest::{Host, UnitFile};
use zino_core::share::{Files, NfsServer, OWN_NFS_CONF};
use zino_core::upgrade;
use zino_core::zpool::ReadError;
use zino_helper::{
    self as helper, Before, Found, Grant, Grants, Listen, Mounted, Payload, Peer, Places,
    Publication, Root, Scope, SettingsOp, Writing,
};
use zino_system::host::Secret;
use zino_system::own::TimerFiles;
use zino_system::pam::LoginError;

type Gate = (oneshot::Sender<()>, oneshot::Receiver<()>);

/// How one `zfs` command of a longer sequence ends.
pub struct Step {
    pub ok: bool,
    /// What root reads from then on.
    pub readings: Vec<(Query, Run)>,
    /// Something else that happens while the command runs.
    pub meanwhile: Option<Box<dyn FnOnce() + Send>>,
}

/// Answers status from a list of guest stages, one per call, and records every command.
pub struct Fake {
    /// Where the homes of the accounts are, if they are mounted.
    pub homes: Option<Scratch>,
    pub statuses: Mutex<Vec<Run>>,
    pub commands: Mutex<Vec<Vec<String>>>,
    pub command: Run,
    /// What a failed command writes to its standard error, unless it reads a secret.
    pub said: Mutex<Option<NativeText>>,
    /// Root readings other than status; unscripted ones are unavailable.
    pub readings: Mutex<HashMap<Query, Run>>,
    /// Readings that replace the above once a native command ran.
    pub after_zfs: Mutex<HashMap<Query, Run>>,
    /// One entry per `zfs` command; without one, `command` decides.
    pub steps: Mutex<VecDeque<Step>>,
    /// The passphrase each `zfs` command received.
    pub secrets: Mutex<Vec<Option<Passphrase>>>,
    pub max_recordsize: Option<u64>,
    /// How long each root reading takes.
    pub read_time: Duration,
    pub restore_facts: Mutex<Result<FileFacts, Reason>>,
    pub restore_error: Mutex<Option<Reason>>,
    pub restore_gate: Mutex<Option<Gate>>,
    pub published: Arc<AtomicU32>,
    /// For each look at a file, whether the peer has to be able to write there.
    pub restorers: Mutex<Vec<bool>>,
    pub exports: Mutex<Exports>,
    /// Holds the next loading of the exports until the sender sends.
    pub exports_gate: Mutex<Option<Gate>>,
    pub samba: Mutex<Samba>,
    /// The top directory of every dataset.
    pub top: Mutex<Permissions>,
    /// What the directories at a new mountpoint allow.
    pub mountpoint: Mutex<Result<(), Reason>>,
    /// What someone else makes of it right after the next reading.
    pub next_top: Mutex<Option<Permissions>>,
    /// The accounts whose password PAM was asked about.
    pub verified: Mutex<Vec<String>>,
    pub verify_time: Duration,
    pub module: Mutex<Option<Module>>,
    pub timers: Mutex<Option<Timers>>,
    pub self_tests: Mutex<SelfTests>,
    pub snapshots: Mutex<Option<Snapshots>>,
    pub features: Mutex<upgrade::Host>,
}

impl Fake {
    pub fn new(statuses: &[&str]) -> Self {
        Self::with(statuses.iter().map(|s| stage(s)).collect())
    }

    /// Answer status with these readings in turn, then repeat the last.
    pub fn with(statuses: Vec<Run>) -> Self {
        Self {
            homes: None,
            statuses: Mutex::new(statuses.into_iter().rev().collect()),
            commands: Mutex::new(Vec::new()),
            command: ok(b""),
            said: Mutex::default(),
            readings: Mutex::new(HashMap::new()),
            after_zfs: Mutex::new(HashMap::new()),
            steps: Mutex::new(VecDeque::new()),
            secrets: Mutex::new(Vec::new()),
            // The guest read 16 MiB.
            max_recordsize: Some(16 << 20),
            read_time: Duration::ZERO,
            restore_facts: Mutex::new(Err(Reason::UnsafeFile)),
            restore_error: Mutex::new(None),
            restore_gate: Mutex::new(None),
            published: Arc::new(AtomicU32::new(0)),
            restorers: Mutex::default(),
            exports: Mutex::new(Exports::new(&[])),
            exports_gate: Mutex::new(None),
            samba: Mutex::new(Samba::new(INCLUDING)),
            top: Mutex::new(Permissions::plain(Owner {
                uid: 0,
                gid: 0,
                mode: 0o755,
            })),
            mountpoint: Mutex::new(Ok(())),
            next_top: Mutex::new(None),
            verified: Mutex::default(),
            verify_time: Duration::ZERO,
            module: Mutex::default(),
            timers: Mutex::default(),
            self_tests: Mutex::default(),
            snapshots: Mutex::default(),
            features: Mutex::default(),
        }
    }

    /// Root sees the two-pool Debian inventory.
    pub fn inventory(statuses: &[&str]) -> Self {
        let fake = Self::new(statuses);
        let guest = super::guest();
        for query in [
            Query::PoolList,
            Query::DatasetList,
            Query::DatasetProperties,
            Query::PoolFeatures,
        ] {
            fake.set(query.clone(), guest.replies[&query].clone());
        }
        // The trimmed feature fixture omits Zstandard; tank had it enabled in the dataset probe.
        fake.edit(Query::PoolFeatures, |doc| {
            doc["pools"]["tank"]["properties"]["feature@zstd_compress"] =
                serde_json::json!({"value": "enabled", "source": {"type": "LOCAL", "data": "-"}});
        });
        fake.set(
            Query::Settable,
            settable(&guest.replies[&Query::DatasetProperties]),
        );
        fake
    }

    pub fn set(&self, query: Query, run: Run) {
        self.readings.lock().unwrap().insert(query, run);
    }

    /// Edit the JSON a root reading returns from now on.
    pub fn edit(&self, query: Query, edit: impl FnOnce(&mut serde_json::Value)) {
        let mut readings = self.readings.lock().unwrap();
        let Some(Run::Success { stdout, .. }) = readings.get_mut(&query) else {
            panic!("{query:?} has no successful reading")
        };
        let mut doc = serde_json::from_slice(stdout).unwrap();
        edit(&mut doc);
        *stdout = serde_json::to_vec(&doc).unwrap();
    }

    /// Every native write reports failure.
    pub fn failing(mut self) -> Self {
        self.command = Run::Error(zino_core::zpool::ReadError::CommandFailed);
        self
    }

    /// A command that also says why.
    pub fn saying(self, text: &str) -> Self {
        *self.said.lock().unwrap() = NativeText::read(text.as_bytes(), false);
        self
    }

    fn wrote(&self, ok: bool) -> Wrote {
        match ok {
            true => Ok(()),
            false => Err(self.said.lock().unwrap().clone()),
        }
    }

    pub fn max_recordsize(mut self, bytes: Option<u64>) -> Self {
        self.max_recordsize = bytes;
        self
    }

    pub fn reading(&self, query: &Query) -> Run {
        self.readings.lock().unwrap()[query].clone()
    }

    /// What `query` reads once a `zfs` command ran.
    pub fn after(&self, query: Query, run: Run) {
        self.after_zfs.lock().unwrap().insert(query, run);
    }

    pub fn after_all(&self, readings: impl IntoIterator<Item = (Query, Run)>) {
        self.after_zfs.lock().unwrap().extend(readings);
    }

    pub fn commands(&self) -> Vec<Vec<String>> {
        self.commands.lock().unwrap().clone()
    }
}

impl Root for Fake {
    async fn status(&self) -> Run {
        let mut statuses = self.statuses.lock().unwrap();
        if statuses.len() > 1 {
            statuses.pop().unwrap()
        } else {
            statuses[0].clone()
        }
    }

    async fn zpool(&self, args: Vec<String>, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(args);
        // A command that fails can have done a part.
        let after = std::mem::take(&mut *self.after_zfs.lock().unwrap());
        self.readings.lock().unwrap().extend(after);
        self.wrote(matches!(self.command, Run::Success { .. }))
    }

    async fn zfs(&self, args: Vec<String>, secret: Secret<'_, Passphrase>, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(args);
        self.secrets.lock().unwrap().push(secret.given().cloned());
        let wrote = |ok| match secret {
            Secret::Nothing => self.wrote(ok),
            _ => self.wrote(ok).map_err(|_| None),
        };
        if let Some(timers) = &mut *self.timers.lock().unwrap() {
            return wrote(timers.run(self.commands.lock().unwrap().last().unwrap()));
        }
        let after = std::mem::take(&mut *self.after_zfs.lock().unwrap());
        self.readings.lock().unwrap().extend(after);
        if let Some(step) = self.steps.lock().unwrap().pop_front() {
            self.readings.lock().unwrap().extend(step.readings);
            if let Some(meanwhile) = step.meanwhile {
                meanwhile();
            }
            return wrote(step.ok);
        }
        wrote(matches!(self.command, Run::Success { .. }))
    }

    async fn schedule_files(&self) -> zino_core::schedule::Files {
        Timers::files()
    }

    fn timer_files(&self) -> std::io::Result<TimerFiles> {
        match self.timers.lock().unwrap().as_ref() {
            Some(timers) => timers.units.files(),
            None => self.self_tests.lock().unwrap().timer_files(),
        }
    }

    async fn self_tests(&self, _: Vec<String>) -> Host {
        self.self_tests.lock().unwrap().host()
    }

    async fn replace_unit(&self, unit: &'static UnitFile, text: Option<&'static str>) -> bool {
        match self.snapshots.lock().unwrap().as_mut() {
            Some(snapshots) => snapshots.replace_unit(unit.name, text),
            None => self.self_tests.lock().unwrap().replace(unit.name, text),
        }
    }

    async fn snapshots(&self) -> zino_core::schedule::snapshots::Host {
        let snapshots = self.snapshots.lock().unwrap();
        let host = snapshots.as_ref().map(Snapshots::host);
        host.unwrap_or_else(zino_core::schedule::snapshots::Host::empty)
    }

    async fn try_policies(&self, text: String) -> bool {
        self.snapshots
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .accept(text)
    }

    async fn replace_policies(&self, text: Option<String>) -> bool {
        self.snapshots
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .replace(text)
    }

    async fn systemctl(&self, args: Vec<String>, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(args.clone());
        if let Some(snapshots) = self.snapshots.lock().unwrap().as_mut() {
            return self.wrote(snapshots.run(&args));
        }
        if self.timers.lock().unwrap().is_none() {
            let ok = self.self_tests.lock().unwrap().run(&args).unwrap();
            return self.wrote(ok);
        }
        let (late, worked) = {
            let mut timers = self.timers.lock().unwrap();
            let timers = timers.as_mut().unwrap();
            let late = timers.outcomes.front() == Some(&Outcome::Late);
            (late, timers.run(&args))
        };
        if late {
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(20)).await;
            tokio::time::resume();
        }
        self.wrote(worked)
    }

    async fn share_files(&self) -> Files {
        let mut files = self.exports.lock().unwrap().files.clone();
        files.own_shares = Ok(self.samba.lock().unwrap().own.clone().unwrap_or_default());
        files
    }

    async fn replace_exports(&self, text: Option<String>) -> bool {
        self.commands.lock().unwrap().push(vec!["replace".into()]);
        self.exports.lock().unwrap().replace(text)
    }

    async fn load_exports(&self, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(vec!["load".into()]);
        let gate = self.exports_gate.lock().unwrap().take();
        if let Some((loading, resume)) = gate {
            let _ = loading.send(());
            let _ = resume.await;
        }
        self.wrote(self.exports.lock().unwrap().load())
    }

    async fn restart_nfs(&self, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(vec!["restart".into()]);
        self.wrote(self.exports.lock().unwrap().restart())
    }

    async fn nfs_server(&self) -> Result<NfsServer, ReadError> {
        match &self.exports.lock().unwrap() {
            exports if exports.files.nfsd_runs => Ok(exports.server.clone()),
            _ => Err(ReadError::InvalidOutput),
        }
    }

    async fn replace_nfs_conf(&self, text: Option<String>) -> bool {
        self.commands.lock().unwrap().push(vec!["configure".into()]);
        self.exports.lock().unwrap().configure(OWN_NFS_CONF, text)
    }

    async fn try_shares(&self, text: String) -> Result<String, ReadError> {
        self.commands.lock().unwrap().push(vec!["try".into()]);
        let tried = self.samba.lock().unwrap().with(&text);
        tried.ok_or(ReadError::CommandFailed)
    }

    async fn replace_shares(&self, text: Option<String>) -> bool {
        self.commands.lock().unwrap().push(vec!["replace".into()]);
        self.samba.lock().unwrap().replace(text)
    }

    async fn load_shares(&self, closing: Vec<String>, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(vec!["load".into()]);
        self.wrote(self.samba.lock().unwrap().load(closing))
    }

    async fn smbpasswd(
        &self,
        args: Vec<String>,
        secret: Secret<'_, Passphrase>,
        _: &Writing,
    ) -> Wrote {
        self.commands.lock().unwrap().push(args.clone());
        let secret = secret.given();
        let wrote = self.wrote(self.samba.lock().unwrap().smbpasswd(&args, secret));
        wrote.map_err(|said| said.filter(|_| secret.is_none()))
    }

    async fn change_people(&self, program: &'static str, args: Vec<String>, _: &Writing) -> Wrote {
        self.commands.lock().unwrap().push(args.clone());
        if !matches!(self.command, Run::Success { .. }) {
            return self.wrote(false);
        }
        let text = |query| match self.reading(&query) {
            Run::Success { stdout, .. } => String::from_utf8(stdout).unwrap(),
            other => panic!("{other:?}"),
        };
        let (users, groups) = (text(Query::Users), text(Query::Groups));
        let (users, groups) = super::people::change(&users, &groups, program, &args);
        self.set(Query::Users, super::ok(users.as_bytes()));
        self.set(Query::Groups, super::ok(groups.as_bytes()));
        let after = std::mem::take(&mut *self.after_zfs.lock().unwrap());
        self.readings.lock().unwrap().extend(after);
        Ok(())
    }

    fn module_places(&self) -> Result<Places, Reason> {
        match &*self.module.lock().unwrap() {
            Some(module) => module.places(),
            None => Err(Reason::StatusFailed),
        }
    }

    async fn module_files(&self) -> ModuleFiles {
        let module = self.module.lock().unwrap();
        module.as_ref().map(Module::files).unwrap_or_default()
    }

    async fn features(&self) -> upgrade::Host {
        self.features.lock().unwrap().clone()
    }

    async fn write_parameter(
        &self,
        places: &Places,
        name: String,
        value: String,
        _: &Writing,
    ) -> bool {
        let command = vec!["set".into(), name.clone(), value.clone()];
        self.commands.lock().unwrap().push(command);
        let wait = self
            .module
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .late
            .remove(&name);
        tokio::time::sleep(wait.unwrap_or_default()).await;
        let mut module = self.module.lock().unwrap();
        module.as_mut().unwrap().set(places, &name, &value)
    }

    async fn check_mountpoint(&self, _: String) -> Result<(), Reason> {
        *self.mountpoint.lock().unwrap()
    }

    async fn permissions(&self, _: Mounted) -> Result<Permissions, Reason> {
        let mut top = self.top.lock().unwrap();
        let next = self.next_top.lock().unwrap().take();
        let next = next.unwrap_or_else(|| top.clone());
        Ok(std::mem::replace(&mut *top, next))
    }

    async fn set_permissions(
        &self,
        place: Mounted,
        before: Before,
        after: Permissions,
    ) -> Result<(), Reason> {
        let command = vec!["own".into(), place.dataset, place.at];
        self.commands.lock().unwrap().push(command);
        let mut top = self.top.lock().unwrap();
        if !before.is(&top) {
            return Err(Reason::Stale);
        }
        *top = after;
        Ok(())
    }

    async fn smart(&self, _: String) -> Run {
        Run::Error(zino_core::zpool::ReadError::Unavailable)
    }

    async fn inspect_file(
        &self,
        _: RestoreInput,
        _: String,
        peer: Option<Peer>,
    ) -> Result<FileFacts, Reason> {
        self.restorers.lock().unwrap().push(peer.is_some());
        self.restore_facts.lock().unwrap().clone()
    }

    async fn stage_file(
        &self,
        _: RestoreInput,
        _: String,
        expected: FileFacts,
        deadline: Instant,
        peer: Option<Peer>,
    ) -> Result<Publication, Reason> {
        self.restorers.lock().unwrap().push(peer.is_some());
        if let Some(reason) = *self.restore_error.lock().unwrap() {
            return Err(reason);
        }
        if self.restore_facts.lock().unwrap().as_ref() != Ok(&expected) {
            return Err(Reason::Stale);
        }
        let gate = self.restore_gate.lock().unwrap().take();
        if let Some((staging, resume)) = gate {
            staging.send(()).map_err(|_| Reason::RestoreFailed)?;
            resume.await.map_err(|_| Reason::RestoreFailed)?;
        }
        let published = self.published.clone();
        Ok(Publication::new(move |connected| {
            if !connected() || Instant::now() >= deadline {
                return Err(Reason::RestoreTimeout);
            }
            published.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }))
    }

    async fn max_recordsize(&self) -> Option<u64> {
        self.max_recordsize
    }

    async fn account(&self, name: String) -> Option<Found> {
        super::people::account(&name)
    }

    async fn person_settings(&self, name: String, op: SettingsOp) -> Result<PersonFile, Reason> {
        let homes = self.homes.as_ref().ok_or(Reason::SettingsUnreachable)?;
        helper::person_settings(&homes.0.join(name), op)
    }

    async fn verify(&self, name: String, password: Passphrase) -> Result<(), LoginError> {
        self.verified.lock().unwrap().push(name.clone());
        tokio::time::sleep(self.verify_time).await;
        super::people::verify(&name, &password)
    }

    async fn read(&self, query: Query) -> Run {
        tokio::time::sleep(self.read_time).await;
        if let (Query::ParameterMeanings | Query::ParameterOptions, Some(module)) =
            (&query, &*self.module.lock().unwrap())
        {
            return module.read(&query);
        }
        if let Some(run) = super::timers::calendar(&query) {
            return run;
        }
        if query == Query::SnapshotUnits {
            let snapshots = self.snapshots.lock().unwrap();
            return ok(snapshots.clone().unwrap_or_default().units().as_bytes());
        }
        if let Query::SelfTestUnits(timers) = &query {
            let shown = self.self_tests.lock().unwrap().units(timers);
            return ok(shown.as_bytes());
        }
        if let Some(run) = self
            .timers
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|t| t.read(&query))
        {
            return ok(run.as_bytes());
        }
        if query == Query::Samba {
            return self.samba.lock().unwrap().read();
        }
        if query == Query::SmbAccounts {
            return self.samba.lock().unwrap().listed();
        }
        if query == Query::SmbMinimum {
            return self.samba.lock().unwrap().minimum();
        }
        if let Query::NfsSetting(key) = query {
            return self.exports.lock().unwrap().setting(key);
        }
        let readings = self.readings.lock().unwrap();
        let one = match &query {
            Query::SettableOf(name) => Some((Query::Settable, name)),
            Query::Dataset(name) => Some((Query::DatasetList, name)),
            _ => None,
        };
        if let Some((all, name)) = one
            && let Some(all) = readings.get(&all)
        {
            return super::nas::documents::only(all.clone(), name);
        }
        readings
            .get(&query)
            .cloned()
            .unwrap_or(Run::Error(zino_core::zpool::ReadError::Unavailable))
    }
}

/// The inventory's properties as the settable query reports them, with the
/// defaults and `-` values the dataset probe observed for each type.
pub fn settable(properties: &Run) -> Run {
    let Run::Success { stdout, .. } = properties else {
        panic!("no property reading")
    };
    let mut doc: serde_json::Value = serde_json::from_slice(stdout).unwrap();
    let property = |value: &str, source: &str| serde_json::json!({"value": value, "source": {"type": source, "data": "-"}});
    for record in doc["datasets"].as_object_mut().unwrap().values_mut() {
        let volume = record["type"] == "VOLUME";
        let props = record["properties"].as_object_mut().unwrap();
        props.remove("encryption");
        props.remove("keystatus");
        let (atime, recordsize) = if volume {
            (property("-", "NONE"), property("-", "NONE"))
        } else {
            (property("on", "DEFAULT"), property("131072", "DEFAULT"))
        };
        props.insert("atime".into(), atime);
        props.insert("recordsize".into(), recordsize);
        props.insert("sync".into(), property("standard", "DEFAULT"));
        props.insert("reservation".into(), property("0", "DEFAULT"));
    }
    ok(&serde_json::to_vec(&doc).unwrap())
}

/// A snapshot listing in the captured Debian shape, all created at the same second.
pub fn listing(names: &[&str]) -> Run {
    let probe = super::dataset_probe("depth-one");
    let mut doc: serde_json::Value =
        serde_json::from_str(probe["stdout"].as_str().unwrap()).unwrap();
    let template = doc["datasets"]["tank/media@daily"].clone();
    let mut records = serde_json::Map::new();
    for (i, full) in names.iter().enumerate() {
        let (dataset, name) = full.split_once('@').unwrap();
        let mut record = template.clone();
        record["name"] = serde_json::json!(full);
        record["dataset"] = serde_json::json!(dataset);
        record["snapshot_name"] = serde_json::json!(name);
        record["pool"] = serde_json::json!(dataset.split('/').next().unwrap());
        record["properties"]["guid"]["value"] = serde_json::json!((1000 + i).to_string());
        records.insert((*full).to_owned(), record);
    }
    doc["datasets"] = serde_json::Value::Object(records);
    Run::Success {
        stdout: serde_json::to_vec(&doc).unwrap(),
        stderr: if names.is_empty() {
            b"no datasets available\n".to_vec()
        } else {
            Vec::new()
        },
    }
}

/// A fresh directory for one socket test, removed afterwards.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zino-helper-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    pub fn listen(&self, operator: u32) -> Listen {
        let owner = std::fs::metadata(&self.0).unwrap().uid();
        Listen {
            socket: self.0.join("run").join(format!("{operator}.sock")),
            operator,
            directory_owner: owner,
            read_only: false,
            grants: Grants::default(),
            sign_in: false,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A directory this process creates carries its UID.
pub fn own_uid() -> u32 {
    let scratch = Scratch::new();
    std::fs::metadata(&scratch.0).unwrap().uid()
}

/// A dependency reading in the shape the lifecycle probe captured: the dataset first, then snapshots.
pub fn dependencies(
    dataset: &str,
    guid: &str,
    origin: &str,
    snapshots: &[(&str, &str, u64)],
) -> Run {
    let probe = super::lifecycle_probe("clones-root");
    let mut doc: serde_json::Value =
        serde_json::from_str(probe["stdout"].as_str().unwrap()).unwrap();
    let property =
        |value: &str| serde_json::json!({"value": value, "source": {"type": "NONE", "data": "-"}});
    let mut own = doc["datasets"]["tank/media/check"].clone();
    own["name"] = serde_json::json!(dataset);
    own["pool"] = serde_json::json!(dataset.split('/').next().unwrap());
    let props = own["properties"].as_object_mut().unwrap();
    for (key, value) in [
        ("guid", guid),
        ("origin", origin),
        ("clones", "-"),
        ("userrefs", "-"),
        ("usedbysnapshots", "4096"),
        ("usedbydataset", "8192"),
        ("usedbychildren", "32768"),
        ("usedbyrefreservation", "4096"),
        ("encryptionroot", "-"),
    ] {
        props.insert(key.into(), property(value));
    }
    let template = doc["datasets"]["tank/media/docs@b"].clone();
    let mut records = serde_json::Map::new();
    records.insert(dataset.into(), own);
    for (i, (name, clones, holds)) in snapshots.iter().enumerate() {
        let mut record = template.clone();
        record["name"] = serde_json::json!(name);
        record["pool"] = serde_json::json!(dataset.split('/').next().unwrap());
        record["dataset"] = serde_json::json!(dataset);
        record["snapshot_name"] = serde_json::json!(name.split_once('@').unwrap().1);
        let props = record["properties"].as_object_mut().unwrap();
        for (key, value) in [
            ("guid", (5000 + i).to_string()),
            ("origin", "-".into()),
            ("clones", (*clones).into()),
            ("userrefs", holds.to_string()),
            ("usedbysnapshots", "-".into()),
            ("encryptionroot", "-".into()),
        ] {
            props.insert(key.into(), property(&value));
        }
        records.insert((*name).into(), record);
    }
    doc["datasets"] = serde_json::Value::Object(records);
    super::ok(&serde_json::to_vec(&doc).unwrap())
}

/// The grant for `tank/media` in the Debian inventory.
pub fn media() -> Grant {
    Grant {
        name: "tank/media".into(),
        pool_guid: "6087070891990499838".into(),
        guid: "11342623268545973122".into(),
    }
}

/// The grant for the whole `tank` pool in the Debian inventory.
pub fn whole_tank() -> Grant {
    Grant {
        name: "tank".into(),
        pool_guid: "6087070891990499838".into(),
        guid: "802567820450114399".into(),
    }
}

/// Replace one property's value and source in a `zfs get` document.
pub fn set_source(
    doc: &mut serde_json::Value,
    dataset: &str,
    key: &str,
    value: &str,
    source: &str,
    data: &str,
) {
    doc["datasets"][dataset]["properties"][key] =
        serde_json::json!({"value": value, "source": {"type": source, "data": data}});
}

/// The encryption root in [`key_reading`].
pub const ENCRYPTED: &str = "tank/media/photos";

pub fn key_query() -> Query {
    Query::Keys("tank".into())
}

/// Encryption properties of `tank`, where only [`ENCRYPTED`] is an encryption root and is locked.
pub fn key_reading(root: &Fake, location: &str, canmount: &str) -> serde_json::Value {
    let Run::Success { stdout, .. } = root.reading(&Query::DatasetList) else {
        panic!("expected a listing")
    };
    let mut reading: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    reading["output_version"]["command"] = serde_json::json!("zfs get");
    let records = reading["datasets"].as_object_mut().unwrap();
    records.retain(|_, record| record["pool"] == "tank");
    for (name, record) in records {
        let volume = record["type"] == "VOLUME";
        let root = name == ENCRYPTED;
        let props = record["properties"].as_object_mut().unwrap();
        for (key, value) in [
            ("encryptionroot", if root { ENCRYPTED } else { "-" }),
            ("keystatus", if root { "unavailable" } else { "-" }),
            ("keyformat", if root { "passphrase" } else { "none" }),
            ("keylocation", if root { location } else { "none" }),
            ("mounted", if volume { "-" } else { "no" }),
            ("canmount", if volume { "-" } else { canmount }),
            ("sharenfs", if volume { "-" } else { "off" }),
            ("sharesmb", if volume { "-" } else { "off" }),
        ] {
            props.insert(
                key.into(),
                serde_json::json!({"value": value, "source": {"type": "NONE", "data": "-"}}),
            );
        }
    }
    reading
}

/// A request to change the key of [`ENCRYPTED`] as `reading` shows it, without a passphrase.
pub fn key_request(reading: &serde_json::Value, action: &str) -> serde_json::Value {
    let datasets = reading["datasets"].as_object().unwrap();
    let of = |name: &str, key: &str| {
        let value = &datasets[name]["properties"][key]["value"];
        value.as_str().unwrap().to_owned()
    };
    let mount = |name: &str| {
        serde_json::json!({
            "mounted": of(name, "mounted") == "yes",
            "mountpoint": of(name, "mountpoint"),
            "canmount": of(name, "canmount"),
            "shared": of(name, "sharenfs") != "off",
        })
    };
    let member = |name: &&String| *name != ENCRYPTED && of(name, "encryptionroot") == ENCRYPTED;
    let members = datasets.keys().filter(member).map(|name| {
        let guid: u64 = of(name, "guid").parse().unwrap();
        serde_json::json!({"name": name, "guid": guid, "mount": mount(name)})
    });
    let members: Vec<_> = members.collect();
    let value = |key: &str| of(ENCRYPTED, key);
    serde_json::json!({
        "version": 2,
        "grant": media(),
        "op": {"key": {"plan": {
            "name": ENCRYPTED,
            "action": action,
            "before": {
                "guid": value("guid").parse::<u64>().unwrap(),
                "root": value("encryptionroot"),
                "format": value("keyformat"),
                "location": value("keylocation"),
                "status": value("keystatus"),
                "mount": mount(ENCRYPTED),
            },
            "members": members,
        }}},
    })
}

/// Another filesystem that uses the key of [`ENCRYPTED`].
pub fn key_member(
    reading: &mut serde_json::Value,
    name: &str,
    guid: &str,
    [mountpoint, canmount, sharenfs]: [&str; 3],
) {
    let mut record = reading["datasets"][ENCRYPTED].clone();
    record["name"] = name.into();
    for (key, value) in [
        ("guid", guid),
        ("mountpoint", mountpoint),
        ("canmount", canmount),
        ("sharenfs", sharenfs),
        ("mounted", "no"),
    ] {
        record["properties"][key]["value"] = value.into();
    }
    reading["datasets"][name] = record;
}

/// Add a passphrase to a [`key_request`] the way `serve` sends it.
pub fn set_passphrase(request: &mut serde_json::Value, text: &str) {
    let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
    request["op"]["key"]["passphrase_hex"] = hex.into();
}

/// The grant set a helper holds: none, or one dataset subtree.
/// The answer to `scope` while every one of these can be used.
pub fn usable(grants: &[Grant]) -> Payload {
    Payload::Scope(Scope {
        grants: grants.to_vec(),
        unavailable: BTreeMap::new(),
    })
}

pub fn granted(grant: Option<&Grant>) -> Grants {
    grant.map_or_else(Grants::default, |grant| Grants::dataset(grant.clone()))
}
