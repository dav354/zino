//! Read models shared by the explorer's adapters and views.

use serde::{Serialize, Serializer};

pub mod change;
pub mod cli;
pub mod dataset;
pub mod discovery;
pub mod format;
pub mod helper;
pub mod host;
pub mod live;
pub mod maintenance;
mod messages;
pub mod metrics;
pub mod pam;
mod preview;
#[cfg(test)]
mod properties;
pub mod query;
pub mod reason;
pub mod secret;
pub mod server;
pub mod session;
pub mod smart;
pub mod task;
mod view;
pub mod web;
mod workflow;
pub mod zpool;

/// One imported pool. Space values are independent native observations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PoolSummary {
    /// A string in JSON: JavaScript numbers lose precision above 2^53.
    #[serde(serialize_with = "decimal_string")]
    pub guid: u64,
    pub name: String,
    pub health: String,
    pub size_bytes: u64,
    pub allocated_bytes: u64,
    pub free_bytes: u64,
}

fn decimal_string<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}
