//! The request and response types on the helper socket.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::change::{
    CloneSnapshot, Create, Destructive, KeyPlan, Passphrase, PropertyChange, Row, Snapshot,
};
use crate::dataset::{Compare, Comparison, RestoreInput, RestorePlan, RestoreReview};
use crate::maintenance::{Observed, Op};

pub const VERSION: u32 = 1;
pub const DATASET_VERSION: u32 = 2;
pub(super) const MAX_REQUEST: u64 = 4096;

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
}

impl Request {
    pub fn hello() -> Self {
        Self {
            version: VERSION,
            op: "hello".into(),
            pool: None,
            guid: None,
            expect: None,
        }
    }

    pub fn apply(op: Op, pool: &str, expect: Observed) -> Self {
        Self {
            version: VERSION,
            op: op.name().into(),
            pool: Some(pool.into()),
            guid: Some(expect.guid.clone()),
            expect: Some(expect),
        }
    }
}

/// A dataset request. Each operation names its own fields; nothing else is accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetRequest {
    pub version: u32,
    pub op: DatasetOp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DatasetOp {
    /// Which subtree this helper may change, checked against a fresh reading.
    Scope,
    /// Create the listed snapshots under the grant the plan was made with.
    Snapshot {
        grant: Grant,
        plan: Snapshot,
    },
    /// Set or inherit one property under the grant the plan was made with.
    Property {
        grant: Grant,
        plan: PropertyChange,
    },
    /// Create a filesystem or volume below a granted filesystem.
    Create {
        grant: Grant,
        plan: Create,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        passphrase: Option<Passphrase>,
    },
    Key {
        grant: Grant,
        plan: KeyPlan,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        passphrase: Option<Passphrase>,
    },
    /// Clone a snapshot to a new dataset inside the same grant.
    Clone {
        grant: Grant,
        plan: CloneSnapshot,
    },
    /// A destroy or rollback with independently reviewed targets.
    Destructive {
        grant: Grant,
        plan: Destructive,
    },
    /// A read-only native comparison inside the same dataset.
    Compare {
        grant: Grant,
        input: Compare,
    },
    RestorePreview {
        grant: Grant,
        input: RestoreInput,
    },
    Restore {
        grant: Grant,
        plan: RestorePlan,
    },
}

impl DatasetRequest {
    pub fn scope() -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Scope,
        }
    }

    pub fn snapshot(grant: Grant, plan: Snapshot) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Snapshot { grant, plan },
        }
    }

    pub fn create(grant: Grant, plan: Create) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Create {
                grant,
                plan,
                passphrase: None,
            },
        }
    }

    pub fn clone_snapshot(grant: Grant, plan: CloneSnapshot) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Clone { grant, plan },
        }
    }

    pub fn destructive(grant: Grant, plan: Destructive) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Destructive { grant, plan },
        }
    }

    pub fn compare(grant: Grant, input: Compare) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Compare { grant, input },
        }
    }

    pub fn restore_preview(grant: Grant, input: RestoreInput) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::RestorePreview { grant, input },
        }
    }

    pub fn restore(grant: Grant, plan: RestorePlan) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Restore { grant, plan },
        }
    }

    pub fn property(grant: Grant, plan: PropertyChange) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Property { grant, plan },
        }
    }
}

/// Whether `request` fits the helper's request limit, including the newline.
pub fn fits(request: &impl Serialize) -> bool {
    fits_apply(request, false)
}

pub(crate) fn fits_apply(request: &impl Serialize, needs_passphrase: bool) -> bool {
    // Quotes and backslashes can double the encoded passphrase size.
    let extra = if needs_passphrase {
        2 * Passphrase::MAX_BYTES + b",\"passphrase\":\"\"".len()
    } else {
        0
    };
    serde_json::to_vec(request).is_ok_and(|body| body.len() + extra < MAX_REQUEST as usize)
}

/// The subtree `--datasets` grants, bound to the identities read at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub name: String,
    pub pool_guid: String,
    pub guid: String,
}

/// Fixed refusal reasons; never raw command output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    WrongPeer,
    BadRequest,
    UnsupportedVersion,
    UnknownOperation,
    ReadOnly,
    InvalidPool,
    UnknownPool,
    IdentityChanged,
    Stale,
    NotAllowed,
    StatusFailed,
    OutputLimit,
    UnsafeFile,
    FileTooLarge,
    NoSpace,
    DestinationExists,
    RestoreTimeout,
    RestoreFailed,
    CommandFailed,
    UnsafeKeyFile,
    KeyUnchanged,
    KeyPartlyApplied,
    /// The granted root was renamed, replaced or removed.
    ScopeChanged,
    /// This helper has no grant, another grant, or the target is outside it.
    NotGranted,
    /// A dataset or snapshot with this name already exists.
    Exists,
    /// The command succeeded but the result could not be read back.
    Unverified,
    /// The pool, dataset type, a feature or a source does not support this value.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RestoreResult {
    Review(RestoreReview),
    Verified(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub ok: bool,
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// The state after the command, or the one that refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<Observed>,
    /// The dataset grant, answered to `scope` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Grant>,
    /// Planned snapshots found afterwards, with native creation time in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<BTreeMap<String, u64>>,
    /// The property's rows after a change, as the helper read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Row>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Comparison>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore: Option<RestoreResult>,
}
