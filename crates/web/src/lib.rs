//! The browser side: HTTP, templates, sessions and the way from a form to a reviewed plan.
//!
//! Of the helper it uses only what a client needs.

pub mod live;
pub mod messages;
pub mod oidc;
pub mod origin;
pub mod preview;
pub mod server;
pub mod session;
pub mod socket;
mod view;
pub mod web;
mod workflow;

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Lock `shared` also after a panic elsewhere, which must not fail every later request.
fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}
