//! How much feedback comes from one place (decision 633). Only in memory, and never the address itself: its sha256 with a
//! random salt chooses a slot, and salt and slots are new every day (UTC). Where a proxy or Docker hides the addresses,
//! everybody is one place.
//!
//! An attempt counts before it is checked, so a parallel burst gains nothing.

use std::{
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::request::Parts,
};
use sha2::{Digest, Sha256};
use time::Date;
use tokio::time::Instant;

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

pub struct Limits(Mutex<Used>);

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
        Self(Mutex::new(Used::new(today)))
    }

    /// One try to send. `Err`: how long to wait for the next one.
    pub fn send(&self, place: Place, today: Date) -> Result<(), Duration> {
        let mut used = self.used(today);
        let slot = used.slot(place);
        let used = &mut *used;
        // The place comes first, so that one alone cannot use up what everybody shares.
        take(&mut [
            (&mut used.senders[slot], &ONE_SENDER),
            (&mut used.all_senders, &ALL_SENDERS),
        ])
    }

    /// One question about the state of an entry, as `send`.
    pub fn read(&self, place: Place, today: Date) -> Result<(), Duration> {
        let mut used = self.used(today);
        let slot = used.slot(place);
        take(&mut [(&mut used.readers[slot], &ONE_READER)])
    }

    fn used(&self, today: Date) -> MutexGuard<'_, Used> {
        let mut used = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if used.day != today {
            *used = Used {
                all_senders: used.all_senders,
                ..Used::new(today)
            };
        }
        used
    }
}

/// One of each or none at all: what one of them refuses does not use up the others.
fn take(all: &mut [(&mut Instant, &Rate)]) -> Result<(), Duration> {
    let now = Instant::now();
    for (full, rate) in all.iter() {
        let until_full = full.saturating_duration_since(now);
        let wait = until_full.saturating_sub(rate.every * (rate.burst - 1));
        if !wait.is_zero() {
            return Err(wait);
        }
    }
    for (full, rate) in all {
        **full = (**full).max(now) + rate.every;
    }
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
    use std::collections::HashSet;

    use time::Month;
    use tokio::time::advance;

    use super::*;

    fn day(day: u8) -> Date {
        Date::from_calendar_date(2026, Month::December, day).unwrap()
    }

    fn place(address: &str) -> Place {
        address.parse::<IpAddr>().unwrap().into()
    }

    /// Places that do not meet in a slot.
    fn places(limits: &Limits) -> impl Iterator<Item = Place> {
        let mut slots = HashSet::new();
        let all = (0..).map(|i| Place::from(IpAddr::from(Ipv4Addr::from_bits(i))));
        all.filter(move |place| slots.insert(limits.used(day(24)).slot(*place)))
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
    async fn all_places_share_a_ceiling_that_one_alone_does_not_reach() {
        let limits = Limits::new(day(24));
        let places: Vec<_> = places(&limits).take(20).collect();
        let sent = |place: &Place| sent(&limits, *place);
        assert_eq!(sent(&places[0]), 5);
        // What the first one was refused has not used up anything.
        assert_eq!(places[1..].iter().map(sent).sum::<usize>(), 55);
        // Also for the next day: only the places are forgotten.
        let wait = limits.send(places[19], day(25)).unwrap_err();
        assert_eq!(wait, Duration::from_secs(30));
        advance(Duration::from_secs(30)).await;
        assert!(limits.send(places[19], day(25)).is_ok());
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
