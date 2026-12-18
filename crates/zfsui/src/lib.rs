//! Read models shared by the explorer's adapters and views.

pub mod pam;
pub mod zpool;

/// One imported pool. Space values are independent native observations.
#[derive(Debug, PartialEq, Eq)]
pub struct PoolSummary {
    pub guid: u64,
    pub name: String,
    pub health: String,
    pub size_bytes: u64,
    pub allocated_bytes: u64,
    pub free_bytes: u64,
}
