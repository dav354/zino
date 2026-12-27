//! What this helper may change, resolved once at startup (ADR 0022, ADR 0023).

use super::{Grant, Reason, Root};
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

/// Every grant this helper serves. Scrub and TRIM need none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grants {
    datasets: Vec<Grant>,
    restore: Restore,
    /// Whether shares of these datasets may change too (ADR 0033).
    shares: bool,
    /// Whether accounts may get, lose or change their SMB password.
    smb_users: bool,
    /// Whether accounts and groups may be created and members changed (ADR 0047).
    people: bool,
}

impl Grants {
    pub fn new(datasets: Vec<Grant>) -> Self {
        Self {
            datasets,
            restore: Restore::default(),
            shares: false,
            smb_users: false,
            people: false,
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
        Self::new(vec![grant])
    }

    pub fn datasets(&self) -> &[Grant] {
        &self.datasets
    }

    /// Whether `grant`, with its name and both GUIDs, is one of ours.
    pub(super) fn holds(&self, grant: &Grant) -> bool {
        self.datasets.contains(grant)
    }
}

/// The narrowest grant whose subtree contains `dataset`.
pub fn covering<'a>(grants: &'a [Grant], dataset: &str) -> Option<&'a Grant> {
    grants
        .iter()
        .filter(|grant| in_subtree(dataset, &grant.name))
        .max_by_key(|grant| grant.name.len())
}

/// Why `--datasets` cannot be served.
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
    match resolve(root, &grant.name).await {
        Ok(current) if current == *grant => Ok(()),
        Ok(_) | Err(GrantError::Missing) => Err(Reason::ScopeChanged),
        Err(_) => Err(Reason::StatusFailed),
    }
}
