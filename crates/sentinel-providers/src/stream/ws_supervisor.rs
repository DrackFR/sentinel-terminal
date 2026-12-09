//! Resilient WebSocket supervisor (SPEC-0007 §4.1).
//!
//! One [`Supervisor`] owns one venue connection at a time and drives a
//! [`VenueAdapter`] (frame parsing, subscriptions, REST snapshots). It provides:
//!
//! - bounded `tokio-tungstenite` sessions (`max_message_size` 16 MiB, `max_frame_size`
//!   4 MiB) whose writes go through one bounded `mpsc` writer task, so no lock is ever
//!   held across `.await`; server pings are answered by flushing tungstenite's auto-pong
//!   from that task;
//! - per-venue heartbeats, whose replies are control frames, never data;
//! - silence detection per connection over parsed **data** frames only: past
//!   [`FreshnessBadge::STREAM_SILENCE_STALE_AFTER`] every topic gets `Status(Stale)`, the
//!   connection is dropped and re-established with `backoff_with_jitter` from 50 ms;
//! - the same resync path on **every** (re)connect: `Status(Resyncing)`, deltas buffered
//!   (bounded), venue snapshot, buffered deltas after the snapshot applied, `Live`
//!   `BookSnapshot`. Deltas are never applied to an unsynced book;
//! - `Status(Live)` keepalives on quiet topics of a synced connection (one per 10 s) and
//!   periodic local `BookSnapshot`s stamped with the newest venue event time;
//! - early local `BookSnapshot`s after a DataHub-rejected `BookDelta` or on request
//!   ([`SnapshotRequests`], "snapshot now"), rate-limited per instrument and never a
//!   venue REST resync;
//! - producer-side `MarketTickEnvelope::sequence` per topic that keeps increasing across
//!   reconnects and resyncs.
//!
//! The synchronous [`StreamCore`] holds every book and sequence decision and performs no
//! I/O, so the performance gate (§5) and unit tests drive it directly.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::FuturesUnordered;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use sentinel_core::{
    CoreError, DataHubPublisher, DataHubTopic, FreshnessBadge, InstrumentKey, MarketTickEnvelope,
    MarketTickPayload, OrderBookDelta, OrderBookSnapshot, PerpStatsUpdate, ProviderId, StreamState,
    StreamStatusUpdate, TradeTick,
};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::http::{BoxFuture, SecretString};
use crate::official::clock::Clock;
use crate::rate_limit::{backoff_with_jitter, RateLimiter};
use crate::stream::book::{LevelChange, LocalBook};
use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{TickRule, Units};

/// `WebSocketConfig::max_message_size` (16 MiB).
pub const WS_MAX_MESSAGE_SIZE: usize = 16 << 20;
/// `WebSocketConfig::max_frame_size` (4 MiB).
pub const WS_MAX_FRAME_SIZE: usize = 4 << 20;
/// A quiet topic of a synced connection receives one `Status(Live)` per this period.
pub const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);
/// Default period of local `BookSnapshot`s.
pub const PERIODIC_SNAPSHOT_EVERY: Duration = Duration::from_secs(60);
/// The reconnect `attempt` resets once a session stayed up this long.
///
/// Measured as **connected lifetime** (from the completed handshake), not as time spent
/// `Live`: on a multi-instrument connection `Live` is per instrument, so a session has
/// no single "stayed Live" instant. A session that keeps receiving data but never
/// syncs (snapshot fetches retried on the same connection) therefore also resets the
/// backoff after 60 s; a silent session ends at 30 s and never does.
pub const ATTEMPT_RESET_AFTER: Duration = Duration::from_secs(60);
/// Bound of the connect + TLS + WebSocket handshake of one session. A peer that accepts
/// TCP but stalls the handshake counts as a failed connect (backoff, then retry).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Granularity of silence, keepalive and periodic-snapshot checks.
pub const HOUSEKEEPING_TICK: Duration = Duration::from_millis(250);
/// Minimum time since an instrument's last `BookSnapshot` (of any kind) before a local
/// snapshot is re-published because the DataHub rejected one of its `BookDelta`s
/// (throttles a closed hub, which rejects everything) or because a [`SnapshotRequests`]
/// handle asked for one (bounds the snapshot rate whatever the request rate).
pub const REJECTED_DELTA_SNAPSHOT_MIN: Duration = Duration::from_secs(1);
/// Default bound of the per-instrument resync buffer (frames).
pub const RESYNC_BUFFER_MAX: usize = 4_096;
/// Bound of the writer task queue.
pub const WRITER_QUEUE: usize = 256;

/// The bounded tungstenite configuration of every session.
#[must_use]
pub fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(WS_MAX_MESSAGE_SIZE))
        .max_frame_size(Some(WS_MAX_FRAME_SIZE))
}

/// `scheme://host[:port]/path` of a URL: never the query (tokens) or credentials.
#[must_use]
pub fn loggable_ws_url(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or("");
    match without_query.split_once("://") {
        Some((scheme, rest)) => {
            let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
            format!("{scheme}://{rest}")
        }
        None => String::from("<invalid url>"),
    }
}

/// Host of a WebSocket URL (log field).
#[must_use]
pub fn ws_host(url: &str) -> String {
    let logged = loggable_ws_url(url);
    let rest = logged.split_once("://").map_or("", |(_, r)| r);
    rest.split('/').next().unwrap_or("").to_owned()
}

/// A WebSocket handshake request. `Debug` prints only `scheme://host/path`: the URL
/// query (Finnhub token) and every header value (Kalshi signature) are redacted.
pub struct WsRequest {
    request: Request,
    loggable: String,
    host: String,
}

impl WsRequest {
    /// Request for a URL that carries no secret.
    pub fn new(url: &str) -> Result<Self, StreamError> {
        let request = url
            .into_client_request()
            .map_err(|_| StreamError::protocol("websocket", "invalid websocket url"))?;
        Ok(Self {
            loggable: loggable_ws_url(url),
            host: ws_host(url),
            request,
        })
    }

    /// Request for a URL whose query carries a secret (built at the last moment).
    pub fn with_secret_url(url: &SecretString) -> Result<Self, StreamError> {
        Self::new(url.expose())
    }

    /// Adds a header (the value is never printed).
    pub fn with_header(mut self, name: &'static str, value: &str) -> Result<Self, StreamError> {
        let value = tokio_tungstenite::tungstenite::http::HeaderValue::from_str(value)
            .map_err(|_| StreamError::protocol("websocket", "invalid header value"))?;
        self.request.headers_mut().insert(name, value);
        Ok(self)
    }

    /// `scheme://host[:port]/path` (safe to log).
    #[must_use]
    pub fn loggable(&self) -> &str {
        &self.loggable
    }

    /// Host (safe to log).
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Names of the headers set on the request (values are never exposed by `Debug`).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
    }

    /// The underlying request (transport use only; contains secrets).
    #[must_use]
    pub fn into_inner(self) -> Request {
        self.request
    }
}

impl fmt::Debug for WsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.request.headers().keys().map(|k| k.as_str()).collect();
        f.debug_struct("WsRequest")
            .field("url", &self.loggable)
            .field("headers", &names)
            .field("values", &crate::http::REDACTED)
            .finish()
    }
}

/// A connected WebSocket (any `AsyncRead + AsyncWrite` stream).
pub trait WsTransport:
    Stream<Item = Result<Message, WsError>> + Sink<Message, Error = WsError> + Send + Unpin
{
}

impl<T> WsTransport for T where
    T: Stream<Item = Result<Message, WsError>> + Sink<Message, Error = WsError> + Send + Unpin
{
}

/// Boxed WebSocket.
pub type BoxWs = Box<dyn WsTransport>;

/// Opens WebSocket sessions.
pub trait WsConnector: Send + Sync {
    /// Connects and completes the handshake.
    fn connect(&self, request: WsRequest) -> BoxFuture<'_, Result<BoxWs, StreamError>>;
}

/// Maps a tungstenite error to a static description: tungstenite errors can embed the
/// request URI (and therefore a query token), so they are never displayed (Rule S5).
#[must_use]
pub fn ws_error_kind(err: &WsError) -> String {
    match err {
        WsError::ConnectionClosed | WsError::AlreadyClosed => "connection closed".into(),
        WsError::Io(e) => format!("io error ({:?})", e.kind()),
        WsError::Tls(_) => "tls error".into(),
        WsError::Capacity(_) => "message too large".into(),
        WsError::Protocol(_) => "websocket protocol error".into(),
        WsError::WriteBufferFull(_) => "write buffer full".into(),
        WsError::Utf8(_) => "invalid utf-8".into(),
        WsError::AttackAttempt => "attack attempt".into(),
        WsError::Url(_) => "invalid url".into(),
        WsError::Http(resp) => format!("http status {}", resp.status().as_u16()),
        WsError::HttpFormat(_) => "http format error".into(),
    }
}

/// Production connector: `wss://` over rustls with the **ring** provider and native
/// roots (`connect_async_tls_with_config(.., connector = None)`; never webpki-roots).
#[derive(Debug, Clone, Copy, Default)]
pub struct TungsteniteConnector;

impl WsConnector for TungsteniteConnector {
    fn connect(&self, request: WsRequest) -> BoxFuture<'_, Result<BoxWs, StreamError>> {
        Box::pin(async move {
            let (ws, _response) = tokio_tungstenite::connect_async_tls_with_config(
                request.into_inner(),
                Some(ws_config()),
                true,
                None,
            )
            .await
            .map_err(|e| StreamError::protocol("websocket", ws_error_kind(&e)))?;
            Ok(Box::new(ws) as BoxWs)
        })
    }
}

/// Per-venue heartbeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heartbeat {
    /// The client sends a text payload periodically (Polymarket `PING` every 10 s,
    /// Hyperliquid `{"method":"ping"}` every 20 s).
    ClientText {
        /// Period.
        every: Duration,
        /// Payload.
        payload: &'static str,
    },
    /// The server pings; the writer task flushes tungstenite's auto-pong.
    ServerPing,
}

/// How a venue sequences book deltas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqRule {
    /// No sequence: deltas older than the snapshot's event time are dropped (Polymarket).
    Unsequenced,
    /// `seq` increments by one per message (Kalshi).
    Contiguous,
    /// Binance `U`/`u`/`pu`: drop `u < lastUpdateId`; the first applied event must have
    /// `U <= lastUpdateId + 1` and `u >= lastUpdateId`; then `pu == previous u`.
    ///
    /// This is the implemented rule, taken from the Binance USD-M order-book sync docs
    /// (`U <= lastUpdateId AND u >= lastUpdateId`, widened by one on `U`). SPEC-0007
    /// §4.4 step 4 reads `U <= lastUpdateId + 1 <= u`, which would resync on an event
    /// with `u == lastUpdateId`; applying that event instead is harmless because level
    /// sizes are absolute (re-applying it is idempotent). Spec erratum tracked in #29.
    Binance,
}

/// Topic slot of an instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Book topic (`*:book:*`).
    Book = 0,
    /// Trade topic.
    Trade = 1,
    /// Perp statistics topic.
    Stats = 2,
}

/// One instrument carried by a connection (resolved once, at subscribe time).
#[derive(Debug, Clone)]
pub struct InstrumentSpec {
    /// Canonical key (Rule D1).
    pub key: InstrumentKey,
    /// Topics by [`Slot`].
    pub topics: [Option<DataHubTopic>; 3],
    /// Native → per-coin / base units.
    pub units: Units,
    /// Initial tick rule of the book.
    pub tick: TickRule,
}

impl InstrumentSpec {
    /// Whether the instrument has a book topic.
    #[must_use]
    pub fn has_book(&self) -> bool {
        self.topics[Slot::Book as usize].is_some()
    }
}

/// Full book snapshot in native venue units.
#[derive(Debug, Clone, PartialEq)]
pub struct BookFrame {
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Venue sequence (`0` when none).
    pub sequence: u64,
    /// `(price, size)` bids, any order.
    pub bids: Vec<(f64, f64)>,
    /// `(price, size)` asks, any order.
    pub asks: Vec<(f64, f64)>,
}

/// One venue delta message (possibly several level changes).
#[derive(Debug, Clone, PartialEq)]
pub struct DeltaFrame {
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// First sequence covered (`U` on Binance, `seq` on Kalshi, `0` when unsequenced).
    pub first_seq: u64,
    /// Last sequence covered (`u` on Binance).
    pub last_seq: u64,
    /// Previous message's last sequence (`pu` on Binance).
    pub prev_seq: Option<u64>,
    /// Level changes.
    pub changes: Vec<LevelChange>,
}

/// A normalized venue event.
#[derive(Debug, Clone, PartialEq)]
pub enum VenueEvent {
    /// Full book from the WebSocket.
    Snapshot {
        /// Instrument index.
        idx: usize,
        /// Book.
        frame: BookFrame,
    },
    /// Book delta.
    Delta {
        /// Instrument index.
        idx: usize,
        /// Delta.
        frame: DeltaFrame,
    },
    /// Trade (already per-coin / base units).
    Trade {
        /// Instrument index.
        idx: usize,
        /// Trade.
        trade: TradeTick,
    },
    /// Perp statistics (already per-coin / base units).
    Stats {
        /// Instrument index.
        idx: usize,
        /// Statistics.
        stats: PerpStatsUpdate,
    },
    /// New tick grid.
    Tick {
        /// Instrument index.
        idx: usize,
        /// Rule.
        rule: TickRule,
    },
    /// Venue top of book: a consistency check against the local book that is never
    /// published (a mismatch only bumps `top_of_book_mismatches`).
    TopOfBook {
        /// Instrument index.
        idx: usize,
        /// Best bid (native).
        bid: Option<f64>,
        /// Best ask (native).
        ask: Option<f64>,
    },
    /// Resolved / expired market.
    Closed {
        /// Instrument index.
        idx: usize,
    },
}

/// Classification of a parsed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    /// Heartbeat reply, subscription acknowledgement, ... (not counted as data).
    Control,
    /// Venue data (resets the silence clock).
    Data {
        /// Venue event time of the frame, when it carries one.
        event_time_ns: Option<i64>,
    },
}

/// Result of a venue snapshot fetch.
#[derive(Debug, Clone, PartialEq)]
pub enum SnapshotOutcome {
    /// Snapshot.
    Book(BookFrame),
    /// Snapshot that also carries the venue tick grid (Polymarket `/book` `tick_size`).
    BookWithTick {
        /// Snapshot.
        frame: BookFrame,
        /// Tick grid in force.
        tick: TickRule,
    },
    /// The market is resolved (e.g. Polymarket `/book` 404): close, never retry.
    Closed,
}

/// A venue protocol driven by the [`Supervisor`].
pub trait VenueAdapter: Send + 'static {
    /// Venue id (log field, error tag).
    fn venue(&self) -> &'static str;
    /// Provider id stamped on envelopes.
    fn provider(&self) -> &ProviderId;
    /// Instruments carried by the connection.
    fn instruments(&self) -> &[InstrumentSpec];
    /// Handshake request (re-signed on every connect when needed).
    fn request(&self) -> Result<WsRequest, StreamError>;
    /// Subscription frames for the still-active instruments.
    fn subscribe_frames(&self, active: &[bool]) -> Vec<String>;
    /// Unsubscribe frames of a closed instrument.
    fn unsubscribe_frames(&self, _idx: usize) -> Vec<String> {
        Vec::new()
    }
    /// Heartbeat policy.
    fn heartbeat(&self) -> Heartbeat;
    /// Proactive reconnect after this session age (Binance: 23 h 50 m).
    fn max_session(&self) -> Option<Duration> {
        None
    }
    /// Delta sequencing.
    fn seq_rule(&self) -> SeqRule;
    /// Whether book resyncs fetch a REST snapshot (`false`: the next WebSocket snapshot
    /// is the resync, as on Hyperliquid).
    fn rest_resync(&self) -> bool;
    /// Parses one text frame.
    fn parse(&mut self, text: &str, out: &mut Vec<VenueEvent>) -> Result<FrameKind, StreamError>;
    /// Fetches the venue snapshot of a book instrument.
    fn fetch_snapshot(
        &self,
        _idx: usize,
    ) -> Option<BoxFuture<'static, Result<SnapshotOutcome, StreamError>>> {
        None
    }
    /// Period of [`VenueAdapter::poll`] (Binance open interest).
    fn poll_every(&self) -> Option<Duration> {
        None
    }
    /// Periodic REST poll.
    fn poll(&self) -> Option<BoxFuture<'static, Result<Vec<VenueEvent>, StreamError>>> {
        None
    }
    /// Limiter charged for every outbound frame (Hyperliquid WebSocket budget).
    fn send_limiter(&self) -> Option<RateLimiter> {
        None
    }
}

/// Lock-free supervisor counters.
#[derive(Debug, Default)]
pub struct SupervisorStats {
    /// Text frames received.
    pub frames: AtomicU64,
    /// Data frames received.
    pub data_frames: AtomicU64,
    /// Frames that failed to parse.
    pub parse_errors: AtomicU64,
    /// Frames rejected as off-tick.
    pub off_tick_frames: AtomicU64,
    /// Sequence gaps detected.
    pub sequence_gaps: AtomicU64,
    /// Book resyncs started.
    pub resyncs: AtomicU64,
    /// Sessions opened.
    pub connects: AtomicU64,
    /// Failed connection attempts.
    pub connect_failures: AtomicU64,
    /// Envelopes rejected by the publisher.
    pub publish_errors: AtomicU64,
    /// Keepalives published.
    pub keepalives: AtomicU64,
    /// Venue top-of-book refreshes that disagreed with the local book.
    pub top_of_book_mismatches: AtomicU64,
    /// Resync buffer overflows.
    pub buffer_overflows: AtomicU64,
    /// Snapshot-now requests that named a book instrument of the supervisor.
    pub snapshot_requests: AtomicU64,
    /// Snapshot-now requests ignored because they named no book instrument of the
    /// supervisor (unknown key, or a topic that is not one of its book topics).
    pub snapshot_requests_ignored: AtomicU64,
}

impl SupervisorStats {
    fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// Reads a counter.
    #[must_use]
    pub fn get(counter: &AtomicU64) -> u64 {
        counter.load(Ordering::Relaxed)
    }
}

/// Supervisor tuning.
#[derive(Debug, Clone, Copy)]
pub struct SupervisorConfig {
    /// Silence threshold (default [`FreshnessBadge::STREAM_SILENCE_STALE_AFTER`]).
    pub silence_stale_after: Duration,
    /// Keepalive period (default 10 s).
    pub keepalive_every: Duration,
    /// Periodic snapshot period (default 60 s).
    pub periodic_snapshot_every: Duration,
    /// Resync buffer bound (frames).
    pub resync_buffer_max: usize,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            silence_stale_after: FreshnessBadge::STREAM_SILENCE_STALE_AFTER,
            keepalive_every: KEEPALIVE_EVERY,
            periodic_snapshot_every: PERIODIC_SNAPSHOT_EVERY,
            resync_buffer_max: RESYNC_BUFFER_MAX,
        }
    }
}

#[derive(Debug)]
enum Buffered {
    Snapshot(BookFrame),
    Delta(DeltaFrame),
}

#[derive(Debug)]
enum SyncState {
    Unsynced {
        buffer: VecDeque<Buffered>,
    },
    Synced {
        last_seq: u64,
        base_ts: i64,
        first: bool,
    },
}

#[derive(Debug)]
struct TopicState {
    topic: DataHubTopic,
    next_seq: u64,
    last_publish: Instant,
    /// Newest `received_at_ns` stamped on this topic (stamps never go back).
    last_received: i64,
    /// `received_at_ns` of the newest `BookSnapshot` on this topic.
    last_snapshot_received: Option<i64>,
}

#[derive(Debug)]
struct InstState {
    key: InstrumentKey,
    units: Units,
    active: bool,
    book: Option<LocalBook>,
    sync: SyncState,
    generation: u64,
    topics: [Option<TopicState>; 3],
    last_snapshot: Instant,
    /// The DataHub rejected a `BookDelta` of this instrument (resync required), or a
    /// [`SnapshotRequests`] request reached housekeeping while the book was synced:
    /// publish a local snapshot at the next housekeeping tick, rate-limited by
    /// [`REJECTED_DELTA_SNAPSHOT_MIN`]. Cleared by every published snapshot.
    snapshot_due: bool,
}

/// Shared state behind a [`SnapshotRequests`] handle.
#[derive(Debug)]
struct SnapshotRequestState {
    /// `(instrument index, key, book topic)` of every instrument with a book.
    books: Vec<(usize, InstrumentKey, DataHubTopic)>,
    /// Pending request flag per instrument index (repeated requests coalesce here).
    pending: Vec<AtomicBool>,
    stats: Arc<SupervisorStats>,
}

/// "Snapshot now" request handle of one supervisor (SPEC-0007 A5, issue #32 option
/// 1(a)), from [`Supervisor::snapshot_requests`] or [`StreamCore::snapshot_requests`].
///
/// A request names a book instrument, by key or by book topic, and sets that
/// instrument's pending flag. It never blocks and never awaits (one atomic store per
/// matching instrument, no lock), so any task or thread may call it. Repeated requests
/// coalesce into the one flag. At the next housekeeping tick ([`HOUSEKEEPING_TICK`])
/// the supervisor takes the flag:
///
/// - book synced: the flag joins the rejected-delta "snapshot due" flag, and one
///   `BookSnapshot` of the **local** book (same timestamp and sequence derivation as the
///   periodic snapshot) is published once at least [`REJECTED_DELTA_SNAPSHOT_MIN`] has
///   passed since the instrument's last snapshot of any kind. A request inside that
///   window stays pending and is honoured by the first tick after the window ends;
/// - book unsynced (resync in progress, between sessions, or closed): the request is
///   **dropped**, because a resync ends with its own `BookSnapshot`. Starting a resync
///   also clears a pending flag.
///
/// Any `BookSnapshot` the supervisor publishes for the instrument (resync base, synced
/// venue snapshot, periodic, rejected-delta or requested) clears its pending flag, because it answers
/// every request made before it.
///
/// A request never calls [`VenueAdapter::fetch_snapshot`], so it never reaches a venue.
/// A request that names no book instrument of the supervisor (unknown key, or a trade
/// or stats topic) returns `false` and is counted in
/// [`SupervisorStats::snapshot_requests_ignored`].
#[derive(Debug, Clone)]
pub struct SnapshotRequests {
    state: Arc<SnapshotRequestState>,
}

impl SnapshotRequests {
    fn new(specs: &[InstrumentSpec], stats: Arc<SupervisorStats>) -> Self {
        let books = specs
            .iter()
            .enumerate()
            .filter_map(|(idx, spec)| {
                spec.topics[Slot::Book as usize]
                    .clone()
                    .map(|topic| (idx, spec.key.clone(), topic))
            })
            .collect();
        Self {
            state: Arc::new(SnapshotRequestState {
                books,
                pending: specs.iter().map(|_| AtomicBool::new(false)).collect(),
                stats,
            }),
        }
    }

    /// Requests a local `BookSnapshot` of `instrument`. `false` (counted as ignored)
    /// when the supervisor carries no book for that key.
    pub fn request_instrument(&self, instrument: &InstrumentKey) -> bool {
        self.mark(|key, _| key == instrument)
    }

    /// Requests a local `BookSnapshot` on a book topic. `false` (counted as ignored)
    /// when `topic` is not the book topic of one of the supervisor's instruments.
    pub fn request_topic(&self, topic: &DataHubTopic) -> bool {
        self.mark(|_, book| book == topic)
    }

    fn mark(&self, matches: impl Fn(&InstrumentKey, &DataHubTopic) -> bool) -> bool {
        let mut hit = false;
        for (idx, key, topic) in &self.state.books {
            if matches(key, topic) {
                if let Some(flag) = self.state.pending.get(*idx) {
                    flag.store(true, Ordering::Release);
                }
                hit = true;
            }
        }
        let stats = &self.state.stats;
        SupervisorStats::bump(if hit {
            &stats.snapshot_requests
        } else {
            &stats.snapshot_requests_ignored
        });
        hit
    }

    /// Takes (and clears) the pending flag of instrument `idx`.
    fn take(&self, idx: usize) -> bool {
        self.state
            .pending
            .get(idx)
            .is_some_and(|flag| flag.swap(false, Ordering::AcqRel))
    }

    /// Clears the pending flag of instrument `idx` (its resync snapshot answers it).
    fn clear(&self, idx: usize) {
        if let Some(flag) = self.state.pending.get(idx) {
            flag.store(false, Ordering::Release);
        }
    }
}

/// Instructions from the core to the I/O loop.
#[derive(Debug, Default)]
pub struct CoreActions {
    /// Instruments whose venue snapshot must be fetched, with their resync generation.
    pub fetch: Vec<(usize, u64)>,
    /// Instruments closed by this step (send their unsubscribe frames).
    pub closed: Vec<usize>,
    /// The session must be re-established: a contiguous-sequence venue (Kalshi) only
    /// re-bases its sequence on a WebSocket snapshot, which a fresh subscription sends.
    pub reconnect: bool,
}

impl CoreActions {
    fn merge(&mut self, other: Self) {
        self.fetch.extend(other.fetch);
        self.closed.extend(other.closed);
        self.reconnect |= other.reconnect;
    }
}

enum SeqDecision {
    Apply,
    Drop,
    Gap { expected: u64, got: u64 },
}

/// Synchronous book / sequence / envelope state machine of one connection's
/// instruments. Topic sequences persist across sessions.
pub struct StreamCore {
    venue: &'static str,
    provider: ProviderId,
    rule: SeqRule,
    rest_resync: bool,
    clock: Arc<dyn Clock>,
    cfg: SupervisorConfig,
    stats: Arc<SupervisorStats>,
    insts: Vec<InstState>,
    last_event_ns: Option<i64>,
    session_live: bool,
    out: Vec<MarketTickEnvelope>,
    /// Instrument index of each envelope in `out` (same length, same order).
    out_idx: Vec<usize>,
    /// Pending "snapshot now" requests, shared with every [`SnapshotRequests`] clone.
    requests: SnapshotRequests,
}

impl fmt::Debug for StreamCore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamCore")
            .field("venue", &self.venue)
            .field("instruments", &self.insts.len())
            .finish_non_exhaustive()
    }
}

/// UTC nanoseconds of a clock reading.
#[must_use]
pub fn now_ns(clock: &dyn Clock) -> i64 {
    i64::try_from(clock.now().as_nanosecond()).unwrap_or(i64::MAX)
}

/// Venue identity and sequencing of a [`StreamCore`].
#[derive(Debug, Clone)]
pub struct CoreVenue {
    /// Venue id.
    pub venue: &'static str,
    /// Provider stamped on envelopes.
    pub provider: ProviderId,
    /// Delta sequencing.
    pub rule: SeqRule,
    /// Whether resyncs fetch a REST snapshot.
    pub rest_resync: bool,
}

impl CoreVenue {
    /// Identity of an adapter.
    pub fn of<A: VenueAdapter>(adapter: &A) -> Self {
        Self {
            venue: adapter.venue(),
            provider: adapter.provider().clone(),
            rule: adapter.seq_rule(),
            rest_resync: adapter.rest_resync(),
        }
    }
}

impl StreamCore {
    /// Core for the given instruments.
    #[must_use]
    pub fn new(
        id: CoreVenue,
        specs: &[InstrumentSpec],
        clock: Arc<dyn Clock>,
        cfg: SupervisorConfig,
        stats: Arc<SupervisorStats>,
    ) -> Self {
        let CoreVenue {
            venue,
            provider,
            rule,
            rest_resync,
        } = id;
        let now = Instant::now();
        let requests = SnapshotRequests::new(specs, Arc::clone(&stats));
        let insts = specs
            .iter()
            .map(|spec| InstState {
                key: spec.key.clone(),
                units: spec.units,
                active: true,
                book: spec.has_book().then(|| LocalBook::new(venue, spec.tick)),
                sync: SyncState::Unsynced {
                    buffer: VecDeque::new(),
                },
                generation: 0,
                topics: spec.topics.clone().map(|t| {
                    t.map(|topic| TopicState {
                        topic,
                        next_seq: 1,
                        last_publish: now,
                        last_received: i64::MIN,
                        last_snapshot_received: None,
                    })
                }),
                last_snapshot: now,
                snapshot_due: false,
            })
            .collect();
        Self {
            venue,
            provider,
            rule,
            rest_resync,
            clock,
            cfg,
            stats,
            insts,
            last_event_ns: None,
            session_live: false,
            out: Vec::new(),
            out_idx: Vec::new(),
            requests,
        }
    }

    /// "Snapshot now" request handle of this core's book instruments.
    #[must_use]
    pub fn snapshot_requests(&self) -> SnapshotRequests {
        self.requests.clone()
    }

    /// Envelopes produced since the last drain, in publication order.
    pub fn drain(&mut self) -> std::vec::Drain<'_, MarketTickEnvelope> {
        self.out_idx.clear();
        self.out.drain(..)
    }

    /// Like [`StreamCore::drain`], with each envelope's instrument index.
    fn drain_indexed(&mut self) -> impl Iterator<Item = (usize, MarketTickEnvelope)> + '_ {
        self.out_idx.drain(..).zip(self.out.drain(..))
    }

    /// The DataHub rejected a `BookDelta` of instrument `idx` with a resync-required
    /// class error: the next housekeeping tick re-publishes the local book (never a
    /// venue REST resync), at most once per [`REJECTED_DELTA_SNAPSHOT_MIN`].
    pub fn book_delta_rejected(&mut self, idx: usize) {
        if let Some(inst) = self.insts.get_mut(idx) {
            inst.snapshot_due = true;
        }
    }

    /// Whether any instrument is still open.
    #[must_use]
    pub fn any_active(&self) -> bool {
        self.insts.iter().any(|i| i.active)
    }

    /// Active flags (for subscription frames).
    #[must_use]
    pub fn active(&self) -> Vec<bool> {
        self.insts.iter().map(|i| i.active).collect()
    }

    /// Records the venue event time of the newest data frame of the connection.
    pub fn note_event_time(&mut self, event_time_ns: i64) {
        self.last_event_ns = Some(event_time_ns);
    }

    fn emit(
        &mut self,
        idx: usize,
        slot: Slot,
        payload: MarketTickPayload,
        freshness: FreshnessBadge,
        received_at_ns: i64,
        now: Instant,
    ) {
        let Some(Some(ts)) = self
            .insts
            .get_mut(idx)
            .map(|i| &mut i.topics[slot as usize])
        else {
            return;
        };
        let sequence = ts.next_seq;
        ts.next_seq += 1;
        ts.last_publish = now;
        // `received_at_ns` never goes back on a topic, and successive snapshots of one
        // instrument carry strictly increasing stamps: the recorder's `snapshot_id` is
        // the snapshot's `received_at_ns`, so a REST base snapshot and a buffered
        // WebSocket snapshot replayed from the same frame batch must not share one
        // (they would merge into a phantom book on replay). Moving a stamp forward by
        // a few nanoseconds only makes it later, which Rule D3 tolerates.
        let mut received_at_ns = received_at_ns.max(ts.last_received);
        if matches!(payload, MarketTickPayload::BookSnapshot(_)) {
            if let Some(prev) = ts.last_snapshot_received {
                received_at_ns = received_at_ns.max(prev.saturating_add(1));
            }
            ts.last_snapshot_received = Some(received_at_ns);
        }
        ts.last_received = received_at_ns;
        self.out_idx.push(idx);
        self.out.push(MarketTickEnvelope {
            topic: ts.topic.clone(),
            sequence,
            received_at_ns,
            freshness,
            source_provider: self.provider.clone(),
            payload,
        });
    }

    fn emit_status_all(
        &mut self,
        idx: usize,
        state: StreamState,
        silent_for_ms: u64,
        received_at_ns: i64,
        now: Instant,
    ) {
        for slot in [Slot::Book, Slot::Trade, Slot::Stats] {
            self.emit_status(idx, slot, state, silent_for_ms, received_at_ns, now);
        }
    }

    fn emit_status(
        &mut self,
        idx: usize,
        slot: Slot,
        state: StreamState,
        silent_for_ms: u64,
        received_at_ns: i64,
        now: Instant,
    ) {
        let Some(inst) = self.insts.get(idx) else {
            return;
        };
        if inst.topics[slot as usize].is_none() {
            return;
        }
        let freshness = if state == StreamState::Live {
            FreshnessBadge::Live
        } else {
            FreshnessBadge::Stale
        };
        let payload = MarketTickPayload::Status(StreamStatusUpdate {
            instrument: inst.key.clone(),
            state,
            silent_for_ms,
        });
        self.emit(idx, slot, payload, freshness, received_at_ns, now);
    }

    /// A new session is subscribed: every active instrument enters the resync path.
    pub fn begin_session(&mut self, now: Instant) -> CoreActions {
        let received = now_ns(self.clock.as_ref());
        let mut actions = CoreActions::default();
        self.session_live = true;
        self.last_event_ns = None;
        for idx in 0..self.insts.len() {
            if !self.insts[idx].active {
                continue;
            }
            self.emit_status_all(idx, StreamState::Resyncing, 0, received, now);
            if self.insts[idx].book.is_some() {
                actions.merge(self.start_resync(idx, false, received, now));
            }
        }
        actions
    }

    /// The connection went silent or dropped: every active topic is `Stale`.
    pub fn mark_stale(&mut self, silent_for_ms: u64, now: Instant) {
        let received = now_ns(self.clock.as_ref());
        self.session_live = false;
        for idx in 0..self.insts.len() {
            if self.insts[idx].active {
                self.emit_status_all(idx, StreamState::Stale, silent_for_ms, received, now);
                if let Some(book) = self.insts[idx].book.as_mut() {
                    book.clear();
                }
                self.insts[idx].sync = SyncState::Unsynced {
                    buffer: VecDeque::new(),
                };
            }
        }
    }

    fn start_resync(
        &mut self,
        idx: usize,
        announce: bool,
        received: i64,
        now: Instant,
    ) -> CoreActions {
        SupervisorStats::bump(&self.stats.resyncs);
        if announce {
            self.emit_status(idx, Slot::Book, StreamState::Resyncing, 0, received, now);
        }
        // The resync ends with a `BookSnapshot`, which answers any pending request.
        self.requests.clear(idx);
        let inst = &mut self.insts[idx];
        inst.generation += 1;
        inst.sync = SyncState::Unsynced {
            buffer: VecDeque::new(),
        };
        let mut actions = CoreActions::default();
        if self.rest_resync {
            actions.fetch.push((idx, inst.generation));
        }
        actions
    }

    /// Current resync generation of an instrument.
    #[must_use]
    pub fn generation(&self, idx: usize) -> u64 {
        self.insts.get(idx).map_or(0, |i| i.generation)
    }

    /// Whether an instrument is active and still waiting for its snapshot.
    #[must_use]
    pub fn awaiting_snapshot(&self, idx: usize, generation: u64) -> bool {
        self.insts.get(idx).is_some_and(|i| {
            i.active && i.generation == generation && matches!(i.sync, SyncState::Unsynced { .. })
        })
    }

    fn close(&mut self, idx: usize, received: i64, now: Instant) -> CoreActions {
        let mut actions = CoreActions::default();
        if self.insts.get(idx).is_some_and(|i| i.active) {
            self.emit_status_all(idx, StreamState::Closed, 0, received, now);
            let inst = &mut self.insts[idx];
            inst.active = false;
            inst.generation += 1;
            if let Some(book) = inst.book.as_mut() {
                book.clear();
            }
            actions.closed.push(idx);
        }
        actions
    }

    /// Applies a venue snapshot fetched for `generation` (stale generations are ignored).
    pub fn on_snapshot(
        &mut self,
        idx: usize,
        generation: u64,
        outcome: SnapshotOutcome,
        now: Instant,
    ) -> CoreActions {
        let received = now_ns(self.clock.as_ref());
        if !self.awaiting_snapshot(idx, generation) {
            return CoreActions::default();
        }
        match outcome {
            SnapshotOutcome::Closed => self.close(idx, received, now),
            SnapshotOutcome::Book(frame) => self.base_snapshot(idx, frame, received, now),
            SnapshotOutcome::BookWithTick { frame, tick } => {
                let reset = self.insts[idx].book.as_mut().map(|b| b.reset(tick));
                if let Some(Err(err)) = reset {
                    return self.reject(idx, &err, received, now);
                }
                self.base_snapshot(idx, frame, received, now)
            }
        }
    }

    /// Installs `frame` as the base of an unsynced book, then replays the buffer.
    fn base_snapshot(
        &mut self,
        idx: usize,
        frame: BookFrame,
        received: i64,
        now: Instant,
    ) -> CoreActions {
        let replaced = match self.insts[idx].book.as_mut() {
            Some(book) => book.replace(&frame.bids, &frame.asks),
            None => return CoreActions::default(),
        };
        if let Err(err) = replaced {
            return self.reject(idx, &err, received, now);
        }
        let buffer = match std::mem::replace(
            &mut self.insts[idx].sync,
            SyncState::Synced {
                last_seq: frame.sequence,
                base_ts: frame.timestamp_ns,
                first: true,
            },
        ) {
            SyncState::Unsynced { buffer } => buffer,
            SyncState::Synced { .. } => VecDeque::new(),
        };
        self.publish_snapshot(idx, frame.timestamp_ns, frame.sequence, received, now);
        let mut actions = CoreActions::default();
        let generation = self.insts[idx].generation;
        for item in buffer {
            if self.insts[idx].generation != generation {
                break; // a gap restarted the resync: the rest is discarded
            }
            let step = match item {
                Buffered::Snapshot(f) => self.synced_snapshot(idx, f, received, now),
                Buffered::Delta(f) => self.synced_delta(idx, &f, received, now),
            };
            actions.merge(step);
        }
        actions
    }

    fn publish_snapshot(
        &mut self,
        idx: usize,
        timestamp_ns: i64,
        sequence: u64,
        received: i64,
        now: Instant,
    ) {
        let inst = &mut self.insts[idx];
        let Some(book) = inst.book.as_ref() else {
            return;
        };
        let (bids, asks) = book.levels(inst.units);
        inst.last_snapshot = now;
        inst.snapshot_due = false;
        // Any snapshot published after a request answers it (resync base, synced WS
        // snapshot, periodic or requested): the request flag is cleared before this
        // envelope reaches the publisher, so a request racing the clear still predates it.
        self.requests.clear(idx);
        let payload = MarketTickPayload::BookSnapshot(OrderBookSnapshot {
            instrument: inst.key.clone(),
            timestamp_ns,
            sequence,
            bids,
            asks,
        });
        self.emit(
            idx,
            Slot::Book,
            payload,
            FreshnessBadge::Live,
            received,
            now,
        );
    }

    fn reject(
        &mut self,
        idx: usize,
        err: &StreamError,
        received: i64,
        now: Instant,
    ) -> CoreActions {
        match err {
            StreamError::OffTick { .. } => SupervisorStats::bump(&self.stats.off_tick_frames),
            StreamError::SequenceGap { .. } => SupervisorStats::bump(&self.stats.sequence_gaps),
            _ => SupervisorStats::bump(&self.stats.parse_errors),
        }
        tracing::warn!(venue = self.venue, error = %err, "book frame rejected; resyncing");
        let mut actions = self.start_resync(idx, true, received, now);
        if self.rule == SeqRule::Contiguous {
            actions.fetch.clear();
            actions.reconnect = true;
        }
        actions
    }

    fn synced_snapshot(
        &mut self,
        idx: usize,
        frame: BookFrame,
        received: i64,
        now: Instant,
    ) -> CoreActions {
        let SyncState::Synced {
            last_seq, base_ts, ..
        } = self.insts[idx].sync
        else {
            return CoreActions::default();
        };
        let newer = match self.rule {
            SeqRule::Unsequenced => frame.timestamp_ns >= base_ts,
            SeqRule::Contiguous | SeqRule::Binance => frame.sequence >= last_seq,
        };
        if !newer {
            return CoreActions::default();
        }
        let replaced = match self.insts[idx].book.as_mut() {
            Some(book) => book.replace(&frame.bids, &frame.asks),
            None => return CoreActions::default(),
        };
        if let Err(err) = replaced {
            return self.reject(idx, &err, received, now);
        }
        self.insts[idx].sync = SyncState::Synced {
            last_seq: frame.sequence,
            base_ts: frame.timestamp_ns,
            first: true,
        };
        self.publish_snapshot(idx, frame.timestamp_ns, frame.sequence, received, now);
        CoreActions::default()
    }

    fn decide(&self, sync: &SyncState, frame: &DeltaFrame) -> SeqDecision {
        let SyncState::Synced {
            last_seq,
            base_ts,
            first,
        } = *sync
        else {
            return SeqDecision::Drop;
        };
        match self.rule {
            SeqRule::Unsequenced => {
                if frame.timestamp_ns < base_ts {
                    SeqDecision::Drop
                } else {
                    SeqDecision::Apply
                }
            }
            SeqRule::Contiguous => {
                if last_seq != 0 && frame.last_seq <= last_seq {
                    SeqDecision::Drop
                } else if last_seq != 0 && frame.first_seq == last_seq.saturating_add(1) {
                    SeqDecision::Apply
                } else {
                    SeqDecision::Gap {
                        expected: last_seq.saturating_add(1),
                        got: frame.first_seq,
                    }
                }
            }
            SeqRule::Binance => {
                if first {
                    if frame.last_seq < last_seq {
                        SeqDecision::Drop
                    } else if frame.first_seq <= last_seq.saturating_add(1)
                        && frame.last_seq >= last_seq
                    {
                        SeqDecision::Apply
                    } else {
                        SeqDecision::Gap {
                            expected: last_seq.saturating_add(1),
                            got: frame.first_seq,
                        }
                    }
                } else if frame.prev_seq == Some(last_seq) {
                    SeqDecision::Apply
                } else {
                    SeqDecision::Gap {
                        expected: last_seq,
                        got: frame.prev_seq.unwrap_or(0),
                    }
                }
            }
        }
    }

    fn synced_delta(
        &mut self,
        idx: usize,
        frame: &DeltaFrame,
        received: i64,
        now: Instant,
    ) -> CoreActions {
        match self.decide(&self.insts[idx].sync, frame) {
            SeqDecision::Drop => CoreActions::default(),
            SeqDecision::Gap { expected, got } => {
                let err = StreamError::SequenceGap {
                    venue: self.venue,
                    expected,
                    got,
                };
                self.reject(idx, &err, received, now)
            }
            SeqDecision::Apply => {
                let checked = match self.insts[idx].book.as_ref() {
                    Some(book) => book.check(&frame.changes),
                    None => return CoreActions::default(),
                };
                if let Err(err) = checked {
                    return self.reject(idx, &err, received, now);
                }
                for change in &frame.changes {
                    let inst = &mut self.insts[idx];
                    let Some(book) = inst.book.as_mut() else {
                        break;
                    };
                    let Ok(size) = book.apply(change) else {
                        continue; // unreachable: checked above
                    };
                    let payload = MarketTickPayload::BookDelta(OrderBookDelta {
                        instrument: inst.key.clone(),
                        timestamp_ns: frame.timestamp_ns,
                        sequence: frame.last_seq,
                        side: change.side,
                        price: inst.units.price(change.price),
                        size: inst.units.size(size),
                    });
                    self.emit(
                        idx,
                        Slot::Book,
                        payload,
                        FreshnessBadge::Live,
                        received,
                        now,
                    );
                }
                if let SyncState::Synced {
                    last_seq, first, ..
                } = &mut self.insts[idx].sync
                {
                    *last_seq = frame.last_seq;
                    *first = false;
                }
                CoreActions::default()
            }
        }
    }

    fn buffer(&mut self, idx: usize, item: Buffered, received: i64, now: Instant) -> CoreActions {
        let max = self.cfg.resync_buffer_max;
        let overflow = match &mut self.insts[idx].sync {
            SyncState::Unsynced { buffer } => {
                buffer.push_back(item);
                buffer.len() > max
            }
            SyncState::Synced { .. } => false,
        };
        if overflow {
            SupervisorStats::bump(&self.stats.buffer_overflows);
            return self.start_resync(idx, false, received, now);
        }
        CoreActions::default()
    }

    /// Applies the events of one data frame captured at `received_at_ns`.
    pub fn on_events(
        &mut self,
        events: &mut Vec<VenueEvent>,
        received_at_ns: i64,
        now: Instant,
    ) -> CoreActions {
        let mut actions = CoreActions::default();
        for event in events.drain(..) {
            let step = self.on_event(event, received_at_ns, now);
            actions.merge(step);
        }
        actions
    }

    fn on_event(&mut self, event: VenueEvent, received: i64, now: Instant) -> CoreActions {
        let idx = match &event {
            VenueEvent::Snapshot { idx, .. }
            | VenueEvent::Delta { idx, .. }
            | VenueEvent::Trade { idx, .. }
            | VenueEvent::Stats { idx, .. }
            | VenueEvent::Tick { idx, .. }
            | VenueEvent::TopOfBook { idx, .. }
            | VenueEvent::Closed { idx } => *idx,
        };
        if !self.insts.get(idx).is_some_and(|i| i.active) {
            return CoreActions::default();
        }
        match event {
            VenueEvent::Trade { trade, .. } => {
                self.emit(
                    idx,
                    Slot::Trade,
                    MarketTickPayload::Trade(trade),
                    FreshnessBadge::Live,
                    received,
                    now,
                );
                CoreActions::default()
            }
            VenueEvent::Stats { stats, .. } => {
                self.emit(
                    idx,
                    Slot::Stats,
                    MarketTickPayload::PerpStats(stats),
                    FreshnessBadge::Live,
                    received,
                    now,
                );
                CoreActions::default()
            }
            VenueEvent::Closed { .. } => self.close(idx, received, now),
            VenueEvent::Tick { rule, .. } => {
                let changed = self.insts[idx].book.as_mut().map(|b| b.set_rule(rule));
                match changed {
                    Some(Err(err)) => self.reject(idx, &err, received, now),
                    _ => CoreActions::default(),
                }
            }
            VenueEvent::TopOfBook { bid, ask, .. } => {
                let synced = matches!(self.insts[idx].sync, SyncState::Synced { .. });
                if let (true, Some(book)) = (synced, self.insts[idx].book.as_ref()) {
                    let (b, a) = book.top();
                    if b != bid || a != ask {
                        SupervisorStats::bump(&self.stats.top_of_book_mismatches);
                        tracing::debug!(venue = self.venue, "top of book differs from local book");
                    }
                }
                CoreActions::default()
            }
            VenueEvent::Snapshot { frame, .. } => {
                if self.insts[idx].book.is_none() {
                    return CoreActions::default();
                }
                match self.insts[idx].sync {
                    SyncState::Synced { .. } => self.synced_snapshot(idx, frame, received, now),
                    SyncState::Unsynced { .. } if !self.rest_resync => {
                        self.base_snapshot(idx, frame, received, now)
                    }
                    SyncState::Unsynced { .. } => {
                        self.buffer(idx, Buffered::Snapshot(frame), received, now)
                    }
                }
            }
            VenueEvent::Delta { frame, .. } => {
                if self.insts[idx].book.is_none() {
                    return CoreActions::default();
                }
                match self.insts[idx].sync {
                    SyncState::Synced { .. } => self.synced_delta(idx, &frame, received, now),
                    SyncState::Unsynced { .. } => {
                        self.buffer(idx, Buffered::Delta(frame), received, now)
                    }
                }
            }
        }
    }

    /// Keepalives and periodic snapshots; `silence` is the connection's data silence.
    pub fn housekeeping(&mut self, now: Instant, silence: Duration) {
        if !self.session_live || silence > self.cfg.silence_stale_after {
            return;
        }
        let received = now_ns(self.clock.as_ref());
        let silent_ms = u64::try_from(silence.as_millis()).unwrap_or(u64::MAX);
        for idx in 0..self.insts.len() {
            if self.requests.take(idx) {
                // A snapshot-now request joins the rejected-delta flag on a synced book;
                // on an unsynced one it is dropped (the resync snapshot follows).
                let inst = &mut self.insts[idx];
                if inst.active && matches!(inst.sync, SyncState::Synced { .. }) {
                    inst.snapshot_due = true;
                }
            }
            let inst = &self.insts[idx];
            if !inst.active {
                continue;
            }
            let book_synced = matches!(inst.sync, SyncState::Synced { .. });
            let since_snapshot = now.duration_since(inst.last_snapshot);
            let due = since_snapshot >= self.cfg.periodic_snapshot_every
                || (inst.snapshot_due && since_snapshot >= REJECTED_DELTA_SNAPSHOT_MIN);
            if inst.book.is_some() && book_synced && due {
                let ts = self.last_event_ns.unwrap_or(match inst.sync {
                    SyncState::Synced { base_ts, .. } => base_ts,
                    SyncState::Unsynced { .. } => received,
                });
                let seq = match inst.sync {
                    SyncState::Synced { last_seq, .. } => last_seq,
                    SyncState::Unsynced { .. } => 0,
                };
                self.publish_snapshot(idx, ts, seq, received, now);
            }
            for slot in [Slot::Book, Slot::Trade, Slot::Stats] {
                let inst = &self.insts[idx];
                let Some(ts) = &inst.topics[slot as usize] else {
                    continue;
                };
                // Freshness is per topic: trade and stats topics stay `Live` (and get
                // keepalives) while the same instrument's book resyncs, because they do
                // not depend on the book. Only the book topic waits for its snapshot.
                let synced = slot != Slot::Book || book_synced;
                if synced && now.duration_since(ts.last_publish) >= self.cfg.keepalive_every {
                    SupervisorStats::bump(&self.stats.keepalives);
                    self.emit_status(idx, slot, StreamState::Live, silent_ms, received, now);
                }
            }
        }
    }
}

enum Outbound {
    Text(String),
    Flush,
}

enum SessionEnd {
    Shutdown,
    Ended { lived: Duration },
}

enum EndCause {
    AllClosed,
    Silent,
    Disconnected,
    SessionCap,
}

type FetchFuture = BoxFuture<'static, (usize, u64, Result<SnapshotOutcome, StreamError>)>;
type PollFuture = BoxFuture<'static, Result<Vec<VenueEvent>, StreamError>>;

/// Drives one venue connection: connect, subscribe, read, heartbeat, resync, reconnect.
pub struct Supervisor<A, P> {
    adapter: A,
    publisher: P,
    connector: Arc<dyn WsConnector>,
    core: StreamCore,
    stats: Arc<SupervisorStats>,
}

impl<A, P> fmt::Debug for Supervisor<A, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Supervisor")
            .field("core", &self.core)
            .finish_non_exhaustive()
    }
}

impl<A: VenueAdapter, P: DataHubPublisher + Send + Sync> Supervisor<A, P> {
    /// Supervisor over an adapter, a publisher and a connector.
    pub fn new(
        adapter: A,
        publisher: P,
        connector: Arc<dyn WsConnector>,
        clock: Arc<dyn Clock>,
        cfg: SupervisorConfig,
    ) -> Self {
        let stats = Arc::new(SupervisorStats::default());
        let core = StreamCore::new(
            CoreVenue::of(&adapter),
            adapter.instruments(),
            clock,
            cfg,
            Arc::clone(&stats),
        );
        Self {
            adapter,
            publisher,
            connector,
            core,
            stats,
        }
    }

    /// Shared counters.
    #[must_use]
    pub fn stats(&self) -> Arc<SupervisorStats> {
        Arc::clone(&self.stats)
    }

    /// "Snapshot now" request handle (SPEC-0007 A5): cheap to clone, `Send + Sync`,
    /// never blocks. Take it before [`Supervisor::run_until`] consumes the supervisor.
    #[must_use]
    pub fn snapshot_requests(&self) -> SnapshotRequests {
        self.core.snapshot_requests()
    }

    async fn flush_out(&mut self) {
        let envelopes: Vec<(usize, MarketTickEnvelope)> = self.core.drain_indexed().collect();
        for (idx, envelope) in envelopes {
            let is_delta = matches!(envelope.payload, MarketTickPayload::BookDelta(_));
            if let Err(err) = self.publisher.publish(envelope).await {
                SupervisorStats::bump(&self.stats.publish_errors);
                tracing::warn!(venue = self.adapter.venue(), error = %err, "publish rejected");
                // SPEC-0006 broker: `Provider` on a delta means frame subscribers never
                // got it (ring overflow, book awaiting a snapshot): send a fresh local
                // snapshot. `InvalidTopic` (out of order) is not fixed by a snapshot.
                if is_delta && matches!(err, CoreError::Provider(_)) {
                    self.core.book_delta_rejected(idx);
                }
            }
        }
    }

    fn fetch_future(&self, idx: usize, generation: u64, delay: Duration) -> Option<FetchFuture> {
        let fetch = self.adapter.fetch_snapshot(idx)?;
        Some(Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            (idx, generation, fetch.await)
        }))
    }

    /// Starts fetches and sends unsubscribes; `true` when the session must reconnect.
    async fn apply_actions(
        &mut self,
        actions: CoreActions,
        fetches: &mut FuturesUnordered<FetchFuture>,
        tx: &mpsc::Sender<Outbound>,
    ) -> bool {
        for (idx, generation) in actions.fetch {
            if let Some(f) = self.fetch_future(idx, generation, Duration::ZERO) {
                fetches.push(f);
            }
        }
        for idx in actions.closed {
            for frame in self.adapter.unsubscribe_frames(idx) {
                self.send(tx, frame).await;
            }
        }
        actions.reconnect
    }

    async fn send(&self, tx: &mpsc::Sender<Outbound>, frame: String) {
        if let Some(limiter) = self.adapter.send_limiter() {
            if limiter.acquire(1).await.is_err() {
                return;
            }
        }
        let _ = tx.send(Outbound::Text(frame)).await;
    }

    /// Runs until `shutdown` resolves or every instrument is closed.
    pub async fn run_until<F>(mut self, shutdown: F) -> Result<(), StreamError>
    where
        F: Future<Output = ()> + Send,
    {
        let mut shutdown = std::pin::pin!(shutdown);
        let mut attempt = 0_u32;
        let mut first = true;
        while self.core.any_active() {
            if !first {
                let wait = backoff_with_jitter(attempt, rand::random());
                attempt = attempt.saturating_add(1);
                tracing::debug!(
                    venue = self.adapter.venue(),
                    backoff_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                    "reconnecting"
                );
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = &mut shutdown => return Ok(()),
                }
            }
            first = false;
            match self.session(shutdown.as_mut()).await {
                SessionEnd::Shutdown => return Ok(()),
                SessionEnd::Ended { lived } => {
                    if lived >= ATTEMPT_RESET_AFTER {
                        attempt = 0;
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    async fn session<F>(&mut self, mut shutdown: Pin<&mut F>) -> SessionEnd
    where
        F: Future<Output = ()> + Send,
    {
        let venue = self.adapter.venue();
        let request = match self.adapter.request() {
            Ok(r) => r,
            Err(err) => {
                SupervisorStats::bump(&self.stats.connect_failures);
                tracing::warn!(venue, error = %err, "cannot build handshake");
                return SessionEnd::Ended {
                    lived: Duration::ZERO,
                };
            }
        };
        let host = request.host().to_owned();
        let connected = tokio::select! {
            r = tokio::time::timeout(CONNECT_TIMEOUT, self.connector.connect(request)) => r,
            () = shutdown.as_mut() => return SessionEnd::Shutdown,
        };
        let ws = match connected {
            Ok(Ok(ws)) => ws,
            Err(_elapsed) => {
                SupervisorStats::bump(&self.stats.connect_failures);
                tracing::warn!(venue, host = %host, "websocket connect timed out");
                return SessionEnd::Ended {
                    lived: Duration::ZERO,
                };
            }
            Ok(Err(err)) => {
                SupervisorStats::bump(&self.stats.connect_failures);
                tracing::warn!(venue, host = %host, error = %err, "websocket connect failed");
                return SessionEnd::Ended {
                    lived: Duration::ZERO,
                };
            }
        };
        SupervisorStats::bump(&self.stats.connects);
        tracing::info!(venue, host = %host, "websocket connected");
        let connected_at = Instant::now();
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::channel::<Outbound>(WRITER_QUEUE);
        let writer = tokio::spawn(async move {
            while let Some(out) = rx.recv().await {
                let res = match out {
                    Outbound::Text(t) => sink.send(Message::text(t)).await,
                    Outbound::Flush => sink.flush().await,
                };
                if res.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        for frame in self.adapter.subscribe_frames(&self.core.active()) {
            self.send(&tx, frame).await;
        }
        let mut fetches: FuturesUnordered<FetchFuture> = FuturesUnordered::new();
        let mut polls: FuturesUnordered<PollFuture> = FuturesUnordered::new();
        let actions = self.core.begin_session(Instant::now());
        self.flush_out().await;
        let _ = self.apply_actions(actions, &mut fetches, &tx).await;

        let mut last_data = Instant::now();
        let mut fetch_attempts = vec![0_u32; self.adapter.instruments().len()];
        let mut housekeeping = tokio::time::interval(HOUSEKEEPING_TICK);
        housekeeping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let (hb_every, hb_payload) = match self.adapter.heartbeat() {
            Heartbeat::ClientText { every, payload } => (Some(every), payload),
            Heartbeat::ServerPing => (None, ""),
        };
        let far = Duration::from_secs(86_400 * 365);
        let mut heartbeat = tokio::time::interval_at(
            Instant::now() + hb_every.unwrap_or(far),
            hb_every.unwrap_or(far),
        );
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let poll_every = self.adapter.poll_every();
        let mut poll_timer = tokio::time::interval(poll_every.unwrap_or(far));
        poll_timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let cap = self.adapter.max_session().unwrap_or(far);
        let session_cap = tokio::time::sleep_until(connected_at + cap);
        let mut session_cap = std::pin::pin!(session_cap);
        let mut events: Vec<VenueEvent> = Vec::new();
        let silence_limit = self.core.cfg.silence_stale_after;

        let cause = loop {
            if !self.core.any_active() {
                break EndCause::AllClosed;
            }
            tokio::select! {
                () = shutdown.as_mut() => {
                    writer.abort();
                    return SessionEnd::Shutdown;
                }
                msg = stream.next() => {
                    let text = match msg {
                        Some(Ok(Message::Text(t))) => t,
                        Some(Ok(Message::Binary(b))) => match std::str::from_utf8(&b) {
                            Ok(s) => s.into(),
                            Err(_) => continue,
                        },
                        Some(Ok(Message::Ping(_))) => {
                            let _ = tx.try_send(Outbound::Flush);
                            continue;
                        }
                        Some(Ok(Message::Pong(_) | Message::Frame(_))) => continue,
                        Some(Ok(Message::Close(_))) | None => break EndCause::Disconnected,
                        Some(Err(err)) => {
                            tracing::warn!(venue, host = %host, error = %ws_error_kind(&err), "websocket read failed");
                            break EndCause::Disconnected;
                        }
                    };
                    SupervisorStats::bump(&self.stats.frames);
                    match self.adapter.parse(text.as_str(), &mut events) {
                        Ok(FrameKind::Control) => {}
                        Ok(FrameKind::Data { event_time_ns }) => {
                            SupervisorStats::bump(&self.stats.data_frames);
                            last_data = Instant::now();
                            if let Some(t) = event_time_ns {
                                self.core.note_event_time(t);
                            }
                        }
                        Err(err) => {
                            // Sampled like the recorder's dropped-event warning: the
                            // first rejection and every 1,000th warn, the rest log at
                            // debug (the counter stays exact).
                            let n = self.stats.parse_errors.fetch_add(1, Ordering::Relaxed) + 1;
                            if n == 1 || n.is_multiple_of(1_000) {
                                tracing::warn!(venue, parse_errors = n, error = %err, "frame rejected");
                            } else {
                                tracing::debug!(venue, error = %err, "frame rejected");
                            }
                        }
                    }
                    if !events.is_empty() {
                        let received = now_ns(self.core.clock.as_ref());
                        let actions = self.core.on_events(&mut events, received, Instant::now());
                        self.flush_out().await;
                        if self.apply_actions(actions, &mut fetches, &tx).await {
                            break EndCause::Disconnected;
                        }
                    }
                }
                Some((idx, generation, result)) = fetches.next(), if !fetches.is_empty() => {
                    match result {
                        Ok(outcome) => {
                            fetch_attempts[idx] = 0;
                            let actions = self.core.on_snapshot(idx, generation, outcome, Instant::now());
                            self.flush_out().await;
                            if self.apply_actions(actions, &mut fetches, &tx).await {
                                break EndCause::Disconnected;
                            }
                        }
                        Err(err) => {
                            tracing::warn!(venue, error = %err, "snapshot fetch failed; retrying");
                            if self.core.awaiting_snapshot(idx, generation) {
                                let wait = backoff_with_jitter(fetch_attempts[idx], rand::random());
                                fetch_attempts[idx] = fetch_attempts[idx].saturating_add(1);
                                if let Some(f) = self.fetch_future(idx, generation, wait) {
                                    fetches.push(f);
                                }
                            }
                        }
                    }
                }
                Some(result) = polls.next(), if !polls.is_empty() => {
                    match result {
                        Ok(mut polled) => {
                            let received = now_ns(self.core.clock.as_ref());
                            let actions = self.core.on_events(&mut polled, received, Instant::now());
                            self.flush_out().await;
                            if self.apply_actions(actions, &mut fetches, &tx).await {
                                break EndCause::Disconnected;
                            }
                        }
                        Err(err) => tracing::warn!(venue, error = %err, "poll failed"),
                    }
                }
                _ = housekeeping.tick() => {
                    let now = Instant::now();
                    let silence = now.duration_since(last_data);
                    if silence > silence_limit {
                        let ms = u64::try_from(silence.as_millis()).unwrap_or(u64::MAX);
                        tracing::warn!(venue, host = %host, silent_for_ms = ms, "stream silent; reconnecting");
                        self.core.mark_stale(ms, now);
                        self.flush_out().await;
                        break EndCause::Silent;
                    }
                    self.core.housekeeping(now, silence);
                    self.flush_out().await;
                }
                _ = heartbeat.tick(), if hb_every.is_some() => {
                    self.send(&tx, hb_payload.to_owned()).await;
                }
                _ = poll_timer.tick(), if poll_every.is_some() => {
                    if polls.is_empty() {
                        if let Some(p) = self.adapter.poll() {
                            polls.push(p);
                        }
                    }
                }
                () = session_cap.as_mut() => break EndCause::SessionCap,
            }
        };
        match cause {
            EndCause::Silent => {}
            EndCause::AllClosed => {
                tracing::info!(venue, "every instrument closed");
                // Let the writer flush the unsubscribe frames before closing.
                drop(tx);
                let _ = writer.await;
                return SessionEnd::Ended {
                    lived: connected_at.elapsed(),
                };
            }
            EndCause::Disconnected | EndCause::SessionCap => {
                let silence = Instant::now().duration_since(last_data);
                let ms = u64::try_from(silence.as_millis()).unwrap_or(u64::MAX);
                if matches!(cause, EndCause::SessionCap) {
                    tracing::info!(venue, host = %host, "proactive reconnect (session cap)");
                } else {
                    tracing::warn!(venue, host = %host, "websocket disconnected");
                }
                self.core.mark_stale(ms, Instant::now());
                self.flush_out().await;
            }
        }
        drop(tx);
        writer.abort();
        SessionEnd::Ended {
            lived: connected_at.elapsed(),
        }
    }
}

/// Offline test doubles shared by the venue contract tests.
#[cfg(test)]
pub(crate) mod testing {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::{Arc, Mutex, PoisonError};

    use futures_util::{SinkExt, StreamExt};
    use tokio::io::DuplexStream;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::WebSocketStream;

    use super::{ws_config, BoxWs, WsConnector, WsRequest};
    use crate::http::BoxFuture;
    use crate::stream::error::StreamError;

    /// In-memory connector: every `connect` creates a `tokio::io::duplex` pair and hands
    /// the server half to the test. Fully deterministic under paused time.
    #[derive(Clone)]
    pub(crate) struct DuplexConnector {
        tx: mpsc::UnboundedSender<DuplexStream>,
        pub(crate) connects: Arc<Mutex<Vec<(tokio::time::Instant, String)>>>,
    }

    pub(crate) fn duplex_connector() -> (DuplexConnector, mpsc::UnboundedReceiver<DuplexStream>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            DuplexConnector {
                tx,
                connects: Arc::new(Mutex::new(Vec::new())),
            },
            rx,
        )
    }

    impl DuplexConnector {
        pub(crate) fn connect_times(&self) -> Vec<tokio::time::Instant> {
            self.connects
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .map(|c| c.0)
                .collect()
        }
    }

    impl WsConnector for DuplexConnector {
        fn connect(&self, request: WsRequest) -> BoxFuture<'_, Result<BoxWs, StreamError>> {
            Box::pin(async move {
                self.connects
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((tokio::time::Instant::now(), format!("{request:?}")));
                let (client, server) = tokio::io::duplex(1 << 20);
                self.tx.send(server).map_err(|_| StreamError::Closed)?;
                let (ws, _) = tokio_tungstenite::client_async_with_config(
                    request.into_inner(),
                    client,
                    Some(ws_config()),
                )
                .await
                .map_err(|e| StreamError::protocol("websocket", super::ws_error_kind(&e)))?;
                Ok(Box::new(ws) as BoxWs)
            })
        }
    }

    /// Server side of one accepted session.
    pub(crate) struct ServerConn {
        pub(crate) ws: WebSocketStream<DuplexStream>,
    }

    pub(crate) async fn accept(rx: &mut mpsc::UnboundedReceiver<DuplexStream>) -> ServerConn {
        let io = rx.recv().await.unwrap();
        ServerConn {
            ws: tokio_tungstenite::accept_async(io).await.unwrap(),
        }
    }

    impl ServerConn {
        pub(crate) async fn send(&mut self, text: &str) {
            self.ws.send(Message::text(text.to_owned())).await.unwrap();
        }

        /// Next text frame from the client.
        pub(crate) async fn recv_text(&mut self) -> String {
            loop {
                match self.ws.next().await {
                    Some(Ok(Message::Text(t))) => return t.as_str().to_owned(),
                    Some(Ok(_)) => continue,
                    other => panic!("connection ended: {other:?}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex, PoisonError};

    use sentinel_core::{BookSide, TradeSide, VenueInstrumentKey};
    use serde::Deserialize;

    use super::testing::{accept, duplex_connector};
    use super::*;
    use crate::official::clock::FixedClock;
    use crate::stream::book::SizeUpdate;
    use crate::stream::test_support::CapturingPublisher;

    /// Minimal synthetic venue: `{"k":"snap"|"delta"|"trade"|"pong", ...}`.
    struct TestVenue {
        provider: ProviderId,
        specs: Vec<InstrumentSpec>,
        snapshots: Arc<Mutex<VecDeque<BookFrame>>>,
    }

    #[derive(Deserialize)]
    struct TestFrame<'a> {
        k: &'a str,
        #[serde(default)]
        i: usize,
        #[serde(default)]
        ts: i64,
        #[serde(default)]
        seq: u64,
        #[serde(default)]
        b: Vec<(f64, f64)>,
        #[serde(default)]
        a: Vec<(f64, f64)>,
        #[serde(default)]
        p: f64,
    }

    fn key(sym: &str) -> VenueInstrumentKey {
        format!("testvenue:{sym}").parse().unwrap()
    }

    fn spec(sym: &str) -> InstrumentSpec {
        let k = key(sym);
        InstrumentSpec {
            key: InstrumentKey::Venue(k.clone()),
            topics: [
                Some(DataHubTopic::PerpBook(k.clone())),
                Some(DataHubTopic::PerpTrade(k.clone())),
                Some(DataHubTopic::PerpStats(k)),
            ],
            units: Units::identity(),
            tick: TickRule::Fixed { tick: 0.5 },
        }
    }

    impl VenueAdapter for TestVenue {
        fn venue(&self) -> &'static str {
            "testvenue"
        }
        fn provider(&self) -> &ProviderId {
            &self.provider
        }
        fn instruments(&self) -> &[InstrumentSpec] {
            &self.specs
        }
        fn request(&self) -> Result<WsRequest, StreamError> {
            WsRequest::new("ws://loopback.test/ws")
        }
        fn subscribe_frames(&self, active: &[bool]) -> Vec<String> {
            vec![format!("sub {}", active.iter().filter(|a| **a).count())]
        }
        fn heartbeat(&self) -> Heartbeat {
            Heartbeat::ClientText {
                every: Duration::from_secs(10),
                payload: "ping",
            }
        }
        fn seq_rule(&self) -> SeqRule {
            SeqRule::Contiguous
        }
        fn rest_resync(&self) -> bool {
            true
        }
        fn parse(
            &mut self,
            text: &str,
            out: &mut Vec<VenueEvent>,
        ) -> Result<FrameKind, StreamError> {
            let f: TestFrame<'_> = sonic_rs::from_str(text)
                .map_err(|e| StreamError::protocol("testvenue", e.to_string()))?;
            let change = |side, (price, size): (f64, f64)| LevelChange {
                side,
                price,
                size: SizeUpdate::Absolute(size),
            };
            match f.k {
                "pong" => return Ok(FrameKind::Control),
                "snap" => out.push(VenueEvent::Snapshot {
                    idx: f.i,
                    frame: BookFrame {
                        timestamp_ns: f.ts,
                        sequence: f.seq,
                        bids: f.b,
                        asks: f.a,
                    },
                }),
                "delta" => out.push(VenueEvent::Delta {
                    idx: f.i,
                    frame: DeltaFrame {
                        timestamp_ns: f.ts,
                        first_seq: f.seq,
                        last_seq: f.seq,
                        prev_seq: None,
                        changes: f
                            .b
                            .into_iter()
                            .map(|l| change(BookSide::Bid, l))
                            .chain(f.a.into_iter().map(|l| change(BookSide::Ask, l)))
                            .collect(),
                    },
                }),
                "trade" => out.push(VenueEvent::Trade {
                    idx: f.i,
                    trade: TradeTick {
                        instrument: self.specs[f.i].key.clone(),
                        timestamp_ns: f.ts,
                        price: f.p,
                        size: 1.0,
                        aggressor: TradeSide::Buy,
                        is_liquidation: false,
                        trade_id: None,
                    },
                }),
                _ => return Err(StreamError::protocol("testvenue", "unknown kind")),
            }
            Ok(FrameKind::Data {
                event_time_ns: Some(f.ts),
            })
        }
        fn fetch_snapshot(
            &self,
            _idx: usize,
        ) -> Option<BoxFuture<'static, Result<SnapshotOutcome, StreamError>>> {
            let next = self
                .snapshots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            Some(Box::pin(async move {
                next.map(SnapshotOutcome::Book)
                    .ok_or_else(|| StreamError::protocol("testvenue", "no snapshot scripted"))
            }))
        }
    }

    fn snap(ts: i64, seq: u64) -> BookFrame {
        BookFrame {
            timestamp_ns: ts,
            sequence: seq,
            bids: vec![(100.0, 1.0), (99.5, 2.0)],
            asks: vec![(100.5, 1.0)],
        }
    }

    fn clock() -> Arc<dyn Clock> {
        Arc::new(FixedClock("2026-12-07T12:00:00Z".parse().unwrap()))
    }

    fn kind(p: &MarketTickPayload) -> String {
        match p {
            MarketTickPayload::BookSnapshot(s) => format!("snap@{}", s.sequence),
            MarketTickPayload::BookDelta(d) => format!("delta@{}", d.sequence),
            MarketTickPayload::Trade(_) => "trade".into(),
            MarketTickPayload::PerpStats(_) => "stats".into(),
            MarketTickPayload::Status(s) => format!("{:?}", s.state),
            _ => "other".into(),
        }
    }

    fn assert_sequences_increase(envs: &[MarketTickEnvelope]) {
        let mut last: HashMap<String, u64> = HashMap::new();
        for e in envs {
            let t = e.topic.to_string();
            if let Some(prev) = last.get(&t) {
                assert!(e.sequence > *prev, "{t}: {} after {prev}", e.sequence);
            }
            last.insert(t, e.sequence);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn silence_goes_stale_then_reconnects_with_backoff_and_resyncs() {
        let snapshots = Arc::new(Mutex::new(VecDeque::from([snap(1_000, 4), snap(2_000, 9)])));
        let venue = TestVenue {
            provider: ProviderId::new("testvenue").unwrap(),
            specs: vec![spec("BTC")],
            snapshots: Arc::clone(&snapshots),
        };
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = Supervisor::new(
            venue,
            publisher.clone(),
            Arc::new(connector.clone()),
            clock(),
            SupervisorConfig::default(),
        );
        let stats = sup.stats();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(sup.run_until(async move {
            let _ = stop_rx.await;
        }));

        // Session 1: a delta arrives before the REST snapshot, so it is buffered.
        let mut s1 = accept(&mut servers).await;
        assert_eq!(s1.recv_text().await, "sub 1");
        s1.send(r#"{"k":"delta","seq":5,"ts":1100,"b":[[100.0,3.0]]}"#)
            .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        s1.send(r#"{"k":"delta","seq":6,"ts":1200,"a":[[100.5,0.0]]}"#)
            .await;
        // A heartbeat reply is not data: silence keeps growing.
        tokio::time::sleep(Duration::from_secs(5)).await;
        s1.send(r#"{"k":"pong"}"#).await;
        assert_eq!(s1.recv_text().await, "ping");
        // > 30 s without data frames.
        tokio::time::sleep(Duration::from_secs(40)).await;

        // Session 2: buffered delta 10 is applied only after snapshot 9.
        let mut s2 = accept(&mut servers).await;
        assert_eq!(s2.recv_text().await, "sub 1");
        s2.send(r#"{"k":"delta","seq":10,"ts":2100,"b":[[99.5,0.0]]}"#)
            .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        stop_tx.send(()).unwrap();
        task.await.unwrap().unwrap();
        drop(s1);

        let envs = publisher.envelopes();
        assert_sequences_increase(&envs);
        let book: Vec<String> = envs
            .iter()
            .filter(|e| matches!(e.topic, DataHubTopic::PerpBook(_)))
            .filter(|e| !matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Live))
            .map(|e| kind(&e.payload))
            .collect();
        assert_eq!(
            book,
            [
                "Resyncing",
                "snap@4",
                "delta@5",
                "delta@6",
                "Stale",
                "Resyncing",
                "snap@9",
                "delta@10"
            ]
        );
        // Stale is published on every topic of the connection, after > 30 s, as `S`.
        let stale: Vec<&MarketTickEnvelope> = envs
            .iter()
            .filter(|e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Stale))
            .collect();
        assert_eq!(stale.len(), 3);
        for e in &stale {
            assert_eq!(e.freshness, FreshnessBadge::Stale);
            let MarketTickPayload::Status(s) = &e.payload else {
                unreachable!()
            };
            assert!(s.silent_for_ms > 30_000, "{}", s.silent_for_ms);
        }
        // Data envelopes are Live.
        assert!(envs
            .iter()
            .filter(|e| !matches!(e.payload, MarketTickPayload::Status(_)))
            .all(|e| e.freshness == FreshnessBadge::Live));
        // Jittered backoff from 50 ms between the stale drop and the reconnect.
        let times = connector.connect_times();
        assert_eq!(times.len(), 2);
        let gap = times[1] - times[0];
        assert!(
            gap > Duration::from_secs(30) + Duration::from_millis(50),
            "{gap:?}"
        );
        assert_eq!(SupervisorStats::get(&stats.connects), 2);
        // The resync snapshot reflects the buffered delta (99.5 removed after snap 9).
        let last_snap = envs
            .iter()
            .rev()
            .find_map(|e| match &e.payload {
                MarketTickPayload::BookSnapshot(s) => Some(s.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(last_snap.timestamp_ns, 2_000);
    }

    #[tokio::test(start_paused = true)]
    async fn quiet_instrument_gets_one_keepalive_per_10s_and_periodic_snapshot_time() {
        let snapshots = Arc::new(Mutex::new(VecDeque::from([snap(1_000, 1), snap(1_000, 1)])));
        let venue = TestVenue {
            provider: ProviderId::new("testvenue").unwrap(),
            specs: vec![spec("QUIET"), spec("BUSY")],
            snapshots,
        };
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = Supervisor::new(
            venue,
            publisher.clone(),
            Arc::new(connector),
            clock(),
            SupervisorConfig::default(),
        );
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(sup.run_until(async move {
            let _ = stop_rx.await;
        }));
        let mut s = accept(&mut servers).await;
        assert_eq!(s.recv_text().await, "sub 2");
        tokio::time::sleep(Duration::from_millis(10)).await;
        let start = tokio::time::Instant::now();
        // BUSY trades every second keep the connection data-live for 65 s.
        for k in 1..=65_i64 {
            tokio::time::sleep_until(
                start + Duration::from_secs(u64::try_from(k).unwrap()) - Duration::from_millis(500),
            )
            .await;
            s.send(&format!(
                r#"{{"k":"trade","i":1,"ts":{},"p":100.0}}"#,
                5_000 + k
            ))
            .await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop_tx.send(()).unwrap();
        task.await.unwrap().unwrap();

        let envs = publisher.envelopes();
        assert_sequences_increase(&envs);
        let quiet = key("QUIET");
        let keepalives = |topic: &DataHubTopic| {
            envs.iter()
                .filter(|e| &e.topic == topic)
                .filter(|e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Live))
                .count()
        };
        // 65 s of quiet: one keepalive per 10 s on each of QUIET's topics
        // (book keepalives restart after the 60 s periodic snapshot).
        let trade = keepalives(&DataHubTopic::PerpTrade(quiet.clone()));
        let stats = keepalives(&DataHubTopic::PerpStats(quiet.clone()));
        assert_eq!((trade, stats), (6, 6));
        // Keepalives are Live and carry the connection's (short) data silence.
        for e in envs
            .iter()
            .filter(|e| e.topic == DataHubTopic::PerpTrade(quiet.clone()))
        {
            let MarketTickPayload::Status(st) = &e.payload else {
                continue;
            };
            if st.state == StreamState::Live {
                assert_eq!(e.freshness, FreshnessBadge::Live);
                assert!(st.silent_for_ms < 2_000, "{}", st.silent_for_ms);
            }
        }
        // The periodic local snapshot carries the newest venue event time on the
        // connection (BUSY's latest trade), not the quiet book's own snapshot time.
        let mut newest = None;
        let mut periodic = None;
        for e in &envs {
            match &e.payload {
                MarketTickPayload::Trade(t) => newest = Some(t.timestamp_ns),
                MarketTickPayload::BookSnapshot(s)
                    if e.topic == DataHubTopic::PerpBook(quiet.clone())
                        && s.timestamp_ns != 1_000 =>
                {
                    periodic = Some((s.timestamp_ns, newest));
                }
                _ => {}
            }
        }
        let (snap_ts, newest_before) = periodic.expect("periodic snapshot published");
        assert_eq!(Some(snap_ts), newest_before);
    }

    #[test]
    fn requests_never_print_secrets() {
        let secret = SecretString::new("wss://ws.example.test/?token=SECRET-TOKEN-1");
        let req = WsRequest::with_secret_url(&secret)
            .unwrap()
            .with_header("X-SIGNATURE", "SIGNATURE-VALUE")
            .unwrap();
        let dbg = format!("{req:?}");
        assert!(
            !dbg.contains("SECRET-TOKEN-1") && !dbg.contains("SIGNATURE-VALUE"),
            "{dbg}"
        );
        assert!(dbg.contains("wss://ws.example.test/"));
        assert_eq!(req.host(), "ws.example.test");
        assert_eq!(
            loggable_ws_url("wss://u:p@h.test:9/x?y=1"),
            "wss://h.test:9/x"
        );
        let cfg = ws_config();
        assert_eq!(cfg.max_message_size, Some(16 << 20));
        assert_eq!(cfg.max_frame_size, Some(4 << 20));
    }

    fn core(rule: SeqRule) -> StreamCore {
        StreamCore::new(
            CoreVenue {
                venue: "testvenue",
                provider: ProviderId::new("testvenue").unwrap(),
                rule,
                rest_resync: true,
            },
            &[spec("BTC")],
            clock(),
            SupervisorConfig::default(),
            Arc::new(SupervisorStats::default()),
        )
    }

    fn delta(first: u64, last: u64, prev: Option<u64>, price: f64) -> VenueEvent {
        VenueEvent::Delta {
            idx: 0,
            frame: DeltaFrame {
                timestamp_ns: 10,
                first_seq: first,
                last_seq: last,
                prev_seq: prev,
                changes: vec![LevelChange {
                    side: BookSide::Bid,
                    price,
                    size: SizeUpdate::Absolute(1.0),
                }],
            },
        }
    }

    #[tokio::test(start_paused = true)]
    async fn binance_rule_drops_old_events_and_resyncs_on_pu_break() {
        let mut c = core(SeqRule::Binance);
        let now = Instant::now();
        let a = c.begin_session(now);
        assert_eq!(a.fetch, [(0, 1)]);
        let mut ev = vec![
            delta(90, 99, Some(89), 98.0),   // u < lastUpdateId: dropped
            delta(100, 105, Some(99), 98.5), // U <= L+1 <= u: first applied
            delta(106, 110, Some(105), 99.0),
        ];
        c.on_events(&mut ev, 1, now);
        let a = c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 100)), now);
        assert!(a.fetch.is_empty());
        let seqs: Vec<String> = c.drain().map(|e| kind(&e.payload)).collect();
        assert_eq!(
            seqs,
            [
                "Resyncing",
                "Resyncing",
                "Resyncing",
                "snap@100",
                "delta@105",
                "delta@110"
            ]
        );
        // pu break: 112's pu is 111, not 110.
        let mut ev = vec![delta(112, 115, Some(111), 99.0)];
        let a = c.on_events(&mut ev, 1, now);
        assert_eq!(a.fetch, [(0, 2)]);
        assert_eq!(
            c.drain().map(|e| kind(&e.payload)).collect::<Vec<_>>(),
            ["Resyncing"]
        );
        assert_eq!(SupervisorStats::get(&c.stats.sequence_gaps), 1);
        // A snapshot answering the superseded generation is ignored.
        assert!(c
            .on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 120)), now)
            .fetch
            .is_empty());
        assert_eq!(c.drain().count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn off_tick_frames_are_counted_and_force_a_resync() {
        let mut c = core(SeqRule::Unsequenced);
        let now = Instant::now();
        c.begin_session(now);
        c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 1)), now);
        c.drain().for_each(drop);
        let mut ev = vec![delta(2, 2, None, 100.25)]; // tick is 0.5
        let a = c.on_events(&mut ev, 1, now);
        assert_eq!(a.fetch, [(0, 2)]);
        assert!(!a.reconnect);
        assert_eq!(SupervisorStats::get(&c.stats.off_tick_frames), 1);
        // A contiguous venue re-bases only on a fresh WebSocket snapshot: reconnect.
        let mut c = core(SeqRule::Contiguous);
        c.begin_session(now);
        c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 1)), now);
        let mut ev = vec![delta(3, 3, None, 100.0)];
        let a = c.on_events(&mut ev, 1, now);
        assert!(a.reconnect && a.fetch.is_empty());
        // A buffer overflow restarts the resync.
        let mut c = core(SeqRule::Contiguous);
        c.cfg.resync_buffer_max = 2;
        c.begin_session(now);
        let mut ev = vec![
            delta(2, 2, None, 100.0),
            delta(3, 3, None, 100.0),
            delta(4, 4, None, 100.0),
        ];
        let a = c.on_events(&mut ev, 1, now);
        assert_eq!(a.fetch, [(0, 2)]);
        assert_eq!(SupervisorStats::get(&c.stats.buffer_overflows), 1);
        // Closed: Status(Closed) on every topic, nothing after.
        let a = c.on_snapshot(0, 2, SnapshotOutcome::Closed, now);
        assert_eq!(a.closed, [0]);
        let closed: Vec<_> = c.drain().filter(|e| matches!(&e.payload, MarketTickPayload::Status(s) if s.state == StreamState::Closed)).collect();
        assert_eq!(closed.len(), 3);
        assert!(closed.iter().all(|e| e.freshness == FreshnessBadge::Stale));
        assert!(!c.any_active());
    }

    #[tokio::test(start_paused = true)]
    async fn a_buffered_ws_snapshot_replayed_after_the_rest_base_gets_its_own_stamp() {
        // Kalshi order: the WS snapshot arrives while the REST GET is in flight, and the
        // whole replay happens at one clock reading (the clock here never moves).
        let mut c = core(SeqRule::Contiguous);
        let now = Instant::now();
        c.begin_session(now);
        let ws = BookFrame {
            timestamp_ns: 20,
            sequence: 7,
            bids: vec![(100.0, 3.0)],
            asks: vec![(101.0, 8.0)],
        };
        let mut ev = vec![
            VenueEvent::Snapshot {
                idx: 0,
                frame: ws.clone(),
            },
            delta(8, 8, None, 99.5),
        ];
        let received = now_ns(c.clock.as_ref());
        c.on_events(&mut ev, received, now);
        let rest = BookFrame {
            timestamp_ns: 10,
            sequence: 5,
            bids: vec![(100.0, 3.0), (99.0, 1.5), (98.0, 1.0)],
            asks: vec![(100.5, 1.0)],
        };
        c.on_snapshot(0, 1, SnapshotOutcome::Book(rest), now);
        let book: Vec<MarketTickEnvelope> = c
            .drain()
            .filter(|e| e.topic == DataHubTopic::PerpBook(key("BTC")))
            .collect();
        let snaps: Vec<&MarketTickEnvelope> = book
            .iter()
            .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
            .collect();
        assert_eq!(snaps.len(), 2);
        assert!(
            snaps[0].received_at_ns < snaps[1].received_at_ns,
            "snapshots share a stamp: {} vs {}",
            snaps[0].received_at_ns,
            snaps[1].received_at_ns
        );
        // Stamps never go back on the topic, and the replayed delta follows its base.
        assert!(book
            .windows(2)
            .all(|w| w[0].received_at_ns <= w[1].received_at_ns));
        let last = book.last().unwrap();
        assert!(matches!(&last.payload, MarketTickPayload::BookDelta(d) if d.sequence == 8));
        assert_eq!(last.received_at_ns, snaps[1].received_at_ns);
        // The live book is the WS snapshot plus its delta, not a merge with the REST base.
        let MarketTickPayload::BookSnapshot(s) = &snaps[1].payload else {
            unreachable!()
        };
        assert_eq!(s.sequence, 7);
        assert_eq!(s.bids.len(), 1);
        assert_eq!(s.asks.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn binance_rule_survives_u64_max_sequence() {
        let mut c = core(SeqRule::Binance);
        let now = Instant::now();
        c.begin_session(now);
        c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, u64::MAX)), now);
        c.drain().for_each(drop);
        // `lastUpdateId + 1` would overflow here (panic in debug, a wrap and a spurious
        // gap in release).
        let mut ev = vec![delta(u64::MAX, u64::MAX, None, 98.0)];
        let a = c.on_events(&mut ev, 1, now);
        assert!(a.fetch.is_empty() && !a.reconnect);
        let kinds: Vec<String> = c.drain().map(|e| kind(&e.payload)).collect();
        assert_eq!(kinds, [format!("delta@{}", u64::MAX)]);
        assert_eq!(SupervisorStats::get(&c.stats.sequence_gaps), 0);
        // Contiguous: a frame at the top of the range is dropped, never an overflow.
        let mut c = core(SeqRule::Contiguous);
        c.begin_session(now);
        c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, u64::MAX)), now);
        c.drain().for_each(drop);
        let mut ev = vec![delta(u64::MAX, u64::MAX, None, 98.0)];
        let a = c.on_events(&mut ev, 1, now);
        assert!(a.fetch.is_empty() && !a.reconnect);
        assert_eq!(c.drain().count(), 0);
    }

    /// First `connect` never completes (a peer that accepts TCP and stalls the
    /// handshake); later calls go through the duplex connector.
    struct StallingConnector {
        inner: super::testing::DuplexConnector,
        calls: AtomicU64,
    }

    impl WsConnector for StallingConnector {
        fn connect(&self, request: WsRequest) -> BoxFuture<'_, Result<BoxWs, StreamError>> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return Box::pin(std::future::pending());
            }
            self.inner.connect(request)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn connect_that_never_completes_times_out_and_reconnects() {
        let snapshots = Arc::new(Mutex::new(VecDeque::from([snap(1_000, 4)])));
        let venue = TestVenue {
            provider: ProviderId::new("testvenue").unwrap(),
            specs: vec![spec("BTC")],
            snapshots,
        };
        let publisher = CapturingPublisher::new();
        let (duplex, mut servers) = duplex_connector();
        let connector = Arc::new(StallingConnector {
            inner: duplex.clone(),
            calls: AtomicU64::new(0),
        });
        let sup = Supervisor::new(
            venue,
            publisher.clone(),
            Arc::clone(&connector) as Arc<dyn WsConnector>,
            clock(),
            SupervisorConfig::default(),
        );
        let stats = sup.stats();
        let start = Instant::now();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        assert_eq!(s.recv_text().await, "sub 1");
        tokio::time::sleep(Duration::from_millis(10)).await;
        task.abort();

        assert_eq!(SupervisorStats::get(&stats.connect_failures), 1);
        assert_eq!(SupervisorStats::get(&stats.connects), 1);
        assert_eq!(connector.calls.load(Ordering::SeqCst), 2);
        // The second attempt follows the timeout plus the jittered backoff from 50 ms.
        let times = duplex.connect_times();
        assert_eq!(times.len(), 1);
        let waited = times[0] - start;
        assert!(waited >= CONNECT_TIMEOUT, "{waited:?}");
        assert!(
            waited < CONNECT_TIMEOUT + Duration::from_secs(1),
            "{waited:?}"
        );
        assert!(publisher
            .envelopes()
            .iter()
            .any(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_))));
    }

    #[tokio::test(start_paused = true)]
    async fn rejected_delta_snapshot_is_local_rate_limited_and_needs_a_synced_book() {
        let book_snaps = |c: &mut StreamCore| {
            c.drain()
                .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
                .count()
        };
        let t0 = Instant::now();
        let mut c = core(SeqRule::Contiguous);
        c.begin_session(t0);
        // Unsynced: nothing to re-publish (and no REST resync is requested).
        c.book_delta_rejected(0);
        c.housekeeping(t0 + Duration::from_secs(2), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        // Synced at t0 + 2 s: the resync snapshot satisfies the request.
        let t1 = t0 + Duration::from_secs(2);
        let a = c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 4)), t1);
        assert!(a.fetch.is_empty());
        assert_eq!(book_snaps(&mut c), 1);
        c.housekeeping(t1 + Duration::from_secs(5), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        // A rejection long after the previous snapshot: published at the next tick, from
        // the local book (the rejected delta is in it).
        let t2 = t1 + Duration::from_secs(5);
        let mut ev = vec![delta(5, 5, None, 98.0)];
        c.on_events(&mut ev, 1, t2);
        c.drain().for_each(drop);
        c.book_delta_rejected(0);
        c.housekeeping(t2, Duration::ZERO);
        let snaps: Vec<MarketTickEnvelope> = c
            .drain()
            .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
            .collect();
        assert_eq!(snaps.len(), 1, "{snaps:?}");
        let MarketTickPayload::BookSnapshot(snapshot) = &snaps[0].payload else {
            unreachable!()
        };
        assert_eq!(snaps[0].freshness, FreshnessBadge::Live);
        assert_eq!(snapshot.sequence, 5);
        assert!(snapshot.bids.iter().any(|l| l.price == 98.0));
        // A rejection right after a snapshot waits 1 s, then publishes once.
        c.book_delta_rejected(0);
        c.housekeeping(t2 + Duration::from_millis(500), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        c.housekeeping(t2 + Duration::from_secs(1), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 1);
        // Cleared by the snapshot: nothing more until the 60 s period.
        c.housekeeping(t2 + Duration::from_secs(4), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        assert_eq!(SupervisorStats::get(&c.stats.resyncs), 1);
    }

    /// Records every envelope; rejects `BookDelta`s while `reject` holds an error kind.
    #[derive(Clone, Default)]
    struct RejectingPublisher {
        seen: Arc<Mutex<Vec<MarketTickEnvelope>>>,
        /// `Some(true)`: `CoreError::Provider`; `Some(false)`: `CoreError::InvalidTopic`.
        reject: Arc<Mutex<Option<bool>>>,
    }

    impl RejectingPublisher {
        fn set(&self, reject: Option<bool>) {
            *self.reject.lock().unwrap_or_else(PoisonError::into_inner) = reject;
        }

        /// Sequences of the published book snapshots.
        fn snapshots(&self) -> Vec<u64> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter_map(|e| match &e.payload {
                    MarketTickPayload::BookSnapshot(s) => Some(s.sequence),
                    _ => None,
                })
                .collect()
        }
    }

    impl DataHubPublisher for RejectingPublisher {
        fn publish(
            &self,
            envelope: MarketTickEnvelope,
        ) -> impl Future<Output = Result<(), CoreError>> + Send {
            let delta = matches!(envelope.payload, MarketTickPayload::BookDelta(_));
            let topic = envelope.topic.to_string();
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(envelope);
            let reject = *self.reject.lock().unwrap_or_else(PoisonError::into_inner);
            async move {
                match (delta, reject) {
                    (true, Some(true)) => Err(CoreError::Provider(format!(
                        "datahub ring dropped the envelope on {topic}: resync required, send a book snapshot"
                    ))),
                    (true, Some(false)) => Err(CoreError::InvalidTopic(topic)),
                    _ => Ok(()),
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn hub_rejected_delta_triggers_early_local_snapshot() {
        // One scripted REST snapshot plus a sentinel: the sentinel still queued at the
        // end proves no REST resync ran.
        let snapshots = Arc::new(Mutex::new(VecDeque::from([snap(1_000, 4), snap(9, 99)])));
        let venue = TestVenue {
            provider: ProviderId::new("testvenue").unwrap(),
            specs: vec![spec("BTC")],
            snapshots: Arc::clone(&snapshots),
        };
        let publisher = RejectingPublisher::default();
        let (connector, mut servers) = duplex_connector();
        let sup = Supervisor::new(
            venue,
            publisher.clone(),
            Arc::new(connector),
            clock(),
            SupervisorConfig::default(),
        );
        let stats = sup.stats();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        assert_eq!(s.recv_text().await, "sub 1");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(publisher.snapshots(), [4]); // the resync snapshot

        // A rejected delta: a local snapshot follows at the next housekeeping tick,
        // long before the 60 s periodic one.
        publisher.set(Some(true));
        s.send(r#"{"k":"delta","seq":5,"ts":1100,"b":[[98.0,3.0]]}"#)
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(publisher.snapshots(), [4, 5]);

        // An always-rejecting hub: at most one forced snapshot per second.
        for seq in 6..=25_u64 {
            s.send(&format!(
                r#"{{"k":"delta","seq":{seq},"ts":{},"b":[[98.0,{seq}.0]]}}"#,
                1_100 + seq
            ))
            .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let forced = publisher.snapshots().len() - 2;
        assert!(
            (1..=3).contains(&forced),
            "{forced} forced snapshots in 2 s"
        );

        // Out-of-order rejections (`InvalidTopic`) are not fixed by a snapshot.
        publisher.set(Some(false));
        tokio::time::sleep(Duration::from_secs(2)).await;
        let before = publisher.snapshots().len();
        s.send(r#"{"k":"delta","seq":26,"ts":1200,"b":[[98.0,1.0]]}"#)
            .await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(publisher.snapshots().len(), before);
        task.abort();

        assert_eq!(SupervisorStats::get(&stats.resyncs), 1);
        assert_eq!(SupervisorStats::get(&stats.publish_errors), 22);
        assert_eq!(
            snapshots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            1
        );
    }

    /// [`TestVenue`] that records every `fetch_snapshot` call and never answers the fetch
    /// of instrument 1, which therefore stays unsynced.
    struct CountingVenue {
        inner: TestVenue,
        fetches: Arc<Mutex<Vec<usize>>>,
    }

    impl VenueAdapter for CountingVenue {
        fn venue(&self) -> &'static str {
            self.inner.venue()
        }
        fn provider(&self) -> &ProviderId {
            self.inner.provider()
        }
        fn instruments(&self) -> &[InstrumentSpec] {
            self.inner.instruments()
        }
        fn request(&self) -> Result<WsRequest, StreamError> {
            self.inner.request()
        }
        fn subscribe_frames(&self, active: &[bool]) -> Vec<String> {
            self.inner.subscribe_frames(active)
        }
        fn heartbeat(&self) -> Heartbeat {
            self.inner.heartbeat()
        }
        fn seq_rule(&self) -> SeqRule {
            self.inner.seq_rule()
        }
        fn rest_resync(&self) -> bool {
            self.inner.rest_resync()
        }
        fn parse(
            &mut self,
            text: &str,
            out: &mut Vec<VenueEvent>,
        ) -> Result<FrameKind, StreamError> {
            self.inner.parse(text, out)
        }
        fn fetch_snapshot(
            &self,
            idx: usize,
        ) -> Option<BoxFuture<'static, Result<SnapshotOutcome, StreamError>>> {
            self.fetches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(idx);
            if idx == 1 {
                return Some(Box::pin(std::future::pending()));
            }
            self.inner.fetch_snapshot(idx)
        }
    }

    fn assert_handle<T: Send + Sync + Clone + 'static>(_: &T) {}

    #[tokio::test(start_paused = true)]
    async fn snapshot_request_publishes_one_local_snapshot_per_window_without_rest() {
        // One scripted REST snapshot plus a sentinel: the sentinel still queued at the
        // end proves no request reached `fetch_snapshot`.
        let snapshots = Arc::new(Mutex::new(VecDeque::from([snap(1_000, 4), snap(9, 99)])));
        let fetches = Arc::new(Mutex::new(Vec::new()));
        let venue = CountingVenue {
            inner: TestVenue {
                provider: ProviderId::new("testvenue").unwrap(),
                specs: vec![spec("BTC"), spec("ETH")],
                snapshots: Arc::clone(&snapshots),
            },
            fetches: Arc::clone(&fetches),
        };
        let publisher = CapturingPublisher::new();
        let (connector, mut servers) = duplex_connector();
        let sup = Supervisor::new(
            venue,
            publisher.clone(),
            Arc::new(connector),
            clock(),
            SupervisorConfig::default(),
        );
        let stats = sup.stats();
        let requests = sup.snapshot_requests();
        assert_handle(&requests);
        let book_snaps = |sym: &str| -> Vec<OrderBookSnapshot> {
            publisher
                .envelopes()
                .into_iter()
                .filter(|e| e.topic == DataHubTopic::PerpBook(key(sym)))
                .filter_map(|e| match e.payload {
                    MarketTickPayload::BookSnapshot(s) => Some(s),
                    _ => None,
                })
                .collect()
        };
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        assert_eq!(s.recv_text().await, "sub 2");
        // Housekeeping ticks at 0, 250, 500, ... ms of the session.
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(book_snaps("BTC").len(), 1); // the resync snapshot
        s.send(r#"{"k":"delta","seq":5,"ts":1100,"b":[[98.0,3.0]]}"#)
            .await;
        tokio::time::sleep(Duration::from_millis(100)).await;

        // t = 2.1 s, long after the resync snapshot: published at the 2.25 s tick, from
        // the local book (the delta is in it), stamped like a periodic snapshot.
        assert!(requests.request_topic(&DataHubTopic::PerpBook(key("BTC"))));
        // ETH is unsynced (its REST fetch never answers): nothing is published.
        assert!(requests.request_instrument(&InstrumentKey::Venue(key("ETH"))));
        tokio::time::sleep(HOUSEKEEPING_TICK).await;
        let btc = book_snaps("BTC");
        assert_eq!(btc.len(), 2, "{btc:?}");
        assert_eq!(btc[1].sequence, 5);
        assert_eq!(btc[1].timestamp_ns, 1_100);
        assert!(btc[1].bids.iter().any(|l| l.price == 98.0 && l.size == 3.0));

        // t = 2.35 s, inside the 1 s window: two requests coalesce into one snapshot,
        // published at the first tick after the window ends (3.25 s).
        assert!(requests.request_instrument(&InstrumentKey::Venue(key("BTC"))));
        assert!(requests.request_topic(&DataHubTopic::PerpBook(key("BTC"))));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(book_snaps("BTC").len(), 2);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let btc = book_snaps("BTC");
        assert_eq!(btc.len(), 3, "{btc:?}");
        assert_eq!(btc[2].sequence, 5);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(book_snaps("BTC").len(), 3);
        assert!(book_snaps("ETH").is_empty());

        // Requests that name no book instrument are ignored and counted.
        assert!(!requests.request_instrument(&InstrumentKey::Venue(key("SOL"))));
        assert!(!requests.request_topic(&DataHubTopic::PerpTrade(key("BTC"))));
        task.abort();

        assert_eq!(
            *fetches.lock().unwrap_or_else(PoisonError::into_inner),
            [0, 1]
        );
        assert_eq!(
            snapshots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            1
        );
        assert_eq!(SupervisorStats::get(&stats.snapshot_requests), 4);
        assert_eq!(SupervisorStats::get(&stats.snapshot_requests_ignored), 2);
        assert_eq!(SupervisorStats::get(&stats.resyncs), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn snapshot_request_on_an_unsynced_book_is_dropped_not_deferred() {
        let book_snaps = |c: &mut StreamCore| {
            c.drain()
                .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
                .count()
        };
        let btc = InstrumentKey::Venue(key("BTC"));
        let t0 = Instant::now();
        let mut c = core(SeqRule::Contiguous);
        let requests = c.snapshot_requests();
        // Made during a resync: dropped at the next tick, not carried past the resync.
        c.begin_session(t0);
        assert!(requests.request_instrument(&btc));
        c.housekeeping(t0 + Duration::from_secs(1), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        let t1 = t0 + Duration::from_secs(2);
        c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 4)), t1);
        assert_eq!(book_snaps(&mut c), 1);
        c.housekeeping(t1 + Duration::from_secs(5), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        // Pending between sessions (no housekeeping runs): the next session's resync
        // clears it.
        let t2 = t1 + Duration::from_secs(5);
        c.mark_stale(31_000, t2);
        assert!(requests.request_instrument(&btc));
        let a = c.begin_session(t2);
        assert_eq!(a.fetch, [(0, 2)]);
        let t3 = t2 + Duration::from_secs(2);
        c.on_snapshot(0, 2, SnapshotOutcome::Book(snap(6, 10)), t3);
        assert_eq!(book_snaps(&mut c), 1);
        c.housekeeping(t3 + Duration::from_secs(5), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        // Synced: honoured.
        assert!(requests.request_instrument(&btc));
        c.housekeeping(t3 + Duration::from_secs(6), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 1);
        assert_eq!(SupervisorStats::get(&c.stats.resyncs), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_snapshot_published_between_ticks_answers_a_pending_request() {
        let book_snaps = |c: &mut StreamCore| {
            c.drain()
                .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
                .count()
        };
        let btc = InstrumentKey::Venue(key("BTC"));
        let t0 = Instant::now();
        let mut c = core(SeqRule::Contiguous);
        let requests = c.snapshot_requests();
        // Requested while the resync is in flight, with no tick before the base lands:
        // the resync snapshot answers it, so no second snapshot follows.
        c.begin_session(t0);
        assert!(requests.request_instrument(&btc));
        let t1 = t0 + Duration::from_millis(100);
        c.on_snapshot(0, 1, SnapshotOutcome::Book(snap(5, 4)), t1);
        assert_eq!(book_snaps(&mut c), 1);
        c.housekeeping(t1 + Duration::from_secs(5), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        // Synced book: a venue WS snapshot published between ticks answers the request.
        let t2 = t1 + Duration::from_secs(6);
        assert!(requests.request_instrument(&btc));
        let mut ev = vec![VenueEvent::Snapshot {
            idx: 0,
            frame: snap(20, 9),
        }];
        let received = now_ns(c.clock.as_ref());
        c.on_events(&mut ev, received, t2);
        assert_eq!(book_snaps(&mut c), 1);
        c.housekeeping(t2 + Duration::from_secs(5), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 0);
        // A request after that snapshot is still honoured.
        assert!(requests.request_instrument(&btc));
        c.housekeeping(t2 + Duration::from_secs(6), Duration::ZERO);
        assert_eq!(book_snaps(&mut c), 1);
        assert_eq!(SupervisorStats::get(&c.stats.snapshot_requests), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn malformed_frames_warn_is_sampled() {
        let (_guard, logs) = crate::stream::test_support::capture_logs();
        let snapshots = Arc::new(Mutex::new(VecDeque::from([snap(1_000, 4)])));
        let venue = TestVenue {
            provider: ProviderId::new("testvenue").unwrap(),
            specs: vec![spec("BTC")],
            snapshots,
        };
        let (connector, mut servers) = duplex_connector();
        let sup = Supervisor::new(
            venue,
            CapturingPublisher::new(),
            Arc::new(connector),
            clock(),
            SupervisorConfig::default(),
        );
        let stats = sup.stats();
        let task = tokio::spawn(sup.run_until(std::future::pending()));
        let mut s = accept(&mut servers).await;
        assert_eq!(s.recv_text().await, "sub 1");
        for _ in 0..1_001 {
            s.send(r#"{"k":"bogus"}"#).await;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        task.abort();

        assert_eq!(SupervisorStats::get(&stats.parse_errors), 1_001);
        let text = crate::stream::test_support::logged(&logs);
        let rejected = |level: &str| {
            text.lines()
                .filter(|l| l.contains(level) && l.contains("frame rejected"))
                .filter(|l| !l.contains("book frame rejected"))
                .count()
        };
        // n = 1 and n = 1,000 warn; the other 999 log at debug.
        assert_eq!(rejected(" WARN "), 2);
        assert_eq!(rejected("DEBUG"), 999);
    }
}
