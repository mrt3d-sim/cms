//! Limit on sign-in attempts. Client addresses are no help: behind Docker's proxy all clients have the same one.
//!
//! An attempt counts before the passphrase is checked, so a parallel burst gains nothing; a successful one is given back.
//! A browser that signed in before has its own allowance, so a flood of guesses does not lock out the owner.

use std::{
    hash::{BuildHasher, RandomState},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::time::Instant;

/// `burst` attempts at once, and then one more after each `every`.
struct Rate {
    burst: u32,
    every: Duration,
}

const ONE_LOGIN: Rate = Rate {
    burst: 5,
    every: Duration::from_secs(60),
};
const ALL_LOGINS: Rate = Rate {
    burst: 30,
    every: Duration::from_secs(5),
};

/// Logins share these by a keyed hash: fixed memory, and nobody can aim at the slot of another login.
const SLOTS: usize = 1024;

pub struct Limiter {
    slot: RandomState,
    used: Mutex<Used>,
}

struct Used {
    logins: Vec<Allowance>,
    devices: Vec<Allowance>,
    all: Allowance,
}

/// The time at which the full burst is available again.
#[derive(Clone, Copy)]
struct Allowance(Instant);

impl Allowance {
    fn has_one(self, rate: &Rate, now: Instant) -> bool {
        self.0.saturating_duration_since(now) <= rate.every * (rate.burst - 1)
    }
    fn take(&mut self, rate: &Rate, now: Instant) {
        self.0 = self.0.max(now) + rate.every;
    }
    fn give_back(&mut self, rate: &Rate) {
        self.0 -= rate.every;
    }
}

impl Limiter {
    pub fn new() -> Self {
        let unused = Allowance(Instant::now());
        Self {
            slot: RandomState::new(),
            used: Mutex::new(Used {
                logins: vec![unused; SLOTS],
                devices: vec![unused; SLOTS],
                all: unused,
            }),
        }
    }

    /// False: no attempt now. The same for a login that does not exist.
    pub fn take(&self, login: &str, known_device: bool) -> bool {
        let now = Instant::now();
        let slot = self.slot(login);
        let mut used = self.used();
        if known_device {
            let allowed = used.devices[slot].has_one(&ONE_LOGIN, now);
            if allowed {
                used.devices[slot].take(&ONE_LOGIN, now);
            }
            return allowed;
        }
        // Both or none, so that guesses at one login do not use up the attempts of all.
        let allowed =
            used.logins[slot].has_one(&ONE_LOGIN, now) && used.all.has_one(&ALL_LOGINS, now);
        if allowed {
            used.logins[slot].take(&ONE_LOGIN, now);
            used.all.take(&ALL_LOGINS, now);
        }
        allowed
    }

    /// Only after a `take` with the same arguments that returned true.
    pub fn give_back(&self, login: &str, known_device: bool) {
        let slot = self.slot(login);
        let mut used = self.used();
        if known_device {
            used.devices[slot].give_back(&ONE_LOGIN);
        } else {
            used.logins[slot].give_back(&ONE_LOGIN);
            used.all.give_back(&ALL_LOGINS);
        }
    }

    fn slot(&self, login: &str) -> usize {
        self.slot.hash_one(login) as usize % SLOTS
    }

    fn used(&self) -> MutexGuard<'_, Used> {
        self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::advance;

    use super::*;

    fn takes(limiter: &Limiter, login: &str, known_device: bool) -> usize {
        (0..100)
            .filter(|_| limiter.take(login, known_device))
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn one_login_gets_a_burst_and_then_one_per_minute() {
        let limiter = Limiter::new();
        assert_eq!(takes(&limiter, "a", false), 5);
        advance(Duration::from_secs(59)).await;
        assert_eq!(takes(&limiter, "a", false), 0);
        advance(Duration::from_secs(1)).await;
        assert_eq!(takes(&limiter, "a", false), 1);
        advance(Duration::from_secs(3600)).await;
        assert_eq!(takes(&limiter, "a", false), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn many_logins_share_one_limit_but_a_known_device_gets_through() {
        let limiter = Limiter::new();
        let taken = (0..1000).filter(|i| limiter.take(&i.to_string(), false));
        assert_eq!(taken.count(), 30);
        assert!(!limiter.take("owner", false));
        assert_eq!(takes(&limiter, "owner", true), 5);
        advance(Duration::from_secs(5)).await;
        assert!(limiter.take("owner", false));
    }

    #[tokio::test(start_paused = true)]
    async fn guesses_at_one_login_leave_the_others_alone() {
        let limiter = Limiter::new();
        takes(&limiter, "a", false);
        // Another login can share the slot of "a", with a chance of 1 in 1024; three do not.
        assert!((0..3).any(|i| limiter.take(&format!("b{i}"), false)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_success_is_free() {
        let limiter = Limiter::new();
        for known_device in [false, true] {
            for _ in 0..100 {
                assert!(limiter.take("a", known_device));
                limiter.give_back("a", known_device);
            }
            assert_eq!(takes(&limiter, "a", known_device), 5);
        }
    }
}
