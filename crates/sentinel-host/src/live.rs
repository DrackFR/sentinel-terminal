//! Live DataHub topics on the host (SPEC-0006 A4.5, SPEC-0026 §4.8 item 4; 2026-12-10).
//!
//! The host is the only process that runs producers (Rule S1), so live data reaches a
//! panel through this path:
//!
//! 1. A `Desktop` connection sends `datahub.subscribe { topic }` when the desktop broker's
//!    demand for a topic goes `0 → 1`, and `datahub.unsubscribe` on `1 → 0`. Each
//!    connection holds a [`LiveConn`]; the [`LiveHub`] refcounts demand across
//!    connections, and a dropped connection releases everything it held.
//! 2. Producers publish canonical [`MarketTickEnvelope`]s through [`LiveHub::publish`]:
//!    the envelope is validated (`MarketTickEnvelope::validate`), stamped with a
//!    per-topic sequence that never goes backwards (also across host restarts: it starts
//!    from the wall clock in microseconds), encoded **once** as a
//!    `FrameKind::DataHubEnvelope` frame and broadcast.
//! 3. Each `Desktop` connection's push task forwards the frames of the topics it holds.
//!    Backpressure: a full connection outbox drops the envelope (the next poll replaces
//!    it; quotes are snapshots), and a lagging broadcast receiver skips the oldest frames.
//!
//! Producer in this slice: `market:quote:<FIGI>` from one **batched** personal-use Yahoo
//! quote request per cycle (every [`QUOTE_EVERY`] while demanded, under the provider's
//! registry limiter). Personal-use sources off: no request at all and nothing is
//! published, so the topic stays `S` on the desktop. The FIGI → listing map comes from
//! [`ListingBook`], filled by verified identity resolutions (Rule D1: a FIGI the host
//! never resolved from a listing is never fetched under a guessed symbol).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use sentinel_core::shp1::{
    DataHubEnvelopeDto, FrameKind, IdentityLookupDto, IdentityResolutionDto, LookupHintDto,
    NO_SOURCE,
};
use sentinel_core::{
    CoreError, DataHubTopic, Figi, FreshnessBadge, MarketTickEnvelope, MarketTickPayload,
    ProviderId, QuoteSnapshot,
};
use sentinel_providers::personal::yahoo::{to_yahoo_symbol, Yahoo, YahooBatchQuote};
use tokio::sync::{broadcast, watch, Notify};

use crate::clock::HostClock;
use crate::identity::{BoxFuture, HostIdentity};

/// Quote poll cadence while at least one quote topic is demanded. Below the 30 s stream
/// silence rule of `FreshnessPolicy::STREAMING`, so a healthy topic never turns `S`.
pub const QUOTE_EVERY: Duration = Duration::from_secs(10);
/// Shortest gap between two quote cycles (a burst of panel opens shares one request).
pub const QUOTE_MIN_GAP: Duration = Duration::from_secs(2);
/// Most topics one connection may hold.
pub const MAX_TOPICS_PER_CONN: usize = 1024;
/// Broadcast depth (frames); a slower receiver skips the oldest.
const BROADCAST_DEPTH: usize = 1024;
/// Most FIGIs per Yahoo batch request.
const YAHOO_BATCH: usize = sentinel_providers::personal::yahoo::MAX_QUOTE_BATCH;
const YAHOO: &str = "yahoo";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------------ listing book

/// FIGI → `(ticker, exchange)` learned from verified identity resolutions.
#[derive(Debug, Default)]
pub struct ListingBook {
    map: Mutex<HashMap<String, (String, String)>>,
}

impl ListingBook {
    /// Records that `(ticker, exchange)` resolved to canonical `figi`.
    pub fn record(&self, figi: &str, ticker: &str, exchange: &str) {
        let mut map = lock(&self.map);
        if map.len() >= 65_536 && !map.contains_key(figi) {
            return;
        }
        map.insert(
            figi.to_owned(),
            (ticker.trim().to_owned(), exchange.trim().to_owned()),
        );
    }

    /// The listing of `figi`, when known.
    #[must_use]
    pub fn get(&self, figi: &str) -> Option<(String, String)> {
        lock(&self.map).get(figi).cloned()
    }
}

/// Wraps the host identity service and records every verified `(ticker, exchange)` →
/// FIGI resolution into a [`ListingBook`]. Answers are passed through unchanged.
pub struct RecordingIdentity {
    inner: Arc<dyn HostIdentity>,
    book: Arc<ListingBook>,
}

impl RecordingIdentity {
    /// Wraps `inner`.
    #[must_use]
    pub fn new(inner: Arc<dyn HostIdentity>, book: Arc<ListingBook>) -> Self {
        Self { inner, book }
    }
}

impl HostIdentity for RecordingIdentity {
    fn resolve<'a>(
        &'a self,
        lookup: &'a IdentityLookupDto,
    ) -> BoxFuture<'a, IdentityResolutionDto> {
        Box::pin(async move {
            let out = self.inner.resolve(lookup).await;
            if let (
                IdentityResolutionDto::Resolved(resolved),
                LookupHintDto::User {
                    exchange: Some(exchange),
                },
            ) = (&out, &lookup.namespace_hint)
            {
                // A FIGI typed as the symbol teaches nothing about a listing.
                if Figi::parse(&lookup.symbol).is_err() && !exchange.trim().is_empty() {
                    self.book
                        .record(&resolved.family.canonical, &lookup.symbol, exchange);
                }
            }
            out
        })
    }
}

// --------------------------------------------------------------------- the hub

/// One encoded `DataHubEnvelope` frame and its topic.
#[derive(Debug, Clone)]
pub struct LiveFrame {
    /// Canonical topic.
    pub topic: Arc<DataHubTopic>,
    /// The whole encoded `SHP1` frame (header + JSON payload).
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Debug, Default)]
struct LiveState {
    demand: HashMap<DataHubTopic, u32>,
    seq: HashMap<DataHubTopic, u64>,
}

/// Live counters (tests and the heartbeat).
#[derive(Debug, Default)]
pub struct LiveCounters {
    /// Envelopes published.
    pub published: AtomicU64,
    /// Envelopes refused by validation.
    pub rejected: AtomicU64,
    /// Envelopes dropped on a full connection outbox.
    pub dropped_backpressure: AtomicU64,
    /// Quote cycles that sent a request.
    pub quote_requests: AtomicU64,
}

/// The host's live topic hub.
pub struct LiveHub {
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    listings: Arc<ListingBook>,
    state: Mutex<LiveState>,
    tx: broadcast::Sender<LiveFrame>,
    wake: Notify,
    every: Duration,
    min_gap: Duration,
    /// Counters.
    pub counters: LiveCounters,
}

impl std::fmt::Debug for LiveHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveHub")
            .field("topics", &self.active_topics())
            .finish_non_exhaustive()
    }
}

impl LiveHub {
    /// A hub; `yahoo` is `Some` only while personal-use sources are on.
    #[must_use]
    pub fn new(
        clock: Arc<dyn HostClock>,
        yahoo: Option<Arc<Yahoo>>,
        listings: Arc<ListingBook>,
    ) -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_DEPTH);
        Self {
            clock,
            yahoo,
            listings,
            state: Mutex::new(LiveState::default()),
            tx,
            wake: Notify::new(),
            every: QUOTE_EVERY,
            min_gap: QUOTE_MIN_GAP,
            counters: LiveCounters::default(),
        }
    }

    /// The quote cadence `(every, min_gap)` (tests).
    #[must_use]
    pub fn with_cadence(mut self, every: Duration, min_gap: Duration) -> Self {
        self.every = every;
        self.min_gap = min_gap;
        self
    }

    /// Topics with demand from at least one connection.
    #[must_use]
    pub fn active_topics(&self) -> u32 {
        u32::try_from(lock(&self.state).demand.len()).unwrap_or(u32::MAX)
    }

    /// Whether any connection demands `topic`.
    #[must_use]
    pub fn is_demanded(&self, topic: &DataHubTopic) -> bool {
        lock(&self.state).demand.contains_key(topic)
    }

    /// A receiver of every published frame.
    #[must_use]
    pub fn frames(&self) -> broadcast::Receiver<LiveFrame> {
        self.tx.subscribe()
    }

    /// The producer that serves `topic` (`Ok(provider)`) or why none does.
    #[must_use]
    pub fn source_of(&self, topic: &DataHubTopic) -> Result<&'static str, &'static str> {
        match topic {
            DataHubTopic::MarketQuote(_) if self.yahoo.is_some() => Ok(YAHOO),
            _ => Err(NO_SOURCE),
        }
    }

    fn acquire(&self, topic: &DataHubTopic) {
        let first = {
            let mut st = lock(&self.state);
            let n = st.demand.entry(topic.clone()).or_insert(0);
            *n = n.saturating_add(1);
            *n == 1
        };
        if first {
            self.wake.notify_one();
        }
    }

    fn release(&self, topic: &DataHubTopic) {
        let mut st = lock(&self.state);
        if let Some(n) = st.demand.get_mut(topic) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                st.demand.remove(topic);
            }
        }
    }

    /// Validates, stamps and broadcasts one envelope. Its `sequence` is replaced by the
    /// hub's per-topic sequence (strictly increasing, wall-clock based so a restarted
    /// host continues above the previous run).
    ///
    /// # Errors
    ///
    /// The validation error; nothing is broadcast.
    pub fn publish(&self, mut envelope: MarketTickEnvelope) -> Result<(), CoreError> {
        if let Err(e) = envelope.validate() {
            self.counters.rejected.fetch_add(1, Ordering::Relaxed);
            return Err(e);
        }
        let floor = u64::try_from(self.clock.now().as_microsecond()).unwrap_or(0);
        {
            let mut st = lock(&self.state);
            let last = st.seq.entry(envelope.topic.clone()).or_insert(0);
            *last = floor.max(last.saturating_add(1));
            envelope.sequence = *last;
        }
        let dto = DataHubEnvelopeDto::try_from(&envelope)?;
        let json = serde_json::to_string(&dto)
            .map_err(|_| CoreError::InvalidPayload("envelope encoding".into()))?;
        let bytes = sentinel_core::shp1::encode_frame(FrameKind::DataHubEnvelope, 0, &json)
            .map_err(|_| CoreError::InvalidPayload("envelope frame too large".into()))?;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        // No receiver is fine (no desktop connected).
        let _ = self.tx.send(LiveFrame {
            topic: Arc::new(envelope.topic),
            bytes: Arc::new(bytes),
        });
        Ok(())
    }

    /// Runs the producers until shutdown.
    pub fn spawn(self: &Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let figis = hub.quote_figis();
                let polled = !figis.is_empty() && hub.yahoo.is_some();
                if polled {
                    hub.poll_quotes(&figis).await;
                }
                let wait = if polled {
                    hub.every
                } else {
                    Duration::from_secs(3_600)
                };
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = hub.wake.notified() => {}
                    _ = shutdown.wait_for(|stop| *stop) => break,
                }
                // Let a burst of subscriptions land in one request.
                tokio::select! {
                    () = tokio::time::sleep(hub.min_gap) => {}
                    _ = shutdown.wait_for(|stop| *stop) => break,
                }
            }
        });
    }

    fn quote_figis(&self) -> Vec<Figi> {
        let mut out: Vec<Figi> = lock(&self.state)
            .demand
            .keys()
            .filter_map(|t| match t {
                DataHubTopic::MarketQuote(figi) => Some(figi.clone()),
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        out
    }

    /// One batched quote cycle for the demanded FIGIs with a known listing.
    async fn poll_quotes(&self, figis: &[Figi]) {
        let Some(yahoo) = &self.yahoo else { return };
        let mut by_symbol: HashMap<String, Vec<Figi>> = HashMap::new();
        for figi in figis {
            let Some((ticker, exchange)) = self.listings.get(figi.as_str()) else {
                continue;
            };
            let Ok(symbol) = to_yahoo_symbol(&ticker, Some(&exchange)) else {
                continue;
            };
            by_symbol.entry(symbol).or_default().push(figi.clone());
        }
        let mut symbols: Vec<&str> = by_symbol.keys().map(String::as_str).collect();
        symbols.sort_unstable();
        for chunk in symbols.chunks(YAHOO_BATCH) {
            self.counters.quote_requests.fetch_add(1, Ordering::Relaxed);
            let quotes = match yahoo.fetch_quote_batch(chunk).await {
                Ok(quotes) => quotes,
                Err(e) => {
                    tracing::debug!(target: "sentinel::live", code = crate::ingest::source::provider_error_code(&e), "quote cycle failed");
                    continue;
                }
            };
            for q in &quotes {
                for figi in by_symbol.get(&q.symbol).into_iter().flatten() {
                    if let Some(env) = quote_envelope(figi, q) {
                        if self.publish(env).is_err() {
                            tracing::debug!(target: "sentinel::live", "quote envelope refused");
                        }
                    }
                }
            }
        }
    }
}

/// The canonical quote envelope of one Yahoo batch row. A polled last price has no top
/// of book: `bid`/`ask` and their sizes are `0` (the desktop decoder reads a zero price
/// with a zero size as "no side"). `received_at_ns` is the capture instant (Rule D3).
fn quote_envelope(figi: &Figi, q: &YahooBatchQuote) -> Option<MarketTickEnvelope> {
    if !q.price.is_finite() || q.price <= 0.0 {
        return None;
    }
    let received_at_ns = i64::try_from(q.known_at.as_nanosecond()).ok()?;
    let event = q.price_time.unwrap_or(q.known_at).min(q.known_at);
    let timestamp_ns = i64::try_from(event.as_nanosecond()).ok()?;
    let volume = q.volume.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0);
    let freshness = if q.delay_minutes.unwrap_or(0) > 0 {
        FreshnessBadge::DelayedShort
    } else {
        FreshnessBadge::Live
    };
    Some(MarketTickEnvelope {
        topic: DataHubTopic::MarketQuote(figi.clone()),
        sequence: 0,
        received_at_ns,
        freshness,
        source_provider: ProviderId::new(YAHOO).ok()?,
        payload: MarketTickPayload::Quote(QuoteSnapshot {
            figi: figi.clone(),
            timestamp_ns,
            bid: 0.0,
            ask: 0.0,
            last: q.price,
            bid_size: 0.0,
            ask_size: 0.0,
            volume,
        }),
    })
}

// ------------------------------------------------------------- per connection

/// The topics one `Desktop` connection holds. Dropping it releases them all.
pub struct LiveConn {
    hub: Arc<LiveHub>,
    topics: Mutex<HashSet<DataHubTopic>>,
}

impl LiveConn {
    /// A connection with no topic.
    #[must_use]
    pub fn new(hub: Arc<LiveHub>) -> Self {
        Self {
            hub,
            topics: Mutex::new(HashSet::new()),
        }
    }

    /// The hub.
    #[must_use]
    pub fn hub(&self) -> &Arc<LiveHub> {
        &self.hub
    }

    /// Adds `topic` (idempotent). `Err` when the connection already holds
    /// [`MAX_TOPICS_PER_CONN`] topics. Returns the number held.
    ///
    /// # Errors
    ///
    /// `()` when the per-connection bound is reached.
    pub fn subscribe(&self, topic: &DataHubTopic) -> Result<usize, ()> {
        let mut topics = lock(&self.topics);
        if topics.contains(topic) {
            return Ok(topics.len());
        }
        if topics.len() >= MAX_TOPICS_PER_CONN {
            return Err(());
        }
        topics.insert(topic.clone());
        self.hub.acquire(topic);
        Ok(topics.len())
    }

    /// Removes `topic` (idempotent). Returns the number held.
    pub fn unsubscribe(&self, topic: &DataHubTopic) -> usize {
        let mut topics = lock(&self.topics);
        if topics.remove(topic) {
            self.hub.release(topic);
        }
        topics.len()
    }

    /// Whether this connection holds `topic`.
    #[must_use]
    pub fn holds(&self, topic: &DataHubTopic) -> bool {
        lock(&self.topics).contains(topic)
    }
}

impl Drop for LiveConn {
    fn drop(&mut self) {
        let topics = std::mem::take(&mut *lock(&self.topics));
        for topic in &topics {
            self.hub.release(topic);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::clock::FakeClock;

    const FIGI: &str = "BBG000B9XRY4";

    fn hub() -> Arc<LiveHub> {
        let clock = FakeClock::new("2026-12-10T15:00:00Z".parse().unwrap());
        Arc::new(LiveHub::new(
            Arc::new(clock),
            None,
            Arc::new(ListingBook::default()),
        ))
    }

    fn quote(figi: &Figi, last: f64) -> MarketTickEnvelope {
        MarketTickEnvelope {
            topic: DataHubTopic::MarketQuote(figi.clone()),
            sequence: 0,
            received_at_ns: 1,
            freshness: FreshnessBadge::Live,
            source_provider: ProviderId::new("yahoo").unwrap(),
            payload: MarketTickPayload::Quote(QuoteSnapshot {
                figi: figi.clone(),
                timestamp_ns: 1,
                bid: 0.0,
                ask: 0.0,
                last,
                bid_size: 0.0,
                ask_size: 0.0,
                volume: 0.0,
            }),
        }
    }

    #[test]
    fn demand_is_refcounted_across_connections_and_released_on_drop() {
        let hub = hub();
        let topic: DataHubTopic = format!("market:quote:{FIGI}").parse().unwrap();
        let a = LiveConn::new(Arc::clone(&hub));
        let b = LiveConn::new(Arc::clone(&hub));
        assert_eq!(a.subscribe(&topic), Ok(1));
        assert_eq!(a.subscribe(&topic), Ok(1), "idempotent per connection");
        b.subscribe(&topic).unwrap();
        assert!(hub.is_demanded(&topic));
        a.unsubscribe(&topic);
        assert!(hub.is_demanded(&topic), "b still holds it");
        drop(b);
        assert!(!hub.is_demanded(&topic));
        assert_eq!(hub.active_topics(), 0);
    }

    #[test]
    fn sequence_is_strictly_increasing_and_invalid_envelopes_are_refused() {
        let hub = hub();
        let figi = Figi::parse(FIGI).unwrap();
        let mut rx = hub.frames();
        hub.publish(quote(&figi, 10.0)).unwrap();
        hub.publish(quote(&figi, 11.0)).unwrap();
        let seq = |f: &LiveFrame| {
            let text = std::str::from_utf8(&f.bytes[sentinel_core::shp1::Shp1Header::HEADER_LEN..])
                .unwrap()
                .to_owned();
            serde_json::from_str::<DataHubEnvelopeDto>(&text)
                .unwrap()
                .sequence
        };
        let (s1, s2) = (seq(&rx.try_recv().unwrap()), seq(&rx.try_recv().unwrap()));
        assert!(s2 > s1 && s1 >= 1_765_378_800_000_000, "{s1} {s2}");
        assert!(hub.publish(quote(&figi, f64::NAN)).is_err());
        assert_eq!(hub.counters.rejected.load(Ordering::Relaxed), 1);
    }
}
