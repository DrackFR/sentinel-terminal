//! In-process DataHub broker (SPEC-0006 §4.1, §4.2).
//!
//! - Producers publish through `sentinel_core::DataHubPublisher` (the broker itself, or a
//!   cheap [`BrokerPublisher`] handle) or the object-safe `sentinel_core::DataHubSink`
//!   (`BrokerPublisher` again). Every envelope is validated by
//!   `MarketTickEnvelope::validate()` and by a stateful sequence check keyed by
//!   `(topic, source_provider)`.
//! - In-process consumers use `sentinel_core::DataHubSubscriber` (envelope queues).
//! - The WebView subscribes with [`DataHubBroker::subscribe_topic`] and receives `SNF1`
//!   frames through a [`FrameSink`]: one bounded coalescing ring per active topic, flushed
//!   by [`DataHubBroker::flush_tick`] on the global 16 ms / 8 ms cadence
//!   ([`DataHubBroker::run`]).
//! - Book topics carry a "base wanted" flag (SPEC-0006 A6): a book sink that joins
//!   without a usable replay, or a resync the broker forces itself, asks the producer for
//!   a `BookSnapshot` through [`DataHubBroker::take_base_requests`] and
//!   [`DataHubBroker::base_requests_notified`], at most once per topic per
//!   [`BASE_REQUEST_MIN_INTERVAL`].
//!
//! The hub state sits behind one `std::sync::Mutex`; critical sections are short, never
//! span an `.await`, and Arrow encoding plus channel sends happen after the lock is
//! released. A poisoned lock is mapped to an error, never a panic.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::Duration;

use sentinel_core::{
    AnalyticalBatch, CoreError, DataHubPublisher, DataHubSink, DataHubSubscriber, DataHubTopic,
    FreshnessBadge, MarketTickEnvelope, MarketTickPayload, ProviderId, StreamState, SubscriptionId,
    TopicPolicy,
};
use tokio::sync::futures::Notified;
use tokio::sync::Notify;
use tokio::time::MissedTickBehavior;

use super::clock::{rfc3339_utc, to_ns, SystemClock, WallClock};
use super::frame::{encode_frame, FrameError, FrameHeaderDto, FrameKindDto, FreshnessCodeDto};
use super::ring_buffer::{CoalescingRing, Drained, PushOutcome};
use super::watchdog::{effective_badge, span, FreshnessView};
use crate::arrow_ipc::encode_stream;
use crate::ipc_error::IpcError;

/// Longest topic string accepted from the WebView (checked before parsing).
pub const MAX_TOPIC_LEN: usize = 256;
/// Most topics tracked at once (topics without subscribers are evicted first).
///
/// Known limit (SPEC-0006 §4.2.1 rule 2 vs §4.2.2): evicting a topic drops its whole
/// state, including the per-`(topic, source_provider)` sequence high-water mark. If an
/// evicted topic is published again, its first envelope is accepted whatever its
/// sequence, so a replayed lower sequence can get through. Only topics with no subscriber
/// are evicted, the longest-silent first, and real topic counts are far below this bound.
pub const MAX_TOPICS: usize = 4096;
/// Default flush cadence in milliseconds (one frame per display refresh at 16 ms).
pub const CADENCE_60HZ_MS: u16 = 16;
/// Fast flush cadence in milliseconds (8 ms).
pub const CADENCE_120HZ_MS: u16 = 8;
/// `sourceProvider` of a frame for a topic that never accepted an envelope.
pub const NO_PROVIDER: &str = "datahub";
const MAX_SUBSCRIBE_CATCH_UP_PASSES: usize = 8;
/// Shortest time between two base requests of one book topic (SPEC-0006 A6, OQ-3),
/// measured from the topic's last report by [`DataHubBroker::take_base_requests`].
pub const BASE_REQUEST_MIN_INTERVAL: Duration = Duration::from_millis(1_000);
/// [`BASE_REQUEST_MIN_INTERVAL`] in nanoseconds (the wall-clock unit of the hub).
const BASE_REQUEST_MIN_INTERVAL_NS: i64 = 1_000_000_000;

/// Receiver of encoded `SNF1` frames (a Tauri `Channel` in the app, a collector in tests).
pub trait FrameSink: Send + Sync {
    /// Delivers one frame; `false` when the receiver is gone (the WebView reloaded or
    /// closed), which auto-unsubscribes the sink. Implementations must not panic; a panic
    /// is caught, logged and handled like `false`. After interrupted delivery (any other
    /// panic during a flush), the next flush forces book topics to resync.
    fn send_frame(&self, frame: Vec<u8>) -> bool;
}

/// Monotonic broker counters (structured `tracing` reports the same events).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BrokerStats {
    pub published: u64,
    pub rejected_invalid: u64,
    pub dropped_out_of_order: u64,
    pub dropped_overflow: u64,
    pub frames_sent: u64,
    pub freshness_frames: u64,
    pub channel_failures: u64,
    pub encode_failures: u64,
}

#[derive(Debug, Default)]
struct Counters {
    published: AtomicU64,
    rejected_invalid: AtomicU64,
    dropped_out_of_order: AtomicU64,
    dropped_overflow: AtomicU64,
    frames_sent: AtomicU64,
    freshness_frames: AtomicU64,
    channel_failures: AtomicU64,
    encode_failures: AtomicU64,
}

fn bump(counter: &AtomicU64, by: u64) -> u64 {
    counter.fetch_add(by, Ordering::Relaxed).saturating_add(by)
}

/// What one [`DataHubBroker::flush_tick`] emitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FlushReport {
    /// Topics whose ring was drained.
    pub topics_flushed: usize,
    /// Data frames encoded (one per payload kind per flushed topic).
    pub data_frames: usize,
    /// Freshness-only frames encoded.
    pub freshness_frames: usize,
}

/// Flush period of a topic in cadence ticks: `max(cadence, coalesce_window_ms rounded up
/// to a multiple of the cadence)`; `0` means every tick.
#[must_use]
pub fn effective_window_ticks(cadence_ms: u16, coalesce_window_ms: u16) -> u32 {
    let cadence = u32::from(cadence_ms.max(1));
    u32::from(coalesce_window_ms).div_ceil(cadence).max(1)
}

const fn is_book_topic(topic: &DataHubTopic) -> bool {
    matches!(
        topic,
        DataHubTopic::MarketBook(_) | DataHubTopic::PredictionBook(_) | DataHubTopic::PerpBook(_)
    )
}

/// `true` once `BASE_REQUEST_MIN_INTERVAL` has passed since `last_report_ns` (or there was
/// no report yet, or the wall clock went backwards).
fn base_window_elapsed(last_report_ns: Option<i64>, now_ns: i64) -> bool {
    last_report_ns.is_none_or(|last| {
        !(0..BASE_REQUEST_MIN_INTERVAL_NS).contains(&now_ns.saturating_sub(last))
    })
}

/// Venue event time of a data payload (`Status` carries none).
fn data_timestamp_ns(payload: &MarketTickPayload) -> Option<i64> {
    match payload {
        MarketTickPayload::Quote(q) => Some(q.timestamp_ns),
        MarketTickPayload::BookDelta(d) => Some(d.timestamp_ns),
        MarketTickPayload::BookSnapshot(s) => Some(s.timestamp_ns),
        MarketTickPayload::Trade(t) => Some(t.timestamp_ns),
        MarketTickPayload::PerpStats(p) => Some(p.timestamp_ns),
        _ => None,
    }
}

/// Bounded envelope queue of one in-process (`DataHubSubscriber`) subscription.
#[derive(Debug)]
struct CoreSub {
    capacity: usize,
    drop_oldest: bool,
    queue: Mutex<VecDeque<MarketTickEnvelope>>,
    notify: Notify,
    closed: AtomicBool,
}

impl CoreSub {
    fn new(policy: &TopicPolicy) -> Self {
        Self {
            capacity: policy.ring_capacity.max(1),
            drop_oldest: policy.drop_oldest,
            queue: Mutex::new(VecDeque::new()),
            notify: Notify::new(),
            closed: AtomicBool::new(false),
        }
    }

    /// Enqueues; returns how many envelopes were dropped.
    fn push(&self, envelope: MarketTickEnvelope) -> u64 {
        let Ok(mut queue) = self.queue.lock() else {
            return 1;
        };
        let mut dropped = 0;
        if queue.len() >= self.capacity {
            if !self.drop_oldest {
                return 1;
            }
            let _ = queue.pop_front();
            dropped = 1;
        }
        queue.push_back(envelope);
        drop(queue);
        self.notify.notify_one();
        dropped
    }

    fn pop(&self) -> Result<Option<MarketTickEnvelope>, CoreError> {
        self.queue
            .lock()
            .map(|mut q| q.pop_front())
            .map_err(|_| CoreError::Provider("datahub subscription queue poisoned".into()))
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.notify.notify_one();
    }
}

#[derive(Clone)]
struct FrameSub {
    id: u32,
    sink: Arc<dyn FrameSink>,
    awaiting_base: bool,
    /// WebView label of the subscriber, if any ([`DataHubBroker::unsubscribe_owner`]).
    owner: Option<Arc<str>>,
}

/// Delivers one frame; a panicking sink counts as gone instead of unwinding the caller.
fn deliver(sink: &dyn FrameSink, frame: Vec<u8>) -> bool {
    std::panic::catch_unwind(AssertUnwindSafe(|| sink.send_frame(frame))).unwrap_or_else(|_| {
        tracing::error!(target: "sentinel::datahub", "frame sink panicked");
        false
    })
}

struct EncodedFrame {
    kind: FrameKindDto,
    rows: u32,
    dropped: u32,
    bytes: Vec<u8>,
    body_offset: usize,
}

impl EncodedFrame {
    fn new(header: &FrameHeaderDto, body: &[u8]) -> Result<Self, FrameError> {
        let bytes = encode_frame(header, body)?;
        Ok(Self {
            kind: header.kind,
            rows: header.rows,
            dropped: header.dropped,
            body_offset: bytes.len() - body.len(),
            bytes,
        })
    }

    fn with_header(&self, base: &FrameHeaderDto, dropped: u32) -> Result<Vec<u8>, FrameError> {
        let header = FrameHeaderDto {
            kind: self.kind,
            rows: self.rows,
            dropped,
            ..base.clone()
        };
        encode_frame(&header, &self.bytes[self.body_offset..])
    }
}

#[derive(Default)]
struct BookReplay {
    // Changes when the book loses continuity, including while a flush encodes Arrow.
    epoch: Arc<()>,
    frames: Vec<Arc<EncodedFrame>>,
    bytes: usize,
}

impl BookReplay {
    fn append(&mut self, frame: &Arc<EncodedFrame>, max_bytes: usize) {
        match frame.kind {
            FrameKindDto::BookSnapshot => {
                self.frames = Vec::new();
                self.bytes = 0;
            }
            FrameKindDto::BookDelta if !self.frames.is_empty() => {}
            _ => return,
        }
        let bytes = self
            .bytes
            .saturating_add(frame.bytes.capacity())
            .saturating_add(std::mem::size_of::<EncodedFrame>());
        if bytes <= max_bytes {
            self.bytes = bytes;
            self.frames.push(Arc::clone(frame));
        } else {
            // An incomplete replay is unusable. Only absent/new sinks wait for a base.
            self.frames = Vec::new();
            self.bytes = 0;
        }
    }
}

struct BookFlush {
    topic: DataHubTopic,
    epoch: Arc<()>,
    has_snapshot: bool,
}

struct FlushWork {
    header: FrameHeaderDto,
    drained: Option<Drained>,
    sinks: Vec<FrameSub>,
    book: Option<BookFlush>,
}

struct TopicState {
    topic_str: String,
    policy: TopicPolicy,
    is_book: bool,
    ring: Option<CoalescingRing>,
    book_replay: Option<BookReplay>,
    seq_by_provider: HashMap<ProviderId, u64>,
    last_seq: u64,
    last_provider: Option<ProviderId>,
    last_badge: Option<FreshnessBadge>,
    last_receipt_ns: Option<i64>,
    data_delay: Option<Duration>,
    newest_data_ts_ns: Option<i64>,
    resync_required: bool,
    dropped_since_frame: u32,
    last_emitted: Option<FreshnessBadge>,
    frame_subs: Vec<FrameSub>,
    core_subs: Vec<(u64, Arc<CoreSub>)>,
    /// Book topics only: a producer `BookSnapshot` is wanted (SPEC-0006 A6).
    base_wanted: bool,
    /// The base-request `Notify` already fired for the pending flag.
    base_notified: bool,
    /// Wall time of the topic's last base request report.
    base_reported_ns: Option<i64>,
}

impl TopicState {
    fn new(topic: &DataHubTopic, policy: TopicPolicy) -> Self {
        let is_book = is_book_topic(topic);
        Self {
            topic_str: topic.to_string(),
            policy,
            is_book,
            ring: None,
            book_replay: None,
            seq_by_provider: HashMap::new(),
            last_seq: 0,
            last_provider: None,
            last_badge: None,
            last_receipt_ns: None,
            data_delay: None,
            newest_data_ts_ns: None,
            resync_required: is_book,
            dropped_since_frame: 0,
            last_emitted: None,
            frame_subs: Vec::new(),
            core_subs: Vec::new(),
            base_wanted: false,
            base_notified: false,
            base_reported_ns: None,
        }
    }

    fn has_subscribers(&self) -> bool {
        !self.frame_subs.is_empty() || !self.core_subs.is_empty()
    }

    /// Releases the frame-side state once the last WebView subscriber is gone.
    fn release_frame_state(&mut self) {
        self.ring = None;
        self.book_replay = None;
        self.resync_required = self.is_book;
        self.dropped_since_frame = 0;
        self.last_emitted = None;
        self.base_wanted = false;
        self.base_notified = false;
    }

    fn restore_discarded_flush(&mut self, dropped: u32) {
        self.dropped_since_frame = self.dropped_since_frame.saturating_add(dropped);
        self.last_emitted = None;
    }

    fn view(&self) -> FreshnessView {
        FreshnessView {
            last_badge: self.last_badge,
            last_receipt_ns: self.last_receipt_ns,
            data_delay: self.data_delay,
            resync_required: self.resync_required,
        }
    }

    fn badge(&self, now_ns: i64) -> FreshnessBadge {
        effective_badge(&self.policy.freshness, &self.view(), now_ns)
    }

    /// Header shared by every frame of one emission.
    fn header_base(&self, badge: FreshnessBadge) -> FrameHeaderDto {
        FrameHeaderDto {
            topic: self.topic_str.clone(),
            kind: FrameKindDto::Freshness,
            seq: self.last_seq.to_string(),
            code: FreshnessCodeDto::from(badge),
            source_provider: self
                .last_provider
                .as_ref()
                .map_or_else(|| NO_PROVIDER.to_owned(), |p| p.as_str().to_owned()),
            updated_at_utc: rfc3339_utc(self.newest_data_ts_ns.unwrap_or(0)),
            rows: 0,
            dropped: 0,
            resync_required: self.resync_required,
        }
    }
}

#[derive(Default)]
struct Hub {
    topics: HashMap<DataHubTopic, TopicState>,
    handles: HashMap<u32, DataHubTopic>,
    core_handles: HashMap<u64, (DataHubTopic, Arc<CoreSub>)>,
}

impl Hub {
    /// Topic state for `topic`, created on first use. When the table is full, a topic with
    /// no subscriber is evicted first; [`CoreError::Provider`] if none can be.
    fn topic_mut(
        &mut self,
        topic: &DataHubTopic,
        policy_fn: fn(&DataHubTopic) -> TopicPolicy,
    ) -> Result<&mut TopicState, CoreError> {
        if !self.topics.contains_key(topic) {
            if self.topics.len() >= MAX_TOPICS {
                let victim = self
                    .topics
                    .iter()
                    .filter(|(_, st)| !st.has_subscribers())
                    .min_by_key(|(_, st)| st.last_receipt_ns.unwrap_or(i64::MIN))
                    .map(|(t, _)| t.clone());
                let Some(victim) = victim else {
                    return Err(CoreError::Provider("datahub topic table is full".into()));
                };
                self.topics.remove(&victim);
            }
            self.topics
                .insert(topic.clone(), TopicState::new(topic, policy_fn(topic)));
        }
        self.topics
            .get_mut(topic)
            .ok_or_else(|| CoreError::Provider("datahub topic table is inconsistent".into()))
    }
}

/// Removes WebView subscription `handle_id`; the topic's frame state goes with its last
/// subscriber. `false` when no live subscription has this handle.
fn remove_frame_sub(hub: &mut Hub, handle_id: u32) -> bool {
    let Some(topic) = hub.handles.remove(&handle_id) else {
        return false;
    };
    if let Some(st) = hub.topics.get_mut(&topic) {
        st.frame_subs.retain(|sub| sub.id != handle_id);
        if st.frame_subs.is_empty() {
            st.release_frame_state();
        }
    }
    true
}

struct Inner {
    clock: Arc<dyn WallClock>,
    policy_fn: fn(&DataHubTopic) -> TopicPolicy,
    hub: Mutex<Hub>,
    flush: Mutex<()>,
    next_handle: AtomicU32,
    next_core: AtomicU64,
    ticks: AtomicU64,
    cadence_ms: AtomicU16,
    wake: Notify,
    base_requests: Notify,
    /// Signalled when a WebView subscription is added or removed (SPEC-0006 A4.5 demand).
    demand: Notify,
    closed: AtomicBool,
    counters: Counters,
}

/// The single in-process DataHub (Rules S4, D2). Cheap to clone (shared state).
#[derive(Clone)]
pub struct DataHubBroker {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for DataHubBroker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataHubBroker")
            .field("cadence_ms", &self.cadence_ms())
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}

impl Default for DataHubBroker {
    fn default() -> Self {
        Self::new(Arc::new(SystemClock))
    }
}

/// Zero-row Arrow stream with `stream_status_arrow_schema()` (freshness-only frames).
fn freshness_body() -> &'static [u8] {
    static BODY: OnceLock<Vec<u8>> = OnceLock::new();
    BODY.get_or_init(|| {
        AnalyticalBatch::from_stream_status(&[])
            .ok()
            .and_then(|b| encode_stream(b.record_batch()).ok())
            .unwrap_or_default()
    })
}

impl DataHubBroker {
    /// A broker on `clock` with the default `TopicPolicy::for_topic` table.
    #[must_use]
    pub fn new(clock: Arc<dyn WallClock>) -> Self {
        Self::with_policy_fn(clock, TopicPolicy::for_topic)
    }

    /// A broker with a custom policy table (benches and tests only; the WebView can never
    /// override a policy).
    #[must_use]
    pub fn with_policy_fn(
        clock: Arc<dyn WallClock>,
        policy_fn: fn(&DataHubTopic) -> TopicPolicy,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                clock,
                policy_fn,
                hub: Mutex::new(Hub::default()),
                flush: Mutex::new(()),
                next_handle: AtomicU32::new(1),
                next_core: AtomicU64::new(1),
                ticks: AtomicU64::new(0),
                cadence_ms: AtomicU16::new(CADENCE_60HZ_MS),
                wake: Notify::new(),
                base_requests: Notify::new(),
                demand: Notify::new(),
                closed: AtomicBool::new(false),
                counters: Counters::default(),
            }),
        }
    }

    /// A cheap, clonable producer handle (`DataHubPublisher` + `DataHubSink`).
    #[must_use]
    pub fn publisher(&self) -> BrokerPublisher {
        BrokerPublisher {
            broker: self.clone(),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, Hub>, CoreError> {
        self.inner
            .hub
            .lock()
            .map_err(|_| CoreError::Provider("datahub lock poisoned".into()))
    }

    fn now_ns(&self) -> i64 {
        to_ns(self.inner.clock.now())
    }

    /// Current flush cadence in milliseconds (8 or 16).
    #[must_use]
    pub fn cadence_ms(&self) -> u16 {
        self.inner.cadence_ms.load(Ordering::Acquire)
    }

    /// Sets the global flush cadence; only 8 and 16 ms are accepted.
    ///
    /// # Errors
    ///
    /// [`IpcError::InvalidCoalesceInterval`] for any other value.
    pub fn set_cadence_ms(&self, interval_ms: u16) -> Result<(), IpcError> {
        if interval_ms != CADENCE_60HZ_MS && interval_ms != CADENCE_120HZ_MS {
            return Err(IpcError::InvalidCoalesceInterval { interval_ms });
        }
        self.inner.cadence_ms.store(interval_ms, Ordering::Release);
        self.inner.wake.notify_one();
        Ok(())
    }

    /// `true` once [`DataHubBroker::close`] ran.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    /// Closes the hub: publishing fails, every in-process subscription ends,
    /// [`DataHubBroker::run`] returns and a base-request consumer is woken.
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        if let Ok(mut hub) = self.lock() {
            for (_, (_, sub)) in hub.core_handles.drain() {
                sub.close();
            }
        }
        self.inner.wake.notify_one();
        self.inner.base_requests.notify_one();
        self.inner.demand.notify_one();
    }

    /// Snapshot of the broker counters.
    #[must_use]
    pub fn stats(&self) -> BrokerStats {
        let c = &self.inner.counters;
        let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
        BrokerStats {
            published: load(&c.published),
            rejected_invalid: load(&c.rejected_invalid),
            dropped_out_of_order: load(&c.dropped_out_of_order),
            dropped_overflow: load(&c.dropped_overflow),
            frames_sent: load(&c.frames_sent),
            freshness_frames: load(&c.freshness_frames),
            channel_failures: load(&c.channel_failures),
            encode_failures: load(&c.encode_failures),
        }
    }

    /// Accounted bytes held by every ring right now.
    #[must_use]
    pub fn ring_bytes(&self) -> usize {
        self.lock().map_or(0, |hub| {
            hub.topics
                .values()
                .filter_map(|st| st.ring.as_ref().map(CoalescingRing::bytes))
                .sum()
        })
    }

    /// Current effective badge of `topic` (watchdog view), if the topic is tracked.
    #[must_use]
    pub fn topic_badge(&self, topic: &DataHubTopic) -> Option<FreshnessBadge> {
        let now = self.now_ns();
        self.lock()
            .ok()
            .and_then(|hub| hub.topics.get(topic).map(|st| st.badge(now)))
    }

    /// Number of WebView (frame) subscribers of `topic`.
    #[must_use]
    pub fn frame_subscriber_count(&self, topic: &DataHubTopic) -> usize {
        self.lock().map_or(0, |hub| {
            hub.topics.get(topic).map_or(0, |st| st.frame_subs.len())
        })
    }

    /// Validates and accepts one envelope (shared by every producer entry point).
    ///
    /// # Errors
    ///
    /// The `validate()` error, [`CoreError::InvalidTopic`] for a non-increasing sequence
    /// of the same `(topic, source_provider)`, or [`CoreError::Provider`] when the hub is
    /// closed, cannot track the topic, or the topic's ring discarded this envelope (a book
    /// overflow that forces a resync, a delta while the book awaits a snapshot, a trade
    /// dropped as newest under `drop_oldest = false`, or an unknown payload kind). In the
    /// last case the envelope still counts as received (sequence, freshness and core
    /// subscribers are updated, `dropped_overflow` is counted and `resyncRequired` is set);
    /// the error tells the producer that frame subscribers never got it, so a book producer
    /// knows to send a fresh `BookSnapshot`.
    pub fn accept(&self, envelope: MarketTickEnvelope) -> Result<(), CoreError> {
        if self.is_closed() {
            return Err(CoreError::Provider("datahub is closed".into()));
        }
        if let Err(e) = envelope.validate() {
            bump(&self.inner.counters.rejected_invalid, 1);
            return Err(e);
        }
        let now_ns = self.now_ns();
        let mut hub = self.lock()?;
        let st = hub.topic_mut(&envelope.topic, self.inner.policy_fn)?;
        match st.seq_by_provider.get_mut(&envelope.source_provider) {
            Some(last) if envelope.sequence <= *last => {
                let total = bump(&self.inner.counters.dropped_out_of_order, 1);
                tracing::debug!(
                    target: "sentinel::datahub",
                    topic = %st.topic_str,
                    total,
                    "dropped_out_of_order"
                );
                return Err(CoreError::InvalidTopic(st.topic_str.clone()));
            }
            Some(last) => *last = envelope.sequence,
            None => {
                st.seq_by_provider
                    .insert(envelope.source_provider.clone(), envelope.sequence);
            }
        }
        bump(&self.inner.counters.published, 1);
        st.last_seq = envelope.sequence;
        if st.last_provider.as_ref() != Some(&envelope.source_provider) {
            st.last_provider = Some(envelope.source_provider.clone());
        }
        st.last_badge = Some(envelope.freshness);
        st.last_receipt_ns = Some(now_ns);
        if let Some(event_ns) = data_timestamp_ns(&envelope.payload) {
            st.data_delay = Some(span(event_ns, envelope.received_at_ns));
            st.newest_data_ts_ns = Some(st.newest_data_ts_ns.map_or(event_ns, |n| n.max(event_ns)));
        }
        let mut queue_drops = 0;
        for (_, sub) in &st.core_subs {
            queue_drops += sub.push(envelope.clone());
        }
        // A breaking `Status` is a resync the producer already owns (SPEC-0006 A6, OQ-2).
        let producer_resync = matches!(
            &envelope.payload,
            MarketTickPayload::Status(s)
                if matches!(s.state, StreamState::Stale | StreamState::Resyncing | StreamState::Closed)
        );
        let mut rejected = false;
        if let Some(ring) = st.ring.as_mut() {
            let outcome = ring.push(envelope.payload);
            rejected = outcome.rejected;
            self.record_ring_outcome(st, outcome);
            if outcome.resync && !producer_resync {
                self.raise_base_wanted(st, now_ns);
            }
        }
        if queue_drops > 0 {
            let total = bump(&self.inner.counters.dropped_overflow, queue_drops);
            tracing::warn!(target: "sentinel::datahub", dropped = queue_drops, total, "subscriber_queue_overflow");
        }
        if rejected {
            let reason = if st
                .ring
                .as_ref()
                .is_some_and(CoalescingRing::awaiting_snapshot)
            {
                "resync required, send a book snapshot"
            } else {
                "ring full"
            };
            return Err(CoreError::Provider(format!(
                "datahub ring dropped the envelope on {}: {reason}",
                st.topic_str
            )));
        }
        Ok(())
    }

    fn record_ring_outcome(&self, st: &mut TopicState, outcome: PushOutcome) {
        if outcome.resync {
            if !st.resync_required {
                st.resync_required = true;
                // A stale topic must announce that a snapshot is now required too.
                st.last_emitted = None;
            }
            if let Some(replay) = &mut st.book_replay {
                *replay = BookReplay::default();
            }
        }
        if outcome.dropped > 0 {
            st.dropped_since_frame = st.dropped_since_frame.saturating_add(outcome.dropped);
            let total = bump(
                &self.inner.counters.dropped_overflow,
                u64::from(outcome.dropped),
            );
            tracing::warn!(
                target: "sentinel::datahub",
                topic = %st.topic_str,
                dropped = outcome.dropped,
                resync = outcome.resync,
                rejected = outcome.rejected,
                total,
                "ring_entries_dropped"
            );
        }
    }

    /// Raises the "base wanted" flag of a book topic with frame subscribers (never blocks;
    /// called under the hub lock). Wakes a base-request consumer at once when the topic's
    /// window is closed; otherwise the flush tick wakes it when the window ends.
    fn raise_base_wanted(&self, st: &mut TopicState, now_ns: i64) {
        if !st.is_book || st.frame_subs.is_empty() {
            return;
        }
        st.base_wanted = true;
        if !st.base_notified && base_window_elapsed(st.base_reported_ns, now_ns) {
            st.base_notified = true;
            self.inner.base_requests.notify_one();
        }
    }

    /// Drains the book topics whose producer should publish a `BookSnapshot` now
    /// (SPEC-0006 A6), one entry per topic. The flag is raised when a book sink joins
    /// without a usable replay and on every resync the broker forces itself (ring
    /// overflow, a book frame that could not be encoded, recovery from an interrupted
    /// flush); an accepted `Status` never raises it. It clears when an accepted
    /// `BookSnapshot` is flushed and when the topic's last frame subscriber leaves.
    ///
    /// A topic is reported at most once per [`BASE_REQUEST_MIN_INTERVAL`], measured from
    /// its last report. A flag raised inside that window stays pending and is left out
    /// until the window ends; reporting consumes it. Order is unspecified.
    #[must_use]
    pub fn take_base_requests(&self) -> Vec<DataHubTopic> {
        let now_ns = self.now_ns();
        let Ok(mut hub) = self.lock() else {
            return Vec::new();
        };
        let mut due = Vec::new();
        for (topic, st) in &mut hub.topics {
            if !st.base_wanted {
                continue;
            }
            // Either way the flag is no longer covered by a fired wake-up: a reported
            // flag is consumed, and a flag left out (the wall clock stepped back into the
            // window after the wake-up) is re-armed so a later flush tick wakes again.
            st.base_notified = false;
            if base_window_elapsed(st.base_reported_ns, now_ns) {
                st.base_wanted = false;
                st.base_reported_ns = Some(now_ns);
                due.push(topic.clone());
            }
        }
        due
    }

    /// Completes once [`DataHubBroker::take_base_requests`] may have something to report:
    /// a flag was raised outside its topic's window, or a pending flag's window ended
    /// (checked by every flush tick). A wake-up that arrives while nobody waits is kept
    /// for the next call (`tokio::sync::Notify::notify_one`), so a consumer loops on
    /// `notified().await` then `take_base_requests()` without polling. Spurious wake-ups
    /// are possible; an empty drain is normal.
    ///
    /// [`DataHubBroker::close`] wakes the consumer once (a single stored wake-up, not a
    /// permanent signal): the consumer must check [`DataHubBroker::is_closed`] after every
    /// wake-up and stop when it is `true`, or its next `notified().await` never completes.
    pub fn base_requests_notified(&self) -> Notified<'_> {
        self.inner.base_requests.notified()
    }

    fn next_handle(&self, hub: &Hub) -> u32 {
        loop {
            let id = self.inner.next_handle.fetch_add(1, Ordering::Relaxed);
            if id != 0 && !hub.handles.contains_key(&id) {
                return id;
            }
        }
    }

    /// Subscribes the WebView `sink` to a canonical topic string. The sink immediately
    /// receives a cached book base and deltas when available, then a freshness-only
    /// frame. A book sink without a replay or unable to catch up within the retry limit
    /// waits for the next broadcast snapshot and raises a base request
    /// ([`DataHubBroker::take_base_requests`]).
    ///
    /// # Errors
    ///
    /// [`IpcError::InvalidTopic`] for a topic over [`MAX_TOPIC_LEN`] bytes or not in one of
    /// the 11 canonical forms (raw vendor symbols included); [`IpcError::NotReady`] when
    /// the hub is closed; [`IpcError::Internal`] when the topic cannot be tracked or the
    /// sink is already gone.
    pub fn subscribe_topic(&self, topic: &str, sink: Arc<dyn FrameSink>) -> Result<u32, IpcError> {
        self.subscribe_frames(None, topic, sink)
    }

    /// [`DataHubBroker::subscribe_topic`] on behalf of the WebView labelled `owner`, so
    /// [`DataHubBroker::unsubscribe_owner`] can release it when that page goes away.
    ///
    /// # Errors
    ///
    /// As [`DataHubBroker::subscribe_topic`].
    pub fn subscribe_topic_for(
        &self,
        owner: &str,
        topic: &str,
        sink: Arc<dyn FrameSink>,
    ) -> Result<u32, IpcError> {
        self.subscribe_frames(Some(Arc::from(owner)), topic, sink)
    }

    fn subscribe_frames(
        &self,
        owner: Option<Arc<str>>,
        topic: &str,
        sink: Arc<dyn FrameSink>,
    ) -> Result<u32, IpcError> {
        if topic.len() > MAX_TOPIC_LEN {
            let mut cut = 64;
            while !topic.is_char_boundary(cut) {
                cut -= 1;
            }
            return Err(IpcError::InvalidTopic {
                topic: topic.get(..cut).unwrap_or_default().to_owned(),
            });
        }
        let parsed = DataHubTopic::from_str(topic).map_err(|_| IpcError::InvalidTopic {
            topic: topic.to_owned(),
        })?;
        if self.is_closed() {
            return Err(IpcError::not_ready("datahub"));
        }
        let mut sent_freshness = None;
        let mut replayed: Option<(Arc<EncodedFrame>, usize)> = None;
        // Leave two passes after catch-up to send S and register an awaiting book sink.
        for pass in 0..MAX_SUBSCRIBE_CATCH_UP_PASSES + 2 {
            let (header, freshness, frames) = {
                let now_ns = self.now_ns();
                let mut hub = self
                    .lock()
                    .map_err(|_| IpcError::internal("datahub_lock"))?;
                if self.is_closed() {
                    return Err(IpcError::not_ready("datahub"));
                }
                let st = hub
                    .topic_mut(&parsed, self.inner.policy_fn)
                    .map_err(|_| IpcError::internal("datahub_topic_table_full"))?;
                let cached = st
                    .book_replay
                    .as_ref()
                    .filter(|_| pass < MAX_SUBSCRIBE_CATCH_UP_PASSES)
                    .map_or(&[][..], |r| r.frames.as_slice());
                let awaiting_base = st.is_book && cached.is_empty();
                let badge = if awaiting_base {
                    FreshnessBadge::Stale
                } else {
                    st.badge(now_ns)
                };
                let mut header = st.header_base(badge);
                header.resync_required |= awaiting_base;
                let freshness = (badge, header.resync_required);
                let start = cached
                    .first()
                    .zip(replayed.as_ref())
                    .filter(|(base, (sent, _))| Arc::ptr_eq(base, sent))
                    .map_or(0, |(_, (_, count))| *count);

                // Flush commits replay frames and chooses its recipients under this same
                // lock. Anything flushed during the initial sends is replayed before join.
                if let Some(sent) = sent_freshness.filter(|_| {
                    start == cached.len() && (!st.is_book || sent_freshness == Some(freshness))
                }) {
                    st.ring
                        .get_or_insert_with(|| CoalescingRing::new(&st.policy, st.is_book));
                    if st.is_book {
                        st.book_replay.get_or_insert_with(BookReplay::default);
                    }
                    if st.frame_subs.is_empty() {
                        st.last_emitted = Some(badge);
                    }
                    if sent != freshness {
                        st.last_emitted = None;
                    }
                    let id = self.next_handle(&hub);
                    let Some(st) = hub.topics.get_mut(&parsed) else {
                        return Err(IpcError::internal("datahub_topic_table_full"));
                    };
                    st.frame_subs.push(FrameSub {
                        id,
                        sink,
                        awaiting_base,
                        owner,
                    });
                    if awaiting_base {
                        self.raise_base_wanted(st, now_ns);
                    }
                    hub.handles.insert(id, parsed);
                    drop(hub);
                    self.inner.demand.notify_one();
                    return Ok(id);
                }
                replayed = cached.first().map(|base| (Arc::clone(base), cached.len()));
                (header, freshness, cached[start..].to_vec())
            };
            if frames.is_empty() {
                bump(&self.inner.counters.freshness_frames, 1);
                self.send_initial(sink.as_ref(), encode_frame(&header, freshness_body()))?;
                sent_freshness = Some(freshness);
            } else {
                for frame in frames {
                    self.send_initial(sink.as_ref(), frame.with_header(&header, 0))?;
                }
            }
        }
        Err(IpcError::internal("datahub_subscribe_retries_exhausted"))
    }

    fn send_initial(
        &self,
        sink: &dyn FrameSink,
        frame: Result<Vec<u8>, FrameError>,
    ) -> Result<(), IpcError> {
        let frame = frame.map_err(|_| {
            bump(&self.inner.counters.encode_failures, 1);
            IpcError::internal("frame_encode")
        })?;
        if !deliver(sink, frame) {
            let total = bump(&self.inner.counters.channel_failures, 1);
            tracing::info!(target: "sentinel::datahub", total, "initial_channel_closed");
            return Err(IpcError::internal("channel_closed"));
        }
        bump(&self.inner.counters.frames_sent, 1);
        Ok(())
    }

    /// Cancels a WebView subscription. The topic's ring is released with its last
    /// subscriber.
    ///
    /// # Errors
    ///
    /// [`IpcError::UnknownSubscription`] when no live subscription has this handle.
    pub fn unsubscribe_topic(&self, handle_id: u32) -> Result<(), IpcError> {
        let mut hub = self
            .lock()
            .map_err(|_| IpcError::internal("datahub_lock"))?;
        if remove_frame_sub(&mut hub, handle_id) {
            drop(hub);
            self.inner.demand.notify_one();
            Ok(())
        } else {
            Err(IpcError::UnknownSubscription { handle_id })
        }
    }

    /// Releases every WebView subscription made through
    /// [`DataHubBroker::subscribe_topic_for`] by `owner` (its page reloaded or is
    /// navigating away, so its channels are orphaned even if sends still succeed).
    /// Each released sink counts as a channel failure. Returns how many were released.
    pub fn unsubscribe_owner(&self, owner: &str) -> usize {
        let Ok(mut hub) = self.lock() else {
            tracing::error!(target: "sentinel::datahub", "owner unsubscribe skipped: datahub lock poisoned");
            return 0;
        };
        let ids: Vec<u32> = hub
            .topics
            .values()
            .flat_map(|st| &st.frame_subs)
            .filter(|sub| sub.owner.as_deref() == Some(owner))
            .map(|sub| sub.id)
            .collect();
        let mut released = 0;
        for id in ids {
            if remove_frame_sub(&mut hub, id) {
                released += 1;
                let total = bump(&self.inner.counters.channel_failures, 1);
                tracing::info!(target: "sentinel::datahub", handle_id = id, total, "owner_page_unloaded_auto_unsubscribe");
            }
        }
        drop(hub);
        if released > 0 {
            self.inner.demand.notify_one();
        }
        released
    }

    /// Topics with at least one WebView subscription (the demand the desktop host bridge
    /// forwards to the host, SPEC-0006 A4.5).
    #[must_use]
    pub fn demanded_topics(&self) -> Vec<DataHubTopic> {
        let Ok(hub) = self.lock() else {
            return Vec::new();
        };
        hub.topics
            .iter()
            .filter(|(_, st)| !st.frame_subs.is_empty())
            .map(|(topic, _)| topic.clone())
            .collect()
    }

    /// Resolves after a WebView subscription is added or removed (one stored wake-up).
    pub fn demand_notified(&self) -> Notified<'_> {
        self.inner.demand.notified()
    }

    /// Auto-unsubscribe after a failed `Channel::send` (the WebView reloaded or closed).
    fn drop_dead(&self, handle_id: u32) {
        if self.unsubscribe_topic(handle_id).is_ok() {
            let total = bump(&self.inner.counters.channel_failures, 1);
            tracing::info!(target: "sentinel::datahub", handle_id, total, "channel_closed_auto_unsubscribe");
        }
    }

    /// One cadence tick: drains every due ring into `SNF1` frames (one per payload kind,
    /// in the order `book_snapshot`, `book_delta`, `trade`, `quote`, `perp_stats`,
    /// `status`), runs the freshness watchdog, and fans the frames out.
    pub fn flush_tick(&self) -> FlushReport {
        // Serialize drains through delivery so a later flush cannot overtake a snapshot.
        let (_flush, recovered) = match self.inner.flush.try_lock() {
            Ok(guard) => (guard, false),
            Err(TryLockError::WouldBlock) => return FlushReport::default(),
            Err(TryLockError::Poisoned(poisoned)) => {
                let guard = poisoned.into_inner();
                tracing::error!(target: "sentinel::datahub", "recovered poisoned flush lock");
                self.inner.flush.clear_poison();
                (guard, true)
            }
        };
        let now_ns = self.now_ns();
        let cadence = self.cadence_ms();
        // Windows are aligned on the global tick counter, so every topic with the same
        // window flushes on the same tick (16 ms boundaries at the 8 ms cadence).
        let tick = self
            .inner
            .ticks
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let mut work = Vec::new();
        let mut wake_base_consumer = false;
        {
            let Ok(mut hub) = self.lock() else {
                tracing::error!(target: "sentinel::datahub", "flush skipped: datahub lock poisoned");
                return FlushReport::default();
            };
            for (topic, st) in &mut hub.topics {
                if recovered {
                    // A panic can interrupt delivery after a drain or replay commit.
                    st.last_emitted = None;
                    if st.is_book {
                        let outcome = st.ring.as_mut().map_or(
                            PushOutcome {
                                resync: true,
                                ..PushOutcome::default()
                            },
                            CoalescingRing::require_snapshot,
                        );
                        self.record_ring_outcome(st, outcome);
                        self.raise_base_wanted(st, now_ns);
                    }
                }
                if st.base_wanted
                    && !st.base_notified
                    && base_window_elapsed(st.base_reported_ns, now_ns)
                {
                    st.base_notified = true;
                    wake_base_consumer = true;
                }
                if st.frame_subs.is_empty() {
                    continue;
                }
                let window = effective_window_ticks(cadence, st.policy.coalesce_window_ms);
                let due = tick.is_multiple_of(u64::from(window));
                let drained = match st.ring.as_mut() {
                    Some(ring) if due && !ring.is_empty() => Some(ring.drain()),
                    _ => None,
                };
                let has_snapshot = drained.as_ref().is_some_and(|d| d.book_snapshot.is_some());
                let mut view = st.view();
                view.resync_required &= !has_snapshot;
                let badge = effective_badge(&st.policy.freshness, &view, now_ns);
                let pending = st.ring.as_ref().is_some_and(|r| !r.is_empty());
                if drained.is_some() || (!pending && st.last_emitted != Some(badge)) {
                    st.last_emitted = Some(badge);
                    let mut header = st.header_base(badge);
                    header.resync_required = view.resync_required;
                    header.dropped = std::mem::take(&mut st.dropped_since_frame);
                    let book = st.book_replay.as_ref().map(|replay| BookFlush {
                        topic: topic.clone(),
                        epoch: Arc::clone(&replay.epoch),
                        has_snapshot,
                    });
                    let sinks = if book.is_some() {
                        Vec::new()
                    } else {
                        st.frame_subs.clone()
                    };
                    work.push(FlushWork {
                        header,
                        drained,
                        sinks,
                        book,
                    });
                }
            }
        }
        if wake_base_consumer {
            // A pending base request's window ended (SPEC-0006 A6).
            self.inner.base_requests.notify_one();
        }
        let mut report = FlushReport::default();
        let mut dead: Vec<u32> = Vec::new();
        for FlushWork {
            header,
            drained,
            sinks,
            book,
        } in work
        {
            let frames = match drained {
                Some(d) => {
                    report.topics_flushed += 1;
                    let frames = match self.encode_drained(&header, d) {
                        Ok(frames) => frames,
                        Err(dropped) => {
                            if let Some(book) = &book {
                                self.restore_book_resync(book, header.dropped, dropped);
                                continue;
                            }
                            // Unreachable today: `Err` implies book data, which `validate()`
                            // only admits on book topics, and a book topic with frame
                            // subscribers always has `book_replay` (so `book` is `Some`).
                            Vec::new()
                        }
                    };
                    report.data_frames += frames.len();
                    frames
                }
                None => match EncodedFrame::new(&header, freshness_body()) {
                    Ok(frame) => {
                        report.freshness_frames += 1;
                        bump(&self.inner.counters.freshness_frames, 1);
                        vec![Arc::new(frame)]
                    }
                    Err(_) => {
                        bump(&self.inner.counters.encode_failures, 1);
                        Vec::new()
                    }
                },
            };
            if frames.is_empty() {
                self.restore_empty_flush(&header);
                continue;
            }
            let sinks = match book {
                Some(book) => self.commit_book_flush(&book, &frames, header.dropped),
                None => sinks,
            };
            for frame in frames {
                let waiting_frame = if !header.resync_required
                    && frame.kind != FrameKindDto::BookDelta
                    && sinks.iter().any(|sub| sub.awaiting_base)
                {
                    let mut waiting_header = header.clone();
                    waiting_header.code = FreshnessCodeDto::S;
                    waiting_header.resync_required = true;
                    frame.with_header(&waiting_header, frame.dropped).ok()
                } else {
                    None
                };
                for sub in &sinks {
                    if dead.contains(&sub.id)
                        || (sub.awaiting_base && frame.kind == FrameKindDto::BookDelta)
                    {
                        continue;
                    }
                    let bytes = if sub.awaiting_base && !header.resync_required {
                        let Some(waiting) = &waiting_frame else {
                            continue;
                        };
                        waiting
                    } else {
                        &frame.bytes
                    };
                    if deliver(sub.sink.as_ref(), bytes.clone()) {
                        bump(&self.inner.counters.frames_sent, 1);
                    } else {
                        dead.push(sub.id);
                    }
                }
            }
        }
        for id in dead {
            self.drop_dead(id);
        }
        report
    }

    fn restore_empty_flush(&self, header: &FrameHeaderDto) {
        let Ok(topic) = DataHubTopic::from_str(&header.topic) else {
            return;
        };
        let Ok(mut hub) = self.lock() else {
            return;
        };
        if let Some(st) = hub.topics.get_mut(&topic) {
            st.restore_discarded_flush(header.dropped);
        }
    }

    fn commit_book_flush(
        &self,
        book: &BookFlush,
        frames: &[Arc<EncodedFrame>],
        dropped: u32,
    ) -> Vec<FrameSub> {
        let Ok(mut hub) = self.lock() else {
            return Vec::new();
        };
        let Some(st) = hub.topics.get_mut(&book.topic) else {
            return Vec::new();
        };
        let (Some(replay), Some(ring)) = (&mut st.book_replay, &st.ring) else {
            st.restore_discarded_flush(dropped);
            return Vec::new();
        };
        if !Arc::ptr_eq(&replay.epoch, &book.epoch) {
            // A resync or last-sink teardown superseded this drain during encoding.
            st.restore_discarded_flush(dropped);
            return Vec::new();
        }
        for frame in frames {
            replay.append(frame, ring.max_bytes());
        }
        if book.has_snapshot {
            st.resync_required = false;
            st.base_wanted = false;
            st.base_notified = false;
            for sub in &mut st.frame_subs {
                sub.awaiting_base = false;
            }
        }
        st.frame_subs.clone()
    }

    fn restore_book_resync(&self, book: &BookFlush, previous_drops: u32, dropped: u32) {
        let now_ns = self.now_ns();
        let Ok(mut hub) = self.lock() else {
            return;
        };
        let Some(st) = hub.topics.get_mut(&book.topic) else {
            return;
        };
        st.restore_discarded_flush(previous_drops);
        if !st
            .book_replay
            .as_ref()
            .is_some_and(|replay| Arc::ptr_eq(&replay.epoch, &book.epoch))
        {
            return;
        }
        let mut outcome = PushOutcome {
            dropped,
            resync: true,
            rejected: false,
        };
        if let Some(ring) = st.ring.as_mut().filter(|ring| !ring.has_snapshot()) {
            outcome.dropped = outcome
                .dropped
                .saturating_add(ring.require_snapshot().dropped);
        }
        self.record_ring_outcome(st, outcome);
        self.raise_base_wanted(st, now_ns);
    }

    /// Encodes one drained ring with the SPEC-0011 builders, one frame per payload kind.
    /// On book encode failure, returns the number of discarded entries.
    fn encode_drained(
        &self,
        base: &FrameHeaderDto,
        d: Drained,
    ) -> Result<Vec<Arc<EncodedFrame>>, u32> {
        let mut out = Vec::with_capacity(6);
        let mut dropped = base.dropped;
        let mut emit = |kind: FrameKindDto, batch: Result<AnalyticalBatch, CoreError>| {
            let encoded = batch
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    let rows = u32::try_from(b.num_rows()).unwrap_or(u32::MAX);
                    encode_stream(b.record_batch())
                        .map(|bytes| (rows, bytes))
                        .map_err(|e| e.to_string())
                })
                .and_then(|(rows, bytes)| {
                    let header = FrameHeaderDto {
                        kind,
                        rows,
                        dropped,
                        ..base.clone()
                    };
                    EncodedFrame::new(&header, &bytes).map_err(|e| e.to_string())
                });
            match encoded {
                Ok(frame) => {
                    dropped = 0;
                    out.push(Arc::new(frame));
                    true
                }
                Err(reason) => {
                    let total = bump(&self.inner.counters.encode_failures, 1);
                    tracing::error!(target: "sentinel::datahub", topic = %base.topic, ?kind, %reason, total, "frame_encode_failed");
                    false
                }
            }
        };
        if d.book_snapshot.as_ref().is_some_and(|snapshot| {
            !emit(
                FrameKindDto::BookSnapshot,
                AnalyticalBatch::from_book_snapshot(snapshot),
            )
        }) {
            let discarded = 1 + d.book_deltas.len() + usize::from(d.status.is_some());
            return Err(u32::try_from(discarded).unwrap_or(u32::MAX));
        }
        if !d.book_deltas.is_empty()
            && !emit(
                FrameKindDto::BookDelta,
                AnalyticalBatch::from_book_deltas(&d.book_deltas),
            )
        {
            let discarded = usize::from(d.book_snapshot.is_some())
                + d.book_deltas.len()
                + usize::from(d.status.is_some());
            return Err(u32::try_from(discarded).unwrap_or(u32::MAX));
        }
        if !d.trades.is_empty() {
            emit(FrameKindDto::Trade, AnalyticalBatch::from_trades(&d.trades));
        }
        if let Some(q) = &d.quote {
            emit(
                FrameKindDto::Quote,
                AnalyticalBatch::from_quotes(std::slice::from_ref(q)),
            );
        }
        if let Some(p) = &d.perp_stats {
            emit(
                FrameKindDto::PerpStats,
                AnalyticalBatch::from_perp_stats(std::slice::from_ref(p)),
            );
        }
        if let Some(s) = &d.status {
            emit(
                FrameKindDto::Status,
                AnalyticalBatch::from_stream_status(std::slice::from_ref(s)),
            );
        }
        Ok(out)
    }

    /// Flush loop on the global cadence; returns once the broker is closed. The cadence
    /// change of [`DataHubBroker::set_cadence_ms`] takes effect on the next tick.
    pub async fn run(self) {
        while !self.is_closed() {
            let period = Duration::from_millis(u64::from(self.cadence_ms()));
            let mut interval =
                tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        // A panic outside the hub lock only poisons the flush lock, which the
                        // next tick recovers (book topics resync); it must not end this loop.
                        let flush = AssertUnwindSafe(|| self.flush_tick());
                        if std::panic::catch_unwind(flush).is_err() {
                            tracing::error!(target: "sentinel::datahub", "flush tick panicked");
                        }
                    }
                    () = self.inner.wake.notified() => break,
                }
                if self.is_closed() {
                    return;
                }
            }
        }
    }

    fn subscribe_envelopes(
        &self,
        topic: &DataHubTopic,
        policy: &TopicPolicy,
    ) -> Result<SubscriptionId, CoreError> {
        policy.validate()?;
        if self.is_closed() {
            return Err(CoreError::Provider("datahub is closed".into()));
        }
        let id = self.inner.next_core.fetch_add(1, Ordering::Relaxed);
        let sub = Arc::new(CoreSub::new(policy));
        let mut hub = self.lock()?;
        let st = hub.topic_mut(topic, self.inner.policy_fn)?;
        st.core_subs.push((id, Arc::clone(&sub)));
        hub.core_handles.insert(id, (topic.clone(), sub));
        Ok(SubscriptionId(id))
    }

    fn core_sub(&self, id: SubscriptionId) -> Result<Option<Arc<CoreSub>>, CoreError> {
        Ok(self
            .lock()?
            .core_handles
            .get(&id.0)
            .map(|(_, sub)| Arc::clone(sub)))
    }

    fn unsubscribe_envelopes(&self, id: SubscriptionId) -> Result<(), CoreError> {
        let mut hub = self.lock()?;
        if let Some((topic, sub)) = hub.core_handles.remove(&id.0) {
            sub.close();
            if let Some(st) = hub.topics.get_mut(&topic) {
                st.core_subs.retain(|(i, _)| *i != id.0);
            }
        }
        Ok(())
    }
}

impl DataHubPublisher for DataHubBroker {
    fn publish(
        &self,
        envelope: MarketTickEnvelope,
    ) -> impl Future<Output = Result<(), CoreError>> + Send {
        std::future::ready(self.accept(envelope))
    }
}

impl DataHubSubscriber for DataHubBroker {
    fn subscribe(
        &self,
        topic: &DataHubTopic,
        policy: TopicPolicy,
    ) -> impl Future<Output = Result<SubscriptionId, CoreError>> + Send {
        std::future::ready(self.subscribe_envelopes(topic, &policy))
    }

    fn recv(
        &self,
        id: SubscriptionId,
    ) -> impl Future<Output = Result<Option<MarketTickEnvelope>, CoreError>> + Send {
        let sub = self.core_sub(id);
        async move {
            let Some(sub) = sub? else {
                return Ok(None);
            };
            loop {
                if let Some(envelope) = sub.pop()? {
                    return Ok(Some(envelope));
                }
                if sub.closed.load(Ordering::Acquire) {
                    return Ok(None);
                }
                sub.notify.notified().await;
            }
        }
    }

    fn unsubscribe(
        &self,
        id: SubscriptionId,
    ) -> impl Future<Output = Result<(), CoreError>> + Send {
        std::future::ready(self.unsubscribe_envelopes(id))
    }
}

/// Clonable producer handle of a [`DataHubBroker`]: implements the generic
/// `DataHubPublisher` and the object-safe `DataHubSink`, so
/// `SinkPublisher(Arc::new(broker.publisher()))` drives any `P: DataHubPublisher`
/// producer (the gap G1 seam).
#[derive(Clone, Debug)]
pub struct BrokerPublisher {
    broker: DataHubBroker,
}

impl DataHubPublisher for BrokerPublisher {
    fn publish(
        &self,
        envelope: MarketTickEnvelope,
    ) -> impl Future<Output = Result<(), CoreError>> + Send {
        std::future::ready(self.broker.accept(envelope))
    }
}

impl DataHubSink for BrokerPublisher {
    /// Never blocks or awaits; validates the envelope; [`CoreError::Provider`] when the
    /// broker is closed, cannot track the topic, or its ring discarded this envelope
    /// (see [`DataHubBroker::accept`]).
    fn try_publish(&self, envelope: MarketTickEnvelope) -> Result<(), CoreError> {
        self.broker.accept(envelope)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn window_ticks_round_up_to_the_cadence() {
        assert_eq!(effective_window_ticks(16, 0), 1);
        assert_eq!(effective_window_ticks(16, 16), 1);
        assert_eq!(effective_window_ticks(8, 16), 2);
        assert_eq!(effective_window_ticks(8, 0), 1);
        assert_eq!(effective_window_ticks(16, 17), 2);
        assert_eq!(effective_window_ticks(8, 5), 1);
    }

    #[test]
    fn base_request_window_is_one_second_and_survives_a_backward_clock() {
        assert_eq!(
            Duration::from_nanos(BASE_REQUEST_MIN_INTERVAL_NS.unsigned_abs()),
            BASE_REQUEST_MIN_INTERVAL
        );
        assert!(base_window_elapsed(None, 0));
        assert!(!base_window_elapsed(Some(10), 10));
        assert!(!base_window_elapsed(
            Some(10),
            10 + BASE_REQUEST_MIN_INTERVAL_NS - 1
        ));
        assert!(base_window_elapsed(
            Some(10),
            10 + BASE_REQUEST_MIN_INTERVAL_NS
        ));
        assert!(
            base_window_elapsed(Some(10), 9),
            "a backward clock never stalls requests"
        );
    }

    #[test]
    fn only_a_book_topic_with_a_frame_sink_raises_the_base_flag() {
        struct Accept;
        impl FrameSink for Accept {
            fn send_frame(&self, _frame: Vec<u8>) -> bool {
                true
            }
        }
        let broker = DataHubBroker::default();
        let figi = crate::datahub::loopback::synthetic_figi(1).unwrap();
        let book = DataHubTopic::MarketBook(figi.clone());
        let unsubscribed_book =
            DataHubTopic::MarketBook(crate::datahub::loopback::synthetic_figi(2).unwrap());
        let trade = DataHubTopic::MarketTrade(figi.clone());
        let quote = DataHubTopic::MarketQuote(figi);
        for topic in [&book, &trade, &quote] {
            broker
                .subscribe_topic(&topic.to_string(), Arc::new(Accept))
                .unwrap();
        }
        let _ = broker.take_base_requests();
        let mut hub = broker.lock().unwrap();
        hub.topics.insert(
            unsubscribed_book.clone(),
            TopicState::new(
                &unsubscribed_book,
                TopicPolicy::for_topic(&unsubscribed_book),
            ),
        );
        let now_ns = i64::MAX;
        for topic in [&trade, &quote, &unsubscribed_book] {
            let st = hub.topics.get_mut(topic).unwrap();
            broker.raise_base_wanted(st, now_ns);
            assert!(!st.base_wanted, "{topic}");
        }
        let st = hub.topics.get_mut(&book).unwrap();
        broker.raise_base_wanted(st, now_ns);
        assert!(st.base_wanted);
    }

    #[test]
    fn cadence_accepts_only_8_and_16() {
        let broker = DataHubBroker::default();
        assert_eq!(broker.cadence_ms(), 16);
        broker.set_cadence_ms(8).unwrap();
        assert_eq!(broker.cadence_ms(), 8);
        assert_eq!(
            broker.set_cadence_ms(10),
            Err(IpcError::InvalidCoalesceInterval { interval_ms: 10 })
        );
    }
}
