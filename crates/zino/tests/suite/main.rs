//! Everything that can share one process. `host` and `secrets` cannot and say why.

mod broken_pools;
mod cli;
#[path = "../common/mod.rs"]
mod common;
mod datasets;
mod discovery;
mod files;
mod helper;
mod live;
mod maintenance;
mod metrics;
mod oidc;
mod running_system;
mod settings;
mod shares;
mod sign_in;
mod support;
mod web;
mod workspace;
