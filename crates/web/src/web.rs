//! The explorer: login, session cookie, read API and pages.
//!
//! Writes require a reviewed plan. Every request must name the loopback listener
//! in `Host`, which blocks DNS rebinding; state-changing forms also need a
//! same-origin `Origin` when the browser sends one (ADR 0013).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::future;
use serde_json::json;
use tokio::time::Instant;

use crate::live::{self, Hub};
use crate::locked;
use crate::messages::{Kind, Start, problem};
use crate::oidc::SignIns;
use crate::origin::Origin;
use crate::preview::Refusal;
use crate::server::read_body;
use crate::session::{IDLE, LIFETIME, Member, Sessions};
use crate::view::attention::{Beside, Count, List, Sources};
use crate::view::dataset::Selection;
use crate::view::field::Problem as FormProblem;
use crate::view::panel::Journal;
use crate::view::pool::{Disks, Heat};
use crate::view::shares::PermissionRow;
use crate::view::{self, Frame, Outcome, Panel, Shape, Site};
use crate::workflow::accounts::Accounts;
use crate::workflow::datasets::Pending;
use crate::workflow::maintenance::Plan;
use crate::workflow::plans::Plans;
use crate::workflow::settings::{Homes, Store};
use crate::workflow::shares::Draft;
use crate::workflow::temperature::Temperatures;
use crate::workflow::{self, Problem};
use api::{api_history, api_inventory, api_pools, api_schedules, api_tasks, api_temperatures};
use pages::{
    accounts_page, dashboard, dataset_page, disk_page, history_page, host_page, pool_page,
    schedules_page, shares_page, snapshot_page, tasks,
};
use zino_core::accounts::Role;
use zino_core::change::Job;
use zino_core::config::Settings;
use zino_core::dataset::{observe_dependencies, observe_snapshots};
use zino_core::discovery::{Discovery, Memory, Vdev, discover};
use zino_core::parameter;
use zino_core::query::{Runner, read_history};
use zino_core::reason::Reason;
use zino_core::schedule::selftest::SelfTestPlan;
use zino_core::schedule::snapshots::SnapshotPlan;
use zino_core::schedule::timer::TimerPlan;
use zino_core::schedule::{self, Gap, Present, Schedules};
use zino_core::seen::Seen;
use zino_core::share::{self, Shares};
use zino_core::upgrade::UpgradePlan;
use zino_core::zpool::ReadError;
use zino_helper::MAX_REQUEST;
use zino_system::accounts::Account;
use zino_system::host;
use zino_system::metrics::{Metrics, Proc, Range, Reader, unix_now};
use zino_system::pam::{self, LoginError, Password};

pub use zino_core::format::{iec, rfc3339};

mod accounts;
mod api;
mod assets;
pub(crate) mod auth;
mod datasets;
mod maintenance;
mod memory;
mod pages;
pub(crate) mod parameters;
mod providers;
mod schedules;
mod selftests;
mod settings;
mod shares;
mod snapshots;
mod stream;
pub(crate) mod upgrade;

/// The port of a local address as browsers write it in `Host`, which leaves out 80.
fn local_port(host: &str) -> Option<u16> {
    let rest = host.strip_prefix("127.0.0.1");
    let rest = rest.or_else(|| host.strip_prefix("localhost"))?;
    if rest.is_empty() {
        return Some(80);
    }
    let port: u16 = rest.strip_prefix(':')?.parse().ok()?;
    (port != 0 && port != 80 && rest == format!(":{port}")).then_some(port)
}

fn host_header(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::HOST)?.to_str().ok()
}

/// Browsers share cookies between ports, so each server needs its own name.
fn cookie_name(port: u16) -> String {
    format!("zino_session_{port}")
}

const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self'; \
                   connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
/// A comment on an idle stream keeps proxies open and rechecks the session.
pub const HEARTBEAT: Duration = Duration::from_secs(15);

/// Checks a password for the invoking account. Blocking.
pub trait Verifier: Send + Sync + 'static {
    fn verify(&self, account: &Account, password: Password) -> Result<(), LoginError>;
}

/// The live verifier: Linux-PAM with the `login` service.
pub struct Pam;

impl Verifier for Pam {
    fn verify(&self, account: &Account, password: Password) -> Result<(), LoginError> {
        pam::verify(&account.name, password)
    }
}

/// How long a page waits for a reading before it shows the last one.
const PATIENCE: Duration = Duration::from_secs(2);
/// The same for what the dashboard says beside the pools.
const BRIEFLY: Duration = Duration::from_millis(500);
/// How old that may be. An older one says too little about the host.
const RECENT: Duration = Duration::from_secs(60);
/// From when on a count is left out, because no page was open to renew it.
const FORGOTTEN: Duration = Duration::from_secs(5 * 60);

/// Who asked, and for which part of a page.
#[derive(Clone)]
pub(crate) struct Visit {
    person: Arc<Member>,
    /// What the page calls them.
    shown: String,
    /// Presentation only.
    shape: Shape,
}

impl Visit {
    fn new(person: Arc<Member>, shape: Shape) -> Self {
        Self {
            shown: person.shown(),
            person,
            shape,
        }
    }

    fn name(&self) -> &str {
        &self.person.name
    }

    /// Whether this person may change anything, or a note that says why not.
    fn may_change(&self) -> Result<(), String> {
        match self.person.role {
            Role::Administrator => Ok(()),
            Role::Viewer => Err("Your account may only look.".into()),
        }
    }
}

type Completed = (Instant, Arc<Discovery>);

pub struct App<R, V> {
    runner: R,
    verifier: V,
    account: Account,
    /// Shown in the header, so that two open hosts are never confused.
    host: String,
    /// None on a socket, which a tunnel offers at any port of another computer.
    port: Option<u16>,
    /// The address of a reverse proxy, besides the local ones.
    origin: OnceLock<Origin>,
    sessions: Mutex<Sessions>,
    /// Held while PAM checks a password; the next sign-in waits for its turn.
    signing_in: Arc<tokio::sync::Mutex<()>>,
    /// The places to wait for that turn.
    waiting: tokio::sync::Semaphore,
    memory: Mutex<Memory>,
    /// Pools and disks that were here before, and the file of the installed service for them.
    seen: Mutex<Seen>,
    seen_file: OnceLock<PathBuf>,
    /// Held while that file is written.
    keeping: tokio::sync::Mutex<()>,
    /// The latest inventory and its completion time.
    reading: tokio::sync::Mutex<Option<Completed>>,
    /// The same without waiting for the reading in progress.
    last: Mutex<Option<Completed>>,
    /// What the dashboard asked last, when that began, and the turn to ask.
    sources: Mutex<Option<(Instant, Arc<Sources>)>>,
    asking: tokio::sync::Mutex<()>,
    /// How much the dashboard lists, when that was counted, and the turn to count.
    attention: Mutex<Option<(Instant, Count)>>,
    counting: Arc<tokio::sync::Mutex<()>>,
    /// What the last page read from the journal.
    journal: Mutex<Option<Arc<Journal>>>,
    /// The same two for what maintains the host.
    schedules: tokio::sync::Mutex<Option<(Instant, Schedules)>>,
    last_schedules: Mutex<Option<(Instant, Schedules)>>,
    hub: Arc<Hub>,
    metrics: Arc<Metrics>,
    reader: Arc<dyn Reader>,
    temperatures: Temperatures,
    /// Asks for sign-ins there instead of `verifier`.
    sign_in: OnceLock<PathBuf>,
    /// How people sign in to the service, if its configuration was read.
    sign_ins: OnceLock<SignIns>,
    /// The helper socket; set only when `serve` runs without `--read-only`.
    writes: OnceLock<PathBuf>,
    settings: OnceLock<Store>,
    plans: Plans<Plan>,
    /// Reviewed dataset changes, kept apart so neither apply route can take the other's plan.
    changes: Plans<Pending>,
    /// Reviewed changes to shares, and those that nobody reviewed yet.
    share_plans: Plans<workflow::shares::Pending>,
    draft: Draft,
    /// The same for the parameters of the ZFS module.
    parameter_plans: Plans<workflow::parameters::Reviewed>,
    parameters: workflow::parameters::Draft,
    /// The settings of the NFS server that nobody reviewed yet.
    nfsd: workflow::nfsd::Draft,
    timer_plans: Plans<TimerPlan>,
    self_test_plans: Plans<SelfTestPlan>,
    snapshot_plans: Plans<SnapshotPlan>,
    upgrade_plans: Plans<UpgradePlan>,
    /// The helper's last known work on files.
    job: Mutex<Option<Job>>,
    /// Held while the job is followed, so that one task does it.
    following: tokio::sync::Mutex<()>,
}

pub use crate::workflow::PLAN_LIFETIME;

impl<R: Runner, V: Verifier> App<R, V> {
    pub fn new(runner: R, verifier: V, account: Account, port: Option<u16>) -> Arc<Self> {
        Self::with_timeouts(runner, verifier, account, port, IDLE, LIFETIME)
    }

    pub fn with_timeouts(
        runner: R,
        verifier: V,
        account: Account,
        port: impl Into<Option<u16>>,
        idle: Duration,
        lifetime: Duration,
    ) -> Arc<Self> {
        Self::with_reader(
            runner,
            verifier,
            account,
            port,
            idle,
            lifetime,
            Arc::new(Proc),
        )
    }

    /// Like [`Self::with_timeouts`] with a replacement for the metric files.
    pub fn with_reader(
        runner: R,
        verifier: V,
        account: Account,
        port: impl Into<Option<u16>>,
        idle: Duration,
        lifetime: Duration,
        reader: Arc<dyn Reader>,
    ) -> Arc<Self> {
        Arc::new(Self {
            runner,
            verifier,
            account,
            host: host::name().unwrap_or_else(|| "this host".into()),
            port: port.into(),
            origin: OnceLock::new(),
            sessions: Mutex::new(Sessions::new(idle, lifetime)),
            signing_in: Arc::default(),
            waiting: tokio::sync::Semaphore::new(auth::WAITING),
            memory: Mutex::new(Memory::default()),
            seen: Mutex::default(),
            seen_file: OnceLock::new(),
            keeping: tokio::sync::Mutex::default(),
            reading: tokio::sync::Mutex::new(None),
            last: Mutex::new(None),
            sources: Mutex::default(),
            attention: Mutex::default(),
            counting: Arc::default(),
            journal: Mutex::default(),
            asking: tokio::sync::Mutex::default(),
            schedules: tokio::sync::Mutex::new(None),
            last_schedules: Mutex::new(None),
            hub: Arc::new(Hub::default()),
            metrics: Arc::new(Metrics::default()),
            reader,
            temperatures: Temperatures::default(),
            sign_in: OnceLock::new(),
            sign_ins: OnceLock::new(),
            writes: OnceLock::new(),
            settings: OnceLock::new(),
            plans: Plans::new(),
            changes: Plans::new(),
            share_plans: Plans::new(),
            draft: Draft::default(),
            parameter_plans: Plans::new(),
            parameters: workflow::parameters::Draft::default(),
            nfsd: workflow::nfsd::Draft::default(),
            timer_plans: Plans::new(),
            self_test_plans: Plans::new(),
            snapshot_plans: Plans::new(),
            upgrade_plans: Plans::new(),
            job: Mutex::default(),
            following: tokio::sync::Mutex::default(),
        })
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// Measure the host load until the process ends (ADR 0037).
    pub async fn measure(self: Arc<Self>) {
        self.metrics.collect(self.reader.clone()).await;
    }

    pub fn metrics(&self) -> &Arc<Metrics> {
        &self.metrics
    }

    /// Accept requests for `origin` too, where a proxy adds HTTPS.
    pub fn accept_origin(&self, origin: Origin) {
        let _ = self.origin.set(origin);
    }

    /// Only the installed service signs in through its helper (ADR 0049).
    fn start(&self) -> Start {
        match self.sign_in.get() {
            Some(_) => Start::Service,
            None => Start::Terminal,
        }
    }

    /// Offer maintenance through the helper at `socket` (ADR 0022).
    pub fn enable_writes(&self, socket: PathBuf) {
        let _ = self.writes.set(socket);
    }

    /// Let the helper at `socket` verify Linux accounts instead of only the own one (ADR 0049).
    pub fn sign_in_through(&self, socket: PathBuf) {
        let _ = self.sign_in.set(socket);
    }

    /// Let people sign in as the file of the host says (ADR 0009). Only the installed service does;
    /// a run by hand belongs to one account.
    pub fn sign_in_as(&self, sign_ins: SignIns) {
        if self.sign_in.get().is_some() {
            let _ = self.sign_ins.set(sign_ins);
        }
    }

    /// Where the settings of Zino are. `home` is that of this account; without it the helper
    /// opens the one of each person. `people` takes the files of those without a Linux account.
    pub fn configure(&self, host: PathBuf, home: Option<PathBuf>, people: Option<PathBuf>) {
        let homes = match (home, self.sign_in.get()) {
            (Some(home), _) => Homes::Own(home),
            (None, Some(socket)) => Homes::Helper(socket.clone()),
            (None, None) => return,
        };
        let _ = self.settings.set(Store::new(host, homes, people));
    }

    fn settings(&self) -> &Store {
        self.settings.get_or_init(Store::default)
    }

    fn look_of_nobody(&self) -> view::Look {
        view::Look::from(&self.settings().defaults())
    }

    /// The state of the host. A disk that does not answer delays a page only until [`PATIENCE`]
    /// ends; the reading goes on for the next one.
    async fn read(self: &Arc<Self>) -> Arc<Discovery> {
        let app = self.clone();
        let reading = tokio::spawn(async move { app.read_now().await });
        if let Ok(Ok(found)) = tokio::time::timeout(PATIENCE, reading).await {
            return found;
        }
        let last = locked(&self.last).clone();
        match last.filter(|(completed, _)| completed.elapsed() < RECENT) {
            Some((_, found)) => found,
            None => self.read_now().await,
        }
    }

    /// The latest reading of any age, for what shows nothing of it or only a preview.
    async fn known(self: &Arc<Self>) -> Arc<Discovery> {
        let last = locked(&self.last).clone();
        match last {
            Some((_, found)) => found,
            None => self.read().await,
        }
    }

    /// The socket of the helper, unless `serve` is read-only.
    fn socket(&self) -> Option<&Path> {
        self.writes.get().map(|socket| socket.as_path())
    }

    /// Where a filesystem was mounted lately, for the preview of a line.
    async fn mounted_at(self: &Arc<Self>, dataset: &str) -> Option<String> {
        let found = self.known().await;
        let dataset = found.datasets.as_ref().ok()?.get(dataset)?;
        dataset.mounted_at().map(str::to_owned)
    }

    /// The state and the task panel around a form or an outcome. A dialog shows neither, so what
    /// it does show of the host must come from a reading of its own.
    async fn around(self: &Arc<Self>, visit: &Visit) -> (Arc<Discovery>, Panel) {
        match visit.shape {
            Shape::Dialog | Shape::Cell => (self.known().await, self.last_panel(visit)),
            Shape::Page | Shape::Workspace => future::join(self.read(), self.panel(visit)).await,
        }
    }

    /// A form around the host as [`Self::around`] gives it, with why its values were refused.
    async fn form(
        self: &Arc<Self>,
        visit: &Visit,
        (path, title): (&str, &str),
        refusal: Option<Refusal>,
        show: impl FnOnce(&Discovery, Frame<'_>, StatusCode, Option<FormProblem>) -> Response,
    ) -> Response {
        let (found, panel) = self.around(visit).await;
        let frame = Frame::new(&found, self.site(visit), path.into(), title.into(), panel);
        let (status, problem) = match refusal {
            None => (StatusCode::OK, None),
            Some(refusal) => {
                // The form itself is the plan here.
                let text = refusal.problem.replace(" Nothing was planned.", "");
                let problem = Problem::Planning(refusal);
                let code = problem::code(&problem);
                (problem_status(&problem), Some(FormProblem { text, code }))
            }
        };
        show(&found, frame, status, problem)
    }

    /// The next page must not show the reading from before a change.
    async fn forget(&self) {
        let mut reading = self.reading.lock().await;
        *reading = None;
        let mut last = locked(&self.last);
        let expired = Instant::now().checked_sub(RECENT);
        *last = last.take().and_then(|(_, found)| Some((expired?, found)));
        let mut attention = locked(&self.attention);
        *attention = attention.and_then(|(_, count)| Some((expired?, count)));
    }

    /// One round of every query, with retained copies attached to failed sections.
    async fn read_now(self: &Arc<Self>) -> Arc<Discovery> {
        let mut last = self.reading.lock().await;
        if let Some((completed, found)) = last.as_ref()
            && completed.elapsed() < live::BUSY
        {
            return found.clone();
        }
        let mut found = discover(&self.runner).await;
        locked(&self.memory).retain(&mut found);
        if let Ok(pools) = &found.pools
            && self.seen_now(pools, found.status.as_ref().ok()).await
        {
            let app = self.clone();
            tokio::spawn(async move { app.keep().await });
        }
        let found = Arc::new(found);
        *last = Some((Instant::now(), found.clone()));
        locked(&self.last).clone_from(&last);
        found
    }

    /// Like [`Self::read`] for the tasks, which the hub keeps with the time of their reading.
    async fn fresh_tasks(self: &Arc<Self>) {
        let app = self.clone();
        let mut refresh =
            tokio::spawn(async move { app.hub.refresh(&app.runner, live::BUSY).await });
        let waited = tokio::time::timeout(PATIENCE, &mut refresh).await;
        // Before the first answer there is nothing to show, not even an error.
        if waited.is_err() && matches!(self.hub.tasks(), (_, None, None)) {
            let _ = refresh.await;
        }
    }

    async fn panel(self: &Arc<Self>, visit: &Visit) -> Panel {
        self.fresh_tasks().await;
        self.last_panel(visit)
    }

    fn last_panel(&self, visit: &Visit) -> Panel {
        let (tasks, _, error) = self.hub.tasks();
        let writes = self.writes.get().is_some() && visit.may_change().is_ok();
        let mut panel = Panel::new(
            &tasks,
            &self.hub.operations(),
            error,
            &self.hub.pool_errors(),
            writes,
        );
        let last = *locked(&self.attention);
        let last = last.filter(|(counted, _)| counted.elapsed() < FORGOTTEN);
        panel.attention = last.map(|(_, count)| count).unwrap_or_default();
        panel
    }

    /// Keep how much the dashboard lists, for the bar on every page, and tell the open ones.
    fn attended(&self, list: &List) -> Count {
        let count = list.count();
        let before = locked(&self.attention).replace((Instant::now(), count));
        if before.map(|(_, count)| count) != Some(count) {
            self.hub.attention();
        }
        count
    }

    /// Count again if the last time is too long ago, once for all open pages and in the
    /// background, so that no page and no task waits for it.
    fn attend(self: &Arc<Self>) {
        let last = *locked(&self.attention);
        if last.is_some_and(|(counted, _)| counted.elapsed() < RECENT) {
            return;
        }
        let Ok(turn) = self.counting.clone().try_lock_owned() else {
            return;
        };
        let app = self.clone();
        tokio::spawn(async move {
            let _turn = turn;
            let found = app.read().await;
            let heat = app.heat(found.status.iter().flat_map(|t| &t.pools));
            let sources = app.read_sources(&found).await;
            let facts = app.hub.facts();
            // The names of the disks only matter for the texts.
            let seen = app.seen();
            let beside = Beside {
                seen: &seen,
                sources: Some(&sources),
                missing: app.missing(found.pools.as_deref().ok()),
            };
            let list = List::new(&found, &facts, &Disks::default(), &heat, &beside);
            app.attended(&list);
        });
    }

    /// Read the journal, which starts `journalctl` twice.
    async fn journal(&self) -> Arc<Journal> {
        let journal = Arc::new(Journal {
            read_at: SystemTime::now(),
            entries: read_history(&self.runner).await,
        });
        *locked(&self.journal) = Some(journal.clone());
        journal
    }

    /// What maintains the host by itself. Like [`Self::read`] it waits only until [`PATIENCE`]
    /// ends; then the last reading counts, with a gap that says so.
    async fn schedules(self: &Arc<Self>, found: &Discovery) -> Schedules {
        let (app, present) = (self.clone(), Present::new(found));
        let reading = tokio::spawn(async move { app.schedules_now(&present).await });
        let reading = tokio::time::timeout(PATIENCE, reading);
        let mut found = match future::join(reading, self.fresh_tasks()).await.0 {
            Ok(Ok(found)) => found,
            _ => {
                let last = locked(&self.last_schedules).clone();
                let last = last.filter(|(completed, _)| completed.elapsed() < RECENT);
                let mut found = last.map(|(_, found)| found).unwrap_or_default();
                found.gaps.push(Gap {
                    what: "the current schedules",
                    error: ReadError::Pending,
                });
                found
            }
        };
        found.compare(&self.hub.tasks().0);
        found.add_test_results(|guid, test| {
            guid.parse()
                .is_ok_and(|guid| self.temperatures.test_failed(guid, test))
        });
        found
    }

    /// One round of every query about schedules, shared by all who ask meanwhile.
    async fn schedules_now(&self, present: &Present) -> Schedules {
        let mut last = self.schedules.lock().await;
        if let Some((completed, found)) = last.as_ref()
            && completed.elapsed() < live::BUSY
        {
            return found.clone();
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_secs();
        let found = schedule::observe(&self.runner, present, now).await;
        *last = Some((Instant::now(), found.clone()));
        locked(&self.last_schedules).clone_from(&last);
        found
    }

    /// The next page must not show the schedules from before a change.
    async fn forget_schedules(&self) {
        *self.schedules.lock().await = None;
        *locked(&self.last_schedules) = None;
    }

    /// The snapshots of a dataset and what depends on them.
    async fn selection(&self, found: &Discovery, dataset: &str) -> Selection {
        let (snapshots, dependencies) = future::join(
            observe_snapshots(&self.runner, &found.datasets, dataset),
            observe_dependencies(&self.runner, &found.datasets, dataset),
        )
        .await;
        Selection {
            snapshots,
            dependencies,
            settable: None,
            shares: None,
            share_access: None,
            lacking: Vec::new(),
            permissions: None,
            schedules: Schedules::default(),
            may_schedule: false,
            job: None,
        }
    }

    /// The known temperatures of the disks of some pools. What is missing is read in the
    /// background, and `reading` says so.
    fn heat<'a>(self: &Arc<Self>, pools: impl Iterator<Item = (&'a String, &'a Vdev)>) -> Heat {
        let mut heat = Heat::default();
        let mut missing = Vec::new();
        for (pool, root) in pools {
            for guid in root.readable() {
                match self.temperatures.of(guid) {
                    Some(reading) => {
                        heat.celsius.extend(reading.celsius.map(|n| (guid, n)));
                        heat.findings
                            .extend(reading.findings.map(|text| (guid, text)));
                        heat.unread.extend(reading.unread.then_some(guid));
                    }
                    None => missing.push((pool.clone(), guid)),
                }
            }
        }
        if let Some(socket) = self.socket().filter(|_| !missing.is_empty()) {
            let (app, socket) = (self.clone(), socket.to_owned());
            self.temperatures.announce();
            tokio::spawn(async move { app.temperatures.read(&socket, missing).await });
            heat.reading = true;
            heat.silent = self.temperatures.silent();
        }
        heat
    }

    /// What the dashboard asks the host beside its inventory, or nothing yet. A slow source
    /// delays the page only until [`BRIEFLY`] ends; its reading goes on for the next one.
    async fn sources(self: &Arc<Self>, found: &Arc<Discovery>) -> Option<Arc<Sources>> {
        let (app, found) = (self.clone(), found.clone());
        let reading = tokio::spawn(async move { app.read_sources(&found).await });
        if let Ok(Ok(sources)) = tokio::time::timeout(BRIEFLY, reading).await {
            return Some(sources);
        }
        let last = locked(&self.sources).clone();
        let last = last.filter(|(began, _)| began.elapsed() < RECENT);
        last.map(|(_, sources)| sources)
    }

    async fn read_sources(self: &Arc<Self>, found: &Discovery) -> Arc<Sources> {
        let asked = Instant::now();
        let _turn = self.asking.lock().await;
        let last = locked(&self.sources).clone();
        // Someone else read all of it after this page asked.
        if let Some((_, sources)) = last.filter(|(began, _)| *began >= asked) {
            return sources;
        }
        let began = Instant::now();
        let (shares, schedules, module) = future::join3(
            self.shares(found),
            self.schedules(found),
            parameter::observe(&self.runner),
        )
        .await;
        let sources = Arc::new(Sources {
            shares,
            schedules,
            module,
        });
        *locked(&self.sources) = Some((began, sources.clone()));
        sources
    }

    async fn shares(&self, found: &Discovery) -> Shares {
        let kept = found.stale.datasets.as_ref().map(|kept| &kept.data);
        let datasets = found.datasets.as_ref().ok().or(kept);
        share::observe(&self.runner, found.servers, datasets).await
    }

    /// Who may use the files of a mounted filesystem.
    async fn permissions(
        &self,
        found: &Discovery,
        name: &str,
    ) -> Option<Result<Vec<PermissionRow>, String>> {
        let dataset = found.datasets.as_ref().ok()?.get(name)?;
        let path = dataset.mounted_at()?.to_owned();
        Some(match self.runner.permissions(path.clone()).await {
            Ok(permissions) => {
                let accounts = Accounts::read(&self.runner).await;
                Ok(view::shares::permissions(&permissions, &accounts))
            }
            Err(error) => Err(view::unreadable(&path, error)),
        })
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        locked(&self.sessions)
    }

    /// The port in the names of the cookies for this browser.
    fn cookie_port(&self, headers: &HeaderMap) -> u16 {
        // A proxy leaves out the port of its address, which is the one of HTTPS.
        let port = self.port.or_else(|| local_port(host_header(headers)?));
        port.unwrap_or(443)
    }

    fn cookie_name(&self, headers: &HeaderMap) -> String {
        cookie_name(self.cookie_port(headers))
    }

    fn token<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        cookie(headers, &self.cookie_name(headers))
    }

    fn signed_in(&self, headers: &HeaderMap) -> Option<Arc<Member>> {
        let token = self.token(headers)?;
        self.sessions().touch(token, Instant::now().into_std())
    }

    fn visit(&self, headers: &HeaderMap) -> Option<Visit> {
        Some(Visit::new(self.signed_in(headers)?, shape(headers)))
    }

    /// Like [`Self::signed_in`] but without counting as activity.
    fn session(&self, token: &str) -> Option<Arc<Member>> {
        self.sessions().valid(token, Instant::now().into_std())
    }

    fn session_valid(&self, token: &str) -> bool {
        self.session(token).is_some()
    }
}

pub fn router<R: Runner, V: Verifier>(app: Arc<App<R, V>>) -> Router {
    let known = Arc::new((app.port, app.origin.get().cloned()));
    let routes = Router::new()
        .route("/", get(dashboard::<R, V>))
        .route("/settings", get(settings::settings_page::<R, V>))
        .route("/settings/change", post(settings::change::<R, V>))
        .route("/schedules", get(schedules_page::<R, V>))
        .route(
            "/schedules/timer",
            get(schedules::form::<R, V>).post(schedules::review::<R, V>),
        )
        .route("/schedules/timer/check", post(schedules::check::<R, V>))
        .route("/schedules/timer/runs", post(schedules::live::<R, V>))
        .route("/schedules/apply", post(schedules::apply::<R, V>))
        .route(
            "/schedules/self-tests",
            get(selftests::form::<R, V>).post(selftests::review::<R, V>),
        )
        .route(
            "/schedules/self-tests/check",
            post(selftests::check::<R, V>),
        )
        .route(
            "/schedules/snapshots",
            get(snapshots::form::<R, V>).post(snapshots::review::<R, V>),
        )
        .route("/schedules/snapshots/check", post(snapshots::check::<R, V>))
        .route("/schedules/snapshots/runs", post(snapshots::live::<R, V>))
        .route("/schedules/snapshots/apply", post(snapshots::apply::<R, V>))
        .route("/schedules/self-tests/runs", post(selftests::live::<R, V>))
        .route(
            "/schedules/self-tests/apply",
            post(selftests::apply::<R, V>),
        )
        .route("/host", get(host_page::<R, V>))
        .route(
            "/host/change",
            get(parameters::form::<R, V>).post(parameters::save::<R, V>),
        )
        .route("/host/favorite", post(settings::mark::<R, V>))
        .route("/host/review", post(parameters::review::<R, V>))
        .route("/host/remove", post(parameters::remove::<R, V>))
        .route("/host/discard", post(parameters::discard::<R, V>))
        .route("/host/apply", post(parameters::apply::<R, V>))
        .route("/shares", get(shares_page::<R, V>))
        .route("/pools/{name}", get(pool_page::<R, V>))
        .route("/pools/{name}/disks/{guid}", get(disk_page::<R, V>))
        .route("/datasets/{*name}", get(dataset_page::<R, V>))
        .route("/snapshots/{*name}", get(snapshot_page::<R, V>))
        .route(
            "/login",
            get(auth::login_page::<R, V>).post(auth::login::<R, V>),
        )
        .route("/login/{provider}", get(providers::begin::<R, V>))
        .route("/login/{provider}/callback", get(providers::finish::<R, V>))
        .route("/logout", post(auth::logout::<R, V>))
        .route("/api/v1/pools", get(api_pools::<R, V>))
        .route("/api/v1/inventory", get(api_inventory::<R, V>))
        .route("/history", get(history_page::<R, V>))
        .route("/missing-pools", post(memory::judge::<R, V>))
        .route("/warnings/mute", post(memory::mute::<R, V>))
        .route("/warnings/unmute", post(memory::unmute::<R, V>))
        .route("/tasks", get(tasks::<R, V>))
        .route("/api/v1/tasks", get(api_tasks::<R, V>))
        .route("/api/v1/schedules", get(api_schedules::<R, V>))
        .route("/api/v1/temperatures", get(api_temperatures::<R, V>))
        .route("/api/v1/events", get(stream::api_events::<R, V>))
        .route("/api/v1/history", get(api_history::<R, V>))
        .route("/api/v1/keepalive", post(auth::keepalive::<R, V>))
        .route(
            "/pools/{name}/maintenance",
            post(maintenance::preview::<R, V>),
        )
        .route("/maintenance/apply", post(maintenance::apply::<R, V>))
        .route("/upgrade", post(upgrade::review::<R, V>))
        .route("/upgrade/apply", post(upgrade::apply::<R, V>))
        .route(
            "/changes/snapshot",
            get(datasets::snapshot_form::<R, V>).post(datasets::preview_snapshot::<R, V>),
        )
        .route(
            "/changes/property",
            get(datasets::property_form::<R, V>).post(datasets::preview_property::<R, V>),
        )
        .route(
            "/changes/property/commands",
            post(datasets::property_commands::<R, V>),
        )
        .route(
            "/changes/mountpoint",
            get(datasets::mountpoint_form::<R, V>).post(datasets::preview_mountpoint::<R, V>),
        )
        .route(
            "/changes/mountpoint/commands",
            post(datasets::mountpoint_commands),
        )
        .route(
            "/changes/create",
            get(datasets::create_form::<R, V>).post(datasets::preview_create::<R, V>),
        )
        .route("/changes/rewrite", post(datasets::preview_rewrite::<R, V>))
        .route(
            "/changes/permissions",
            get(datasets::permissions_form::<R, V>).post(datasets::preview_permissions::<R, V>),
        )
        .route("/jobs/stop", post(datasets::stop::<R, V>))
        .route("/changes/key", post(datasets::preview_key::<R, V>))
        .route("/changes/clone", post(datasets::preview_clone::<R, V>))
        .route("/changes/compare", post(datasets::compare::<R, V>))
        .route(
            "/changes/restore",
            get(datasets::restore_form::<R, V>).post(datasets::preview_restore::<R, V>),
        )
        .route(
            "/changes/destructive",
            post(datasets::preview_destructive::<R, V>),
        )
        .route(
            "/changes/destroy-snapshots",
            post(datasets::preview_selection::<R, V>),
        )
        .route(
            "/shares/export",
            get(shares::exports::export_form::<R, V>).post(shares::exports::save_export::<R, V>),
        )
        .route(
            "/shares/export/line",
            post(shares::exports::export_line::<R, V>),
        )
        .route(
            "/shares/restart-nfs",
            post(shares::exports::restart::<R, V>),
        )
        .route("/shares/nfs", get(shares::nfsd::server::<R, V>))
        .route(
            "/shares/nfs/change",
            get(shares::nfsd::form::<R, V>).post(shares::nfsd::save::<R, V>),
        )
        .route("/shares/nfs/review", post(shares::nfsd::review::<R, V>))
        .route("/shares/nfs/remove", post(shares::nfsd::remove::<R, V>))
        .route("/shares/nfs/discard", post(shares::nfsd::discard::<R, V>))
        .route("/shares/remove", post(shares::exports::remove::<R, V>))
        .route(
            "/shares/smb",
            get(shares::samba::smb_form::<R, V>).post(shares::samba::save_smb::<R, V>),
        )
        .route("/shares/smb/text", post(shares::samba::smb_text::<R, V>))
        .route(
            "/shares/smb/remove",
            post(shares::samba::remove_smb::<R, V>),
        )
        .route(
            "/shares/discard",
            get(shares::ask_discard::<R, V>).post(shares::discard::<R, V>),
        )
        .route("/shares/add", get(shares::add::<R, V>))
        .route("/shares/forget", post(shares::forget::<R, V>))
        .route("/shares/review", post(shares::review::<R, V>))
        .route(
            "/shares/directory",
            get(shares::permissions::directory_form::<R, V>)
                .post(shares::permissions::preview_directory::<R, V>),
        )
        .route("/accounts", get(accounts_page::<R, V>))
        .route(
            "/accounts/change",
            get(accounts::form::<R, V>).post(accounts::preview::<R, V>),
        )
        .route("/shares/account", post(accounts::preview_account::<R, V>))
        .route("/shares/apply", post(shares::apply::<R, V>))
        .route("/changes/apply", post(datasets::apply::<R, V>))
        .route("/api/v1/metrics", get(stream::api_metrics::<R, V>))
        .route(
            "/api/v1/metrics/history/{range}",
            get(stream::api_metric_history::<R, V>),
        )
        .merge(assets::routes())
        .layer(middleware::from_fn_with_state(
            app.clone(),
            settings::prepare::<R, V>,
        ))
        .with_state(app);
    routes
        .layer(middleware::from_fn(read_body))
        // A selection of snapshots may fill a helper request.
        .layer(DefaultBodyLimit::max(MAX_REQUEST))
        .layer(middleware::from_fn_with_state(known, guard))
}

/// The address of Zino that this request means, if it is one of the known ones.
fn own_address(
    headers: &HeaderMap,
    port: Option<u16>,
    external: Option<&Origin>,
) -> Option<String> {
    let host = host_header(headers)?;
    // Behind a tunnel any port is right: `Origin` still has to name the same one.
    if local_port(host).is_some_and(|used| port.is_none_or(|own| own == used)) {
        return Some(format!("http://{host}"));
    }
    external
        .filter(|origin| origin.host() == host)
        .map(|_| format!("https://{host}"))
}

/// Forwarded headers are never read: only `Host` decides which of the known addresses was meant.
async fn guard(
    State(known): State<Arc<(Option<u16>, Option<Origin>)>>,
    request: Request,
    next: Next,
) -> Response {
    let (port, external) = &*known;
    let origin = own_address(request.headers(), *port, external.as_ref());
    let external = origin.as_ref().is_some_and(|own| own.starts_with("https:"));
    let mut response = match origin {
        Some(own) => {
            let safe = matches!(*request.method(), Method::GET | Method::HEAD);
            let origin = request.headers().get(header::ORIGIN);
            let same_origin = origin.is_none_or(|o| o.as_bytes() == own.as_bytes());
            if safe || same_origin {
                next.run(request).await
            } else {
                (StatusCode::FORBIDDEN, "Cross-origin request refused.\n").into_response()
            }
        }
        None => (StatusCode::MISDIRECTED_REQUEST, "Unexpected Host header.\n").into_response(),
    };
    let headers = response.headers_mut();
    if external {
        for (name, cookie) in headers.iter_mut() {
            if name == header::SET_COOKIE {
                *cookie = HeaderValue::from_bytes(&[cookie.as_bytes(), b"; Secure"].concat())
                    .expect("a valid value and ASCII");
            }
        }
    }
    // Only the embedded styles and scripts say otherwise.
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        // `no-referrer` makes Chromium send `Origin: null` on form posts, failing the check above.
        (header::REFERRER_POLICY, "same-origin"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn cookie<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

/// The part of the page HTMX asked for. A forged header changes only the markup around an answer.
fn shape(headers: &HeaderMap) -> Shape {
    if !headers.contains_key("hx-request") || restores_history(headers) {
        return Shape::Page;
    }
    match headers.get("hx-target").map(HeaderValue::as_bytes) {
        Some(b"workspace") => Shape::Workspace,
        Some(b"dialog-body") => Shape::Dialog,
        Some(id) if id.starts_with(view::setting::ID.as_bytes()) => Shape::Cell,
        _ => Shape::Page,
    }
}

/// HTMX reloads a page of its history and takes the workspace out of the full document.
fn restores_history(headers: &HeaderMap) -> bool {
    headers.contains_key("hx-history-restore-request")
}

/// The answer to a page request without a valid session.
///
/// HTMX follows a plain redirect itself and would put the sign-in page into the fragment.
fn sign_in(headers: &HeaderMap) -> Response {
    match shape(headers) {
        Shape::Page if !restores_history(headers) => Redirect::to("/login").into_response(),
        // HTMX takes only the workspace out of a whole page.
        shape => view::expired(shape, view::Look::from(&Settings::default())),
    }
}

/// Run an Apply to its end and record its result, even if the browser goes away meanwhile.
async fn detached(apply: impl Future<Output = Response> + Send + 'static) -> Response {
    match tokio::spawn(apply).await {
        Ok(response) => response,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
    }
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// The disks behind these device nodes, with their load during the last hour.
    async fn disks(&self, paths: Vec<String>) -> view::pool::Disks {
        let devices = self.reader.devices(paths).await;
        let history = self.metrics.history();
        let with_load = devices.into_iter().map(|(path, device)| {
            let busy = history.read(&format!("busy:{}", device.name), Range::Hour, unix_now());
            let busy = busy.into_iter().map(|p| p.map(|(average, _)| average));
            let busy = busy.collect();
            (path, view::pool::Disk { device, busy })
        });
        with_load.collect()
    }

    fn site<'a>(&'a self, visit: &'a Visit) -> Site<'a> {
        let viewer = visit.may_change().is_err();
        Site {
            host: &self.host,
            user: &visit.shown,
            viewer,
            shape: visit.shape,
            look: view::Look::from(&self.settings().last(&visit.person)),
            drafts: [
                (self.draft.len(), "shares", "shares", "/shares"),
                (self.nfsd.len(), "nfs", "the NFS server", "/shares/nfs"),
                (self.parameters.len(), "parameters", "parameters", "/host"),
            ]
            .map(|(count, id, what, place)| view::Draft {
                // Whoever may only look can do nothing about it.
                count: if viewer { 0 } else { count },
                id,
                what,
                place,
            }),
        }
    }

    /// Render a preview, refusal or result inside the usual frame.
    async fn outcome(
        self: &Arc<Self>,
        visit: &Visit,
        status: StatusCode,
        outcome: Outcome,
    ) -> Response {
        let (found, panel) = self.around(visit).await;
        let frame = Frame::new(
            &found,
            self.site(visit),
            "/maintenance".into(),
            outcome.heading.clone(),
            panel,
        );
        let mut response = view::outcome(&found, frame, status, outcome);
        if visit.shape == Shape::Cell {
            // More than fits into a table, so it opens the dialog.
            for (name, value) in [("hx-retarget", "#dialog-body"), ("hx-reswap", "innerHTML")] {
                let value = HeaderValue::from_static(value);
                response.headers_mut().insert(name, value);
            }
        }
        response
    }
}

/// A form body; any malformed or unexpected field is one plain 400.
pub(crate) struct ValidForm<T>(pub(crate) T);

impl<T: serde::de::DeserializeOwned, S: Send + Sync> axum::extract::FromRequest<S>
    for ValidForm<T>
{
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        axum::Form::<T>::from_request(request, state)
            .await
            .map(|axum::Form(form)| Self(form))
            .map_err(|error| {
                let status = match error.status() {
                    StatusCode::PAYLOAD_TOO_LARGE => StatusCode::PAYLOAD_TOO_LARGE,
                    _ => StatusCode::BAD_REQUEST,
                };
                (status, "Invalid form. Nothing ran.\n").into_response()
            })
    }
}

/// An HTML checkbox: absent is false, `on` is true, anything else is invalid.
pub(crate) fn checkbox<'de, D: serde::Deserializer<'de>>(field: D) -> Result<bool, D::Error> {
    use serde::Deserialize;
    match Option::<String>::deserialize(field)?.as_deref() {
        None | Some("off") => Ok(false),
        Some("on") => Ok(true),
        Some(_) => Err(serde::de::Error::custom("only on and off are possible")),
    }
}

/// The HTTP status of a problem; the text and code come from [`crate::messages`].
fn problem_status(problem: &Problem) -> StatusCode {
    match problem {
        Problem::Access(_) | Problem::NotRunning => StatusCode::SERVICE_UNAVAILABLE,
        Problem::Planning(refusal) => datasets::status(refusal.kind),
        Problem::OutsideGrant(_) => StatusCode::FORBIDDEN,
        Problem::TooLarge | Problem::RequestTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        Problem::NoPlan => StatusCode::INTERNAL_SERVER_ERROR,
        Problem::Missing => StatusCode::GONE,
        Problem::Passphrase(_) => StatusCode::BAD_REQUEST,
        Problem::Helper(Reason::CommandFailed, _) => StatusCode::BAD_GATEWAY,
        Problem::JobEnded
        | Problem::Expired
        | Problem::Unconfirmed
        | Problem::Changed(_)
        | Problem::Helper(..) => StatusCode::CONFLICT,
        Problem::UnknownOutcome => StatusCode::GATEWAY_TIMEOUT,
        Problem::Partial { cause, .. } => problem_status(cause),
    }
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// Show `problem` with an operation of `kind` on `target` and answer with its status.
    async fn refuse(
        self: &Arc<Self>,
        visit: &Visit,
        outcome: Outcome,
        problem: &Problem,
        kind: Kind,
        target: &str,
    ) -> Response {
        let outcome = refused(outcome, problem, kind, target, self.start());
        self.outcome(visit, problem_status(problem), outcome).await
    }
}

/// `outcome` with `problem` and the state that explains it.
fn refused(
    mut outcome: Outcome,
    problem: &Problem,
    kind: Kind,
    target: &str,
    start: Start,
) -> Outcome {
    outcome.notice(problem, kind, target, start);
    if outcome.state.is_empty() {
        outcome.state = problem.state().to_vec();
    }
    outcome
}

fn unauthenticated() -> Response {
    let body = Json(json!({"error": "unauthenticated"}));
    (StatusCode::UNAUTHORIZED, body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_address_is_taken_only_as_browsers_write_it() {
        for (host, port) in [
            ("127.0.0.1", 80),
            ("localhost", 80),
            ("localhost:1", 1),
            ("127.0.0.1:65535", 65535),
        ] {
            assert_eq!(local_port(host), Some(port), "{host}");
        }
        for host in [
            "",
            "127.0.0.1:",
            "127.0.0.1:0",
            "127.0.0.1:80",
            "127.0.0.1:08080",
            "127.0.0.1:+8080",
            "127.0.0.1:65536",
            "127.0.0.1:8080:8080",
            "127.0.0.1.evil.example:8080",
            "127.0.0.18080",
            "localhost.evil.example",
            "localhost@evil.example:8080",
            "evil.example:8080",
            "nas:8080",
            "[::1]:8080",
        ] {
            assert_eq!(local_port(host), None, "{host}");
        }
    }

    #[test]
    fn session_cookie_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; zino_session_8080=abc; b=2"),
        );
        assert_eq!(cookie(&headers, &cookie_name(8080)), Some("abc"));
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("zino_sessionx=abc"),
        );
        assert_eq!(cookie(&headers, &cookie_name(8080)), None);
    }
}
