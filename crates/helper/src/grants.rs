//! What this helper may change (ADR 0022, ADR 0023).

use std::sync::OnceLock;

use super::{Grant, Reason, Root, Scope};
use zino_core::change::in_subtree;
use zino_core::dataset::{self, valid_name};
use zino_core::query::Query;
use zino_core::zpool::parse_pools;

/// Where a single file may be restored (ADR 0025, ADR 0031).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Restore {
    /// Where the peer could create the file itself.
    #[default]
    AsPeer,
    /// Nowhere: the peer is a service, and its own rights say nothing about the person.
    Refused,
    /// Everywhere in the granted datasets, because root said so.
    Granted,
}

/// One `--datasets` argument, bound to the first dataset that has its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    name: String,
    bound: OnceLock<Grant>,
}

impl Named {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            bound: OnceLock::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The dataset, once it was there.
    pub fn bound(&self) -> Option<&Grant> {
        self.bound.get()
    }

    /// Bind the name if it is still free. It never moves on to another dataset.
    pub(super) async fn check(&self, root: &impl Root) -> Result<&Grant, Reason> {
        match resolve(root, &self.name).await {
            Ok(now) => match self.bound.get_or_init(|| now.clone()) {
                bound if *bound == now => Ok(bound),
                _ => Err(Reason::ScopeChanged),
            },
            Err(GrantError::Missing) if self.bound().is_none() => Err(Reason::GrantMissing),
            Err(GrantError::Missing) => Err(Reason::ScopeChanged),
            Err(_) => Err(Reason::StatusFailed),
        }
    }
}

impl From<Grant> for Named {
    fn from(grant: Grant) -> Self {
        Self {
            name: grant.name.clone(),
            bound: grant.into(),
        }
    }
}

/// Every grant this helper serves. Scrub and TRIM need none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grants {
    datasets: Vec<Named>,
    restore: Restore,
    /// Whether shares of these datasets may change too (ADR 0033).
    shares: bool,
    /// Whether accounts may get, lose or change their SMB password.
    smb_users: bool,
    /// Whether accounts and groups may be created and members changed (ADR 0047).
    people: bool,
    /// Whether the parameters of the ZFS module may change (ADR 0051).
    parameters: bool,
    /// Whether the timers of every pool may change (ADR 0006).
    schedules: bool,
    /// The pools whose features may be enabled, bound like datasets (ADR 0055).
    upgrades: Vec<Named>,
}

impl Grants {
    /// The names from the command line; none is bound yet.
    pub fn new(names: &[String]) -> Self {
        Self {
            datasets: names.iter().map(|name| Named::new(name)).collect(),
            ..Self::default()
        }
    }

    pub fn with_restore(self, restore: Restore) -> Self {
        Self { restore, ..self }
    }

    pub fn restore(&self) -> Restore {
        self.restore
    }

    pub fn with_shares(self, shares: bool) -> Self {
        Self { shares, ..self }
    }

    pub fn with_smb_users(self, smb_users: bool) -> Self {
        Self { smb_users, ..self }
    }

    pub fn with_people(self, people: bool) -> Self {
        Self { people, ..self }
    }

    pub fn with_parameters(self, parameters: bool) -> Self {
        Self { parameters, ..self }
    }

    pub fn with_schedules(self, schedules: bool) -> Self {
        Self { schedules, ..self }
    }

    pub fn with_upgrades(self, pools: &[String]) -> Self {
        let upgrades = pools.iter().map(|name| Named::new(name)).collect();
        Self { upgrades, ..self }
    }

    /// Whether the features of `pool` may be enabled, and it is still the pool that was named.
    pub(super) async fn upgrades(&self, root: &impl Root, pool: &str) -> Result<(), Reason> {
        let named = self.upgrades.iter().find(|named| named.name == pool);
        match named.ok_or(Reason::UpgradeNotGranted)?.check(root).await {
            Err(Reason::GrantMissing) => Err(Reason::UnknownPool),
            Err(Reason::ScopeChanged) => Err(Reason::PoolReplaced),
            checked => checked.map(drop),
        }
    }

    pub fn schedules(&self) -> bool {
        self.schedules
    }

    pub fn parameters(&self) -> bool {
        self.parameters
    }

    pub fn people(&self) -> bool {
        self.people
    }

    pub fn smb_users(&self) -> bool {
        self.smb_users
    }

    pub fn shares(&self) -> bool {
        self.shares
    }

    /// One dataset subtree, as `--datasets` grants it.
    pub fn dataset(grant: Grant) -> Self {
        Self {
            datasets: vec![grant.into()],
            ..Self::default()
        }
    }

    pub fn datasets(&self) -> &[Named] {
        &self.datasets
    }

    /// Check every grant against a fresh reading and bind those that appeared.
    pub async fn scope(&self, root: &impl Root) -> Scope {
        let mut scope = Scope::default();
        for named in &self.datasets {
            match named.check(root).await {
                Ok(grant) => scope.grants.push(grant.clone()),
                Err(reason) => {
                    scope.unavailable.insert(named.name.clone(), reason);
                }
            }
        }
        scope
    }

    /// `grant` is one of ours, with its name and both GUIDs.
    pub(super) fn holds(&self, grant: &Grant) -> Result<(), Reason> {
        let named = self.datasets.iter().find(|named| named.name == grant.name);
        match named.ok_or(Reason::NotGranted)?.bound() {
            Some(bound) if bound == grant => Ok(()),
            Some(_) => Err(Reason::NotGranted),
            None => Err(Reason::GrantMissing),
        }
    }

    /// The narrowest grant whose subtree contains `dataset`.
    pub(super) fn covering(&self, dataset: &str) -> Option<&Named> {
        let names = self.datasets.iter().map(Named::name);
        let name = narrowest(names, dataset)?;
        self.datasets.iter().find(|named| named.name == name)
    }
}

/// The narrowest of these subtrees that contains `dataset`.
pub(super) fn narrowest<'a>(
    names: impl Iterator<Item = &'a str>,
    dataset: &str,
) -> Option<&'a str> {
    names
        .filter(|name| in_subtree(dataset, name))
        .max_by_key(|name| name.len())
}

/// Why a name of `--datasets` stands for no dataset now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantError {
    /// Not a filesystem or volume name.
    InvalidName,
    /// No such filesystem or volume is imported.
    Missing,
    /// The native reading failed or disagreed with itself.
    Unreadable,
}

/// Read the name, pool GUID and dataset GUID of `name` as root.
pub async fn resolve(root: &impl Root, name: &str) -> Result<Grant, GrantError> {
    if !valid_name(name) {
        return Err(GrantError::InvalidName);
    }
    let target = dataset::find(|query| root.read(query), name)
        .await
        .map_err(|_| GrantError::Unreadable)?
        .ok_or(GrantError::Missing)?;
    let pool = name.split('/').next().unwrap_or(name);
    let pools = parse_pools(root.read(Query::PoolList).await.capture(), None)
        .map_err(|_| GrantError::Unreadable)?;
    let pool = pools
        .iter()
        .find(|p| p.name == pool)
        .ok_or(GrantError::Unreadable)?;
    Ok(Grant {
        name: name.to_owned(),
        pool_guid: pool.guid.to_string(),
        guid: target.guid.to_string(),
    })
}

/// A rename or replacement never transfers a grant; a new helper resolves the name again.
pub(super) async fn recheck(root: &impl Root, grant: &Grant) -> Result<(), Reason> {
    Named::from(grant.clone()).check(root).await.map(drop)
}
