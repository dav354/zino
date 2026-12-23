//! Reviewed plans waiting for Apply: single-use, bound to one session, valid for two minutes.
//!
//! An irreversible plan also carries the name the operator must type before it runs.

use std::collections::HashMap;
use std::sync::Mutex;

use tokio::time::Instant;

use super::PLAN_LIFETIME;

pub(crate) struct Plans<T>(Mutex<HashMap<String, Stored<T>>>);

struct Stored<T> {
    session: String,
    created: Instant,
    confirm: Option<String>,
    work: T,
}

/// What Apply found under a plan ID.
pub(crate) enum Taken<T> {
    /// Unknown, already used, or another session's plan, which stays untouched.
    Missing,
    Expired(T),
    /// The typed name differs from the target; the plan is used up.
    Unconfirmed(T),
    Ready(T),
}

impl<T> Plans<T> {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }

    /// Store `work` for `session`, dropping expired plans. `confirm` is the name to type.
    pub(crate) fn insert(&self, session: &str, work: T, confirm: Option<String>) -> Option<String> {
        let id = crate::session::random_token().ok()?;
        let mut plans = self.0.lock().unwrap_or_else(|p| p.into_inner());
        plans.retain(|_, plan| plan.created.elapsed() < PLAN_LIFETIME);
        plans.insert(
            id.clone(),
            Stored {
                session: session.into(),
                created: Instant::now(),
                confirm,
                work,
            },
        );
        Some(id)
    }

    /// Take a plan for Apply. Taking it under the lock makes it single-use, even across tabs.
    pub(crate) fn take(&self, id: &str, session: &str, typed: &str) -> Taken<T> {
        let stored = {
            let mut plans = self.0.lock().unwrap_or_else(|p| p.into_inner());
            match plans.get(id) {
                Some(plan) if plan.session == session => plans.remove(id),
                _ => None,
            }
        };
        let Some(stored) = stored else {
            return Taken::Missing;
        };
        if stored.created.elapsed() >= PLAN_LIFETIME {
            return Taken::Expired(stored.work);
        }
        match stored.confirm {
            // Byte for byte: no trimming, case folding or normalization.
            Some(name) if name != typed => Taken::Unconfirmed(stored.work),
            _ => Taken::Ready(stored.work),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(taken: Taken<u8>) -> Option<u8> {
        match taken {
            Taken::Ready(work) => Some(work),
            _ => None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn plans_are_single_use_session_bound_and_expire() {
        let plans = Plans::new();
        let id = plans.insert("alice", 1, None).unwrap();
        assert!(matches!(plans.take(&id, "other", ""), Taken::Missing));
        assert_eq!(ready(plans.take(&id, "alice", "")), Some(1));
        assert!(matches!(plans.take(&id, "alice", ""), Taken::Missing));
        let old = plans.insert("alice", 2, None).unwrap();
        tokio::time::advance(PLAN_LIFETIME).await;
        assert!(matches!(plans.take(&old, "alice", ""), Taken::Expired(2)));
    }

    #[tokio::test]
    async fn an_irreversible_plan_needs_the_exact_name() {
        let plans = Plans::new();
        for typed in [
            "",
            "tank/media/ol",
            "tank/media/old ",
            "TANK/media/old",
            " tank/media/old",
        ] {
            let id = plans
                .insert("alice", 3, Some("tank/media/old".into()))
                .unwrap();
            assert!(
                matches!(plans.take(&id, "alice", typed), Taken::Unconfirmed(3)),
                "{typed:?}"
            );
            assert!(matches!(
                plans.take(&id, "alice", "tank/media/old"),
                Taken::Missing
            ));
        }
        let id = plans
            .insert("alice", 4, Some("tank/media/old".into()))
            .unwrap();
        assert_eq!(ready(plans.take(&id, "alice", "tank/media/old")), Some(4));
    }
}
