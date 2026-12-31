//! A NAS in memory: it answers the fixed queries as OpenZFS would and obeys the native commands.
//!
//! Browser and workspace tests put it below the real `serve` and the real
//! helper socket, so only OpenZFS itself is replaced. It never reads the host.

mod datasets;
pub mod documents;
mod drives;
mod metrics;
mod module;
mod pools;
mod schedules;
mod seed;
mod shares;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use super::exports::Exports;
use super::module::Module;
use super::people;
use super::samba::Samba;
use super::selftests::SelfTests;
use super::snapshots::Snapshots;
use metrics::smart;
use seed::seed;
use zino_core::acl::{Acl, Permissions};
use zino_core::change::{Passphrase, Setting};
use zino_core::config::PersonFile;
use zino_core::dataset::{FileFacts, RestoreInput};
use zino_core::native::{NativeText, Wrote};
use zino_core::parameter::ModuleFiles;
use zino_core::query::{Query, Run, Runner};
use zino_core::reason::Reason;
use zino_core::schedule::selftest::{Host, UnitFile};
use zino_core::schedule::snapshots::UNITS;
use zino_core::schedule::timer::Own;
use zino_core::share::{Files, NfsServer, OWN_NFS_CONF, Servers};
use zino_core::upgrade;
use zino_core::zpool::ReadError;
use zino_helper::{
    self as helper, Before, FileCommand, FilesFailed, Found, Grants, Listen, Mounted, Peer, Places,
    Publication, Root, Running, SettingsOp, Writing,
};
use zino_system::accounts::Account;
use zino_system::host::Secret;
use zino_system::own::TimerFiles;
use zino_system::pam::LoginError;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, Verifier, router};

/// The subtree the tests let the helper change.
pub const GRANT: &str = "demo-media";

const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;
const MIB: u64 = 1 << 20;

pub struct Nas {
    state: Mutex<State>,
    /// How often the slow query was asked.
    slow: AtomicUsize,
    /// How often a disk was read.
    smart: AtomicUsize,
    started: Instant,
    /// Held work on files that may end, and that has ended.
    may_end: Semaphore,
    has_ended: Semaphore,
    /// The pools of [`drives`] go away as soon as Zino has seen them.
    lost: bool,
    /// In real files, made when something first reads them.
    module: OnceLock<Mutex<Module>>,
    /// Where the accounts have their homes, once it is opened.
    homes: OnceLock<PathBuf>,
}

struct State {
    datasets: BTreeMap<String, Entry>,
    /// The next GUID and transaction group.
    next: u64,
    scrubs: BTreeMap<&'static str, Scrub>,
    trouble: Trouble,
    /// Whether the pools of [`drives`] are there too.
    drives: bool,
    /// Whether one disk of `ids` no longer answers.
    dead: bool,
    /// The features of `demo-media` that are disabled.
    lacks: Vec<String>,
    /// The dataset that is mounted at `/boot`.
    boot: Option<&'static str>,
    /// Timers that `systemctl` switched on or off since the start.
    timers: BTreeMap<String, bool>,
    self_tests: SelfTests,
    snapshots: Snapshots,
    exports: Exports,
    samba: Samba,
    /// `/etc/passwd` and `/etc/group`.
    people: (String, String),
    /// Every `zfs` command and every work on files, in order.
    ran: Vec<String>,
}

/// What goes wrong on request.
#[derive(Default)]
pub struct Trouble {
    /// Commands that fail, by their beginning.
    pub commands: Vec<String>,
    /// What a failed command writes to its standard error, unless it reads a secret.
    pub said: Option<NativeText>,
    /// How often a filesystem is still in use when it should be unmounted.
    pub busy: u32,
    /// The top directory of a new filesystem, if it is not the usual one.
    pub top: Option<Permissions>,
    /// Why nothing can be mounted at a new path.
    pub mountpoint: Option<Reason>,
    /// How work on files ends.
    pub files: Option<Reason>,
    /// How long each of them takes.
    pub time: Duration,
    /// How long it takes to rename a dataset.
    pub rename: Duration,
    /// Each of them ends only with [`Nas::finish`] or when it is stopped.
    pub held: bool,
    /// The pools know the feature for it and have not used it yet.
    pub physical_rewrite: bool,
    /// Queries without an answer.
    pub silent: Vec<Query>,
    /// One that takes this long.
    pub slow: Option<(Query, Duration)>,
    /// After how many features an upgrade ends with an error.
    pub upgrade: Option<usize>,
    /// `demo-media` lost its devices and waits for them.
    pub suspended: bool,
    /// Neither Samba nor the NFS server is installed.
    pub no_servers: bool,
}

/// The last scrub of a pool. A running one advances with real time.
struct Scrub {
    state: &'static str,
    started: u64,
    ended: u64,
    paused: u64,
    done: u64,
    since: Instant,
}

struct Entry {
    guid: u64,
    /// Space of the live data alone; children and snapshots are added on reading.
    referenced: u64,
    /// The size of a volume; `None` for a filesystem.
    volume: Option<u64>,
    block_size: Option<u64>,
    mountpoint: Option<String>,
    unmounted: bool,
    /// Until it is mounted again.
    read_only: bool,
    /// Set at creation or with `zfs set`, beyond what Zino offers to change.
    other: BTreeMap<String, String>,
    local: BTreeMap<Setting, String>,
    /// Set on an encryption root: whether its key is loaded.
    key: Option<bool>,
    origin: Option<String>,
    top: Permissions,
    snapshots: BTreeMap<String, Snapshot>,
    /// The transaction of the snapshot whose files it has again.
    rolled_back: Option<u64>,
}

struct Snapshot {
    guid: u64,
    txg: u64,
    created: u64,
    used: u64,
    holds: u64,
}

impl State {
    /// How a command ended that did its work or not.
    fn wrote(&self, done: bool) -> Wrote {
        match done {
            true => Ok(()),
            false => Err(self.trouble.said.clone()),
        }
    }
}

impl Runner for Nas {
    async fn run(&self, query: Query) -> Run {
        let slow = self.state().trouble.slow.clone();
        if let Some((_, time)) = slow.filter(|(slow, _)| *slow == query) {
            self.slow.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(time).await;
        }
        let state = self.state();
        match state.trouble.silent.contains(&query) {
            true => Run::Error(ReadError::CommandFailed),
            false if query == Query::ParameterOptions => module::options(&self.module()),
            false => state.answer(&query),
        }
    }

    async fn schedule_files(&self) -> zino_core::schedule::Files {
        schedules::files()
    }

    async fn timer_file(&self, timer: String) -> Result<Own, ReadError> {
        let files = self.state().self_tests.units.files();
        let own = files.and_then(|files| files.read(&timer));
        own.map_err(|_| ReadError::Unavailable)
    }

    async fn self_tests(&self, _: Vec<String>) -> Host {
        self.state().self_tests.host()
    }

    async fn snapshots(&self) -> zino_core::schedule::snapshots::Host {
        self.state().snapshots.host()
    }

    async fn timer_used(&self, timer: String) -> Result<Option<u64>, ReadError> {
        Ok(schedules::used(&timer))
    }

    async fn module_files(&self) -> ModuleFiles {
        module::files(&self.module())
    }

    fn servers(&self) -> Servers {
        let there = !self.state().trouble.no_servers;
        Servers {
            smb: there,
            nfs: there,
        }
    }

    fn max_recordsize(&self) -> Option<u64> {
        Some(16 << 20)
    }

    async fn share_files(&self) -> Files {
        let state = self.state();
        let own_shares = state.samba.own.clone().unwrap_or_default();
        Files {
            own_shares: Ok(own_shares),
            ..state.exports.files.clone()
        }
    }

    async fn features(&self) -> upgrade::Host {
        self.state().host_features()
    }

    async fn permissions(&self, path: String) -> Result<Permissions, ReadError> {
        self.state()
            .permissions(&path)
            .ok_or(ReadError::Unavailable)
    }
}

impl Root for Nas {
    async fn status(&self) -> Run {
        self.state().status()
    }

    async fn zpool(&self, args: Vec<String>, _: &Writing) -> Wrote {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let mut state = self.state();
        let done = state.zpool(&args);
        state.wrote(done)
    }

    async fn zfs(&self, args: Vec<String>, secret: Secret<'_, Passphrase>, _: &Writing) -> Wrote {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let done = {
            let mut state = self.state();
            let done = state.zfs(&args);
            state.wrote(done)
        };
        if args[0] == "rename" {
            let time = self.state().trouble.rename;
            tokio::time::sleep(time).await;
        }
        match secret {
            Secret::Nothing => done,
            _ => done.map_err(|_| None),
        }
    }

    async fn read(&self, query: Query) -> Run {
        match query {
            Query::ParameterOptions => module::options(&self.module()),
            query => self.state().answer(&query),
        }
    }

    async fn schedule_files(&self) -> zino_core::schedule::Files {
        schedules::files()
    }

    fn timer_files(&self) -> std::io::Result<TimerFiles> {
        self.state().self_tests.timer_files()
    }

    async fn self_tests(&self, _: Vec<String>) -> Host {
        self.state().self_tests.host()
    }

    async fn replace_unit(&self, unit: &'static UnitFile, text: Option<&'static str>) -> bool {
        match UNITS.iter().any(|own| own.name == unit.name) {
            true => self.state().snapshots.replace_unit(unit.name, text),
            false => self.state().self_tests.replace(unit.name, text),
        }
    }

    async fn snapshots(&self) -> zino_core::schedule::snapshots::Host {
        self.state().snapshots.host()
    }

    async fn try_policies(&self, text: String) -> bool {
        self.state().snapshots.accept(text)
    }

    async fn replace_policies(&self, text: Option<String>) -> bool {
        let mut state = self.state();
        state.snapshots.changed = Some(pools::now());
        state.snapshots.replace(text)
    }

    async fn systemctl(&self, args: Vec<String>, _: &Writing) -> Wrote {
        let mut state = self.state();
        let line = args.join(" ");
        let fails = state.trouble.commands.iter().any(|c| line.starts_with(c));
        state.ran.push(line);
        if fails {
            return state.wrote(false);
        }
        let ours = args
            .last()
            .is_some_and(|unit| unit.starts_with("zino-snapshots."));
        if ours || args[0] == "daemon-reload" {
            let done = state.snapshots.run(&args);
            if ours {
                return state.wrote(done);
            }
        }
        let done = state.self_tests.run(&args);
        match args[0].as_str() {
            _ if done.is_some() => {}
            verb => {
                state.timers.insert(args[3].clone(), verb == "enable");
            }
        }
        state.wrote(done.unwrap_or(true))
    }

    async fn share_files(&self) -> Files {
        Runner::share_files(self).await
    }

    async fn replace_exports(&self, text: Option<String>) -> bool {
        self.state().exports.replace(text)
    }

    async fn load_exports(&self, _: &Writing) -> Wrote {
        let mut state = self.state();
        let done = state.exports.load();
        state.wrote(done)
    }

    async fn restart_nfs(&self, _: &Writing) -> Wrote {
        let mut state = self.state();
        let done = state.exports.restart();
        state.wrote(done)
    }

    async fn nfs_server(&self) -> Result<NfsServer, ReadError> {
        Ok(self.state().exports.server.clone())
    }

    async fn replace_nfs_conf(&self, text: Option<String>) -> bool {
        self.state().exports.configure(OWN_NFS_CONF, text)
    }

    async fn try_shares(&self, text: String) -> Result<String, ReadError> {
        self.state()
            .samba
            .with(&text)
            .ok_or(ReadError::CommandFailed)
    }

    async fn replace_shares(&self, text: Option<String>) -> bool {
        self.state().samba.replace(text)
    }

    async fn load_shares(&self, closing: Vec<String>, _: &Writing) -> Wrote {
        let mut state = self.state();
        let done = state.samba.load(closing);
        state.wrote(done)
    }

    async fn smbpasswd(
        &self,
        args: Vec<String>,
        secret: Secret<'_, Passphrase>,
        _: &Writing,
    ) -> Wrote {
        let mut state = self.state();
        let secret = secret.given();
        let done = state.samba.smbpasswd(&args, secret);
        let wrote = state.wrote(done);
        wrote.map_err(|said| said.filter(|_| secret.is_none()))
    }

    async fn change_people(&self, program: &'static str, args: Vec<String>, _: &Writing) -> Wrote {
        let mut state = self.state();
        let line = format!("{program} {}", args.join(" "));
        if state.trouble.commands.iter().any(|c| line.starts_with(c)) {
            return state.wrote(false);
        }
        let (users, groups) = &state.people;
        state.people = people::change(users, groups, program, &args);
        Ok(())
    }

    /// Every snapshot holds one file, `taxes.ods`, at its top.
    async fn inspect_file(
        &self,
        input: RestoreInput,
        _: String,
        _: Option<Peer>,
    ) -> Result<FileFacts, Reason> {
        let found = (input.path == "taxes.ods").then_some(FileFacts {
            bytes: 48_213,
            uid: 1000,
            gid: 1000,
            mode: 0o644,
            mtime: 1_797_500_000,
            mtime_ns: 0,
            inode: 9,
            directory_dev: 44,
            directory_inode: 12,
        });
        found.ok_or(Reason::SourceMissing)
    }

    async fn stage_file(
        &self,
        _: RestoreInput,
        _: String,
        _: FileFacts,
        _: Instant,
        _: Option<Peer>,
    ) -> Result<Publication, Reason> {
        Ok(Publication::new(|_| Ok(())))
    }

    async fn check_mountpoint(&self, _: String) -> Result<(), Reason> {
        self.state().trouble.mountpoint.map_or(Ok(()), Err)
    }

    async fn permissions(&self, place: Mounted) -> Result<Permissions, Reason> {
        let found = self.state().permissions(&place.at);
        found.ok_or(Reason::UnsafeFile)
    }

    async fn set_permissions(
        &self,
        place: Mounted,
        before: Before,
        after: Permissions,
    ) -> Result<(), Reason> {
        let mut state = self.state();
        let entry = state.datasets.get_mut(&place.dataset).unwrap();
        if !before.is(&entry.top) {
            return Err(Reason::Stale);
        }
        entry.top = after;
        Ok(())
    }

    fn private_directory(&self, job: u64) -> Result<String, Reason> {
        Ok(format!("/run/zino/copy/{job}"))
    }

    async fn on_files(
        &self,
        command: FileCommand,
        source: &Mounted,
        job: &Running,
    ) -> Result<(), FilesFailed> {
        let (time, held, result) = {
            let mut state = self.state();
            state.ran.push(match &command {
                FileCommand::Rewrite { physical: true } => format!("rewrite -P {}", source.at),
                FileCommand::Rewrite { physical: false } => format!("rewrite {}", source.at),
                FileCommand::Permissions(_) => format!("permissions {}", source.at),
                FileCommand::Copy(to) => format!("copy {} {}", source.at, to.dataset),
                FileCommand::Compare(to) => format!("compare {} {}", source.at, to.dataset),
            });
            if let FileCommand::Copy(to) = &command {
                let bytes = state.datasets[&source.dataset].referenced;
                state.datasets.get_mut(&to.dataset).unwrap().referenced = bytes;
            }
            let trouble = &state.trouble;
            let failed = trouble.files.map(|reason| FilesFailed {
                reason,
                native: trouble.said.clone(),
            });
            (trouble.time, trouble.held, failed.map_or(Ok(()), Err))
        };
        let end = Instant::now() + time;
        let taken = |semaphore: &Semaphore| semaphore.try_acquire().map(|one| one.forget()).is_ok();
        while !job.stopped() && (Instant::now() < end || held && !taken(&self.may_end)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.has_ended.add_permits(1);
        result
    }

    async fn smart(&self, path: String) -> Run {
        self.smart.fetch_add(1, Ordering::Relaxed);
        let read = smart(&path);
        match self.state().self_tests.bad_logs.contains(&path) {
            true => metrics::with_failed_test(read),
            false => read,
        }
    }

    fn module_places(&self) -> Result<Places, Reason> {
        self.module().places()
    }

    async fn module_files(&self) -> ModuleFiles {
        module::files(&self.module())
    }

    async fn features(&self) -> upgrade::Host {
        self.state().host_features()
    }

    async fn write_parameter(
        &self,
        places: &Places,
        name: String,
        value: String,
        _: &Writing,
    ) -> bool {
        self.module().set(places, &name, &value)
    }

    async fn max_recordsize(&self) -> Option<u64> {
        Some(16 << 20)
    }

    async fn account(&self, name: String) -> Option<Found> {
        people::account(&name)
    }

    async fn person_settings(&self, name: String, op: SettingsOp) -> Result<PersonFile, Reason> {
        let homes = self.homes.get().ok_or(Reason::SettingsUnreachable)?;
        helper::person_settings(&homes.join(name), op)
    }

    async fn verify(&self, name: String, password: Passphrase) -> Result<(), LoginError> {
        people::verify(&name, &password)
    }
}

/// `serve` on `port` with a helper for [`GRANT`], whose socket lies in the new directory `dir`.
pub async fn open(verifier: impl Verifier, dir: &Path, port: u16) -> axum::Router {
    open_with(Arc::new(Nas::default()), verifier, dir, port).await
}

/// Like [`open`] with a NAS the test keeps.
pub async fn open_with(
    nas: Arc<Nas>,
    verifier: impl Verifier,
    dir: &Path,
    port: u16,
) -> axum::Router {
    start(nas, verifier, dir, port, false, |_| {}).await
}

/// Like the installed service, whose helper verifies the accounts of [`people`]. `prepare` adds
/// other ways to sign in.
pub async fn open_service<V: Verifier>(
    nas: Arc<Nas>,
    verifier: V,
    dir: &Path,
    port: u16,
    prepare: impl FnOnce(&App<Arc<Nas>, V>),
) -> axum::Router {
    start(nas, verifier, dir, port, true, prepare).await
}

async fn start<V: Verifier>(
    nas: Arc<Nas>,
    verifier: V,
    dir: &Path,
    port: u16,
    service: bool,
    prepare: impl FnOnce(&App<Arc<Nas>, V>),
) -> axum::Router {
    std::fs::create_dir(dir).unwrap();
    let (uid, _) = zino_system::host::ids();
    let grant = helper::resolve(&*nas, GRANT).await.unwrap();
    let listen = Listen {
        socket: dir.join("run").join("helper.sock"),
        operator: uid,
        directory_owner: uid,
        read_only: false,
        grants: Grants::dataset(grant)
            .with_shares(true)
            .with_smb_users(true)
            .with_people(true)
            .with_schedules(true)
            .with_upgrades(&[GRANT.to_owned()])
            .with_parameters(true),
        sign_in: service,
    };
    let account = Account {
        uid,
        name: "alice".into(),
    };
    let reader = nas.clone();
    let app = App::with_reader(nas.clone(), verifier, account, port, IDLE, LIFETIME, reader);
    app.enable_writes(listen.socket.clone());
    if service {
        app.sign_in_through(listen.socket.clone());
    }
    let homes = dir.join("homes");
    for person in ["alice", "ada", "vera"] {
        std::fs::create_dir_all(homes.join(person)).unwrap();
    }
    let _ = nas.homes.set(homes.clone());
    let own = (!service).then(|| homes.join("alice"));
    app.configure(dir.join("host.toml"), own, Some(dir.join("people")));
    prepare(&app);
    if nas.lost {
        app.look().await;
        nas.pull_out_drives();
    }
    tokio::spawn(app.clone().measure());
    let socket = helper::bind(&listen).unwrap();
    tokio::spawn(async move {
        helper::serve(&*nas, &listen, socket, std::future::pending(), |_| {}).await;
    });
    router(app)
}

impl Nas {
    pub fn module(&self) -> MutexGuard<'_, Module> {
        let module = self.module.get_or_init(|| Mutex::new(module::module()));
        module.lock().unwrap()
    }

    /// With two more pools: `ids` and `rack`.
    pub fn with_drives() -> Self {
        let nas = Self::default();
        nas.state().drives = true;
        nas
    }

    /// The same two were here before and are missing now.
    pub fn with_lost_drives() -> Self {
        Self {
            lost: true,
            ..Self::with_drives()
        }
    }

    /// The same two arrive while Zino runs.
    pub fn plug_in_drives(&self) {
        self.state().drives = true;
    }

    /// They are exported, or their case has no power.
    pub fn pull_out_drives(&self) {
        self.state().drives = false;
    }

    /// The disk `sdax` of the pool `ids` fails, or comes back.
    pub fn kill_disk(&self, dead: bool) {
        self.state().dead = dead;
    }

    /// Someone enables a feature of `demo-media` in a shell.
    pub fn enable_feature(&self, name: &str) {
        self.state().lacks.retain(|lacks| lacks != name);
    }

    /// The host starts from this dataset.
    pub fn boots_from(&self, dataset: &'static str) {
        self.state().boot = Some(dataset);
    }

    pub fn smart_reads(&self) -> usize {
        self.smart.load(Ordering::Relaxed)
    }

    pub fn snapshots<T>(&self, work: impl FnOnce(&mut Snapshots) -> T) -> T {
        work(&mut self.state().snapshots)
    }

    pub fn self_tests<T>(&self, work: impl FnOnce(&mut SelfTests) -> T) -> T {
        work(&mut self.state().self_tests)
    }

    pub fn trouble(&self, trouble: Trouble) {
        self.state().trouble = trouble;
    }

    /// Let held work on files end, and wait until the job has gone on.
    pub async fn finish(&self) {
        self.may_end.add_permits(1);
        self.has_ended.acquire().await.unwrap().forget();
    }

    /// Let this query fail from now on.
    pub fn silence(&self, query: Query) {
        self.state().trouble.silent.push(query);
    }

    pub fn ran(&self) -> Vec<String> {
        self.state().ran.clone()
    }

    /// Change the NAS as another terminal would.
    pub fn by_hand(&self, command: &str) -> bool {
        let args: Vec<_> = command.split(' ').collect();
        self.state().zfs(&args)
    }

    /// A snapshot from `ago` seconds before now, with user holds.
    pub fn old_snapshot(&self, dataset: &str, name: &str, ago: u64, holds: u64) {
        let mut state = self.state();
        state.snap(dataset, name, pools::now() - ago, 0);
        let entry = state.datasets.get_mut(dataset).unwrap();
        entry.snapshots.get_mut(name).unwrap().holds = holds;
    }

    /// Look at the NFS server, or change it as another terminal would.
    pub fn exports<T>(&self, with: impl FnOnce(&mut Exports) -> T) -> T {
        with(&mut self.state().exports)
    }

    /// Give the top directory of `dataset` an ACL.
    pub fn set_acl(&self, dataset: &str, acl: Acl) {
        self.state().datasets.get_mut(dataset).unwrap().top.acl = Some(acl);
    }

    pub fn set_top(&self, dataset: &str, top: Permissions) {
        self.state().datasets.get_mut(dataset).unwrap().top = top;
    }

    /// The contents of `/etc/passwd` and `/etc/group`.
    pub fn people(&self) -> (String, String) {
        self.state().people.clone()
    }

    /// Someone else runs a native command for accounts.
    pub fn change_people(&self, program: &str, args: &[&str]) {
        let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut state = self.state();
        let (users, groups) = &state.people;
        state.people = people::change(users, groups, program, &args);
    }

    pub fn slow_asked(&self) -> usize {
        self.slow.load(Ordering::Relaxed)
    }

    /// Zino's drop-in for a timer.
    pub fn own_timer(&self, timer: &str) -> std::path::PathBuf {
        self.state().self_tests.units.own(timer)
    }

    /// Like [`Nas::exports`] for Samba.
    pub fn samba<T>(&self, with: impl FnOnce(&mut Samba) -> T) -> T {
        with(&mut self.state().samba)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Default for Nas {
    fn default() -> Self {
        let mut state = State {
            datasets: BTreeMap::new(),
            next: 4000,
            // Long enough to see it at work in a browser.
            trouble: Trouble {
                time: Duration::from_secs(4),
                // One name that it refuses for a reason that Zino does not know.
                commands: vec!["snapshot -- demo-media/exchange@refused".into()],
                said: NativeText::read(
                    b"cannot create snapshot \x1b[1m'demo-media/exchange@refused'\n\
                      <b>out of space</b>\n",
                    true,
                ),
                ..Trouble::default()
            },
            drives: false,
            dead: false,
            lacks: pools::LACKS.map(str::to_owned).into(),
            boot: None,
            timers: BTreeMap::new(),
            self_tests: schedules::self_tests(),
            snapshots: Snapshots::default(),
            exports: shares::exports(),
            samba: shares::samba(),
            people: (shares::USERS.into(), shares::GROUPS.into()),
            ran: Vec::new(),
            scrubs: BTreeMap::from([
                (
                    "demo-media",
                    Scrub {
                        state: "SCANNING",
                        started: 1_797_550_000,
                        ended: 0,
                        paused: 0,
                        done: 3 * TIB + 200 * GIB,
                        since: Instant::now(),
                    },
                ),
                (
                    "demo-backup",
                    Scrub {
                        state: "FINISHED",
                        started: 1_797_460_000,
                        ended: 1_797_480_000,
                        paused: 0,
                        done: 6 * TIB,
                        since: Instant::now(),
                    },
                ),
            ]),
        };
        seed(&mut state);
        Self {
            state: Mutex::new(state),
            slow: AtomicUsize::new(0),
            smart: AtomicUsize::new(0),
            started: Instant::now(),
            may_end: Semaphore::new(0),
            has_ended: Semaphore::new(0),
            homes: OnceLock::new(),
            lost: false,
            module: OnceLock::new(),
        }
    }
}
