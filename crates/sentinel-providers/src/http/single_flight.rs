//! Single-flight de-duplication of identical idempotent requests (SPEC-0028 §4.2.3).
//!
//! The first caller of a key is the leader and performs the request (retries
//! included). Concurrent callers with the same key are followers: they make no
//! limiter acquisition and no transport call, and receive a clone of the leader's
//! `Result`. If the leader's future is dropped, its drop guard removes the entry and
//! wakes the followers; the first to re-enter becomes the new leader and re-issues the
//! request, so followers never hang. Completed results are never cached.
//!
//! The key is a SHA-256 digest that is never logged, displayed or exposed: neither
//! [`SingleFlight`] nor [`FlightKey`] prints it in `Debug`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::transport::{Auth, GatewayRequest, RawResponse};
use crate::error::ProviderError;

type Outcome = Result<RawResponse, ProviderError>;

/// Opaque request digest. Its `Debug` never prints the bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FlightKey([u8; 32]);

impl fmt::Debug for FlightKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FlightKey(..)")
    }
}

impl FlightKey {
    /// `SHA-256(method ‖ 0x00 ‖ resolved URL ‖ 0x00 ‖ body ‖ 0x00 ‖ auth fingerprint)`.
    pub(crate) fn of(method: &str, req: &GatewayRequest, body: &[u8]) -> Self {
        let mut h = Sha256::new();
        h.update(method.as_bytes());
        h.update([0u8]);
        h.update(req.resolved_url().as_str().as_bytes());
        h.update([0u8]);
        h.update(body);
        h.update([0u8]);
        match &req.auth {
            Auth::None => {}
            Auth::Bearer(secret)
            | Auth::Header { value: secret, .. }
            | Auth::Query { value: secret, .. } => h.update(secret.fingerprint()),
        }
        Self(h.finalize().into())
    }
}

#[derive(Clone)]
enum Flight {
    Running,
    Done(Outcome),
    Abandoned,
}

type Slot = Arc<watch::Sender<Flight>>;

/// In-flight table of one gateway (shared by its clones).
#[derive(Default)]
pub(crate) struct SingleFlight {
    flights: Mutex<HashMap<FlightKey, Slot>>,
}

impl fmt::Debug for SingleFlight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SingleFlight")
            .field("in_flight", &self.len())
            .finish()
    }
}

tokio::task_local! {
    /// Keys led by the current task (re-entrancy guard).
    static LEADING: RefCell<Vec<FlightKey>>;
}

fn leads(key: FlightKey) -> bool {
    LEADING
        .try_with(|keys| keys.borrow().contains(&key))
        .unwrap_or(false)
}

/// Removes `key` from the current task's leading set when the leader finishes or is dropped.
struct LeadingMark(FlightKey);

impl Drop for LeadingMark {
    fn drop(&mut self) {
        let _ = LEADING.try_with(|keys| {
            let mut keys = keys.borrow_mut();
            if let Some(i) = keys.iter().position(|k| *k == self.0) {
                keys.swap_remove(i);
            }
        });
    }
}

/// Runs `fut` with `key` recorded as led by the current task.
async fn lead_scope<F: Future>(key: FlightKey, fut: F) -> F::Output {
    if LEADING.try_with(|keys| keys.borrow_mut().push(key)).is_ok() {
        let _mark = LeadingMark(key);
        fut.await
    } else {
        LEADING.scope(RefCell::new(vec![key]), fut).await
    }
}

/// The leader's entry: removed (and followers woken) on completion or on drop.
struct LeaderGuard<'a> {
    table: &'a SingleFlight,
    key: FlightKey,
    slot: Slot,
    done: bool,
}

impl LeaderGuard<'_> {
    fn remove_entry(&self) {
        let mut map = self
            .table
            .flights
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if map
            .get(&self.key)
            .is_some_and(|s| Arc::ptr_eq(s, &self.slot))
        {
            map.remove(&self.key);
        }
    }

    fn finish(mut self, outcome: &Outcome) {
        self.done = true;
        self.remove_entry();
        self.slot.send_replace(Flight::Done(outcome.clone()));
    }
}

impl Drop for LeaderGuard<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.remove_entry();
            self.slot.send_replace(Flight::Abandoned);
        }
    }
}

enum Role {
    Lead(Slot),
    Follow(watch::Receiver<Flight>),
}

impl SingleFlight {
    /// Number of keys currently in flight.
    pub(crate) fn len(&self) -> usize {
        self.flights
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Runs `work` as the leader of `key`, or awaits the current leader's outcome.
    pub(crate) async fn run<F, Fut>(&self, key: FlightKey, work: F) -> Outcome
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Outcome>,
    {
        if leads(key) {
            // Re-entrant call from the task that already leads this key.
            return work().await;
        }
        loop {
            let role = {
                let mut map = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
                match map.get(&key) {
                    Some(slot) => Role::Follow(slot.subscribe()),
                    None => {
                        let slot: Slot = Arc::new(watch::Sender::new(Flight::Running));
                        map.insert(key, Arc::clone(&slot));
                        Role::Lead(slot)
                    }
                }
            };
            match role {
                Role::Lead(slot) => {
                    let guard = LeaderGuard {
                        table: self,
                        key,
                        slot,
                        done: false,
                    };
                    let outcome = lead_scope(key, work()).await;
                    guard.finish(&outcome);
                    return outcome;
                }
                Role::Follow(mut rx) => {
                    if let Some(outcome) = follow(&mut rx).await {
                        return outcome;
                    }
                    // Leader abandoned: race to become the new leader.
                }
            }
        }
    }
}

/// Waits for the leader: `Some(outcome)` when it finished, `None` when it was dropped.
async fn follow(rx: &mut watch::Receiver<Flight>) -> Option<Outcome> {
    loop {
        let state = rx.borrow_and_update().clone();
        match state {
            Flight::Done(outcome) => return Some(outcome),
            Flight::Abandoned => return None,
            Flight::Running => {}
        }
        if rx.changed().await.is_err() {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::http::{Auth, SecretString};

    #[test]
    fn flight_key_debug_is_opaque_and_includes_the_credential() {
        let base = GatewayRequest::new("demo", "https://x.test/a?n=1").unwrap();
        let with = |secret: &str| {
            base.clone().with_auth(Auth::Query {
                name: "api_key",
                value: SecretString::new(secret),
            })
        };
        let k1 = FlightKey::of("GET", &with("one"), &[]);
        assert_eq!(format!("{k1:?}"), "FlightKey(..)");
        assert_eq!(k1, FlightKey::of("GET", &with("one"), &[]));
        assert_ne!(
            k1,
            FlightKey::of("GET", &with("two"), &[]),
            "credential is part of the key"
        );
        assert_ne!(
            k1,
            FlightKey::of("POST", &with("one"), &[]),
            "method is part of the key"
        );
        assert_ne!(
            k1,
            FlightKey::of("GET", &with("one"), b"x"),
            "body is part of the key"
        );
    }
}
