//! Base-request pump (SPEC-0006 Amendment A6.1; slice-local names, SPEC-0006 A6.1).
//!
//! Drains the broker's "base wanted" reports ([`DataHubBroker::take_base_requests`]) into a
//! [`BaseRequestSink`]. Until the SPEC-0006 A4 desktop host bridge exists, `setup` installs
//! the [`NoopBaseRequestSink`]; A4.5 passes its own sink to the same task. The pump adds
//! no storage or recorder path (owner decision on issue #45).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use sentinel_core::DataHubTopic;

use super::broker::DataHubBroker;

/// Receives every book topic whose producer should publish a `BookSnapshot` now.
///
/// The real sink is the SPEC-0006 A4 desktop host bridge (milestone A4.5), which forwards
/// each topic as `datahub.request_snapshot` over `SHP1` (SPEC-0026 A1; payload
/// `sentinel_core::shp1::DataHubRequestSnapshotDto` from A1.1).
///
/// `forward` returns at once: it never blocks, never waits on IO, holds no lock beyond the
/// call and never panics (S2). A sink with async work moves the topic into its own bounded
/// queue.
pub trait BaseRequestSink: Send + Sync + 'static {
    /// Hands one drained topic to the sink.
    fn forward(&self, topic: DataHubTopic);
}

/// Default sink until the SPEC-0006 A4 host bridge exists: drops each topic and counts it.
#[derive(Debug, Default)]
pub struct NoopBaseRequestSink {
    forwarded: AtomicU64,
}

impl NoopBaseRequestSink {
    /// A sink with a zero count.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of topics forwarded so far (tests and diagnostics).
    #[must_use]
    pub fn forwarded(&self) -> u64 {
        self.forwarded.load(Ordering::Relaxed)
    }
}

impl BaseRequestSink for NoopBaseRequestSink {
    fn forward(&self, _topic: DataHubTopic) {
        self.forwarded.fetch_add(1, Ordering::Relaxed);
    }
}

/// Loops until the broker is closed: awaits [`DataHubBroker::base_requests_notified`],
/// returns if [`DataHubBroker::is_closed`] (`close()` stores a single wake-up, so the check
/// follows every wake-up), otherwise hands every topic of
/// [`DataHubBroker::take_base_requests`] to `sink`. An empty drain is normal (spurious
/// wake-up). The pump never sleeps or polls and holds no lock across `.await`.
pub async fn run_base_request_pump(broker: DataHubBroker, sink: Arc<dyn BaseRequestSink>) {
    loop {
        broker.base_requests_notified().await;
        if broker.is_closed() {
            return;
        }
        for topic in broker.take_base_requests() {
            sink.forward(topic);
        }
    }
}
