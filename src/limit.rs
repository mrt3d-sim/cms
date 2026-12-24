//! How much feedback comes from one place (decision 633), and how much at all. Only in memory, and never the address
//! itself: its sha256 with a random salt chooses a slot, and salt and slots are new every day (UTC). Where a proxy or
//! Docker hides the addresses, everybody is one place.
//!
//! A try of one place counts before it is checked, so a parallel burst gains nothing. What everybody shares is used up
//! only by entries that passed every check: otherwise a few places could close the form for all.

use std::{
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::request::Parts,
};
use sha2::{Digest, Sha256};
use time::Date;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

use crate::App;

/// Where a request comes from. Not `Debug`, so that it gets into no log.
#[derive(Clone, Copy)]
pub struct Place(IpAddr);

impl From<IpAddr> for Place {
    fn from(address: IpAddr) -> Self {
        Self(match address.to_canonical() {
            // Whoever has one address of IPv6 has the whole /64.
            IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() >> 64 << 64).into(),
            v4 => v4,
        })
    }
}

impl FromRequestParts<App> for Place {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Infallible> {
        // Only the last address is from the proxy; the ones before it are what the client sent.
        let named = app.config.client_address_header.as_ref().and_then(|name| {
            let last = parts.headers.get_all(name).iter().next_back()?;
            last.to_str().ok()?.rsplit(',').next()?.trim().parse().ok()
        });
        let peer = || parts.extensions.get::<ConnectInfo<SocketAddr>>();
        let address = named.or_else(|| Some(peer()?.ip()));
        // Without any address the limit for one place is the limit for all.
        Ok(address.unwrap_or(Ipv4Addr::UNSPECIFIED.into()).into())
    }
}

/// `burst` at once, and then one more after each `every`.
struct Rate {
    burst: u32,
    every: Duration,
}

const fn rate(burst: u32, seconds: u64) -> Rate {
    let every = Duration::from_secs(seconds);
    Rate { burst, every }
}

const ONE_SENDER: Rate = rate(5, 600);
const ALL_SENDERS: Rate = rate(60, 30);
/// Questions about the state of an entry.
const ONE_READER: Rate = rate(30, 10);

/// Places share these, so the memory is fixed whatever comes.
const SLOTS: usize = 4096;

/// Requests that may wait for their body or for Turnstile at one moment.
const RUNNING: usize = 32;

pub struct Limits {
    used: Mutex<Used>,
    running: Arc<Semaphore>,
}

/// Each value is the time at which the full burst is there again.
struct Used {
    day: Date,
    salt: [u8; 32],
    senders: Vec<Instant>,
    readers: Vec<Instant>,
    all_senders: Instant,
}

impl Used {
    fn new(day: Date) -> Self {
        let now = Instant::now();
        Self {
            day,
            salt: random(),
            senders: vec![now; SLOTS],
            readers: vec![now; SLOTS],
            all_senders: now,
        }
    }

    fn slot(&self, place: Place) -> usize {
        let hash = Sha256::new()
            .chain_update(self.salt)
            .chain_update(place.0.to_string())
            .finalize();
        usize::from(u16::from_be_bytes([hash[0], hash[1]])) % SLOTS
    }
}

impl Limits {
    pub fn new(today: Date) -> Self {
        Self {
            used: Mutex::new(Used::new(today)),
            running: Arc::new(Semaphore::new(RUNNING)),
        }
    }

    /// One try of a place to send. `Err`: how long to wait for the next one.
    pub fn send(&self, place: Place, today: Date) -> Result<(), Duration> {
        let mut used = self.used(today);
        let slot = used.slot(place);
        take(&mut used.senders[slot], &ONE_SENDER)
    }

    /// One entry that passed every check, from wherever, as `send`.
    pub fn store(&self, today: Date) -> Result<(), Duration> {
        take(&mut self.used(today).all_senders, &ALL_SENDERS)
    }

    /// Until it is dropped, one of the requests that are being handled. `None`: there are too many.
    pub fn start(&self) -> Option<OwnedSemaphorePermit> {
        self.running.clone().try_acquire_owned().ok()
    }

    /// One question about the state of an entry, as `send`.
    pub fn read(&self, place: Place, today: Date) -> Result<(), Duration> {
        let mut used = self.used(today);
        let slot = used.slot(place);
        take(&mut used.readers[slot], &ONE_READER)
    }

    fn used(&self, today: Date) -> MutexGuard<'_, Used> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        if used.day != today {
            *used = Used {
                all_senders: used.all_senders,
                ..Used::new(today)
            };
        }
        used
    }
}

/// `full` is the time at which the full burst is there again. What is refused does not move it.
fn take(full: &mut Instant, rate: &Rate) -> Result<(), Duration> {
    let now = Instant::now();
    let until_full = full.saturating_duration_since(now);
    let wait = until_full.saturating_sub(rate.every * (rate.burst - 1));
    if !wait.is_zero() {
        return Err(wait);
    }
    *full = (*full).max(now) + rate.every;
    Ok(())
}

/// From the operating system, so nobody can guess them.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("a system without random bytes has no TLS either");
    bytes
}

#[cfg(test)]
mod tests {
    use time::Month;
    use tokio::time::advance;

    use super::*;

    fn day(day: u8) -> Date {
        Date::from_calendar_date(2026, Month::December, day).unwrap()
    }

    fn place(address: &str) -> Place {
        address.parse::<IpAddr>().unwrap().into()
    }

    fn sent(limits: &Limits, place: Place) -> usize {
        let sent = (0..100).filter(|_| limits.send(place, day(24)).is_ok());
        sent.count()
    }

    #[tokio::test(start_paused = true)]
    async fn one_place_sends_five_and_then_one_every_ten_minutes() {
        let limits = Limits::new(day(24));
        let one = place("192.0.2.1");
        assert_eq!(sent(&limits, one), 5);
        let wait = limits.send(one, day(24)).unwrap_err();
        assert_eq!(wait, Duration::from_secs(600));
        advance(Duration::from_secs(599)).await;
        assert_eq!(sent(&limits, one), 0);
        advance(Duration::from_secs(1)).await;
        assert_eq!(sent(&limits, one), 1);
        advance(Duration::from_secs(3600)).await;
        assert_eq!(sent(&limits, one), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn all_places_share_a_ceiling_that_stays_on_a_new_day() {
        let limits = Limits::new(day(24));
        let stored = |today| {
            let stored = (0..100).filter(|_| limits.store(day(today)).is_ok());
            stored.count()
        };
        assert_eq!(stored(24), 60);
        let wait = limits.store(day(25)).unwrap_err();
        assert_eq!(wait, Duration::from_secs(30));
        advance(Duration::from_secs(30)).await;
        assert_eq!(stored(25), 1);
        // A place has its own allowance beside it.
        assert_eq!(sent(&limits, place("192.0.2.1")), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn questions_have_an_allowance_of_their_own() {
        let limits = Limits::new(day(24));
        let one = place("2001:db8:1:2::1");
        let read = || (0..100).filter(|_| limits.read(one, day(24)).is_ok());
        assert_eq!(read().count(), 30);
        assert_eq!(sent(&limits, one), 5);
        advance(Duration::from_secs(10)).await;
        assert_eq!(read().count(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_day_has_a_new_salt_and_forgets_every_place() {
        let limits = Limits::new(day(24));
        let one = place("192.0.2.1");
        assert_eq!(sent(&limits, one), 5);
        let salt = limits.used(day(24)).salt;
        assert_eq!(limits.used(day(24)).salt, salt);
        let used = limits.used(day(25));
        assert_ne!(used.salt, salt);
        assert!(used.senders.iter().all(|full| *full <= Instant::now()));
        drop(used);
        assert!(limits.send(one, day(25)).is_ok());
    }

    #[test]
    fn an_address_is_one_place_in_every_spelling() {
        for (a, b, same) in [
            ("192.0.2.1", "::ffff:192.0.2.1", true),
            ("192.0.2.1", "192.0.2.2", false),
            ("2001:db8:1:2::1", "2001:db8:1:2:ffff::9", true),
            ("2001:db8:1:2::1", "2001:db8:1:3::1", false),
        ] {
            assert_eq!(place(a).0 == place(b).0, same, "{a} {b}");
        }
    }
}
