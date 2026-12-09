//! Single-flight coalescer for concurrent identical Rosetta lookups (SPEC-0025 §4.3.5).
//!
//! Short `std::sync::Mutex` critical sections only (never held across `.await`, Rule S2).
//! In-flight entries are always removed on completion or cancellation (bounded RAM, §5).

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::watch;

/// Coalesces concurrent async calls sharing the same key `K` into one leader execution.
#[derive(Debug)]
pub(crate) struct RosettaSingleFlight<K, V> {
    inflight: Arc<Mutex<HashMap<K, watch::Receiver<Option<V>>>>>,
}

impl<K, V> Default for RosettaSingleFlight<K, V> {
    fn default() -> Self {
        Self {
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

struct FlightCleanup<K: Eq + Hash, V> {
    inflight: Arc<Mutex<HashMap<K, watch::Receiver<Option<V>>>>>,
    key: Option<K>,
}

impl<K: Eq + Hash, V> Drop for FlightCleanup<K, V> {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            let mut guard = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
            guard.remove(&key);
        }
    }
}

impl<K: Eq + Hash + Clone, V: Clone> RosettaSingleFlight<K, V> {
    /// Runs `work` once for all concurrent callers sharing `key`.
    pub(crate) async fn run<F, Fut>(&self, key: K, work: F) -> V
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = V>,
    {
        let maybe_rx = {
            let mut map = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(rx) = map.get(&key) {
                Err(rx.clone())
            } else {
                let (tx, rx) = watch::channel(None);
                map.insert(key.clone(), rx);
                Ok(tx)
            }
        };

        match maybe_rx {
            Ok(tx) => {
                let _cleanup = FlightCleanup {
                    inflight: Arc::clone(&self.inflight),
                    key: Some(key),
                };
                let value = work().await;
                let _ = tx.send(Some(value.clone()));
                value
            }
            Err(mut rx) => {
                loop {
                    if let Some(val) = rx.borrow().clone() {
                        return val;
                    }
                    if rx.changed().await.is_err() {
                        // Leader was cancelled before publishing; run fallback work.
                        return work().await;
                    }
                }
            }
        }
    }
}
