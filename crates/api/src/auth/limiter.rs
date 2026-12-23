//! How many sign-ins may fail before the server makes the caller wait.
//!
//! Failures are counted in memory, so a restart forgets them, over a sliding window of
//! [`WINDOW`]: by address and username, by address, and by username. Reaching any limit refuses
//! further attempts for [`BLOCK`]. An unknown username counts exactly like a real one.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gridflow_store::normalize_username;
use sha2::{Digest, Sha256};

/// How long a failure counts.
pub const WINDOW: Duration = Duration::from_secs(15 * 60);
/// How long attempts are refused after the failure that reached a limit.
pub const BLOCK: Duration = Duration::from_secs(15 * 60);
/// The failures of one username from one address that block that username from that address.
pub const MAX_PER_ADDRESS_AND_USERNAME: usize = 5;
/// The failures from one address, with any username, that block the address.
pub const MAX_PER_ADDRESS: usize = 20;
/// The failures of one username, from any address, that block the username. Higher than the
/// others, so that locking somebody else out takes more than one address.
pub const MAX_PER_USERNAME: usize = 50;
/// The most counters kept at once, shared equally by the three kinds.
pub const MAX_ENTRIES: usize = 10_000;

/// The wait answered when a limit is taken up by attempts whose passwords are still being
/// checked: most of them end well before this.
const IN_FLIGHT_WAIT: Duration = Duration::from_secs(1);

/// A username as the counters know it: a hash of its normalised form. It takes the same room
/// however long the text is, and a password typed there by mistake is not kept in memory.
type UsernameKey = [u8; 32];

fn username_key(username: &str) -> UsernameKey {
    Sha256::digest(normalize_username(username).as_bytes()).into()
}

/// The address as the counters know it: an IPv6 address by its /64, which is what one customer
/// gets, and an IPv4-mapped one as the IPv4 address it is.
fn address_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from_bits(ip.to_bits() & (u128::MAX << 64))),
        ipv4 => ipv4,
    }
}

/// The attempts of one address, username or both.
struct Counter {
    /// When the failures that still count happened, oldest first; never more than the limit.
    failures: VecDeque<Instant>,
    /// The attempts whose password is being checked right now.
    in_flight: usize,
    /// When the counter last changed.
    touched: Instant,
}

impl Counter {
    /// How much longer attempts are refused because the failures reached `limit`.
    fn blocked_for(&self, limit: usize, now: Instant) -> Option<Duration> {
        if self.failures.len() < limit {
            return None;
        }
        let left = BLOCK.saturating_sub(now.saturating_duration_since(*self.failures.back()?));
        (!left.is_zero()).then_some(left)
    }

    /// Forgets the failures that no longer count.
    fn expire(&mut self, limit: usize, now: Instant) {
        if self.failures.len() >= limit {
            if self.blocked_for(limit, now).is_none() {
                self.failures.clear();
            }
            return;
        }
        while let Some(oldest) = self.failures.front()
            && now.saturating_duration_since(*oldest) >= WINDOW
        {
            self.failures.pop_front();
        }
    }

    fn is_idle(&self) -> bool {
        self.failures.is_empty() && self.in_flight == 0
    }
}

/// The counters of one kind, all with the same limit.
struct Counters<K> {
    limit: usize,
    by_key: HashMap<K, Counter>,
}

impl<K: Copy + Eq + Hash> Counters<K> {
    /// The most counters of one kind. Each kind has its own room, so that flooding the server
    /// with made-up usernames cannot push out the counters of addresses, nor the reverse.
    const CAPACITY: usize = MAX_ENTRIES / 3;

    fn new(limit: usize) -> Counters<K> {
        Counters {
            limit,
            by_key: HashMap::new(),
        }
    }

    /// How long `key` must wait before another attempt, if it must.
    fn wait(&mut self, key: K, now: Instant) -> Option<Duration> {
        let limit = self.limit;
        let counter = self.by_key.get_mut(&key)?;
        counter.expire(limit, now);
        counter.blocked_for(limit, now).or_else(|| {
            (counter.failures.len() + counter.in_flight >= limit).then_some(IN_FLIGHT_WAIT)
        })
    }

    fn start(&mut self, key: K, now: Instant) {
        let counter = self.counter(key, now);
        counter.in_flight += 1;
        counter.touched = now;
    }

    fn finish(&mut self, key: K) {
        if let Some(counter) = self.by_key.get_mut(&key) {
            counter.in_flight = counter.in_flight.saturating_sub(1);
            if counter.is_idle() {
                self.by_key.remove(&key);
            }
        }
    }

    /// Counts a failure. One that arrives while `key` is already blocked does not extend the
    /// wait.
    fn fail(&mut self, key: K, now: Instant) {
        let limit = self.limit;
        let counter = self.counter(key, now);
        counter.expire(limit, now);
        if counter.failures.len() < limit {
            counter.failures.push_back(now);
            counter.touched = now;
        }
    }

    fn forget_failures(&mut self, key: K) {
        if let Some(counter) = self.by_key.get_mut(&key) {
            counter.failures.clear();
            if counter.is_idle() {
                self.by_key.remove(&key);
            }
        }
    }

    fn counter(&mut self, key: K, now: Instant) -> &mut Counter {
        if self.by_key.len() >= Self::CAPACITY && !self.by_key.contains_key(&key) {
            self.make_room(now);
        }
        self.by_key.entry(key).or_insert_with(|| Counter {
            failures: VecDeque::new(),
            in_flight: 0,
            touched: now,
        })
    }

    /// Drops the counters that count nothing any more and, if there is still no room, the one
    /// unused for longest. A counter that is blocking somebody, or has an attempt in flight,
    /// goes only when all of them do: otherwise an attacker could unblock itself by flooding.
    fn make_room(&mut self, now: Instant) {
        let limit = self.limit;
        self.by_key.retain(|_, counter| {
            counter.expire(limit, now);
            !counter.is_idle()
        });
        while self.by_key.len() >= Self::CAPACITY {
            let Some(oldest) = self
                .by_key
                .iter()
                .min_by_key(|(_, counter)| {
                    let in_use = counter.in_flight > 0 || counter.failures.len() >= limit;
                    (in_use, counter.touched)
                })
                .map(|(key, _)| *key)
            else {
                return;
            };
            self.by_key.remove(&oldest);
        }
    }
}

struct Tables {
    pairs: Counters<(IpAddr, UsernameKey)>,
    addresses: Counters<IpAddr>,
    usernames: Counters<UsernameKey>,
}

impl Tables {
    fn check(&mut self, address: IpAddr, username: UsernameKey, now: Instant) -> Option<Duration> {
        [
            self.pairs.wait((address, username), now),
            self.addresses.wait(address, now),
            self.usernames.wait(username, now),
        ]
        .into_iter()
        .flatten()
        .max()
    }

    fn fail(&mut self, address: IpAddr, username: UsernameKey, now: Instant) {
        self.pairs.fail((address, username), now);
        self.addresses.fail(address, now);
        self.usernames.fail(username, now);
    }

    fn start(&mut self, address: IpAddr, username: UsernameKey, now: Instant) {
        self.pairs.start((address, username), now);
        self.addresses.start(address, now);
        self.usernames.start(username, now);
    }

    #[cfg(test)]
    fn sizes(&self) -> [usize; 3] {
        [
            self.pairs.by_key.len(),
            self.addresses.by_key.len(),
            self.usernames.by_key.len(),
        ]
    }

    fn finish(&mut self, address: IpAddr, username: UsernameKey) {
        self.pairs.finish((address, username));
        self.addresses.finish(address);
        self.usernames.finish(username);
    }
}

/// The shared count of failed sign-ins. Cheap to clone: clones share the same counters.
#[derive(Clone)]
pub struct LoginLimiter {
    tables: Arc<Mutex<Tables>>,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl LoginLimiter {
    /// A limiter that reads the time from `clock`, for tests that cannot wait.
    pub fn with_clock(clock: impl Fn() -> Instant + Send + Sync + 'static) -> LoginLimiter {
        LoginLimiter {
            tables: Arc::new(Mutex::new(Tables {
                pairs: Counters::new(MAX_PER_ADDRESS_AND_USERNAME),
                addresses: Counters::new(MAX_PER_ADDRESS),
                usernames: Counters::new(MAX_PER_USERNAME),
            })),
            clock: Arc::new(clock),
        }
    }

    /// The limiter's current time, to pass to its other methods.
    pub fn now(&self) -> Instant {
        (self.clock)()
    }

    /// Whether `username` may try to sign in from `ip`; the error is how long to wait.
    ///
    /// It reserves nothing: parallel requests can all pass it before any of them fails. Code
    /// that checks a password uses [`LoginLimiter::begin`].
    pub fn check(&self, ip: IpAddr, username: &str, now: Instant) -> Result<(), Duration> {
        let (address, username) = (address_key(ip), username_key(username));
        let wait = self.tables().check(address, username, now);
        wait.map_or(Ok(()), Err)
    }

    /// Counts a failed sign-in, against all three limits.
    pub fn record_failure(&self, ip: IpAddr, username: &str, now: Instant) {
        let (address, username) = (address_key(ip), username_key(username));
        self.tables().fail(address, username, now);
    }

    /// Forgets the failures of `username` from `ip`. Those of the address and of the username
    /// elsewhere still count: signing in to one account must not buy guesses at another.
    pub fn record_success(&self, ip: IpAddr, username: &str, _now: Instant) {
        let pair = (address_key(ip), username_key(username));
        self.tables().pairs.forget_failures(pair);
    }

    /// [`LoginLimiter::check`], and in the same step takes a place under every limit until the
    /// returned attempt ends. With at most as many attempts in flight as failures are left, the
    /// limits hold however many requests arrive together.
    pub fn begin(
        &self,
        ip: IpAddr,
        username: &str,
        now: Instant,
    ) -> Result<LoginAttempt, Duration> {
        let (address, username) = (address_key(ip), username_key(username));
        let mut tables = self.tables();
        if let Some(wait) = tables.check(address, username, now) {
            return Err(wait);
        }
        tables.start(address, username, now);
        drop(tables);
        Ok(LoginAttempt {
            limiter: self.clone(),
            address,
            username,
            started: now,
            open: true,
        })
    }

    /// Whether `ip` may try a secret that belongs to no user, such as a setup code. It shares
    /// the per-address limit with sign-ins and touches no username.
    ///
    /// It reserves nothing, so the secret must be compared, and the failure recorded, without
    /// waiting for anything in between.
    pub fn check_address(&self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let wait = self.tables().addresses.wait(address_key(ip), now);
        wait.map_or(Ok(()), Err)
    }

    /// Counts a failure against the per-address limit alone.
    pub fn record_address_failure(&self, ip: IpAddr, now: Instant) {
        self.tables().addresses.fail(address_key(ip), now);
    }

    fn tables(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for LoginLimiter {
    fn default() -> Self {
        LoginLimiter::with_clock(Instant::now)
    }
}

/// A sign-in whose password is being checked.
///
/// Dropping it counts as a failure: a caller that hangs up before the answer has made the server
/// check a password all the same.
#[must_use = "dropping an attempt counts it as a failure"]
pub struct LoginAttempt {
    limiter: LoginLimiter,
    address: IpAddr,
    username: UsernameKey,
    started: Instant,
    open: bool,
}

impl LoginAttempt {
    /// The credentials were wrong.
    pub fn failed(mut self, now: Instant) {
        self.fail(now);
    }

    /// The credentials were right.
    pub fn succeeded(mut self) {
        self.open = false;
        let mut tables = self.limiter.tables();
        tables.finish(self.address, self.username);
        tables.pairs.forget_failures((self.address, self.username));
    }

    /// The credentials could not be checked, because the server failed: nothing is counted.
    pub fn abandoned(mut self) {
        self.open = false;
        self.limiter.tables().finish(self.address, self.username);
    }

    fn fail(&mut self, now: Instant) {
        self.open = false;
        let mut tables = self.limiter.tables();
        tables.finish(self.address, self.username);
        tables.fail(self.address, self.username, now);
    }
}

impl Drop for LoginAttempt {
    fn drop(&mut self) {
        if self.open {
            self.fail(self.started);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const MINUTE: Duration = Duration::from_secs(60);

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    /// The `n`th address of 10.0.0.0/8.
    fn address(n: usize) -> IpAddr {
        IpAddr::V4(Ipv4Addr::from_bits(0x0A00_0000 + u32::try_from(n).unwrap()))
    }

    fn fail(limiter: &LoginLimiter, times: usize, ip: IpAddr, username: &str, now: Instant) {
        for _ in 0..times {
            limiter.record_failure(ip, username, now);
        }
    }

    #[test]
    fn five_failures_block_the_username_from_that_address_only() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        fail(&limiter, 4, address(1), "daniel", now);
        assert_eq!(limiter.check(address(1), "daniel", now), Ok(()));
        fail(&limiter, 1, address(1), "daniel", now);
        assert_eq!(limiter.check(address(1), "daniel", now), Err(BLOCK));
        assert_eq!(limiter.check(address(2), "daniel", now), Ok(()));
        assert_eq!(limiter.check(address(1), "maria", now), Ok(()));
    }

    #[test]
    fn a_block_ends_fifteen_minutes_after_the_last_failure_and_is_not_extended() {
        let limiter = LoginLimiter::default();
        let start = Instant::now();
        for minute in 0..5 {
            limiter.record_failure(address(1), "daniel", start + minute * MINUTE);
        }
        limiter.record_failure(address(1), "daniel", start + 10 * MINUTE);
        let check = |minute| limiter.check(address(1), "daniel", start + minute * MINUTE);
        assert_eq!(check(10), Err(9 * MINUTE));
        assert_eq!(check(18), Err(MINUTE));
        assert_eq!(check(19), Ok(()));
        fail(&limiter, 4, address(1), "daniel", start + 19 * MINUTE);
        assert_eq!(check(19), Ok(()), "the count starts again after a block");
    }

    #[test]
    fn a_failure_stops_counting_after_fifteen_minutes() {
        let limiter = LoginLimiter::default();
        let start = Instant::now();
        limiter.record_failure(address(1), "daniel", start);
        fail(&limiter, 3, address(1), "daniel", start + 10 * MINUTE);
        let later = start + 15 * MINUTE;
        limiter.record_failure(address(1), "daniel", later);
        assert_eq!(limiter.check(address(1), "daniel", later), Ok(()));
        limiter.record_failure(address(1), "daniel", later);
        assert_eq!(limiter.check(address(1), "daniel", later), Err(BLOCK));
    }

    #[test]
    fn twenty_failures_block_the_address_for_every_username() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for n in 0..19 {
            limiter.record_failure(address(1), &format!("user{n}"), now);
        }
        assert_eq!(limiter.check(address(1), "daniel", now), Ok(()));
        limiter.record_failure(address(1), "user19", now);
        assert_eq!(limiter.check(address(1), "daniel", now), Err(BLOCK));
        assert_eq!(limiter.check(address(2), "daniel", now), Ok(()));
        assert_eq!(
            limiter.check(address(1), "daniel", now + 15 * MINUTE),
            Ok(())
        );
    }

    #[test]
    fn fifty_failures_block_the_username_from_everywhere() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for n in 0..49 {
            limiter.record_failure(address(n), "daniel", now);
        }
        assert_eq!(limiter.check(address(99), "daniel", now), Ok(()));
        limiter.record_failure(address(49), "daniel", now);
        assert_eq!(limiter.check(address(99), "daniel", now), Err(BLOCK));
        assert_eq!(limiter.check(address(99), "maria", now), Ok(()));
        assert_eq!(
            limiter.check(address(99), "daniel", now + 15 * MINUTE),
            Ok(())
        );
    }

    #[test]
    fn a_success_clears_only_that_username_from_that_address() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for _ in 0..4 {
            fail(&limiter, 4, address(1), "daniel", now);
            limiter.record_success(address(1), "daniel", now);
        }
        fail(&limiter, 3, address(1), "maria", now);
        assert_eq!(limiter.check(address(1), "daniel", now), Ok(()));
        limiter.record_failure(address(1), "maria", now);
        assert_eq!(limiter.check(address(1), "daniel", now), Err(BLOCK));
        for n in 2..36 {
            limiter.record_failure(address(n), "daniel", now);
        }
        assert_eq!(limiter.check(address(99), "daniel", now), Err(BLOCK));
    }

    #[test]
    fn ipv6_counts_by_64_and_a_mapped_address_is_its_ipv4() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for n in 1..=5 {
            limiter.record_failure(ip(&format!("2001:db8:1:2:{n}::1")), "daniel", now);
        }
        assert!(limiter.check(ip("2001:db8:1:2::9"), "daniel", now).is_err());
        assert_eq!(limiter.check(ip("2001:db8:1:3::9"), "daniel", now), Ok(()));
        fail(&limiter, 5, ip("::ffff:192.0.2.1"), "daniel", now);
        assert!(limiter.check(ip("192.0.2.1"), "daniel", now).is_err());
        assert_eq!(limiter.check(ip("192.0.2.2"), "daniel", now), Ok(()));
        assert_eq!(limiter.check(ip("::ffff:192.0.2.2"), "daniel", now), Ok(()));
    }

    #[test]
    fn case_and_spaces_do_not_make_another_username() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for username in ["daniel", "DANIEL", "  daniel", "Daniel ", "\tdaniel\n"] {
            limiter.record_failure(address(1), username, now);
        }
        assert!(limiter.check(address(1), "dAnIeL", now).is_err());
    }

    #[test]
    fn failures_without_a_username_count_by_address_only() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for n in 0..60 {
            limiter.record_address_failure(address(n), now);
        }
        assert_eq!(limiter.check(address(99), "", now), Ok(()));
        for _ in 0..18 {
            limiter.record_address_failure(address(1), now);
        }
        assert_eq!(limiter.check_address(address(1), now), Ok(()));
        limiter.record_failure(address(1), "daniel", now);
        assert_eq!(limiter.check_address(address(1), now), Err(BLOCK));
        assert_eq!(limiter.check(address(1), "daniel", now), Err(BLOCK));
        assert_eq!(limiter.check_address(address(2), now), Ok(()));
        assert_eq!(limiter.check_address(address(1), now + 15 * MINUTE), Ok(()));
    }

    #[test]
    fn attempts_in_flight_take_a_place_under_the_limit() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let mut attempts: Vec<_> = (0..5)
            .map(|_| limiter.begin(address(1), "daniel", now).unwrap())
            .collect();
        assert_eq!(
            limiter.begin(address(1), "daniel", now).err(),
            Some(IN_FLIGHT_WAIT)
        );
        attempts.pop().unwrap().abandoned();
        attempts.push(limiter.begin(address(1), "daniel", now).unwrap());
        attempts.pop().unwrap().succeeded();
        for attempt in attempts {
            attempt.failed(now);
        }
        assert_eq!(limiter.check(address(1), "daniel", now), Ok(()));
        drop(limiter.begin(address(1), "daniel", now).unwrap());
        assert_eq!(
            limiter.begin(address(1), "daniel", now).err(),
            Some(BLOCK),
            "an attempt whose caller hung up counts as a failure"
        );
    }

    #[test]
    fn an_attempt_that_did_not_fail_leaves_no_counter() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        for end in [LoginAttempt::abandoned, LoginAttempt::succeeded] {
            let attempt = limiter.begin(address(1), "daniel", now).unwrap();
            assert_eq!(limiter.tables().sizes(), [1, 1, 1]);
            end(attempt);
            assert_eq!(limiter.tables().sizes(), [0, 0, 0]);
        }
    }

    #[test]
    fn attempts_in_flight_hold_the_address_and_username_limits_too() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let by_address: Vec<_> = (0..20)
            .map(|n| limiter.begin(address(1), &format!("user{n}"), now).unwrap())
            .collect();
        assert!(limiter.begin(address(1), "other", now).is_err());
        let by_username: Vec<_> = (0..50)
            .map(|n| limiter.begin(address(100 + n), "daniel", now).unwrap())
            .collect();
        assert!(limiter.begin(address(2), "daniel", now).is_err());
        for attempt in by_address.into_iter().chain(by_username) {
            attempt.succeeded();
        }
        assert!(limiter.begin(address(1), "daniel", now).is_ok());
    }

    #[test]
    fn the_counters_are_bounded_and_a_flood_unblocks_nobody() {
        let limiter = LoginLimiter::default();
        let start = Instant::now();
        fail(&limiter, 5, address(0), "daniel", start);
        for n in 0..20 {
            limiter.record_failure(address(1), &format!("user{n}"), start);
        }
        for n in 0..50 {
            limiter.record_failure(address(100 + n), "maria", start);
        }
        let later = start + MINUTE;
        for n in 0..4_000 {
            let long = format!("{n}{}", "x".repeat(200));
            limiter.record_failure(address(10_000 + n), &long, later);
        }
        assert!(limiter.tables().sizes().iter().sum::<usize>() <= MAX_ENTRIES);
        assert!(limiter.check(address(0), "daniel", later).is_err());
        assert!(limiter.check(address(1), "anybody", later).is_err());
        assert!(limiter.check(address(2), "maria", later).is_err());
        assert_eq!(limiter.check(address(2), "daniel", later), Ok(()));
        fail(&limiter, 5, address(3), "ana", later);
        assert!(
            limiter.check(address(3), "ana", later).is_err(),
            "a newcomer is still counted when there is no room"
        );
        let end = later + 15 * MINUTE;
        limiter.record_failure(address(4), "luis", end);
        assert_eq!(limiter.tables().sizes(), [1, 1, 1], "old counters go first");
    }
}
