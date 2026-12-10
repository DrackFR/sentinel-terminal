//! A small keyed display-reference cache shared by the batch G monitors (SPEC-0021
//! Amendment A7): `KALSHI`/`POLY`, `N`, `IPO`, `HALT` and `TREND`.
//!
//! Each key holds the last fetched value with its capture time (`known_at`, Rule D3),
//! the last failure code and the next due instant. A request is answered from the cache
//! at once; when the key is due a background fetch is spawned (never two per key), and
//! a cold key waits a bounded moment for its first answer. Nothing is persisted.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{IndexRowState, MonitorSourceDto};
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};

/// How long a cold request waits for the first fetch.
const COLD_WAIT: Duration = Duration::from_secs(6);

struct Slot<V> {
    value: Option<(Arc<V>, Timestamp)>,
    error: Option<&'static str>,
    next: Option<Timestamp>,
    refreshing: bool,
    asked: Timestamp,
}

/// What a key holds right now.
pub(crate) struct Snap<V> {
    /// The last value and its capture time.
    pub(crate) value: Option<(Arc<V>, Timestamp)>,
    /// The last failure code (cleared by a success).
    pub(crate) error: Option<&'static str>,
    /// A fetch is running.
    pub(crate) refreshing: bool,
}

impl<V> Snap<V> {
    /// The value visible at `as_of` (captured at or before it).
    pub(crate) fn visible(&self, as_of: Timestamp) -> Option<(&V, Timestamp)> {
        self.value
            .as_ref()
            .filter(|(_, at)| *at <= as_of)
            .map(|(v, at)| (v.as_ref(), *at))
    }

    /// The source block of an answer at `as_of`.
    pub(crate) fn source(
        &self,
        as_of: Timestamp,
        provider: &str,
        personal_use: bool,
    ) -> MonitorSourceDto {
        let mut dto = MonitorSourceDto {
            state: IndexRowState::Pending,
            reason: None,
            source: Some(provider.to_owned()),
            personal_use,
            known_at: None,
            delay_minutes: None,
        };
        match (&self.value, self.error) {
            (Some((_, at)), _) if *at <= as_of => {
                dto.state = IndexRowState::Live;
                dto.known_at = Some(rfc3339(*at));
            }
            (Some(_), _) => {
                dto.state = IndexRowState::Unavailable;
                dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
            }
            (None, Some(code)) => {
                dto.state = IndexRowState::Unavailable;
                dto.reason = Some(code.to_owned());
            }
            (None, None) => {}
        }
        dto
    }
}

/// The source block of a monitor without a source (`NO_SOURCE`: personal use off).
pub(crate) fn no_source(provider: &str, personal_use: bool) -> MonitorSourceDto {
    MonitorSourceDto {
        state: IndexRowState::Unavailable,
        reason: Some(sentinel_core::shp1::NO_SOURCE.to_owned()),
        source: Some(provider.to_owned()),
        personal_use,
        known_at: None,
        delay_minutes: None,
    }
}

/// Keyed TTL cache.
pub(crate) struct Keyed<V> {
    clock: Arc<dyn HostClock>,
    every: SignedDuration,
    retry: SignedDuration,
    max_keys: usize,
    slots: Mutex<HashMap<String, Slot<V>>>,
    progress: watch::Sender<u64>,
}

impl<V> std::fmt::Debug for Keyed<V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keyed")
            .field("every", &self.every)
            .finish_non_exhaustive()
    }
}

impl<V: Send + Sync + 'static> Keyed<V> {
    /// A cache refreshing each key every `every` (after a failure: `retry`), holding at
    /// most `max_keys` keys (the least recently asked idle key is evicted).
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        every: SignedDuration,
        retry: SignedDuration,
        max_keys: usize,
    ) -> Arc<Self> {
        Arc::new(Self {
            clock,
            every,
            retry,
            max_keys: max_keys.max(1),
            slots: Mutex::new(HashMap::new()),
            progress: watch::channel(0).0,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Slot<V>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn snap(&self, key: &str) -> Snap<V> {
        let slots = self.lock();
        match slots.get(key) {
            Some(s) => Snap {
                value: s.value.clone(),
                error: s.error,
                refreshing: s.refreshing,
            },
            None => Snap {
                value: None,
                error: None,
                refreshing: false,
            },
        }
    }

    fn is_cold(&self, key: &str) -> bool {
        self.lock()
            .get(key)
            .is_some_and(|s| s.refreshing && s.value.is_none() && s.error.is_none())
    }

    /// The key's state, spawning `fetch` first when the key is due. `fetch` is called
    /// only when a fetch starts; its future must own what it needs.
    pub(crate) async fn get<F, Fut>(self: &Arc<Self>, key: &str, fetch: F) -> Snap<V>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, &'static str>> + Send + 'static,
    {
        let mut progress = self.progress.subscribe();
        let now = self.clock.now();
        let spawn = {
            let mut slots = self.lock();
            if !slots.contains_key(key) && slots.len() >= self.max_keys {
                let idle = slots
                    .iter()
                    .filter(|(_, s)| !s.refreshing)
                    .min_by_key(|(_, s)| s.asked)
                    .map(|(k, _)| k.clone());
                if let Some(k) = idle {
                    slots.remove(&k);
                }
            }
            let slot = slots.entry(key.to_owned()).or_insert(Slot {
                value: None,
                error: None,
                next: None,
                refreshing: false,
                asked: now,
            });
            slot.asked = now;
            let due = !slot.refreshing && slot.next.is_none_or(|n| now >= n);
            if due {
                slot.refreshing = true;
            }
            due
        };
        if spawn {
            let fut = fetch();
            let this = Arc::clone(self);
            let owned = key.to_owned();
            tokio::spawn(async move {
                let result = fut.await;
                let now = this.clock.now();
                if let Some(s) = this.lock().get_mut(&owned) {
                    s.refreshing = false;
                    match result {
                        Ok(v) => {
                            s.value = Some((Arc::new(v), now));
                            s.error = None;
                            s.next = Some(now + this.every);
                        }
                        Err(code) => {
                            s.error = Some(code);
                            s.next = Some(now + this.retry);
                        }
                    }
                }
                this.progress.send_modify(|n| *n = n.wrapping_add(1));
            });
            if self.is_cold(key) {
                let wait = async {
                    while progress.changed().await.is_ok() {
                        if !self.is_cold(key) {
                            break;
                        }
                    }
                };
                let _ = tokio::time::timeout(COLD_WAIT, wait).await;
            }
        }
        self.snap(key)
    }
}
