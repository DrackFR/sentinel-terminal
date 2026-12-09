//! Host events and provider health (SPEC-0026 §4.3.3 item 4, §4.6.1 item 3).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use sentinel_core::shp1::{HostEvent, ProviderHealthState};
use tokio::sync::broadcast;

use crate::clock::{rfc3339, HostClock};

/// Capacity of the event channel per subscriber.
const EVENT_CAPACITY: usize = 1_024;

/// Event fan-out to every `Desktop` connection, plus the provider health map.
#[derive(Debug)]
pub struct Events {
    tx: broadcast::Sender<HostEvent>,
    health: Mutex<BTreeMap<String, (ProviderHealthState, Option<String>)>>,
    clock: Arc<dyn HostClock>,
}

impl Events {
    /// A new event bus.
    #[must_use]
    pub fn new(clock: Arc<dyn HostClock>) -> Self {
        let (tx, _) = broadcast::channel(EVENT_CAPACITY);
        Self {
            tx,
            health: Mutex::new(BTreeMap::new()),
            clock,
        }
    }

    /// A new subscription.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<HostEvent> {
        self.tx.subscribe()
    }

    /// Pushes an event (dropped when nobody listens).
    pub fn push(&self, event: HostEvent) {
        let _ = self.tx.send(event);
    }

    /// Records a provider state; pushes `ProviderHealthChanged` only on a transition.
    pub fn set_health(&self, provider: &str, state: ProviderHealthState, detail: Option<&str>) {
        let changed = {
            let mut map = self.health.lock().unwrap_or_else(PoisonError::into_inner);
            let next = (state, detail.map(str::to_owned));
            let previous = map.insert(provider.to_owned(), next.clone());
            previous.as_ref() != Some(&next)
        };
        if changed {
            self.push_health(provider, state, detail);
        }
    }

    /// Records a provider state and always pushes one event (audit pushes).
    pub fn force_health(&self, provider: &str, state: ProviderHealthState, detail: Option<&str>) {
        self.health
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(provider.to_owned(), (state, detail.map(str::to_owned)));
        self.push_health(provider, state, detail);
    }

    fn push_health(&self, provider: &str, state: ProviderHealthState, detail: Option<&str>) {
        self.push(HostEvent::ProviderHealthChanged {
            provider_id: provider.to_owned(),
            state,
            detail: detail.map(str::to_owned),
            observed_at: rfc3339(self.clock.now()),
        });
    }

    /// Current health of `provider` (`Healthy` when never set).
    #[must_use]
    pub fn health(&self, provider: &str) -> ProviderHealthState {
        self.health
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(provider)
            .map_or(ProviderHealthState::Healthy, |(state, _)| *state)
    }

    /// The health map of every provider that has a state.
    #[must_use]
    pub fn health_map(&self) -> BTreeMap<String, ProviderHealthState> {
        self.health
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(id, (state, _))| (id.clone(), *state))
            .collect()
    }
}

/// Host counters (diagnostics and tests).
#[derive(Debug, Default)]
pub struct Metrics {
    /// `host_ohlcv_forming_dropped`.
    pub forming_dropped: AtomicU64,
    /// `host_ohlcv_overlap_dropped`.
    pub overlap_dropped: AtomicU64,
    /// `host_ohlcv_calendar_unchecked`.
    pub calendar_unchecked: AtomicU64,
    /// Opt-in rows ignored at boot (not on the allow-list).
    pub opt_in_rows_ignored: AtomicU64,
    /// `ipc_protocol_errors`.
    pub ipc_protocol_errors: AtomicU64,
}

/// A point-in-time copy of [`Metrics`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MetricsSnapshot {
    /// `host_ohlcv_forming_dropped`.
    pub forming_dropped: u64,
    /// `host_ohlcv_overlap_dropped`.
    pub overlap_dropped: u64,
    /// `host_ohlcv_calendar_unchecked`.
    pub calendar_unchecked: u64,
    /// Opt-in rows ignored at boot.
    pub opt_in_rows_ignored: u64,
    /// `ipc_protocol_errors`.
    pub ipc_protocol_errors: u64,
}

impl Metrics {
    /// A snapshot.
    #[must_use]
    pub fn snapshot(&self) -> MetricsSnapshot {
        MetricsSnapshot {
            forming_dropped: self.forming_dropped.load(Ordering::SeqCst),
            overlap_dropped: self.overlap_dropped.load(Ordering::SeqCst),
            calendar_unchecked: self.calendar_unchecked.load(Ordering::SeqCst),
            opt_in_rows_ignored: self.opt_in_rows_ignored.load(Ordering::SeqCst),
            ipc_protocol_errors: self.ipc_protocol_errors.load(Ordering::SeqCst),
        }
    }

    pub(crate) fn add(counter: &AtomicU64, n: u64) {
        counter.fetch_add(n, Ordering::SeqCst);
    }
}
