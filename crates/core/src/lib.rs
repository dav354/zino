//! Types, rules, parsers and plans. Nothing here starts a process, opens a file or uses a socket.

pub mod accounts;
pub mod acl;
pub mod calendar;
pub mod change;
pub mod config;
pub mod dataset;
pub mod discovery;
pub mod format;
pub mod maintenance;
pub mod native;
pub mod oidc;
pub mod parameter;
#[cfg(test)]
mod proptests;
pub mod query;
pub mod reason;
pub mod record;
pub mod redact;
pub mod redundancy;
pub mod schedule;
pub mod secret;
pub mod seen;
pub mod share;
pub mod smart;
pub mod support;
pub mod task;
pub mod upgrade;
pub mod zpool;
