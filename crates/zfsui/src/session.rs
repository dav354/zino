//! In-memory browser sessions (ADR 0013). Process exit ends every session.

use std::collections::HashMap;
use std::fmt::Write;
use std::fs::File;
use std::io::{self, Read};
use std::time::{Duration, Instant};

pub const IDLE: Duration = Duration::from_secs(15 * 60);
pub const LIFETIME: Duration = Duration::from_secs(8 * 60 * 60);

pub struct Sessions {
    idle: Duration,
    lifetime: Duration,
    active: HashMap<String, Times>,
}

struct Times {
    created: Instant,
    seen: Instant,
}

impl Times {
    fn valid(&self, now: Instant, idle: Duration, lifetime: Duration) -> bool {
        now.saturating_duration_since(self.seen) < idle
            && now.saturating_duration_since(self.created) < lifetime
    }
}

/// 256 random bits from the kernel as 64 hex digits.
pub fn random_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        }))
}

impl Sessions {
    pub fn new(idle: Duration, lifetime: Duration) -> Self {
        Self {
            idle,
            lifetime,
            active: HashMap::new(),
        }
    }

    /// Start a session with a fresh 256-bit token from the kernel.
    pub fn create(&mut self, now: Instant) -> io::Result<String> {
        let (idle, lifetime) = (self.idle, self.lifetime);
        self.active
            .retain(|_, times| times.valid(now, idle, lifetime));
        let token = random_token()?;
        self.active.insert(
            token.clone(),
            Times {
                created: now,
                seen: now,
            },
        );
        Ok(token)
    }

    /// Accept a live token and extend its idle window; forget expired ones.
    pub fn touch(&mut self, token: &str, now: Instant) -> bool {
        let (idle, lifetime) = (self.idle, self.lifetime);
        match self.active.get_mut(token) {
            Some(times) if times.valid(now, idle, lifetime) => {
                times.seen = now;
                true
            }
            Some(_) => {
                self.active.remove(token);
                false
            }
            None => false,
        }
    }

    /// Check a token without extending it; an open event stream is not activity (ADR 0018).
    pub fn valid(&self, token: &str, now: Instant) -> bool {
        self.active
            .get(token)
            .is_some_and(|times| times.valid(now, self.idle, self.lifetime))
    }

    pub fn remove(&mut self, token: &str) {
        self.active.remove(token);
    }

    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn tokens_are_random_hex() {
        let mut sessions = Sessions::new(IDLE, LIFETIME);
        let now = Instant::now();
        let (a, b) = (sessions.create(now).unwrap(), sessions.create(now).unwrap());
        assert_ne!(a, b);
        assert!(a.len() == 64 && a.bytes().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn activity_extends_the_idle_window_but_not_the_lifetime() {
        let mut sessions = Sessions::new(15 * MIN, 60 * MIN);
        let start = Instant::now();
        let token = sessions.create(start).unwrap();
        for minute in [10, 20, 30, 40, 50] {
            assert!(
                sessions.touch(&token, start + minute * MIN),
                "minute {minute}"
            );
        }
        assert!(!sessions.touch(&token, start + 60 * MIN));
        assert!(sessions.is_empty());
    }

    #[test]
    fn idle_sessions_expire() {
        let mut sessions = Sessions::new(15 * MIN, 60 * MIN);
        let start = Instant::now();
        let token = sessions.create(start).unwrap();
        assert!(!sessions.touch(&token, start + 15 * MIN));
        assert!(
            !sessions.touch(&token, start + MIN),
            "an expired token stays gone"
        );
    }

    #[test]
    fn checking_a_token_does_not_extend_it() {
        let mut sessions = Sessions::new(15 * MIN, 60 * MIN);
        let start = Instant::now();
        let token = sessions.create(start).unwrap();
        assert!(sessions.valid(&token, start + 10 * MIN));
        assert!(!sessions.valid(&token, start + 15 * MIN));
        assert!(!sessions.valid("unknown", start));
    }

    #[test]
    fn logout_and_unknown_tokens() {
        let mut sessions = Sessions::new(IDLE, LIFETIME);
        let now = Instant::now();
        let token = sessions.create(now).unwrap();
        assert!(!sessions.touch("unknown", now));
        sessions.remove(&token);
        assert!(!sessions.touch(&token, now));
    }

    #[test]
    fn expired_sessions_are_pruned_on_login() {
        let mut sessions = Sessions::new(MIN, LIFETIME);
        let start = Instant::now();
        for _ in 0..3 {
            sessions.create(start).unwrap();
        }
        sessions.create(start + 2 * MIN).unwrap();
        assert_eq!(sessions.len(), 1);
    }
}
