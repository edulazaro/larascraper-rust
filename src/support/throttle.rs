use std::collections::BTreeMap;

use laravel::cache::{self, LockTimeout, Repository};
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

use crate::config::{ThrottlePolicy, config};
use crate::error::{Result, ThrottledException};

/// Cache entry holding the state for one throttle key.
const PREFIX: &str = "larascraper:throttle:";

/// What is known about one exit while it is locked out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lockout {
    /// The seconds of the last lockout, doubled on every further refusal.
    pub lock_time: i64,
    /// When the lockout ends, as a Unix timestamp.
    pub lock_until: i64,
}

/// Everything known about one throttle key: the last reserved slot and every exit that was refused.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThrottleState {
    /// When the last request was scheduled to go out.
    #[serde(rename = "_last", default)]
    pub last: i64,
    /// The exits that were refused, by label.
    #[serde(flatten)]
    pub exits: BTreeMap<String, Lockout>,
}

/// Per-target request pacing and proxy lockout.
///
/// Sites that dislike being scraped rarely say so politely: they answer 403 and stop serving that IP
/// for a while. Two things keep a scraper welcome, and this type holds both:
///
/// - **Pacing.** Requests to the same target are spaced apart, across every process that runs them.
///   Queue workers, web requests and commands share one schedule instead of each keeping its own.
/// - **Lockout.** When a proxy is refused, it stops being used for that target for a while. The wait
///   doubles each time it is refused again, and resets the moment it succeeds.
///
/// Both are scoped by a throttle key, a string the scraper chooses, not the host. Scrapers that want
/// to share a budget simply share a key.
///
/// State lives in one cache entry per key, `larascraper:throttle:{key}`, so a full picture costs a
/// single read. Absent proxies are healthy: nothing is written until something is refused. The entry
/// expires on its own once the last lockout has elapsed.
///
/// Doing nothing is the default: with no configuration for a key, requests are neither paced nor
/// locked out, and the cache is never touched.
#[derive(Debug, Clone)]
pub struct Throttle {
    key: String,
}

impl Throttle {
    /// The label of the exit that uses no proxy, so it can be locked out too.
    pub const DIRECT: &'static str = "direct";

    /// The throttle for `key`.
    pub fn new(key: impl Into<String>) -> Self {
        Self { key: key.into() }
    }

    /// Wait until this target may be contacted again, and return the seconds spent waiting.
    ///
    /// A slot is reserved before sleeping, and the reservation is what the lock protects, not the
    /// sleep. Reading when the last request went out and then waiting on it is a race: three workers
    /// waking together read the same answer and fire at the same instant. Reserving first hands them
    /// three different slots, and they sleep in parallel.
    ///
    /// # Errors
    ///
    /// Fails with [`ThrottledException`] when the slot is further away than `max_wait`.
    pub async fn pace(&self) -> Result<u64> {
        let interval = self.setting(|policy| policy.interval);

        if interval == 0 {
            return Ok(0);
        }

        let wait = self.reserve(interval).await?;

        if wait > 0 {
            laravel::task::sleep((wait as i64).seconds()).await;
        }

        Ok(wait)
    }

    /// Claim the next free slot for this target and return the seconds until it.
    ///
    /// The critical section is two cache operations long. A lock that cannot be had falls through to
    /// the unguarded claim: pacing that occasionally lets two requests through together is still
    /// better than no pacing at all.
    async fn reserve(&self, interval: u64) -> Result<u64> {
        let store = self.store()?;
        let lock = store.lock(&format!("{PREFIX}lock:{}", self.key), 10.seconds());
        let claimer = self.clone();

        let reserved = lock
            .block(2.seconds())
            .get(move || async move { Ok(claimer.claim(interval).await) })
            .await;

        match reserved {
            Ok(outcome) => outcome,
            Err(error) if error.is::<LockTimeout>() => self.claim(interval).await,
            Err(error) => Err(error.into()),
        }
    }

    /// Move the schedule forward by one interval and return the wait it implies.
    async fn claim(&self, interval: u64) -> Result<u64> {
        let now = self.now();
        let mut state = self.state().await?;
        let slot = now.max(state.last + interval as i64);
        let wait = (slot - now) as u64;
        let max_wait = self.setting(|policy| policy.max_wait);

        if max_wait > 0 && wait > max_wait {
            return Err(ThrottledException::new(wait).into());
        }

        state.last = slot;
        self.store_state(&state).await?;

        Ok(wait)
    }

    /// The proxies currently locked out for this target, as their labels.
    pub async fn locked_out(&self) -> Result<Vec<String>> {
        let now = self.now();

        Ok(self
            .state()
            .await?
            .exits
            .into_iter()
            .filter(|(_, lockout)| lockout.lock_until > now)
            .map(|(label, _)| label)
            .collect())
    }

    /// Whether this proxy may be used against this target right now.
    pub async fn available(&self, label: &str) -> Result<bool> {
        let now = self.now();

        Ok(self
            .state()
            .await?
            .exits
            .get(label)
            .is_none_or(|lockout| lockout.lock_until <= now))
    }

    /// Seconds until the first locked-out proxy frees up, or `0` if any is free.
    pub async fn next_free_in<S: AsRef<str>>(&self, labels: &[S]) -> Result<i64> {
        let now = self.now();
        let state = self.state().await?;

        Ok(labels
            .iter()
            .map(|label| {
                state
                    .exits
                    .get(label.as_ref())
                    .map_or(0, |lockout| (lockout.lock_until - now).max(0))
            })
            .min()
            .unwrap_or(0))
    }

    /// Record that this proxy was refused: lock it out, twice as long as last time. Returns the
    /// seconds it is locked out for.
    ///
    /// The wait itself carries the escalation, so nothing counts attempts. A first refusal waits
    /// `lock_base`; a proxy refused again while still remembered waits double, up to `lock_max`. One
    /// that has been quiet long enough for its entry to expire starts over at the base.
    pub async fn lock_out(&self, label: &str) -> Result<i64> {
        let base = self.setting(|policy| policy.lock_base) as i64;
        let max = self.setting(|policy| policy.lock_max) as i64;

        let mut state = self.state().await?;
        let previous = state.exits.get(label).map_or(0, |lockout| lockout.lock_time);
        let lock_time = (if previous > 0 { previous * 2 } else { base }).min(max);

        state.exits.insert(
            label.to_owned(),
            Lockout {
                lock_time,
                lock_until: self.now() + lock_time,
            },
        );

        self.store_state(&state).await?;

        Ok(lock_time)
    }

    /// Record that this proxy worked: forget it was ever refused.
    ///
    /// The whole entry goes, not just the deadline: a proxy that recovers should not carry the
    /// penalty of a bad afternoon into its next refusal.
    pub async fn succeeded(&self, label: &str) -> Result<()> {
        let mut state = self.state().await?;

        if state.exits.remove(label).is_some() {
            self.store_state(&state).await?;
        }

        Ok(())
    }

    /// Everything known about this target. Handy in tests and when debugging.
    pub async fn state(&self) -> Result<ThrottleState> {
        Ok(self
            .store()?
            .get::<ThrottleState>(&format!("{PREFIX}{}", self.key))
            .await?
            .unwrap_or_default())
    }

    /// Drop all pacing and lockouts for this target.
    pub async fn forget(&self) -> Result<()> {
        self.store()?.forget(&format!("{PREFIX}{}", self.key)).await?;

        Ok(())
    }

    /// Whether anything is configured for this key at all.
    pub fn configured(&self) -> bool {
        self.policy().is_some()
    }

    /// Persist the state, keeping it alive as long as it still says something: the longest lockout,
    /// or the last reserved slot, whichever runs later.
    async fn store_state(&self, state: &ThrottleState) -> Result<()> {
        let interval = self.setting(|policy| policy.interval) as i64;
        let now = self.now();

        // Slots are reserved into the future, so the entry has to outlive the furthest one: expiring
        // first would hand the same slot out twice.
        let mut deadline = (now + interval.max(1)).max(state.last + interval);

        for lockout in state.exits.values() {
            deadline = deadline.max(lockout.lock_until);
        }

        let ttl = (deadline - now + 10).max(1);

        self.store()?
            .put(&format!("{PREFIX}{}", self.key), state, ttl.seconds())
            .await?;

        Ok(())
    }

    /// The policy for this key, or `None` when there is none.
    ///
    /// The whole table is read and indexed by hand: throttle keys are expected to look like
    /// `shop.listing`, which a dotted configuration path would take for nested tables.
    fn policy(&self) -> Option<ThrottlePolicy> {
        config().throttle.get(&self.key).cloned()
    }

    fn setting(&self, read: impl Fn(&ThrottlePolicy) -> u64) -> u64 {
        read(&self.policy().unwrap_or_default())
    }

    fn store(&self) -> Result<Repository> {
        Ok(cache::manager().default_store()?)
    }

    fn now(&self) -> i64 {
        laravel::now().timestamp().as_second()
    }
}
