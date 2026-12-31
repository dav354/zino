//! The request and response types on the helper socket.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::grants::narrowest;
use super::{Operation, StopJob};
use zino_core::accounts::{PeoplePlan, Person, valid_account_name};
use zino_core::change::{
    CloneSnapshot, Create, Destructive, Directory, FileWork, Job, KeyPlan, MountpointChange,
    Passphrase, PropertyChange, Row, Snapshot,
};
use zino_core::config::{Change, PersonFile};
use zino_core::dataset::{Compare, Comparison, RestoreInput, RestorePlan, RestoreReview};
use zino_core::maintenance::{Observed, Op};
use zino_core::native::NativeText;
use zino_core::parameter::change::ParameterPlan;
use zino_core::reason::Reason;
use zino_core::schedule::selftest::SelfTestPlan;
use zino_core::schedule::snapshots::SnapshotPlan;
use zino_core::schedule::timer::TimerPlan;
use zino_core::share::{
    AccountPlan, Connection, ExportPlan, NfsRestart, NfsServer, NfsSettingsPlan, SmbAccounts,
    SmbPlan,
};
use zino_core::smart::Smart;
use zino_core::upgrade::UpgradePlan;

pub const VERSION: u32 = 1;
pub const DATASET_VERSION: u32 = 2;
pub const DISK_VERSION: u32 = 3;
pub const SHARE_VERSION: u32 = 4;
pub const SIGN_IN_VERSION: u32 = 5;
pub const PARAMETER_VERSION: u32 = 6;
pub const SCHEDULE_VERSION: u32 = 7;
pub const SETTINGS_VERSION: u32 = 8;
pub const UPGRADE_VERSION: u32 = 9;
/// Room for a plan that names several hundred datasets.
pub const MAX_REQUEST: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Observed>,
    /// Who asked for it, as `serve` says. Only the log uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

impl Request {
    pub fn hello() -> Self {
        Self {
            version: VERSION,
            op: "hello".into(),
            pool: None,
            guid: None,
            expect: None,
            person: None,
        }
    }

    pub fn apply(op: Op, pool: &str, expect: Observed) -> Self {
        Self {
            version: VERSION,
            op: op.name().into(),
            pool: Some(pool.into()),
            guid: Some(expect.guid.clone()),
            expect: Some(expect),
            person: None,
        }
    }
}

/// Ask for the SMART data of one member of a pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiskRequest {
    pub version: u32,
    pub pool: String,
    /// The GUID of the device in the pool, not a path.
    pub guid: String,
}

impl DiskRequest {
    pub fn new(pool: &str, guid: u64) -> Self {
        Self {
            version: DISK_VERSION,
            pool: pool.into(),
            guid: guid.to_string(),
        }
    }
}

/// A change to shares, checked against every dataset grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareRequest {
    pub version: u32,
    pub op: ShareOp,
    /// Who asked for it, as `serve` says. Only the log uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ShareOp {
    /// Below which datasets this helper may change shares.
    Scope,
    /// Replace Zino's exports and load them.
    Exports(ExportPlan),
    /// Restart the NFS server, which interrupts its clients.
    RestartNfs(NfsRestart),
    /// How the NFS server runs, and who is connected to it.
    NfsServer,
    /// Replace Zino's settings of the NFS server and restart it.
    NfsSettings(NfsSettingsPlan),
    /// Replace Zino's Samba shares, load them and disconnect the clients of changed ones.
    Samba(SmbPlan),
    /// Who uses Zino's Samba shares now.
    Connections,
    /// Change owner, group and mode of a top directory.
    Directory(Box<Directory>),
    /// Which accounts can sign in over SMB.
    SmbUsers,
    /// Change one of them.
    SmbUser(WithPassphrase<AccountPlan>),
    /// Whether this helper may change the accounts and groups of the host.
    MayChangePeople,
    /// Change one of them.
    People(PeoplePlan),
}

impl ShareOp {
    /// Readings go without the write lock.
    pub(super) fn writes(&self) -> bool {
        !matches!(
            self,
            Self::Scope
                | Self::NfsServer
                | Self::Connections
                | Self::SmbUsers
                | Self::MayChangePeople
        )
    }
}

impl ShareRequest {
    pub fn new(op: ShareOp) -> Self {
        Self {
            version: SHARE_VERSION,
            op,
            person: None,
        }
    }
}

/// A change of module parameters, which no dataset limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParameterRequest {
    pub version: u32,
    pub op: ParameterOp,
    /// Who asked for it, as `serve` says. Only the log uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ParameterOp {
    /// Whether this helper may change parameters.
    MayChange,
    /// Try the values on the running module and save them.
    Change(ParameterPlan),
}

impl ParameterRequest {
    pub fn new(op: ParameterOp) -> Self {
        Self {
            version: PARAMETER_VERSION,
            op,
            person: None,
        }
    }

    pub(super) fn writes(&self) -> bool {
        matches!(self.op, ParameterOp::Change(_))
    }
}

/// A change of schedules, which no dataset limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleRequest {
    pub version: u32,
    pub op: ScheduleOp,
    /// Who asked for it, as `serve` says. Only the log uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

/// None of them can name a unit, a path, a date or a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ScheduleOp {
    /// Whether this helper may change schedules.
    MayChange,
    /// Set the timer for the scrub or TRIM of a pool.
    Timer(Box<TimerPlan>),
    /// Switch the self-tests for the disks of a pool, or of a disk that left it.
    SelfTests(Box<SelfTestPlan>),
    /// Give a dataset a policy for snapshots, or take it away.
    Snapshots(Box<SnapshotPlan>),
}

impl ScheduleRequest {
    pub fn new(op: ScheduleOp) -> Self {
        Self {
            version: SCHEDULE_VERSION,
            op,
            person: None,
        }
    }

    pub(super) fn writes(&self) -> bool {
        !matches!(self.op, ScheduleOp::MayChange)
    }
}

/// A request about the features of a pool, for a helper with `--pool-upgrade` for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpgradeRequest {
    pub version: u32,
    pub op: UpgradeOp,
    /// Who asked for it, as `serve` says. Only the log uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum UpgradeOp {
    /// Whether this helper upgrades the pool with this name.
    MayUpgrade(String),
    Upgrade(Box<UpgradePlan>),
}

impl UpgradeOp {
    pub(super) fn pool(&self) -> &str {
        match self {
            Self::MayUpgrade(pool) => pool,
            Self::Upgrade(plan) => &plan.pool,
        }
    }
}

impl UpgradeRequest {
    pub fn new(op: UpgradeOp) -> Self {
        Self {
            version: UPGRADE_VERSION,
            op,
            person: None,
        }
    }

    pub(super) fn writes(&self) -> bool {
        matches!(self.op, UpgradeOp::Upgrade(_))
    }
}

/// A dataset request. Every operation except `scope` names the grant it was planned under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetRequest {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<Grant>,
    pub op: DatasetOp,
    /// Who asked for it, as `serve` says. Only the log uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DatasetOp {
    /// Which subtree this helper may change, checked against a fresh reading.
    Scope,
    /// Create the listed snapshots.
    Snapshot(Snapshot),
    /// Set or inherit one property.
    Property(PropertyChange),
    /// Create a filesystem or volume below a granted filesystem.
    Create(WithPassphrase<Create>),
    Key(WithPassphrase<KeyPlan>),
    /// Mount a filesystem elsewhere.
    Mountpoint(MountpointChange),
    /// Clone a snapshot to a new dataset inside the same grant.
    Clone(CloneSnapshot),
    /// A destroy or rollback with independently reviewed targets.
    Destructive(Destructive),
    /// A read-only native comparison inside the same dataset.
    Compare(Compare),
    RestorePreview(RestoreInput),
    Restore(RestorePlan),
    /// Start work on existing files that goes on after the answer (ADR 0043).
    Files(FileWork),
    /// The running or last job, if its dataset is granted.
    Job,
    StopJob(StopJob),
}

/// Verify the password of an account of this host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInRequest {
    pub version: u32,
    pub user: String,
    #[serde(rename = "password_hex", with = "passphrase_hex::required")]
    pub password: Passphrase,
}

impl SignInRequest {
    pub fn new(user: String, password: Passphrase) -> Self {
        Self {
            version: SIGN_IN_VERSION,
            user,
            password,
        }
    }

    /// What PAM may see: no empty password, and nothing that ends a C string early.
    pub fn well_formed(&self) -> bool {
        let password = self.password.bytes();
        valid_account_name(&self.user)
            && (1..=Passphrase::MAX_BYTES).contains(&password.len())
            && !password.contains(&0)
    }
}

/// The settings of Zino that a person chose. It needs no grant (ADR 0052).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsRequest {
    pub version: u32,
    /// Whose settings, as `serve` says.
    pub person: String,
    pub op: SettingsOp,
}

/// None of them can name a path, and only known settings can be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SettingsOp {
    Read,
    Save {
        /// The version of the file that the person saw.
        seen: Option<String>,
        change: Change,
    },
}

impl SettingsRequest {
    pub fn new(person: &str, op: SettingsOp) -> Self {
        Self {
            version: SETTINGS_VERSION,
            person: person.to_owned(),
            op,
        }
    }
}

/// A plan and the passphrase that only Apply supplies (ADR 0026).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithPassphrase<T> {
    pub plan: T,
    #[serde(
        default,
        rename = "passphrase_hex",
        with = "passphrase_hex",
        skip_serializing_if = "Option::is_none"
    )]
    pub passphrase: Option<Passphrase>,
}

/// Hex never needs JSON escapes, which `serde_json` would resolve in a buffer it does not wipe.
mod passphrase_hex {
    use serde::de::{Deserializer, Error, Visitor};
    use serde::ser::Serializer;

    use super::Passphrase;

    pub fn serialize<S: Serializer>(
        secret: &Option<Passphrase>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match secret {
            Some(secret) => serializer.collect_str(&secret.hex()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Passphrase>, D::Error> {
        struct Hex;

        impl Visitor<'_> for Hex {
            type Value = Passphrase;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a passphrase in hex")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<Passphrase, E> {
                Passphrase::from_hex(text).ok_or_else(|| E::custom("not a passphrase in hex"))
            }
        }

        deserializer.deserialize_str(Hex).map(Some)
    }

    /// The same for a field that is always there.
    pub mod required {
        use super::{Deserializer, Error, Passphrase, Serializer};

        pub fn serialize<S: Serializer>(
            secret: &Passphrase,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            serializer.collect_str(&secret.hex())
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Passphrase, D::Error> {
            super::deserialize(deserializer)?.ok_or_else(|| D::Error::custom("no passphrase"))
        }
    }
}

impl DatasetOp {
    /// Readings and the request to stop a job go without the write lock.
    pub(super) fn writes(&self) -> bool {
        !matches!(
            self,
            Self::Scope | Self::Compare(_) | Self::RestorePreview(_) | Self::Job | Self::StopJob(_)
        )
    }
}

impl<T> WithPassphrase<T> {
    /// A passphrase is present exactly when the plan needs one, and is acceptable.
    pub(super) fn passphrase_fits(&self, required: bool) -> bool {
        match &self.passphrase {
            None => !required,
            Some(secret) => required && secret.valid(),
        }
    }
}

impl DatasetRequest {
    pub fn scope() -> Self {
        Self {
            version: DATASET_VERSION,
            grant: None,
            op: DatasetOp::Scope,
            person: None,
        }
    }

    /// Ask for the running or last job.
    pub fn job() -> Self {
        Self {
            op: DatasetOp::Job,
            ..Self::scope()
        }
    }

    /// An operation planned under `grant`.
    pub fn new(grant: Grant, op: DatasetOp) -> Self {
        Self {
            version: DATASET_VERSION,
            grant: Some(grant),
            op,
            person: None,
        }
    }

    /// Only `scope` and `job` go without a grant.
    pub(super) fn well_formed(&self) -> bool {
        matches!(self.op, DatasetOp::Scope | DatasetOp::Job) == self.grant.is_none()
    }
}

/// A request that can name the person behind it.
pub trait Write: Operation + Sized {
    fn person(&mut self) -> &mut Option<String>;

    fn by(mut self, person: &str) -> Self {
        *self.person() = Some(person.to_owned());
        self
    }
}

impl Write for Request {
    fn person(&mut self) -> &mut Option<String> {
        &mut self.person
    }
}

impl Write for DatasetRequest {
    fn person(&mut self) -> &mut Option<String> {
        &mut self.person
    }
}

impl Write for ShareRequest {
    fn person(&mut self) -> &mut Option<String> {
        &mut self.person
    }
}

impl Write for ParameterRequest {
    fn person(&mut self) -> &mut Option<String> {
        &mut self.person
    }
}

impl Write for ScheduleRequest {
    fn person(&mut self) -> &mut Option<String> {
        &mut self.person
    }
}

impl Write for UpgradeRequest {
    fn person(&mut self) -> &mut Option<String> {
        &mut self.person
    }
}

/// Whether `request` fits the helper's request limit, including the newline.
pub fn fits(request: &impl Serialize) -> bool {
    fits_apply(request, false)
}

pub fn fits_apply(request: &impl Serialize, needs_passphrase: bool) -> bool {
    // Hex takes two characters for each byte.
    let extra = if needs_passphrase {
        2 * Passphrase::MAX_BYTES + b",\"passphrase_hex\":\"\"".len()
    } else {
        0
    };
    // Count instead of serializing into a buffer that could keep a passphrase.
    let mut size = zino_core::secret::Count::default();
    serde_json::to_writer(&mut size, request).is_ok() && size.0 + extra < MAX_REQUEST
}

/// The subtree `--datasets` grants, bound to the identities of the dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub name: String,
    pub pool_guid: String,
    pub guid: String,
}

/// Every dataset grant as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub grants: Vec<Grant>,
    /// Granted names without a usable dataset, and why.
    pub unavailable: BTreeMap<String, Reason>,
}

impl Scope {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let usable = self.grants.iter().map(|grant| &grant.name);
        usable.chain(self.unavailable.keys()).map(String::as_str)
    }

    /// The narrowest grant for `dataset`, or why it cannot be used now.
    pub fn covering(&self, dataset: &str) -> Option<Result<&Grant, Reason>> {
        let name = narrowest(self.names(), dataset)?;
        let grant = self.grants.iter().find(|grant| grant.name == name);
        Some(grant.ok_or_else(|| self.unavailable[name]))
    }
}

/// What a response carries besides its result; one kind per operation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Payload {
    #[default]
    None,
    /// The pool state after a maintenance command, or the one that refused it.
    Observed(Observed),
    /// Answered to `scope` only.
    Scope(Scope),
    /// Planned snapshots found afterwards, with native creation time in Unix seconds.
    Created(BTreeMap<String, u64>),
    /// The property's rows after a change, as the helper read them.
    Rows(Vec<Row>),
    Comparison(Comparison),
    RestoreReview(RestoreReview),
    Smart(Smart),
    /// The verified size of a published restore.
    Restored(u64),
    Job(Option<Job>),
    /// The exports, shares or settings that a server did not take, values that the module did
    /// not, commands for a schedule that did not work or were left out, or what a loaded key left
    /// unmounted or unshared.
    Refused(Vec<String>),
    /// Which features of a reviewed upgrade are enabled now.
    Upgraded(Vec<String>),
    NfsServer(NfsServer),
    Connections(BTreeSet<Connection>),
    Accounts(SmbAccounts),
    /// Who signed in, answered to the right password only.
    Person(Person),
    Settings(PersonFile),
}

/// One answer: a refusal reason or success, and exactly one payload (ADR 0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    #[serde(default)]
    pub payload: Payload,
    /// What the native command said that failed (ADR 0058).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeText>,
}

impl Response {
    pub fn ok(&self) -> bool {
        self.reason.is_none()
    }

    /// Success with `payload`. The socket sets `read_only` from its own mode.
    pub(super) fn done(payload: Payload) -> Self {
        Self::answer(None, payload)
    }

    pub(super) fn refused(reason: Reason) -> Self {
        Self::answer(Some(reason), Payload::None)
    }

    pub(super) fn of(result: Result<Payload, Reason>) -> Self {
        result.map_or_else(Self::refused, Self::done)
    }

    /// `None` for success; a failed operation may still carry what it read.
    pub(super) fn answer(reason: Option<Reason>, payload: Payload) -> Self {
        Self {
            read_only: false,
            reason,
            payload,
            native: None,
        }
    }

    /// The same answer with the text of the command that failed.
    pub(super) fn telling(self, native: Option<NativeText>) -> Self {
        Self { native, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_that_fits_leaves_room_for_the_longest_passphrase() {
        let longest: Passphrase =
            serde_json::from_value("x".repeat(Passphrase::MAX_BYTES).into()).unwrap();
        let mut outcomes = Vec::new();
        // Only near the limit does the reserve decide.
        for length in MAX_REQUEST - 4 * Passphrase::MAX_BYTES..MAX_REQUEST {
            let plan = |passphrase| WithPassphrase {
                plan: "x".repeat(length),
                passphrase,
            };
            let reserved = fits_apply(&plan(None), true);
            assert_eq!(reserved, fits(&plan(Some(longest.clone()))), "{length}");
            outcomes.push(reserved);
        }
        assert!(outcomes.contains(&true) && outcomes.contains(&false));
    }

    #[test]
    fn a_question_writes_nothing_and_every_request_names_its_person() {
        let parameters = ParameterRequest::new(ParameterOp::MayChange);
        let schedules = ScheduleRequest::new(ScheduleOp::MayChange);
        let upgrade = UpgradeRequest::new(UpgradeOp::MayUpgrade("tank".into()));
        assert!(!parameters.writes() && !schedules.writes() && !upgrade.writes());
        let ada = Some("ada".to_owned());
        assert_eq!(parameters.by("ada").person, ada);
        assert_eq!(schedules.by("ada").person, ada);
        assert_eq!(upgrade.by("ada").person, ada);
        assert_eq!(ShareRequest::new(ShareOp::Scope).by("ada").person, ada);
        assert_eq!(DatasetRequest::scope().by("ada").person, ada);
        assert_eq!(Request::hello().by("ada").person, ada);
    }
}
