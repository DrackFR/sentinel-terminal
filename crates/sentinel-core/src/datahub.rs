//! Asset classes, DataHub topics/policies/envelopes and Arrow transport guards
//! (Rules S3, S4, D1, D2, D4, D5).
//!
//! Panels only subscribe to canonical topics (`market:quote:<FIGI>`,
//! `macro:pit:<SERIES>`, `perp:book:<venue>:<symbol>`, ...); raw vendor symbols of
//! FIGI-covered classes are rejected at parse time, and PERP / PM instruments use the
//! venue-native [`VenueInstrumentKey`]. Analytical tables travel exclusively as Apache
//! Arrow ([`AnalyticalBatch`]), which deliberately does **not** implement
//! `serde::Serialize`; no DataHub payload type implements serde either.
//!
//! ```compile_fail
//! fn needs_serialize<T: serde::Serialize>() {}
//! needs_serialize::<sentinel_core::AnalyticalBatch>();
//! ```
//!
//! ```compile_fail
//! fn needs_deserialize<T: serde::de::DeserializeOwned>() {}
//! needs_deserialize::<sentinel_core::AnalyticalBatch>();
//! ```
//!
//! [`MarketTickPayload`] is `#[non_exhaustive]`: consumers outside this crate must keep a
//! wildcard arm.
//!
//! ```compile_fail
//! use sentinel_core::MarketTickPayload as P;
//! fn kind(p: &P) -> u8 {
//!     match p {
//!         P::Quote(_) => 0,
//!         P::BookDelta(_) => 1,
//!         P::BookSnapshot(_) => 2,
//!         P::Trade(_) => 3,
//!         P::PerpStats(_) => 4,
//!         P::Status(_) => 5,
//!     }
//! }
//! ```
//!
//! ```
//! use sentinel_core::MarketTickPayload as P;
//! fn kind(p: &P) -> u8 {
//!     match p {
//!         P::Quote(_) => 0,
//!         P::BookDelta(_) => 1,
//!         P::BookSnapshot(_) => 2,
//!         P::Trade(_) => 3,
//!         P::PerpStats(_) => 4,
//!         P::Status(_) => 5,
//!         _ => u8::MAX,
//!     }
//! }
//! ```

use std::fmt;
use std::fmt::Write as _;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, OnceLock};

use arrow_array::builder::{BooleanBuilder, StringBuilder};
use arrow_array::{
    Array, ArrayRef, Float64Array, Int64Array, RecordBatch, UInt16Array, UInt32Array, UInt64Array,
    UInt8Array,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef, TimeUnit};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::bitemporal::{validate_key, SeriesId};
use crate::entity::Figi;
use crate::error::CoreError;
use crate::freshness::{FreshnessBadge, FreshnessPolicy};
use crate::ohlcv::RawOhlcvBar;
use crate::provider::ProviderId;

/// The 12 typed asset classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AssetClass {
    #[serde(rename = "EQ")]
    Eq,
    #[serde(rename = "ETF")]
    Etf,
    #[serde(rename = "IDX")]
    Idx,
    #[serde(rename = "CUR")]
    Cur,
    #[serde(rename = "CMD")]
    Cmd,
    #[serde(rename = "FUT")]
    Fut,
    #[serde(rename = "BND")]
    Bnd,
    #[serde(rename = "CC")]
    Cc,
    #[serde(rename = "PERP")]
    Perp,
    #[serde(rename = "OPT")]
    Opt,
    #[serde(rename = "PM")]
    Pm,
    #[serde(rename = "MAC")]
    Mac,
}

impl AssetClass {
    /// All classes in canonical order.
    pub const ALL: [Self; 12] = [
        Self::Eq,
        Self::Etf,
        Self::Idx,
        Self::Cur,
        Self::Cmd,
        Self::Fut,
        Self::Bnd,
        Self::Cc,
        Self::Perp,
        Self::Opt,
        Self::Pm,
        Self::Mac,
    ];

    /// Canonical upper-case code (`EQ`, `ETF`, ...).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Eq => "EQ",
            Self::Etf => "ETF",
            Self::Idx => "IDX",
            Self::Cur => "CUR",
            Self::Cmd => "CMD",
            Self::Fut => "FUT",
            Self::Bnd => "BND",
            Self::Cc => "CC",
            Self::Perp => "PERP",
            Self::Opt => "OPT",
            Self::Pm => "PM",
            Self::Mac => "MAC",
        }
    }
}

impl AssetClass {
    /// Allocation-free, case-insensitive lookup by canonical code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|c| c.code().eq_ignore_ascii_case(code))
    }
}

impl fmt::Display for AssetClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for AssetClass {
    type Err = CoreError;
    /// Case-insensitive parse of the canonical code.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_code(s).ok_or_else(|| {
            CoreError::identifier("AssetClass", format!("unknown asset class `{s}`"))
        })
    }
}

/// Prediction-market identifier (opaque, validated).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MarketId(String);

impl MarketId {
    /// Validates a market id.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        validate_key("MarketId", &value, 128)?;
        Ok(Self(value))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// News channel key (`[a-z0-9_.-]`, 1-64 chars).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NewsChannel(String);

impl NewsChannel {
    /// Validates a channel key.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        let ok = !value.is_empty()
            && value.len() <= 64
            && value.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
            });
        if !ok {
            return Err(CoreError::identifier(
                "NewsChannel",
                "must be 1-64 chars of [a-z0-9_.-]",
            ));
        }
        Ok(Self(value))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Venue-native symbol: 1..=128 bytes of `[A-Za-z0-9._:@/-]`, case preserved, no whitespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VenueSymbol(String);

impl VenueSymbol {
    /// Maximum length in bytes.
    pub const MAX_LEN: usize = 128;

    /// Validates a venue-native symbol (e.g. `BTCUSDT`, `kPEPE`, `xyz:TSLA`).
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        let ok = !value.is_empty()
            && value.len() <= Self::MAX_LEN
            && value.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'@' | b'/' | b'-')
            });
        if !ok {
            return Err(CoreError::identifier(
                "VenueSymbol",
                "must be 1-128 bytes of [A-Za-z0-9._:@/-]",
            ));
        }
        Ok(Self(value))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VenueSymbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Canonical key for asset classes with no FIGI coverage (PERP, PM). This is the sanctioned
/// Rule D1 canonical identity for those classes; raw vendor tickers of FIGI-covered classes
/// are still rejected by the `market:*` topics.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VenueInstrumentKey {
    /// Venue (provider) that defines the symbol namespace.
    pub venue: ProviderId,
    /// Venue-native symbol.
    pub symbol: VenueSymbol,
}

impl VenueInstrumentKey {
    /// Builds a key from validated parts.
    #[must_use]
    pub const fn new(venue: ProviderId, symbol: VenueSymbol) -> Self {
        Self { venue, symbol }
    }
}

impl fmt::Display for VenueInstrumentKey {
    /// `<venue>:<symbol>`, emitted with a single `write_str` (assembled on the stack) so
    /// `to_string()` allocates exactly once.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const CAP: usize = 64 + 1 + VenueSymbol::MAX_LEN;
        let venue = self.venue.as_str().as_bytes();
        let symbol = self.symbol.as_str().as_bytes();
        let n = venue.len() + 1 + symbol.len();
        let mut buf = [0_u8; CAP];
        if let Some(dst) = buf.get_mut(..n) {
            let (head, tail) = dst.split_at_mut(venue.len());
            head.copy_from_slice(venue);
            if let Some((colon, rest)) = tail.split_first_mut() {
                *colon = b':';
                rest.copy_from_slice(symbol);
            }
            if let Ok(text) = std::str::from_utf8(dst) {
                return f.write_str(text);
            }
        }
        f.write_str(self.venue.as_str())?;
        f.write_str(":")?;
        f.write_str(self.symbol.as_str())
    }
}

impl FromStr for VenueInstrumentKey {
    type Err = CoreError;

    /// Splits at the **first** `:`; the symbol may itself contain `:` (Hyperliquid
    /// `dex:` names such as `hyperliquid:xyz:TSLA`).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some((venue, symbol)) = s.split_once(':') else {
            return Err(CoreError::identifier(
                "VenueInstrumentKey",
                "must be `<venue>:<symbol>`",
            ));
        };
        Ok(Self::new(
            ProviderId::new(venue)?,
            VenueSymbol::new(symbol)?,
        ))
    }
}

/// Instrument identity carried by DataHub payloads: a FIGI, or a venue-native key for
/// asset classes without FIGI coverage.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InstrumentKey {
    /// FIGI-covered instrument.
    Figi(Figi),
    /// Venue-native instrument (PERP, PM).
    Venue(VenueInstrumentKey),
}

impl InstrumentKey {
    fn is_figi(&self, figi: &Figi) -> bool {
        matches!(self, Self::Figi(f) if f == figi)
    }

    fn is_venue(&self, key: &VenueInstrumentKey) -> bool {
        matches!(self, Self::Venue(k) if k == key)
    }
}

impl fmt::Display for InstrumentKey {
    /// `Figi` → the 12-char FIGI; `Venue` → `<venue>:<symbol>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Figi(figi) => fmt::Display::fmt(figi, f),
            Self::Venue(key) => fmt::Display::fmt(key, f),
        }
    }
}

impl FromStr for InstrumentKey {
    type Err = CoreError;

    /// Contains `:` → [`InstrumentKey::Venue`], else [`Figi::parse`].
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.contains(':') {
            s.parse().map(Self::Venue)
        } else {
            Figi::parse(s).map(Self::Figi)
        }
    }
}

impl From<Figi> for InstrumentKey {
    fn from(figi: Figi) -> Self {
        Self::Figi(figi)
    }
}

impl From<VenueInstrumentKey> for InstrumentKey {
    fn from(key: VenueInstrumentKey) -> Self {
        Self::Venue(key)
    }
}

/// Canonical DataHub topic. `market:*` topics are keyed by validated FIGI only; PERP and PM
/// topics by [`VenueInstrumentKey`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DataHubTopic {
    /// `market:quote:<FIGI>`
    MarketQuote(Figi),
    /// `market:book:<FIGI>`
    MarketBook(Figi),
    /// `market:trade:<FIGI>`
    MarketTrade(Figi),
    /// `macro:pit:<SERIES>`
    MacroPit(SeriesId),
    /// `prediction:book:<venue>:<symbol>`
    PredictionBook(VenueInstrumentKey),
    /// `prediction:trade:<venue>:<symbol>`
    PredictionTrade(VenueInstrumentKey),
    /// `perp:book:<venue>:<symbol>`
    PerpBook(VenueInstrumentKey),
    /// `perp:trade:<venue>:<symbol>` (liquidations included)
    PerpTrade(VenueInstrumentKey),
    /// `perp:stats:<venue>:<symbol>` (mark / index / open interest / funding)
    PerpStats(VenueInstrumentKey),
    /// `news:stream:<CHANNEL>`
    NewsStream(NewsChannel),
    /// `provider:health:<PROVIDER_ID>`
    ProviderHealth(ProviderId),
}

impl DataHubTopic {
    /// `Perp*` → `Some(AssetClass::Perp)`; `Prediction*` → `Some(AssetClass::Pm)`; every
    /// other topic → `None`.
    #[must_use]
    pub const fn asset_class(&self) -> Option<AssetClass> {
        match self {
            Self::PerpBook(_) | Self::PerpTrade(_) | Self::PerpStats(_) => Some(AssetClass::Perp),
            Self::PredictionBook(_) | Self::PredictionTrade(_) => Some(AssetClass::Pm),
            Self::MarketQuote(_)
            | Self::MarketBook(_)
            | Self::MarketTrade(_)
            | Self::MacroPit(_)
            | Self::NewsStream(_)
            | Self::ProviderHealth(_) => None,
        }
    }
}

impl fmt::Display for DataHubTopic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MarketQuote(v) => write!(f, "market:quote:{v}"),
            Self::MarketBook(v) => write!(f, "market:book:{v}"),
            Self::MarketTrade(v) => write!(f, "market:trade:{v}"),
            Self::MacroPit(v) => write!(f, "macro:pit:{v}"),
            Self::PredictionBook(v) => write!(f, "prediction:book:{v}"),
            Self::PredictionTrade(v) => write!(f, "prediction:trade:{v}"),
            Self::PerpBook(v) => write!(f, "perp:book:{v}"),
            Self::PerpTrade(v) => write!(f, "perp:trade:{v}"),
            Self::PerpStats(v) => write!(f, "perp:stats:{v}"),
            Self::NewsStream(v) => write!(f, "news:stream:{}", v.as_str()),
            Self::ProviderHealth(v) => write!(f, "provider:health:{v}"),
        }
    }
}

impl FromStr for DataHubTopic {
    type Err = CoreError;

    /// Parses a canonical topic; raw vendor symbols (e.g. `market:quote:AAPL`) are rejected.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || CoreError::InvalidTopic(s.to_owned());
        let mut parts = s.splitn(3, ':');
        let (Some(ns), Some(kind), Some(key)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(bad());
        };
        let venue = || key.parse::<VenueInstrumentKey>().map_err(|_| bad());
        Ok(match (ns, kind) {
            ("market", "quote") => Self::MarketQuote(Figi::parse(key).map_err(|_| bad())?),
            ("market", "book") => Self::MarketBook(Figi::parse(key).map_err(|_| bad())?),
            ("market", "trade") => Self::MarketTrade(Figi::parse(key).map_err(|_| bad())?),
            ("macro", "pit") => Self::MacroPit(SeriesId::new(key).map_err(|_| bad())?),
            ("prediction", "book") => Self::PredictionBook(venue()?),
            ("prediction", "trade") => Self::PredictionTrade(venue()?),
            ("perp", "book") => Self::PerpBook(venue()?),
            ("perp", "trade") => Self::PerpTrade(venue()?),
            ("perp", "stats") => Self::PerpStats(venue()?),
            ("news", "stream") => Self::NewsStream(NewsChannel::new(key).map_err(|_| bad())?),
            ("provider", "health") => {
                Self::ProviderHealth(ProviderId::new(key).map_err(|_| bad())?)
            }
            _ => return Err(bad()),
        })
    }
}

/// Per-topic delivery policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopicPolicy {
    /// Coalescing window in milliseconds (`0` = deliver every update).
    pub coalesce_window_ms: u16,
    /// Bounded ring capacity per subscriber.
    pub ring_capacity: usize,
    /// On overflow drop the oldest entry (otherwise drop the newest). `false` on book
    /// topics means overflow forces a resync (SPEC-0006), never a silent coalesce.
    pub drop_oldest: bool,
    /// Freshness classification of the topic (Rule D5).
    pub freshness: FreshnessPolicy,
}

impl TopicPolicy {
    const fn streaming(ring_capacity: usize, drop_oldest: bool) -> Self {
        Self {
            coalesce_window_ms: 16,
            ring_capacity,
            drop_oldest,
            freshness: FreshnessPolicy::STREAMING,
        }
    }

    const fn unbatched(ring_capacity: usize, freshness: FreshnessPolicy) -> Self {
        Self {
            coalesce_window_ms: 0,
            ring_capacity,
            drop_oldest: true,
            freshness,
        }
    }

    /// Rejects zero-capacity rings and invalid freshness policies.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.ring_capacity == 0 {
            return Err(CoreError::InvalidTopicPolicy(
                "ring_capacity must be positive".into(),
            ));
        }
        self.freshness.validate()
    }

    /// The single default policy table shared by SPEC-0006, SPEC-0007 and SPEC-0014.
    #[must_use]
    pub fn for_topic(topic: &DataHubTopic) -> Self {
        match topic {
            DataHubTopic::MarketQuote(_)
            | DataHubTopic::MarketTrade(_)
            | DataHubTopic::PredictionTrade(_)
            | DataHubTopic::PerpTrade(_) => Self::streaming(1024, true),
            DataHubTopic::MarketBook(_)
            | DataHubTopic::PredictionBook(_)
            | DataHubTopic::PerpBook(_) => Self::streaming(4096, false),
            DataHubTopic::PerpStats(_) => Self::streaming(256, true),
            DataHubTopic::MacroPit(_) => Self::unbatched(64, FreshnessPolicy::END_OF_DAY),
            DataHubTopic::NewsStream(_) => Self::unbatched(256, FreshnessPolicy::POLLED),
            DataHubTopic::ProviderHealth(_) => Self::unbatched(16, FreshnessPolicy::POLLED),
        }
    }
}

impl Default for TopicPolicy {
    /// Equal to `TopicPolicy::for_topic(&DataHubTopic::MarketQuote(_))`.
    fn default() -> Self {
        Self::streaming(1024, true)
    }
}

/// Top-of-book / last-trade snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteSnapshot {
    pub figi: Figi,
    pub timestamp_ns: i64,
    pub bid: f64,
    pub ask: f64,
    pub last: f64,
    pub bid_size: f64,
    pub ask_size: f64,
    pub volume: f64,
}

/// Order-book side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BookSide {
    Bid,
    Ask,
}

impl BookSide {
    /// Arrow column code: `Bid` 0, `Ask` 1.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Bid => 0,
            Self::Ask => 1,
        }
    }
}

/// One price level of an order-book snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookLevel {
    pub price: f64,
    pub size: f64,
}

/// Full order-book snapshot (both sides, best level first).
#[derive(Debug, Clone, PartialEq)]
pub struct OrderBookSnapshot {
    pub instrument: InstrumentKey,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Venue sequence (`0` when the venue has none).
    pub sequence: u64,
    /// Best first (strictly descending price).
    pub bids: Vec<BookLevel>,
    /// Best first (strictly ascending price).
    pub asks: Vec<BookLevel>,
}

/// Incremental order-book update (`size == 0.0` removes the level).
#[derive(Debug, Clone, PartialEq)]
pub struct OrderBookDelta {
    pub instrument: InstrumentKey,
    pub timestamp_ns: i64,
    pub sequence: u64,
    pub side: BookSide,
    pub price: f64,
    pub size: f64,
}

/// Aggressor side of a trade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TradeSide {
    Buy,
    Sell,
    Unknown,
}

impl TradeSide {
    /// Arrow column code: `Buy` 0, `Sell` 1, `Unknown` 2.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Buy => 0,
            Self::Sell => 1,
            Self::Unknown => 2,
        }
    }
}

/// One executed trade (every asset class; liquidations flagged).
#[derive(Debug, Clone, PartialEq)]
pub struct TradeTick {
    pub instrument: InstrumentKey,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Per base unit (perps) / probability `0..=1` (PM) / per share (EQ).
    pub price: f64,
    /// Base-asset units (perps) / contracts (PM) / shares (EQ).
    pub size: f64,
    pub aggressor: TradeSide,
    pub is_liquidation: bool,
    pub trade_id: Option<String>,
}

/// Perpetual funding rate with venue-independent normalizations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FundingRate {
    /// Rate per funding interval, as published by the venue.
    pub raw_rate: f64,
    /// Venue funding interval in seconds.
    pub interval_secs: u32,
    /// Equivalent rate per 8 hours.
    pub rate_8h: f64,
    /// Simple annualized rate (365 days).
    pub apr: f64,
    /// Next funding instant, UTC ns.
    pub next_funding_ns: Option<i64>,
}

impl FundingRate {
    const SECS_8H: f64 = 28_800.0;
    const SECS_YEAR: f64 = 31_536_000.0;

    /// `rate_8h = raw * 28_800 / interval_secs`; `apr = raw * 31_536_000 / interval_secs`
    /// (simple, 365 d). [`CoreError::InvalidPayload`] on `interval_secs == 0` or a
    /// non-finite `raw_rate` (or a non-finite result).
    pub fn normalize(
        raw_rate: f64,
        interval_secs: u32,
        next_funding_ns: Option<i64>,
    ) -> Result<Self, CoreError> {
        if interval_secs == 0 {
            return Err(CoreError::InvalidPayload(
                "funding.interval_secs must be positive".into(),
            ));
        }
        if !raw_rate.is_finite() {
            return Err(CoreError::InvalidPayload(
                "funding.raw_rate must be finite".into(),
            ));
        }
        let interval = f64::from(interval_secs);
        let rate_8h = raw_rate * (Self::SECS_8H / interval);
        let apr = raw_rate * (Self::SECS_YEAR / interval);
        if !(rate_8h.is_finite() && apr.is_finite()) {
            return Err(CoreError::InvalidPayload(
                "funding normalization overflowed".into(),
            ));
        }
        Ok(Self {
            raw_rate,
            interval_secs,
            rate_8h,
            apr,
            next_funding_ns,
        })
    }
}

/// Perpetual statistics update (mark / index / open interest / funding).
#[derive(Debug, Clone, PartialEq)]
pub struct PerpStatsUpdate {
    pub instrument: VenueInstrumentKey,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    pub mark_price: Option<f64>,
    pub index_price: Option<f64>,
    pub open_interest_base: Option<f64>,
    pub funding: Option<FundingRate>,
}

/// Connection-level state of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamState {
    Live,
    Stale,
    Resyncing,
    Closed,
}

impl StreamState {
    /// Arrow column code: `Live` 0, `Stale` 1, `Resyncing` 2, `Closed` 3.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Live => 0,
            Self::Stale => 1,
            Self::Resyncing => 2,
            Self::Closed => 3,
        }
    }
}

/// Status-only update. Its badge travels in `envelope.freshness`. A `Status` envelope counts as a
/// receipt for the DataHub silence clock but never changes the data age (SPEC-0006 §4.2.4);
/// producers send `Status(Live)` keepalives on quiet topics (SPEC-0007 §4.1).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamStatusUpdate {
    pub instrument: InstrumentKey,
    pub state: StreamState,
    pub silent_for_ms: u64,
}

/// Payload carried by a [`MarketTickEnvelope`]. Consumers outside `sentinel-core` keep a
/// wildcard arm.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum MarketTickPayload {
    /// FIGI-keyed top of book / last trade.
    Quote(QuoteSnapshot),
    BookDelta(OrderBookDelta),
    BookSnapshot(OrderBookSnapshot),
    Trade(TradeTick),
    PerpStats(PerpStatsUpdate),
    Status(StreamStatusUpdate),
}

/// Envelope published on a DataHub topic.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketTickEnvelope {
    pub topic: DataHubTopic,
    /// Stamped **by the producer** per `(source_provider, topic)`: strictly increasing and
    /// never reset by a reconnect or resync (monotonicity is enforced by the broker).
    pub sequence: u64,
    /// Local capture instant, UTC ns: the first capture (stream analogue of `known_at`).
    /// Venue event time lives in the payload's `timestamp_ns`.
    pub received_at_ns: i64,
    pub freshness: FreshnessBadge,
    pub source_provider: ProviderId,
    pub payload: MarketTickPayload,
}

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

fn finite(value: f64, field: &str) -> Result<(), CoreError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(invalid(field))
    }
}

fn finite_opt(value: Option<f64>, field: &str) -> Result<(), CoreError> {
    value.map_or(Ok(()), |v| finite(v, field))
}

/// Finite price (within `0.0..=1.0` on prediction topics) and finite size.
fn check_price_size(
    price: f64,
    size: f64,
    probability: bool,
    fields: [&str; 4],
) -> Result<(), CoreError> {
    let [price_finite, size_finite, size_range, price_range] = fields;
    finite(price, price_finite)?;
    finite(size, size_finite)?;
    if size < 0.0 {
        return Err(invalid(size_range));
    }
    if probability && !(0.0..=1.0).contains(&price) {
        return Err(invalid(price_range));
    }
    Ok(())
}

fn check_side(levels: &[BookLevel], probability: bool, side: BookSide) -> Result<(), CoreError> {
    let (fields, order) = match side {
        BookSide::Bid => (
            [
                "snapshot.bids.price must be finite",
                "snapshot.bids.size must be finite",
                "snapshot.bids.size must be positive",
                "snapshot.bids.price must be within 0.0..=1.0 on prediction topics",
            ],
            "snapshot.bids must be strictly descending by price",
        ),
        BookSide::Ask => (
            [
                "snapshot.asks.price must be finite",
                "snapshot.asks.size must be finite",
                "snapshot.asks.size must be positive",
                "snapshot.asks.price must be within 0.0..=1.0 on prediction topics",
            ],
            "snapshot.asks must be strictly ascending by price",
        ),
    };
    let mut previous: Option<f64> = None;
    for level in levels {
        check_price_size(level.price, level.size, probability, fields)?;
        if level.size <= 0.0 {
            return Err(invalid(fields[2]));
        }
        if let Some(prev) = previous {
            let ordered = match side {
                BookSide::Bid => level.price < prev,
                BookSide::Ask => level.price > prev,
            };
            if !ordered {
                return Err(invalid(order));
            }
        }
        previous = Some(level.price);
    }
    Ok(())
}

impl MarketTickPayload {
    /// Value invariants (Rule D5 hygiene); `probability` = prediction-market topic.
    fn validate_values(&self, probability: bool) -> Result<(), CoreError> {
        match self {
            Self::Quote(q) => {
                finite(q.bid, "quote.bid must be finite")?;
                finite(q.ask, "quote.ask must be finite")?;
                finite(q.last, "quote.last must be finite")?;
                finite(q.bid_size, "quote.bid_size must be finite")?;
                finite(q.ask_size, "quote.ask_size must be finite")?;
                finite(q.volume, "quote.volume must be finite")
            }
            Self::BookDelta(d) => check_price_size(
                d.price,
                d.size,
                probability,
                [
                    "book_delta.price must be finite",
                    "book_delta.size must be finite",
                    "book_delta.size must be non-negative",
                    "book_delta.price must be within 0.0..=1.0 on prediction topics",
                ],
            ),
            Self::BookSnapshot(s) => {
                check_side(&s.bids, probability, BookSide::Bid)?;
                check_side(&s.asks, probability, BookSide::Ask)
            }
            Self::Trade(t) => check_price_size(
                t.price,
                t.size,
                probability,
                [
                    "trade.price must be finite",
                    "trade.size must be finite",
                    "trade.size must be non-negative",
                    "trade.price must be within 0.0..=1.0 on prediction topics",
                ],
            ),
            Self::PerpStats(p) => {
                finite_opt(p.mark_price, "perp_stats.mark_price must be finite")?;
                finite_opt(p.index_price, "perp_stats.index_price must be finite")?;
                finite_opt(
                    p.open_interest_base,
                    "perp_stats.open_interest_base must be finite",
                )?;
                if let Some(f) = &p.funding {
                    finite(f.raw_rate, "perp_stats.funding.raw_rate must be finite")?;
                    finite(f.rate_8h, "perp_stats.funding.rate_8h must be finite")?;
                    finite(f.apr, "perp_stats.funding.apr must be finite")?;
                    if f.interval_secs == 0 {
                        return Err(invalid("perp_stats.funding.interval_secs must be positive"));
                    }
                }
                Ok(())
            }
            Self::Status(_) => Ok(()),
        }
    }
}

impl MarketTickEnvelope {
    /// Checks topic family ↔ payload kind and topic key ↔ payload instrument (mismatch →
    /// [`CoreError::InvalidTopic`] carrying the topic string), then the payload's value
    /// invariants ([`CoreError::InvalidPayload`], the reason names the field, never a
    /// value). Allocates only on the error path. Sequence monotonicity is stateful and
    /// stays with the broker (SPEC-0006).
    pub fn validate(&self) -> Result<(), CoreError> {
        use DataHubTopic as T;
        use MarketTickPayload as P;
        let keyed = match (&self.topic, &self.payload) {
            (T::MarketQuote(f), P::Quote(q)) => q.figi == *f,
            (T::MarketBook(f), P::BookDelta(d)) => d.instrument.is_figi(f),
            (T::MarketBook(f), P::BookSnapshot(s)) => s.instrument.is_figi(f),
            (T::MarketTrade(f), P::Trade(t)) => t.instrument.is_figi(f),
            (T::MarketQuote(f) | T::MarketBook(f) | T::MarketTrade(f), P::Status(s)) => {
                s.instrument.is_figi(f)
            }
            (T::PredictionBook(k) | T::PerpBook(k), P::BookDelta(d)) => d.instrument.is_venue(k),
            (T::PredictionBook(k) | T::PerpBook(k), P::BookSnapshot(s)) => s.instrument.is_venue(k),
            (T::PredictionTrade(k) | T::PerpTrade(k), P::Trade(t)) => t.instrument.is_venue(k),
            (T::PerpStats(k), P::PerpStats(p)) => p.instrument == *k,
            (
                T::PredictionBook(k)
                | T::PredictionTrade(k)
                | T::PerpBook(k)
                | T::PerpTrade(k)
                | T::PerpStats(k),
                P::Status(s),
            ) => s.instrument.is_venue(k),
            _ => false,
        };
        if !keyed {
            return Err(CoreError::InvalidTopic(self.topic.to_string()));
        }
        let probability = matches!(self.topic, T::PredictionBook(_) | T::PredictionTrade(_));
        self.payload.validate_values(probability)
    }
}

/// Opaque handle of an active subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SubscriptionId(pub u64);

/// Producer side of the DataHub (Rule D2). The concrete broker lives in `SPEC-0006`.
pub trait DataHubPublisher {
    /// Publishes an envelope under its topic's [`TopicPolicy`].
    fn publish(
        &self,
        envelope: MarketTickEnvelope,
    ) -> impl Future<Output = Result<(), CoreError>> + Send;
}

/// Object-safe, non-async producer port (`Arc<dyn DataHubSink>` is legal in a composition
/// root). Implementations MUST NOT block or await, MUST call
/// [`MarketTickEnvelope::validate`], and return [`CoreError::Provider`] when the hub is
/// closed or the topic ring rejects the envelope.
pub trait DataHubSink: Send + Sync {
    /// Publishes one envelope without blocking.
    fn try_publish(&self, envelope: MarketTickEnvelope) -> Result<(), CoreError>;
}

// Compile-time proof that `DataHubSink` is object safe.
const _: Option<&dyn DataHubSink> = None;

/// Adapts a `dyn DataHubSink` to the generic [`DataHubPublisher`] (returns
/// [`std::future::Ready`]), so producers generic over `P: DataHubPublisher` (SPEC-0007)
/// can run against a sink (gap G1).
#[derive(Clone)]
pub struct SinkPublisher(pub Arc<dyn DataHubSink>);

impl fmt::Debug for SinkPublisher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SinkPublisher(..)")
    }
}

impl DataHubPublisher for SinkPublisher {
    fn publish(
        &self,
        envelope: MarketTickEnvelope,
    ) -> impl Future<Output = Result<(), CoreError>> + Send {
        std::future::ready(self.0.try_publish(envelope))
    }
}

/// Read-only consumer side of the DataHub (Rule S4: panels never fetch from vendors).
pub trait DataHubSubscriber {
    /// Subscribes to a canonical topic with a delivery policy.
    fn subscribe(
        &self,
        topic: &DataHubTopic,
        policy: TopicPolicy,
    ) -> impl Future<Output = Result<SubscriptionId, CoreError>> + Send;

    /// Awaits the next envelope; `None` once the subscription is closed.
    fn recv(
        &self,
        id: SubscriptionId,
    ) -> impl Future<Output = Result<Option<MarketTickEnvelope>, CoreError>> + Send;

    /// Cancels a subscription.
    fn unsubscribe(&self, id: SubscriptionId)
        -> impl Future<Output = Result<(), CoreError>> + Send;
}

/// Row count above which a tabular payload MUST use Arrow IPC instead of JSON.
pub const ARROW_ONLY_ROW_THRESHOLD: usize = 1_000;

fn utc_ns() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

fn f64_columns(names: &[&str]) -> Vec<Field> {
    names
        .iter()
        .map(|n| Field::new(*n, DataType::Float64, false))
        .collect()
}

/// Canonical OHLCV schema: exactly 6 columns x 8 bytes (48 bytes/row).
#[must_use]
pub fn ohlcv_arrow_schema() -> Schema {
    let mut fields = vec![Field::new("timestamp_ns", DataType::Int64, false)];
    fields.extend(f64_columns(&["open", "high", "low", "close", "volume"]));
    Schema::new(fields)
}

/// Canonical bitemporal macro observation schema.
#[must_use]
pub fn macro_pit_arrow_schema() -> Schema {
    Schema::new(vec![
        Field::new("series_id", DataType::Utf8, false),
        Field::new("observation_date", DataType::Date32, false),
        Field::new("known_at", utc_ns(), false),
        Field::new("realtime_end", utc_ns(), true),
        Field::new("vintage_id", DataType::Utf8, false),
        Field::new("value", DataType::Float64, false),
        Field::new("is_preliminary", DataType::Boolean, false),
        Field::new("source_provider", DataType::Utf8, false),
        Field::new("snapshot_sha256", DataType::FixedSizeBinary(32), true),
    ])
}

/// Canonical quote snapshot schema.
#[must_use]
pub fn quote_snapshot_arrow_schema() -> Schema {
    let mut fields = vec![
        Field::new("figi", DataType::Utf8, false),
        Field::new("timestamp_ns", DataType::Int64, false),
    ];
    fields.extend(f64_columns(&[
        "bid", "ask", "last", "bid_size", "ask_size", "volume",
    ]));
    Schema::new(fields)
}

fn key_field() -> Field {
    Field::new("instrument_key", DataType::Utf8, false)
}

fn i64_field(name: &str) -> Field {
    Field::new(name, DataType::Int64, false)
}

fn nullable_f64_columns(names: &[&str]) -> Vec<Field> {
    names
        .iter()
        .map(|n| Field::new(*n, DataType::Float64, true))
        .collect()
}

/// Canonical order-book delta schema (`side`: 0 = bid, 1 = ask; `size == 0.0` removes).
#[must_use]
pub fn orderbook_delta_arrow_schema() -> Schema {
    Schema::new(vec![
        key_field(),
        i64_field("timestamp_ns"),
        Field::new("sequence", DataType::UInt64, false),
        Field::new("side", DataType::UInt8, false),
        Field::new("price", DataType::Float64, false),
        Field::new("size", DataType::Float64, false),
    ])
}

/// Canonical order-book snapshot schema: one row per level, bids then asks, `level` 0 = best.
#[must_use]
pub fn orderbook_snapshot_arrow_schema() -> Schema {
    Schema::new(vec![
        key_field(),
        i64_field("timestamp_ns"),
        Field::new("sequence", DataType::UInt64, false),
        Field::new("side", DataType::UInt8, false),
        Field::new("level", DataType::UInt16, false),
        Field::new("price", DataType::Float64, false),
        Field::new("size", DataType::Float64, false),
    ])
}

fn trade_tail() -> [Field; 5] {
    [
        Field::new("price", DataType::Float64, false),
        Field::new("size", DataType::Float64, false),
        Field::new("aggressor", DataType::UInt8, false),
        Field::new("is_liquidation", DataType::Boolean, false),
        Field::new("trade_id", DataType::Utf8, true),
    ]
}

/// Canonical trade schema (`aggressor`: 0 buy, 1 sell, 2 unknown; `trade_id` nullable).
#[must_use]
pub fn trade_tick_arrow_schema() -> Schema {
    let mut fields = vec![key_field(), i64_field("timestamp_ns")];
    fields.extend(trade_tail());
    Schema::new(fields)
}

fn perp_stats_tail() -> Vec<Field> {
    let mut fields = nullable_f64_columns(&["mark_price", "index_price", "open_interest_base"]);
    fields.push(Field::new("funding_raw_rate", DataType::Float64, true));
    fields.push(Field::new("funding_interval_secs", DataType::UInt32, true));
    fields.extend(nullable_f64_columns(&["funding_rate_8h", "funding_apr"]));
    fields.push(Field::new("next_funding_ns", DataType::Int64, true));
    fields
}

/// Canonical perpetual statistics schema (every value column nullable).
#[must_use]
pub fn perp_stats_arrow_schema() -> Schema {
    let mut fields = vec![key_field(), i64_field("timestamp_ns")];
    fields.extend(perp_stats_tail());
    Schema::new(fields)
}

/// Canonical stream status schema (`state`: 0 live, 1 stale, 2 resyncing, 3 closed).
#[must_use]
pub fn stream_status_arrow_schema() -> Schema {
    Schema::new(vec![
        key_field(),
        Field::new("state", DataType::UInt8, false),
        Field::new("silent_for_ms", DataType::UInt64, false),
    ])
}

/// Frozen recorder segment schema of `stream_book_snapshots` (SPEC-0007 §4.0.4).
#[must_use]
pub fn stream_book_snapshot_arrow_schema() -> Schema {
    Schema::new(vec![
        key_field(),
        i64_field("timestamp_ns"),
        i64_field("received_at_ns"),
        Field::new("snapshot_id", DataType::UInt64, false),
        Field::new("sequence", DataType::UInt64, false),
        Field::new("side", DataType::UInt8, false),
        Field::new("level", DataType::UInt16, false),
        Field::new("price", DataType::Float64, false),
        Field::new("size", DataType::Float64, false),
    ])
}

/// Frozen recorder segment schema of `stream_book_deltas` (`snapshot_id` = base snapshot,
/// `size == 0.0` removes).
#[must_use]
pub fn stream_book_delta_arrow_schema() -> Schema {
    Schema::new(vec![
        key_field(),
        i64_field("timestamp_ns"),
        i64_field("received_at_ns"),
        Field::new("snapshot_id", DataType::UInt64, false),
        Field::new("sequence", DataType::UInt64, false),
        Field::new("side", DataType::UInt8, false),
        Field::new("price", DataType::Float64, false),
        Field::new("size", DataType::Float64, false),
    ])
}

/// Frozen recorder segment schema of `stream_trades`.
#[must_use]
pub fn stream_trade_arrow_schema() -> Schema {
    let mut fields = vec![
        key_field(),
        i64_field("timestamp_ns"),
        i64_field("received_at_ns"),
    ];
    fields.extend(trade_tail());
    Schema::new(fields)
}

/// Frozen recorder segment schema of `stream_perp_stats`.
#[must_use]
pub fn stream_perp_stats_arrow_schema() -> Schema {
    let mut fields = vec![
        key_field(),
        i64_field("timestamp_ns"),
        i64_field("received_at_ns"),
    ];
    fields.extend(perp_stats_tail());
    Schema::new(fields)
}

/// Recorder datasets (one directory each below `parquet_root`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamDataset {
    BookSnapshots,
    BookDeltas,
    Trades,
    PerpStats,
}

impl StreamDataset {
    /// All datasets.
    pub const ALL: [Self; 4] = [
        Self::BookSnapshots,
        Self::BookDeltas,
        Self::Trades,
        Self::PerpStats,
    ];

    /// `stream_book_snapshots` | `stream_book_deltas` | `stream_trades` | `stream_perp_stats`.
    #[must_use]
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::BookSnapshots => "stream_book_snapshots",
            Self::BookDeltas => "stream_book_deltas",
            Self::Trades => "stream_trades",
            Self::PerpStats => "stream_perp_stats",
        }
    }

    /// The matching `stream_*_arrow_schema()`.
    #[must_use]
    pub fn arrow_schema(self) -> Schema {
        match self {
            Self::BookSnapshots => stream_book_snapshot_arrow_schema(),
            Self::BookDeltas => stream_book_delta_arrow_schema(),
            Self::Trades => stream_trade_arrow_schema(),
            Self::PerpStats => stream_perp_stats_arrow_schema(),
        }
    }
}

/// Recorder partition directory:
/// `<parquet_root>/<dataset>/asset_class=<CODE>/venue=<provider_id>/date=<YYYY-MM-DD>`
/// (UTC date, rendered by `jiff::civil::Date`'s ISO 8601 `Display`). Exactly 4 components
/// below the root; `ProviderId` admits only `[a-z0-9_-]`, so no component can be `..` or
/// contain a separator. Storage keeps using [`parquet_partition_path`]; the recorder never does.
#[must_use]
pub fn stream_partition_path(
    parquet_root: &Path,
    dataset: StreamDataset,
    asset_class: AssetClass,
    venue: &ProviderId,
    utc_date: Date,
) -> PathBuf {
    parquet_root
        .join(dataset.dir_name())
        .join(format!("asset_class={}", asset_class.code()))
        .join(format!("venue={venue}"))
        .join(format!("date={utc_date}"))
}

fn cached_schema(cell: &'static OnceLock<SchemaRef>, build: fn() -> Schema) -> SchemaRef {
    Arc::clone(cell.get_or_init(|| Arc::new(build())))
}

fn ohlcv_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, ohlcv_arrow_schema)
}

fn quote_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, quote_snapshot_arrow_schema)
}

fn book_delta_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, orderbook_delta_arrow_schema)
}

fn book_snapshot_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, orderbook_snapshot_arrow_schema)
}

fn trade_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, trade_tick_arrow_schema)
}

fn perp_stats_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, perp_stats_arrow_schema)
}

fn stream_status_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    cached_schema(&SCHEMA, stream_status_arrow_schema)
}

/// Pre-sized `instrument_key` column that formats each key once per run of equal
/// consecutive keys (no per-row `Display` for single-instrument batches).
struct KeyColumn<'a, K> {
    builder: StringBuilder,
    last: Option<&'a K>,
    text: String,
}

impl<'a, K: fmt::Display + PartialEq> KeyColumn<'a, K> {
    fn new(rows: usize, first: Option<&'a K>) -> Self {
        let mut column = Self {
            builder: StringBuilder::with_capacity(rows, 0),
            last: None,
            text: String::new(),
        };
        if let Some(key) = first {
            column.format(key);
            column.builder = StringBuilder::with_capacity(rows, rows * column.text.len());
        }
        column
    }

    fn format(&mut self, key: &'a K) {
        self.text.clear();
        // Writing into a `String` cannot fail.
        let _ = write!(self.text, "{key}");
        self.last = Some(key);
    }

    fn push(&mut self, key: &'a K) {
        if self.last != Some(key) {
            self.format(key);
        }
        self.builder.append_value(&self.text);
    }

    fn finish(mut self) -> ArrayRef {
        Arc::new(self.builder.finish())
    }
}

fn batch(schema: SchemaRef, columns: Vec<ArrayRef>) -> Result<AnalyticalBatch, CoreError> {
    RecordBatch::try_new(schema, columns)
        .map(AnalyticalBatch)
        .map_err(|e| CoreError::Arrow(e.to_string()))
}

fn arrow_err(msg: &str) -> CoreError {
    CoreError::Arrow(msg.to_owned())
}

fn column<A: 'static>(batch: &RecordBatch, index: usize) -> Result<&A, CoreError> {
    let array = batch.column(index);
    if array.null_count() != 0 {
        return Err(arrow_err("ohlcv column contains nulls"));
    }
    array
        .as_any()
        .downcast_ref::<A>()
        .ok_or_else(|| arrow_err("ohlcv column has an unexpected array type"))
}

/// Arrow table wrapper for analytical payloads.
///
/// Intentionally implements neither `serde::Serialize` nor `serde::Deserialize`
/// (compile-time enforcement of Rules S3 / D4; see the assertion below).
#[derive(Debug, Clone)]
pub struct AnalyticalBatch(RecordBatch);

impl AnalyticalBatch {
    /// Wraps an existing record batch.
    #[must_use]
    pub const fn new(batch: RecordBatch) -> Self {
        Self(batch)
    }

    /// Builds the canonical OHLCV batch from raw bars in one pass (6 pre-sized columns).
    pub fn from_ohlcv(bars: &[RawOhlcvBar]) -> Result<Self, CoreError> {
        let n = bars.len();
        let mut ts = Vec::with_capacity(n);
        let mut open = Vec::with_capacity(n);
        let mut high = Vec::with_capacity(n);
        let mut low = Vec::with_capacity(n);
        let mut close = Vec::with_capacity(n);
        let mut volume = Vec::with_capacity(n);
        for bar in bars {
            ts.push(bar.timestamp_ns);
            open.push(bar.open);
            high.push(bar.high);
            low.push(bar.low);
            close.push(bar.close);
            volume.push(bar.volume);
        }
        let columns: Vec<Arc<dyn arrow_array::Array>> = vec![
            Arc::new(Int64Array::from(ts)),
            Arc::new(Float64Array::from(open)),
            Arc::new(Float64Array::from(high)),
            Arc::new(Float64Array::from(low)),
            Arc::new(Float64Array::from(close)),
            Arc::new(Float64Array::from(volume)),
        ];
        RecordBatch::try_new(ohlcv_schema_ref(), columns)
            .map(Self)
            .map_err(|e| CoreError::Arrow(e.to_string()))
    }

    /// Inverse of [`AnalyticalBatch::from_ohlcv`]: the batch's field names and types must
    /// equal [`ohlcv_arrow_schema`] and no column may contain nulls, else
    /// [`CoreError::Arrow`]. Bit-exact round trip.
    pub fn to_ohlcv_bars(&self) -> Result<Vec<RawOhlcvBar>, CoreError> {
        let expected = ohlcv_schema_ref();
        let actual = self.0.schema();
        let same_shape = actual.fields().len() == expected.fields().len()
            && actual
                .fields()
                .iter()
                .zip(expected.fields().iter())
                .all(|(a, e)| a.name() == e.name() && a.data_type() == e.data_type());
        if !same_shape {
            return Err(arrow_err("batch schema is not the canonical OHLCV schema"));
        }
        let ts = column::<Int64Array>(&self.0, 0)?.values();
        let open = column::<Float64Array>(&self.0, 1)?.values();
        let high = column::<Float64Array>(&self.0, 2)?.values();
        let low = column::<Float64Array>(&self.0, 3)?.values();
        let close = column::<Float64Array>(&self.0, 4)?.values();
        let volume = column::<Float64Array>(&self.0, 5)?.values();
        let n = ts.len();
        let (open, high, low, close, volume) =
            (&open[..n], &high[..n], &low[..n], &close[..n], &volume[..n]);
        let mut bars = Vec::with_capacity(n);
        for i in 0..n {
            bars.push(RawOhlcvBar {
                timestamp_ns: ts[i],
                open: open[i],
                high: high[i],
                low: low[i],
                close: close[i],
                volume: volume[i],
            });
        }
        Ok(bars)
    }

    /// Builds the canonical quote snapshot batch (pre-sized columns).
    pub fn from_quotes(quotes: &[QuoteSnapshot]) -> Result<Self, CoreError> {
        let n = quotes.len();
        let mut figi = StringBuilder::with_capacity(n, n * 12);
        let mut ts = Vec::with_capacity(n);
        let mut bid = Vec::with_capacity(n);
        let mut ask = Vec::with_capacity(n);
        let mut last = Vec::with_capacity(n);
        let mut bid_size = Vec::with_capacity(n);
        let mut ask_size = Vec::with_capacity(n);
        let mut volume = Vec::with_capacity(n);
        for q in quotes {
            figi.append_value(q.figi.as_str());
            ts.push(q.timestamp_ns);
            bid.push(q.bid);
            ask.push(q.ask);
            last.push(q.last);
            bid_size.push(q.bid_size);
            ask_size.push(q.ask_size);
            volume.push(q.volume);
        }
        batch(
            quote_schema_ref(),
            vec![
                Arc::new(figi.finish()),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Float64Array::from(bid)),
                Arc::new(Float64Array::from(ask)),
                Arc::new(Float64Array::from(last)),
                Arc::new(Float64Array::from(bid_size)),
                Arc::new(Float64Array::from(ask_size)),
                Arc::new(Float64Array::from(volume)),
            ],
        )
    }

    /// Builds the canonical order-book delta batch (pre-sized columns).
    pub fn from_book_deltas(deltas: &[OrderBookDelta]) -> Result<Self, CoreError> {
        let n = deltas.len();
        let mut key = KeyColumn::new(n, deltas.first().map(|d| &d.instrument));
        let mut ts = Vec::with_capacity(n);
        let mut sequence = Vec::with_capacity(n);
        let mut side = Vec::with_capacity(n);
        let mut price = Vec::with_capacity(n);
        let mut size = Vec::with_capacity(n);
        for d in deltas {
            key.push(&d.instrument);
            ts.push(d.timestamp_ns);
            sequence.push(d.sequence);
            side.push(d.side.code());
            price.push(d.price);
            size.push(d.size);
        }
        batch(
            book_delta_schema_ref(),
            vec![
                key.finish(),
                Arc::new(Int64Array::from(ts)),
                Arc::new(UInt64Array::from(sequence)),
                Arc::new(UInt8Array::from(side)),
                Arc::new(Float64Array::from(price)),
                Arc::new(Float64Array::from(size)),
            ],
        )
    }

    /// Bids then asks, `level` 0 = best; more than 65_535 levels per side →
    /// [`CoreError::InvalidPayload`].
    pub fn from_book_snapshot(snapshot: &OrderBookSnapshot) -> Result<Self, CoreError> {
        const MAX_LEVELS: usize = 65_535;
        if snapshot.bids.len() > MAX_LEVELS || snapshot.asks.len() > MAX_LEVELS {
            return Err(invalid("snapshot has more than 65535 levels per side"));
        }
        let n = snapshot.bids.len() + snapshot.asks.len();
        let mut key = KeyColumn::new(n, Some(&snapshot.instrument));
        let mut side = Vec::with_capacity(n);
        let mut level = Vec::with_capacity(n);
        let mut price = Vec::with_capacity(n);
        let mut size = Vec::with_capacity(n);
        for (book_side, levels) in [
            (BookSide::Bid, &snapshot.bids),
            (BookSide::Ask, &snapshot.asks),
        ] {
            for (index, l) in levels.iter().enumerate() {
                let index = u16::try_from(index)
                    .map_err(|_| invalid("snapshot has more than 65535 levels per side"))?;
                key.push(&snapshot.instrument);
                side.push(book_side.code());
                level.push(index);
                price.push(l.price);
                size.push(l.size);
            }
        }
        batch(
            book_snapshot_schema_ref(),
            vec![
                key.finish(),
                Arc::new(Int64Array::from(vec![snapshot.timestamp_ns; n])),
                Arc::new(UInt64Array::from(vec![snapshot.sequence; n])),
                Arc::new(UInt8Array::from(side)),
                Arc::new(UInt16Array::from(level)),
                Arc::new(Float64Array::from(price)),
                Arc::new(Float64Array::from(size)),
            ],
        )
    }

    /// Builds the canonical trade batch (pre-sized columns).
    pub fn from_trades(trades: &[TradeTick]) -> Result<Self, CoreError> {
        let n = trades.len();
        let mut key = KeyColumn::new(n, trades.first().map(|t| &t.instrument));
        let mut ts = Vec::with_capacity(n);
        let mut price = Vec::with_capacity(n);
        let mut size = Vec::with_capacity(n);
        let mut aggressor = Vec::with_capacity(n);
        let mut liquidation = BooleanBuilder::with_capacity(n);
        let id_bytes = trades
            .iter()
            .filter_map(|t| t.trade_id.as_ref().map(String::len))
            .sum();
        let mut trade_id = StringBuilder::with_capacity(n, id_bytes);
        for t in trades {
            key.push(&t.instrument);
            ts.push(t.timestamp_ns);
            price.push(t.price);
            size.push(t.size);
            aggressor.push(t.aggressor.code());
            liquidation.append_value(t.is_liquidation);
            trade_id.append_option(t.trade_id.as_deref());
        }
        batch(
            trade_schema_ref(),
            vec![
                key.finish(),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Float64Array::from(price)),
                Arc::new(Float64Array::from(size)),
                Arc::new(UInt8Array::from(aggressor)),
                Arc::new(liquidation.finish()),
                Arc::new(trade_id.finish()),
            ],
        )
    }

    /// Builds the canonical perpetual statistics batch (pre-sized, nullable value columns).
    pub fn from_perp_stats(updates: &[PerpStatsUpdate]) -> Result<Self, CoreError> {
        let n = updates.len();
        let mut key = KeyColumn::new(n, updates.first().map(|u| &u.instrument));
        let mut ts = Vec::with_capacity(n);
        let mut mark = Vec::with_capacity(n);
        let mut index = Vec::with_capacity(n);
        let mut open_interest = Vec::with_capacity(n);
        let mut raw_rate = Vec::with_capacity(n);
        let mut interval = Vec::with_capacity(n);
        let mut rate_8h = Vec::with_capacity(n);
        let mut apr = Vec::with_capacity(n);
        let mut next_funding = Vec::with_capacity(n);
        for u in updates {
            key.push(&u.instrument);
            ts.push(u.timestamp_ns);
            mark.push(u.mark_price);
            index.push(u.index_price);
            open_interest.push(u.open_interest_base);
            raw_rate.push(u.funding.map(|f| f.raw_rate));
            interval.push(u.funding.map(|f| f.interval_secs));
            rate_8h.push(u.funding.map(|f| f.rate_8h));
            apr.push(u.funding.map(|f| f.apr));
            next_funding.push(u.funding.and_then(|f| f.next_funding_ns));
        }
        batch(
            perp_stats_schema_ref(),
            vec![
                key.finish(),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Float64Array::from(mark)),
                Arc::new(Float64Array::from(index)),
                Arc::new(Float64Array::from(open_interest)),
                Arc::new(Float64Array::from(raw_rate)),
                Arc::new(UInt32Array::from(interval)),
                Arc::new(Float64Array::from(rate_8h)),
                Arc::new(Float64Array::from(apr)),
                Arc::new(Int64Array::from(next_funding)),
            ],
        )
    }

    /// Builds the canonical stream status batch (pre-sized columns).
    pub fn from_stream_status(updates: &[StreamStatusUpdate]) -> Result<Self, CoreError> {
        let n = updates.len();
        let mut key = KeyColumn::new(n, updates.first().map(|u| &u.instrument));
        let mut state = Vec::with_capacity(n);
        let mut silent = Vec::with_capacity(n);
        for u in updates {
            key.push(&u.instrument);
            state.push(u.state.code());
            silent.push(u.silent_for_ms);
        }
        batch(
            stream_status_schema_ref(),
            vec![
                key.finish(),
                Arc::new(UInt8Array::from(state)),
                Arc::new(UInt64Array::from(silent)),
            ],
        )
    }

    /// Number of rows.
    #[must_use]
    pub fn num_rows(&self) -> usize {
        self.0.num_rows()
    }

    /// Borrowed record batch.
    #[must_use]
    pub const fn record_batch(&self) -> &RecordBatch {
        &self.0
    }

    /// Unwraps the record batch.
    #[must_use]
    pub fn into_record_batch(self) -> RecordBatch {
        self.0
    }
}

// Compile-time guard (Rules S3/D4): `AnalyticalBatch` must implement neither
// `Serialize` nor `Deserialize`. If either impl is ever added, the two
// `some_item` paths become ambiguous and compilation fails.
const _: () = {
    trait AmbiguousIfImpl<A> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfImpl<()> for T {}
    struct SerializeMarker;
    impl<T: ?Sized + serde::Serialize> AmbiguousIfImpl<SerializeMarker> for T {}
    struct DeserializeMarker;
    impl<T: for<'de> serde::Deserialize<'de>> AmbiguousIfImpl<DeserializeMarker> for T {}
    let _ = <AnalyticalBatch as AmbiguousIfImpl<_>>::some_item;
};

/// Hive-style partition directory shared by storage and providers:
/// `<root>/asset_class=<CODE>/region=<REGION>/year=<YYYY>`. The region is reduced to
/// `[A-Z0-9_-]` so it can never escape `root`.
#[must_use]
pub fn parquet_partition_path(
    root: &Path,
    asset_class: AssetClass,
    region: &str,
    year: i32,
) -> PathBuf {
    let mut region: String = region
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if region.is_empty() {
        region.push_str("UNKNOWN");
    }
    root.join(format!("asset_class={}", asset_class.code()))
        .join(format!("region={region}"))
        .join(format!("year={year}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use std::path::Component;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    #[test]
    fn asset_classes_are_the_twelve_canonical_codes() {
        let codes: Vec<&str> = AssetClass::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT", "PM", "MAC"]
        );
        assert_eq!("perp".parse::<AssetClass>().unwrap(), AssetClass::Perp);
        assert!("XYZ".parse::<AssetClass>().is_err());
    }

    #[test]
    fn topics_round_trip() {
        for s in [
            "market:quote:BBG000B9XRY4",
            "market:book:BBG000B9XRY4",
            "market:trade:BBG000B9XRY4",
            "macro:pit:FRED:CPIAUCSL",
            "macro:pit:BCB:SGS:432",
            "prediction:book:kalshi:KXFED-25DEC",
            "news:stream:top.global",
            "provider:health:fred",
        ] {
            let topic: DataHubTopic = s.parse().unwrap();
            assert_eq!(topic.to_string(), s);
        }
    }

    #[test]
    fn topics_reject_raw_vendor_symbols_and_garbage() {
        for s in [
            "market:quote:AAPL",
            "market:quote:AAPL US Equity",
            "market:quote:BBG000B9XRY5",
            "market:quote:",
            "macro:pit:",
            "macro:pit:has space",
            "quote:BBG000B9XRY4",
            "unknown:kind:x",
            "news:stream:Upper",
            "provider:health:Bad Id",
            "",
        ] {
            assert!(s.parse::<DataHubTopic>().is_err(), "{s:?} must be rejected");
        }
    }

    #[test]
    fn topic_policy_defaults_and_validation() {
        assert!(TopicPolicy::default().validate().is_ok());
        assert!(TopicPolicy {
            coalesce_window_ms: 0,
            ring_capacity: 0,
            drop_oldest: false,
            freshness: FreshnessPolicy::POLLED,
        }
        .validate()
        .is_err());
    }

    #[test]
    fn ohlcv_schema_is_six_eight_byte_columns() {
        let schema = ohlcv_arrow_schema();
        assert_eq!(schema.fields().len(), 6);
        let names: Vec<&str> = schema.fields().iter().map(|f| f.name().as_str()).collect();
        assert_eq!(
            names,
            ["timestamp_ns", "open", "high", "low", "close", "volume"]
        );
        let widths: Vec<usize> = schema
            .fields()
            .iter()
            .map(|f| f.data_type().primitive_width().unwrap_or(0))
            .collect();
        assert_eq!(widths, vec![8; 6]);
        assert_eq!(widths.iter().sum::<usize>(), 48);
        assert_eq!(schema.field(0).data_type(), &DataType::Int64);
        assert!(schema
            .fields()
            .iter()
            .skip(1)
            .all(|f| f.data_type() == &DataType::Float64));
    }

    #[test]
    fn other_schemas_are_well_formed() {
        let macro_schema = macro_pit_arrow_schema();
        let utc = DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()));
        let expected: Vec<(&str, DataType, bool)> = vec![
            ("series_id", DataType::Utf8, false),
            ("observation_date", DataType::Date32, false),
            ("known_at", utc.clone(), false),
            ("realtime_end", utc, true),
            ("vintage_id", DataType::Utf8, false),
            ("value", DataType::Float64, false),
            ("is_preliminary", DataType::Boolean, false),
            ("source_provider", DataType::Utf8, false),
            ("snapshot_sha256", DataType::FixedSizeBinary(32), true),
        ];
        assert_eq!(macro_schema.fields().len(), 9);
        for (field, (name, ty, nullable)) in macro_schema.fields().iter().zip(expected) {
            assert_eq!(field.name(), name);
            assert_eq!(field.data_type(), &ty, "{name}");
            assert_eq!(field.is_nullable(), nullable, "{name}");
        }
        assert_eq!(quote_snapshot_arrow_schema().fields().len(), 8);
        assert_eq!(orderbook_delta_arrow_schema().fields().len(), 6);
    }

    #[test]
    fn record_batch_matches_schema_and_rows() {
        let bars: Vec<RawOhlcvBar> = (0..5)
            .map(|i| RawOhlcvBar {
                timestamp_ns: i,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 10.0,
            })
            .collect();
        let batch = AnalyticalBatch::from_ohlcv(&bars).unwrap();
        assert_eq!(batch.num_rows(), 5);
        assert_eq!(
            batch.record_batch().schema().as_ref(),
            &ohlcv_arrow_schema()
        );
        assert_eq!(AnalyticalBatch::from_ohlcv(&[]).unwrap().num_rows(), 0);
        let col = batch
            .record_batch()
            .column(4)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert_eq!(col.value(2), 1.5);
        assert_eq!(batch.into_record_batch().num_columns(), 6);
    }

    #[test]
    fn partition_path_is_hive_style_and_sanitized() {
        let p = parquet_partition_path(Path::new("data"), AssetClass::Eq, "br", 2024);
        assert_eq!(
            p,
            Path::new("data")
                .join("asset_class=EQ")
                .join("region=BR")
                .join("year=2024")
        );
        let evil = parquet_partition_path(Path::new("data"), AssetClass::Mac, "../..", 1999);
        assert_eq!(
            evil,
            Path::new("data")
                .join("asset_class=MAC")
                .join("region=UNKNOWN")
                .join("year=1999")
        );
    }

    // Acceptance 7 (static assertion): `AnalyticalBatch: !Serialize`. A positive twin
    // proves the trick detects `Serialize` on a type that has it.
    #[test]
    fn analytical_batch_is_not_serializable_by_construction() {
        trait AmbiguousIfSerialize<A> {
            fn some_item() {}
        }
        impl<T: ?Sized> AmbiguousIfSerialize<()> for T {}
        struct Marker;
        impl<T: ?Sized + serde::Serialize> AmbiguousIfSerialize<Marker> for T {}
        // Compiles only because `AnalyticalBatch` has no Serialize impl.
        let _ = <AnalyticalBatch as AmbiguousIfSerialize<_>>::some_item;
    }

    fn figi() -> Figi {
        Figi::parse("BBG000B9XRY4").unwrap()
    }

    fn other_figi() -> Figi {
        Figi::parse("BBG000BLNNH6").unwrap()
    }

    fn vkey(s: &str) -> VenueInstrumentKey {
        s.parse().unwrap()
    }

    fn columns(schema: &Schema) -> Vec<(String, DataType, bool)> {
        schema
            .fields()
            .iter()
            .map(|f| (f.name().clone(), f.data_type().clone(), f.is_nullable()))
            .collect()
    }

    fn cols(spec: &[(&str, DataType, bool)]) -> Vec<(String, DataType, bool)> {
        spec.iter()
            .map(|(n, t, null)| ((*n).to_owned(), t.clone(), *null))
            .collect()
    }

    #[test]
    fn venue_keys_validate_and_round_trip() {
        assert!(VenueSymbol::new("BTCUSDT").is_ok());
        assert!(VenueSymbol::new("xyz:TSLA").is_ok());
        assert!(VenueSymbol::new("a.b_c:d@e/f-1").is_ok());
        assert_eq!(VenueSymbol::new("kPEPE").unwrap().as_str(), "kPEPE");
        assert!(VenueSymbol::new("x".repeat(128)).is_ok());
        for bad in [
            String::new(),
            "x".repeat(129),
            "BTC USDT".into(),
            "BTC\tUSDT".into(),
            "BTC#".into(),
            "é".into(),
        ] {
            assert!(
                matches!(
                    VenueSymbol::new(bad.clone()),
                    Err(CoreError::InvalidIdentifier {
                        kind: "VenueSymbol",
                        ..
                    })
                ),
                "{bad:?}"
            );
        }

        let key = vkey("hyperliquid:xyz:TSLA");
        assert_eq!(key.venue.as_str(), "hyperliquid");
        assert_eq!(key.symbol.as_str(), "xyz:TSLA");
        assert_eq!(key.to_string(), "hyperliquid:xyz:TSLA");
        assert_eq!(
            VenueInstrumentKey::new(
                ProviderId::new("binance").unwrap(),
                VenueSymbol::new("BTCUSDT").unwrap()
            )
            .to_string(),
            "binance:BTCUSDT"
        );
        for bad in [
            "BTCUSDT",
            "Binance:BTCUSDT",
            "binance:",
            ":BTCUSDT",
            "binance:BTC USDT",
        ] {
            assert!(bad.parse::<VenueInstrumentKey>().is_err(), "{bad:?}");
        }

        let figi_key: InstrumentKey = "BBG000B9XRY4".parse().unwrap();
        assert_eq!(figi_key, InstrumentKey::Figi(figi()));
        assert_eq!(figi_key.to_string(), "BBG000B9XRY4");
        let venue_key: InstrumentKey = "polymarket:7132".parse().unwrap();
        assert_eq!(venue_key, InstrumentKey::Venue(vkey("polymarket:7132")));
        assert_eq!(venue_key.to_string(), "polymarket:7132");
        assert_eq!(InstrumentKey::from(figi()), figi_key);
        assert_eq!(InstrumentKey::from(vkey("polymarket:7132")), venue_key);
        for bad in ["AAPL", "BBG000B9XRY5", "", "kalshi:", "Kalshi:X"] {
            assert!(bad.parse::<InstrumentKey>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn venue_topics_round_trip_and_map_asset_classes() {
        for s in [
            "prediction:book:kalshi:KXFED-25DEC",
            "prediction:trade:polymarket:7132",
            "perp:book:binance:BTCUSDT",
            "perp:trade:binance:1000PEPEUSDT",
            "perp:stats:hyperliquid:kPEPE",
            "perp:book:hyperliquid:xyz:TSLA",
        ] {
            let topic: DataHubTopic = s.parse().unwrap();
            assert_eq!(topic.to_string(), s);
        }
        let topic: DataHubTopic = "perp:book:hyperliquid:xyz:TSLA".parse().unwrap();
        let DataHubTopic::PerpBook(key) = topic else {
            panic!("expected PerpBook, got {topic:?}");
        };
        assert_eq!(key.symbol.as_str(), "xyz:TSLA");

        let cases = [
            ("perp:book:binance:BTCUSDT", Some(AssetClass::Perp)),
            ("perp:trade:binance:BTCUSDT", Some(AssetClass::Perp)),
            ("perp:stats:binance:BTCUSDT", Some(AssetClass::Perp)),
            ("prediction:book:kalshi:X", Some(AssetClass::Pm)),
            ("prediction:trade:kalshi:X", Some(AssetClass::Pm)),
            ("market:quote:BBG000B9XRY4", None),
            ("market:book:BBG000B9XRY4", None),
            ("market:trade:BBG000B9XRY4", None),
            ("macro:pit:FRED:CPIAUCSL", None),
            ("news:stream:top.global", None),
            ("provider:health:fred", None),
        ];
        for (s, class) in cases {
            assert_eq!(
                s.parse::<DataHubTopic>().unwrap().asset_class(),
                class,
                "{s}"
            );
        }
    }

    #[test]
    fn venue_topics_reject_raw_or_malformed_keys() {
        let long = format!("perp:book:binance:{}", "X".repeat(129));
        for s in [
            "prediction:book:KXFED-25DEC",
            "perp:book:BTCUSDT",
            "perp:book:Binance:BTCUSDT",
            "perp:book:binance:BTC USDT",
            "perp:book:binance:",
            "market:quote:binance:BTCUSDT",
            "perp:quote:binance:BTCUSDT",
            long.as_str(),
        ] {
            assert!(
                matches!(s.parse::<DataHubTopic>(), Err(CoreError::InvalidTopic(_))),
                "{s:?} must be rejected"
            );
        }
    }

    fn all_topics() -> Vec<DataHubTopic> {
        [
            "market:quote:BBG000B9XRY4",
            "market:book:BBG000B9XRY4",
            "market:trade:BBG000B9XRY4",
            "macro:pit:FRED:CPIAUCSL",
            "prediction:book:kalshi:KXFED-25DEC",
            "prediction:trade:kalshi:KXFED-25DEC",
            "perp:book:binance:BTCUSDT",
            "perp:trade:binance:BTCUSDT",
            "perp:stats:binance:BTCUSDT",
            "news:stream:top.global",
            "provider:health:fred",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect()
    }

    #[test]
    fn topic_policy_table_matches_the_spec() {
        let topics = all_topics();
        assert_eq!(topics.len(), 11);
        let expected: [(u16, usize, bool, FreshnessPolicy); 11] = [
            (16, 1024, true, FreshnessPolicy::STREAMING),
            (16, 4096, false, FreshnessPolicy::STREAMING),
            (16, 1024, true, FreshnessPolicy::STREAMING),
            (0, 64, true, FreshnessPolicy::END_OF_DAY),
            (16, 4096, false, FreshnessPolicy::STREAMING),
            (16, 1024, true, FreshnessPolicy::STREAMING),
            (16, 4096, false, FreshnessPolicy::STREAMING),
            (16, 1024, true, FreshnessPolicy::STREAMING),
            (16, 256, true, FreshnessPolicy::STREAMING),
            (0, 256, true, FreshnessPolicy::POLLED),
            (0, 16, true, FreshnessPolicy::POLLED),
        ];
        for (topic, (coalesce, ring, drop_oldest, freshness)) in topics.iter().zip(expected) {
            let policy = TopicPolicy::for_topic(topic);
            assert_eq!(
                policy,
                TopicPolicy {
                    coalesce_window_ms: coalesce,
                    ring_capacity: ring,
                    drop_oldest,
                    freshness,
                },
                "{topic}"
            );
            assert!(policy.validate().is_ok(), "{topic}");
        }
        assert_eq!(
            TopicPolicy::default(),
            TopicPolicy::for_topic(&DataHubTopic::MarketQuote(figi()))
        );
        let bad_freshness = TopicPolicy {
            freshness: FreshnessPolicy {
                live_max: Duration::ZERO,
                ..FreshnessPolicy::STREAMING
            },
            ..TopicPolicy::default()
        };
        assert!(matches!(
            bad_freshness.validate(),
            Err(CoreError::InvalidTopicPolicy(_))
        ));
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Quote,
        BookDelta,
        BookSnapshot,
        Trade,
        PerpStats,
        Status,
    }

    const KINDS: [Kind; 6] = [
        Kind::Quote,
        Kind::BookDelta,
        Kind::BookSnapshot,
        Kind::Trade,
        Kind::PerpStats,
        Kind::Status,
    ];

    fn level(price: f64, size: f64) -> BookLevel {
        BookLevel { price, size }
    }

    /// A payload of `kind` keyed on `key` (Quote / PerpStats fall back to a fixed key
    /// of their own type when `key` has the other type).
    fn payload(kind: Kind, key: &InstrumentKey) -> MarketTickPayload {
        let venue = match key {
            InstrumentKey::Venue(v) => v.clone(),
            InstrumentKey::Figi(_) => vkey("binance:BTCUSDT"),
        };
        let quote_figi = match key {
            InstrumentKey::Figi(f) => f.clone(),
            InstrumentKey::Venue(_) => figi(),
        };
        match kind {
            Kind::Quote => MarketTickPayload::Quote(QuoteSnapshot {
                figi: quote_figi,
                timestamp_ns: 1,
                bid: 0.4,
                ask: 0.6,
                last: 0.5,
                bid_size: 1.0,
                ask_size: 1.0,
                volume: 10.0,
            }),
            Kind::BookDelta => MarketTickPayload::BookDelta(OrderBookDelta {
                instrument: key.clone(),
                timestamp_ns: 1,
                sequence: 7,
                side: BookSide::Bid,
                price: 0.5,
                size: 0.0,
            }),
            Kind::BookSnapshot => MarketTickPayload::BookSnapshot(OrderBookSnapshot {
                instrument: key.clone(),
                timestamp_ns: 1,
                sequence: 7,
                bids: vec![level(0.5, 1.0), level(0.4, 2.0)],
                asks: vec![level(0.6, 1.0), level(0.7, 2.0)],
            }),
            Kind::Trade => MarketTickPayload::Trade(TradeTick {
                instrument: key.clone(),
                timestamp_ns: 1,
                price: 0.5,
                size: 3.0,
                aggressor: TradeSide::Buy,
                is_liquidation: false,
                trade_id: Some("t-1".into()),
            }),
            Kind::PerpStats => MarketTickPayload::PerpStats(PerpStatsUpdate {
                instrument: venue,
                timestamp_ns: 1,
                mark_price: Some(100.0),
                index_price: None,
                open_interest_base: Some(5.0),
                funding: Some(FundingRate::normalize(0.0001, 28_800, Some(2)).unwrap()),
            }),
            Kind::Status => MarketTickPayload::Status(StreamStatusUpdate {
                instrument: key.clone(),
                state: StreamState::Live,
                silent_for_ms: 0,
            }),
        }
    }

    fn envelope(topic: DataHubTopic, payload: MarketTickPayload) -> MarketTickEnvelope {
        MarketTickEnvelope {
            topic,
            sequence: 1,
            received_at_ns: 2,
            freshness: FreshnessBadge::Live,
            source_provider: ProviderId::new("binance").unwrap(),
            payload,
        }
    }

    fn topic_key(topic: &DataHubTopic) -> InstrumentKey {
        match topic {
            DataHubTopic::MarketQuote(f)
            | DataHubTopic::MarketBook(f)
            | DataHubTopic::MarketTrade(f) => InstrumentKey::Figi(f.clone()),
            DataHubTopic::PredictionBook(k)
            | DataHubTopic::PredictionTrade(k)
            | DataHubTopic::PerpBook(k)
            | DataHubTopic::PerpTrade(k)
            | DataHubTopic::PerpStats(k) => InstrumentKey::Venue(k.clone()),
            DataHubTopic::MacroPit(_)
            | DataHubTopic::NewsStream(_)
            | DataHubTopic::ProviderHealth(_) => InstrumentKey::Figi(figi()),
        }
    }

    fn accepted(topic: &DataHubTopic) -> &'static [Kind] {
        match topic {
            DataHubTopic::MarketQuote(_) => &[Kind::Quote, Kind::Status],
            DataHubTopic::MarketBook(_)
            | DataHubTopic::PredictionBook(_)
            | DataHubTopic::PerpBook(_) => &[Kind::BookDelta, Kind::BookSnapshot, Kind::Status],
            DataHubTopic::MarketTrade(_)
            | DataHubTopic::PredictionTrade(_)
            | DataHubTopic::PerpTrade(_) => &[Kind::Trade, Kind::Status],
            DataHubTopic::PerpStats(_) => &[Kind::PerpStats, Kind::Status],
            DataHubTopic::MacroPit(_)
            | DataHubTopic::NewsStream(_)
            | DataHubTopic::ProviderHealth(_) => &[],
        }
    }

    #[test]
    fn envelope_validation_matrix_is_exact() {
        let mut accepted_count = 0;
        for topic in all_topics() {
            let key = topic_key(&topic);
            for kind in KINDS {
                let env = envelope(topic.clone(), payload(kind, &key));
                if accepted(&topic).contains(&kind) {
                    assert_eq!(env.validate(), Ok(()), "{topic} x {kind:?}");
                    accepted_count += 1;
                } else {
                    assert_eq!(
                        env.validate(),
                        Err(CoreError::InvalidTopic(topic.to_string())),
                        "{topic} x {kind:?}"
                    );
                }
            }
        }
        assert_eq!(accepted_count, 19);
    }

    #[test]
    fn envelope_key_mismatch_is_invalid_topic() {
        for topic in all_topics() {
            let wrong = match topic_key(&topic) {
                InstrumentKey::Figi(_) => InstrumentKey::Figi(other_figi()),
                InstrumentKey::Venue(_) => InstrumentKey::Venue(vkey("binance:ETHUSDT")),
            };
            for kind in accepted(&topic) {
                let mut p = payload(*kind, &wrong);
                if let MarketTickPayload::PerpStats(stats) = &mut p {
                    stats.instrument = vkey("binance:ETHUSDT");
                }
                assert_eq!(
                    envelope(topic.clone(), p).validate(),
                    Err(CoreError::InvalidTopic(topic.to_string())),
                    "{topic} x {kind:?}"
                );
            }
            // A FIGI-keyed payload never satisfies a venue topic, and vice versa.
            let swapped = match topic_key(&topic) {
                InstrumentKey::Figi(_) => InstrumentKey::Venue(vkey("binance:BTCUSDT")),
                InstrumentKey::Venue(_) => InstrumentKey::Figi(figi()),
            };
            assert!(matches!(
                envelope(topic.clone(), payload(Kind::Status, &swapped)).validate(),
                Err(CoreError::InvalidTopic(_))
            ));
        }
    }

    fn invalid_payload(env: &MarketTickEnvelope) -> String {
        match env.validate() {
            Err(CoreError::InvalidPayload(reason)) => reason,
            other => panic!("expected InvalidPayload, got {other:?}"),
        }
    }

    fn trade_env(topic: &DataHubTopic, price: f64, size: f64) -> MarketTickEnvelope {
        let mut p = payload(Kind::Trade, &topic_key(topic));
        if let MarketTickPayload::Trade(t) = &mut p {
            t.price = price;
            t.size = size;
        }
        envelope(topic.clone(), p)
    }

    fn snapshot_env(
        topic: &DataHubTopic,
        bids: &[(f64, f64)],
        asks: &[(f64, f64)],
    ) -> MarketTickEnvelope {
        let to_level = |&(price, size): &(f64, f64)| level(price, size);
        envelope(
            topic.clone(),
            MarketTickPayload::BookSnapshot(OrderBookSnapshot {
                instrument: topic_key(topic),
                timestamp_ns: 1,
                sequence: 0,
                bids: bids.iter().map(to_level).collect(),
                asks: asks.iter().map(to_level).collect(),
            }),
        )
    }

    fn delta_env(topic: &DataHubTopic, price: f64, size: f64) -> MarketTickEnvelope {
        envelope(
            topic.clone(),
            MarketTickPayload::BookDelta(OrderBookDelta {
                instrument: topic_key(topic),
                timestamp_ns: 1,
                sequence: 1,
                side: BookSide::Ask,
                price,
                size,
            }),
        )
    }

    #[test]
    fn envelope_value_checks_on_trades_and_deltas() {
        let perp: DataHubTopic = "perp:trade:binance:BTCUSDT".parse().unwrap();
        let pm: DataHubTopic = "prediction:trade:kalshi:KXFED-25DEC".parse().unwrap();
        assert_eq!(trade_env(&perp, 65_000.5, 0.0).validate(), Ok(()));
        assert!(invalid_payload(&trade_env(&perp, f64::NAN, 1.0)).contains("trade.price"));
        assert!(invalid_payload(&trade_env(&perp, f64::INFINITY, 1.0)).contains("trade.price"));
        assert!(invalid_payload(&trade_env(&perp, 1.0, -1.0)).contains("trade.size"));
        assert!(invalid_payload(&trade_env(&perp, 1.0, f64::NAN)).contains("trade.size"));
        assert!(invalid_payload(&trade_env(&pm, 1.5, 1.0)).contains("trade.price"));
        assert!(invalid_payload(&trade_env(&pm, -0.1, 1.0)).contains("trade.price"));
        assert_eq!(trade_env(&pm, 1.0, 1.0).validate(), Ok(()));
        assert_eq!(trade_env(&pm, 0.0, 1.0).validate(), Ok(()));
        // The reason names the field, never the value.
        assert!(!invalid_payload(&trade_env(&perp, 1.0, -123.0)).contains("123"));

        let book: DataHubTopic = "perp:book:binance:BTCUSDT".parse().unwrap();
        let pm_book: DataHubTopic = "prediction:book:kalshi:KXFED-25DEC".parse().unwrap();
        assert_eq!(delta_env(&book, 100.0, 0.0).validate(), Ok(()));
        assert!(invalid_payload(&delta_env(&book, 100.0, -0.5)).contains("book_delta.size"));
        assert!(invalid_payload(&delta_env(&book, f64::NAN, 1.0)).contains("book_delta.price"));
        assert!(invalid_payload(&delta_env(&pm_book, 2.0, 1.0)).contains("book_delta.price"));
    }

    #[test]
    fn envelope_value_checks_on_snapshots() {
        let book: DataHubTopic = "perp:book:binance:BTCUSDT".parse().unwrap();
        let pm_book: DataHubTopic = "prediction:book:kalshi:KXFED-25DEC".parse().unwrap();
        assert_eq!(
            snapshot_env(&book, &[(101.0, 1.0), (100.0, 1.0)], &[(102.0, 1.0)]).validate(),
            Ok(())
        );
        assert_eq!(snapshot_env(&book, &[], &[]).validate(), Ok(()));
        let reason = |bids: &[(f64, f64)], asks: &[(f64, f64)]| {
            invalid_payload(&snapshot_env(&book, bids, asks))
        };
        assert!(reason(&[(100.0, 1.0), (101.0, 1.0)], &[]).contains("bids must be strictly"));
        assert!(reason(&[(100.0, 1.0), (100.0, 1.0)], &[]).contains("bids must be strictly"));
        assert!(reason(&[], &[(102.0, 1.0), (101.0, 1.0)]).contains("asks must be strictly"));
        assert!(reason(&[(100.0, 0.0)], &[]).contains("bids.size"));
        assert!(reason(&[], &[(100.0, -1.0)]).contains("asks.size"));
        assert!(reason(&[], &[(f64::NAN, 1.0)]).contains("asks.price"));
        assert!(invalid_payload(&snapshot_env(&pm_book, &[(1.2, 1.0)], &[])).contains("bids.price"));
        assert_eq!(
            snapshot_env(&pm_book, &[(0.4, 1.0)], &[(0.6, 1.0)]).validate(),
            Ok(())
        );
    }

    #[test]
    fn envelope_value_checks_on_stats_and_quotes() {
        let stats: DataHubTopic = "perp:stats:binance:BTCUSDT".parse().unwrap();
        let mut p = payload(Kind::PerpStats, &topic_key(&stats));
        if let MarketTickPayload::PerpStats(s) = &mut p {
            s.index_price = Some(f64::NAN);
        }
        assert!(invalid_payload(&envelope(stats.clone(), p)).contains("index_price"));
        let mut p = payload(Kind::PerpStats, &topic_key(&stats));
        if let MarketTickPayload::PerpStats(s) = &mut p {
            if let Some(f) = &mut s.funding {
                f.apr = f64::INFINITY;
            }
        }
        assert!(invalid_payload(&envelope(stats, p)).contains("funding.apr"));

        let quote: DataHubTopic = "market:quote:BBG000B9XRY4".parse().unwrap();
        let mut p = payload(Kind::Quote, &topic_key(&quote));
        if let MarketTickPayload::Quote(q) = &mut p {
            q.last = f64::NEG_INFINITY;
        }
        assert!(invalid_payload(&envelope(quote, p)).contains("quote.last"));
    }

    #[test]
    fn funding_rate_normalization() {
        let eight_hourly = FundingRate::normalize(0.0001, 28_800, None).unwrap();
        assert_eq!(eight_hourly.rate_8h, 0.0001);
        assert!((eight_hourly.apr - 0.1095).abs() < 1e-12);
        assert_eq!(eight_hourly.interval_secs, 28_800);
        assert_eq!(eight_hourly.next_funding_ns, None);

        let hourly = FundingRate::normalize(0.000_012_5, 3_600, Some(42)).unwrap();
        assert!((hourly.rate_8h - eight_hourly.rate_8h).abs() < 1e-12);
        assert!((hourly.apr - eight_hourly.apr).abs() < 1e-12);
        assert_eq!(hourly.next_funding_ns, Some(42));

        for (raw, interval) in [
            (0.0001, 0),
            (f64::NAN, 3_600),
            (f64::INFINITY, 3_600),
            (f64::NEG_INFINITY, 3_600),
            (f64::MAX, 1),
        ] {
            assert!(
                matches!(
                    FundingRate::normalize(raw, interval, None),
                    Err(CoreError::InvalidPayload(_))
                ),
                "{raw} / {interval}"
            );
        }
    }

    #[test]
    fn code_tables() {
        assert_eq!((BookSide::Bid.code(), BookSide::Ask.code()), (0, 1));
        assert_eq!(
            [TradeSide::Buy, TradeSide::Sell, TradeSide::Unknown].map(TradeSide::code),
            [0, 1, 2]
        );
        assert_eq!(
            [
                StreamState::Live,
                StreamState::Stale,
                StreamState::Resyncing,
                StreamState::Closed
            ]
            .map(StreamState::code),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn datahub_frame_schemas_are_exact() {
        use DataType::{Boolean, Float64, Int64, UInt16, UInt32, UInt64, UInt8, Utf8};
        assert_eq!(
            columns(&orderbook_delta_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("sequence", UInt64, false),
                ("side", UInt8, false),
                ("price", Float64, false),
                ("size", Float64, false),
            ])
        );
        assert_eq!(
            columns(&orderbook_snapshot_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("sequence", UInt64, false),
                ("side", UInt8, false),
                ("level", UInt16, false),
                ("price", Float64, false),
                ("size", Float64, false),
            ])
        );
        assert_eq!(
            columns(&trade_tick_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("price", Float64, false),
                ("size", Float64, false),
                ("aggressor", UInt8, false),
                ("is_liquidation", Boolean, false),
                ("trade_id", Utf8, true),
            ])
        );
        assert_eq!(
            columns(&perp_stats_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("mark_price", Float64, true),
                ("index_price", Float64, true),
                ("open_interest_base", Float64, true),
                ("funding_raw_rate", Float64, true),
                ("funding_interval_secs", UInt32, true),
                ("funding_rate_8h", Float64, true),
                ("funding_apr", Float64, true),
                ("next_funding_ns", Int64, true),
            ])
        );
        assert_eq!(
            columns(&stream_status_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("state", UInt8, false),
                ("silent_for_ms", UInt64, false),
            ])
        );
    }

    #[test]
    fn recorder_segment_schemas_are_frozen() {
        use DataType::{Boolean, Float64, Int64, UInt16, UInt32, UInt64, UInt8, Utf8};
        assert_eq!(
            columns(&stream_book_snapshot_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("received_at_ns", Int64, false),
                ("snapshot_id", UInt64, false),
                ("sequence", UInt64, false),
                ("side", UInt8, false),
                ("level", UInt16, false),
                ("price", Float64, false),
                ("size", Float64, false),
            ])
        );
        assert_eq!(
            columns(&stream_book_delta_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("received_at_ns", Int64, false),
                ("snapshot_id", UInt64, false),
                ("sequence", UInt64, false),
                ("side", UInt8, false),
                ("price", Float64, false),
                ("size", Float64, false),
            ])
        );
        assert_eq!(
            columns(&stream_trade_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("received_at_ns", Int64, false),
                ("price", Float64, false),
                ("size", Float64, false),
                ("aggressor", UInt8, false),
                ("is_liquidation", Boolean, false),
                ("trade_id", Utf8, true),
            ])
        );
        assert_eq!(
            columns(&stream_perp_stats_arrow_schema()),
            cols(&[
                ("instrument_key", Utf8, false),
                ("timestamp_ns", Int64, false),
                ("received_at_ns", Int64, false),
                ("mark_price", Float64, true),
                ("index_price", Float64, true),
                ("open_interest_base", Float64, true),
                ("funding_raw_rate", Float64, true),
                ("funding_interval_secs", UInt32, true),
                ("funding_rate_8h", Float64, true),
                ("funding_apr", Float64, true),
                ("next_funding_ns", Int64, true),
            ])
        );
    }

    #[test]
    fn stream_schemas_derive_from_datahub_schemas() {
        let strip = |schema: Schema, drop: &[&str]| -> Schema {
            Schema::new(
                schema
                    .fields()
                    .iter()
                    .filter(|f| !drop.contains(&f.name().as_str()))
                    .map(|f| f.as_ref().clone())
                    .collect::<Vec<Field>>(),
            )
        };
        let book_extra: &[&str] = &["received_at_ns", "snapshot_id"];
        let extra: &[&str] = &["received_at_ns"];
        let pairs = [
            (
                StreamDataset::BookSnapshots,
                orderbook_snapshot_arrow_schema(),
                book_extra,
            ),
            (
                StreamDataset::BookDeltas,
                orderbook_delta_arrow_schema(),
                book_extra,
            ),
            (StreamDataset::Trades, trade_tick_arrow_schema(), extra),
            (StreamDataset::PerpStats, perp_stats_arrow_schema(), extra),
        ];
        for (dataset, datahub, drop) in pairs {
            assert_eq!(strip(dataset.arrow_schema(), drop), datahub, "{dataset:?}");
        }
        assert_eq!(
            StreamDataset::ALL.map(StreamDataset::dir_name),
            [
                "stream_book_snapshots",
                "stream_book_deltas",
                "stream_trades",
                "stream_perp_stats"
            ]
        );
        assert_eq!(
            StreamDataset::BookSnapshots.arrow_schema(),
            stream_book_snapshot_arrow_schema()
        );
        assert_eq!(
            StreamDataset::BookDeltas.arrow_schema(),
            stream_book_delta_arrow_schema()
        );
        assert_eq!(
            StreamDataset::Trades.arrow_schema(),
            stream_trade_arrow_schema()
        );
        assert_eq!(
            StreamDataset::PerpStats.arrow_schema(),
            stream_perp_stats_arrow_schema()
        );
    }

    fn utf8_column(batch: &AnalyticalBatch, index: usize) -> Vec<Option<String>> {
        let array = batch
            .record_batch()
            .column(index)
            .as_any()
            .downcast_ref::<arrow_array::StringArray>()
            .unwrap();
        (0..array.len())
            .map(|i| array.is_valid(i).then(|| array.value(i).to_owned()))
            .collect()
    }

    fn owned(values: &[&str]) -> Vec<Option<String>> {
        values.iter().map(|s| Some((*s).to_owned())).collect()
    }

    #[test]
    fn quote_and_delta_builders_emit_their_canonical_schemas() {
        let quotes = [QuoteSnapshot {
            figi: figi(),
            timestamp_ns: 1,
            bid: 1.0,
            ask: 2.0,
            last: 1.5,
            bid_size: 3.0,
            ask_size: 4.0,
            volume: 5.0,
        }];
        let b = AnalyticalBatch::from_quotes(&quotes).unwrap();
        assert_eq!(
            b.record_batch().schema().as_ref(),
            &quote_snapshot_arrow_schema()
        );
        assert_eq!(utf8_column(&b, 0), owned(&["BBG000B9XRY4"]));

        let btc = InstrumentKey::Venue(vkey("binance:BTCUSDT"));
        let eth = InstrumentKey::Venue(vkey("binance:ETHUSDT"));
        let deltas: Vec<OrderBookDelta> = [&btc, &btc, &eth, &btc]
            .iter()
            .zip(0_u8..)
            .map(|(k, i)| OrderBookDelta {
                instrument: (*k).clone(),
                timestamp_ns: i64::from(i),
                sequence: u64::from(i),
                side: if i % 2 == 0 {
                    BookSide::Bid
                } else {
                    BookSide::Ask
                },
                price: 100.0,
                size: 1.0,
            })
            .collect();
        let b = AnalyticalBatch::from_book_deltas(&deltas).unwrap();
        assert_eq!(
            b.record_batch().schema().as_ref(),
            &orderbook_delta_arrow_schema()
        );
        assert_eq!(
            utf8_column(&b, 0),
            owned(&[
                "binance:BTCUSDT",
                "binance:BTCUSDT",
                "binance:ETHUSDT",
                "binance:BTCUSDT"
            ])
        );
        let sides = b
            .record_batch()
            .column(3)
            .as_any()
            .downcast_ref::<UInt8Array>()
            .unwrap();
        assert_eq!(sides.values().to_vec(), vec![0, 1, 0, 1]);
    }

    #[test]
    fn snapshot_builder_orders_bids_then_asks() {
        let snapshot = OrderBookSnapshot {
            instrument: InstrumentKey::Venue(vkey("binance:BTCUSDT")),
            timestamp_ns: 9,
            sequence: 3,
            bids: vec![level(101.0, 1.0), level(100.0, 2.0)],
            asks: vec![level(102.0, 3.0)],
        };
        let b = AnalyticalBatch::from_book_snapshot(&snapshot).unwrap();
        assert_eq!(
            b.record_batch().schema().as_ref(),
            &orderbook_snapshot_arrow_schema()
        );
        assert_eq!(b.num_rows(), 3);
        let rb = b.record_batch();
        let side = rb.column(3).as_any().downcast_ref::<UInt8Array>().unwrap();
        let lvl = rb.column(4).as_any().downcast_ref::<UInt16Array>().unwrap();
        let price = rb
            .column(5)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert_eq!(side.values().to_vec(), vec![0, 0, 1]);
        assert_eq!(lvl.values().to_vec(), vec![0, 1, 0]);
        assert_eq!(price.values().to_vec(), vec![101.0, 100.0, 102.0]);
        assert_eq!(utf8_column(&b, 0), owned(&["binance:BTCUSDT"; 3]));
    }

    #[test]
    fn trade_stats_and_status_builders_emit_their_canonical_schemas() {
        let btc = InstrumentKey::Venue(vkey("binance:BTCUSDT"));
        let trades = [
            TradeTick {
                instrument: btc.clone(),
                timestamp_ns: 1,
                price: 1.0,
                size: 2.0,
                aggressor: TradeSide::Sell,
                is_liquidation: true,
                trade_id: Some("abc".into()),
            },
            TradeTick {
                instrument: btc,
                timestamp_ns: 2,
                price: 1.0,
                size: 2.0,
                aggressor: TradeSide::Unknown,
                is_liquidation: false,
                trade_id: None,
            },
        ];
        let b = AnalyticalBatch::from_trades(&trades).unwrap();
        assert_eq!(
            b.record_batch().schema().as_ref(),
            &trade_tick_arrow_schema()
        );
        assert_eq!(utf8_column(&b, 6), vec![Some("abc".to_owned()), None]);

        let stats = [
            PerpStatsUpdate {
                instrument: vkey("hyperliquid:xyz:TSLA"),
                timestamp_ns: 1,
                mark_price: Some(1.0),
                index_price: None,
                open_interest_base: Some(2.0),
                funding: Some(FundingRate::normalize(0.0001, 3_600, Some(77)).unwrap()),
            },
            PerpStatsUpdate {
                instrument: vkey("hyperliquid:xyz:TSLA"),
                timestamp_ns: 2,
                mark_price: None,
                index_price: None,
                open_interest_base: None,
                funding: None,
            },
        ];
        let b = AnalyticalBatch::from_perp_stats(&stats).unwrap();
        assert_eq!(
            b.record_batch().schema().as_ref(),
            &perp_stats_arrow_schema()
        );
        assert_eq!(utf8_column(&b, 0), owned(&["hyperliquid:xyz:TSLA"; 2]));
        let next = b
            .record_batch()
            .column(9)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        assert_eq!((next.value(0), next.is_null(1)), (77, true));

        let status = [StreamStatusUpdate {
            instrument: InstrumentKey::Figi(figi()),
            state: StreamState::Resyncing,
            silent_for_ms: 31_000,
        }];
        let b = AnalyticalBatch::from_stream_status(&status).unwrap();
        assert_eq!(
            b.record_batch().schema().as_ref(),
            &stream_status_arrow_schema()
        );
        assert_eq!(utf8_column(&b, 0), owned(&["BBG000B9XRY4"]));

        // Empty inputs still produce the canonical schemas.
        assert_eq!(AnalyticalBatch::from_trades(&[]).unwrap().num_rows(), 0);
        assert_eq!(
            AnalyticalBatch::from_perp_stats(&[])
                .unwrap()
                .record_batch()
                .schema()
                .as_ref(),
            &perp_stats_arrow_schema()
        );
    }

    #[test]
    fn snapshot_builder_rejects_more_than_65535_levels_per_side() {
        let mut snapshot = OrderBookSnapshot {
            instrument: InstrumentKey::Venue(vkey("binance:BTCUSDT")),
            timestamp_ns: 0,
            sequence: 0,
            bids: vec![level(1.0, 1.0); 65_535],
            asks: Vec::new(),
        };
        let b = AnalyticalBatch::from_book_snapshot(&snapshot).unwrap();
        let levels = b
            .record_batch()
            .column(4)
            .as_any()
            .downcast_ref::<UInt16Array>()
            .unwrap();
        assert_eq!(levels.value(65_534), 65_534);
        snapshot.bids.push(level(1.0, 1.0));
        assert!(matches!(
            AnalyticalBatch::from_book_snapshot(&snapshot),
            Err(CoreError::InvalidPayload(_))
        ));
    }

    #[test]
    fn ohlcv_round_trip_is_bit_exact() {
        let special = [0.0, -0.0, f64::MIN_POSITIVE, f64::MAX, f64::NAN, 1.0 / 3.0];
        let bars: Vec<RawOhlcvBar> = (0_usize..64)
            .zip(i64::MIN..)
            .map(|(i, ts)| RawOhlcvBar {
                timestamp_ns: ts,
                open: special[i % 6],
                high: special[(i + 1) % 6],
                low: special[(i + 2) % 6],
                close: special[(i + 3) % 6],
                volume: special[(i + 4) % 6],
            })
            .collect();
        let back = AnalyticalBatch::from_ohlcv(&bars)
            .unwrap()
            .to_ohlcv_bars()
            .unwrap();
        let bits = |b: &RawOhlcvBar| {
            (
                b.timestamp_ns,
                b.open.to_bits(),
                b.high.to_bits(),
                b.low.to_bits(),
                b.close.to_bits(),
                b.volume.to_bits(),
            )
        };
        assert_eq!(
            back.iter().map(bits).collect::<Vec<_>>(),
            bars.iter().map(bits).collect::<Vec<_>>()
        );
        assert!(AnalyticalBatch::from_ohlcv(&[])
            .unwrap()
            .to_ohlcv_bars()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn to_ohlcv_bars_rejects_wrong_schemas_and_nulls() {
        let quotes = AnalyticalBatch::from_quotes(&[]).unwrap();
        assert!(matches!(quotes.to_ohlcv_bars(), Err(CoreError::Arrow(_))));

        // Same names and types, but nullable fields holding a null.
        let nullable = Schema::new(
            ohlcv_arrow_schema()
                .fields()
                .iter()
                .map(|f| f.as_ref().clone().with_nullable(true))
                .collect::<Vec<Field>>(),
        );
        let mut columns: Vec<ArrayRef> = vec![Arc::new(Int64Array::from(vec![1_i64, 2]))];
        columns.push(Arc::new(Float64Array::from(vec![Some(1.0), None])));
        for _ in 0..4 {
            columns.push(Arc::new(Float64Array::from(vec![1.0, 2.0])));
        }
        let with_null =
            AnalyticalBatch::new(RecordBatch::try_new(Arc::new(nullable), columns).unwrap());
        assert!(matches!(
            with_null.to_ohlcv_bars(),
            Err(CoreError::Arrow(_))
        ));

        // Same shape but a renamed column.
        let mut renamed: Vec<Field> = ohlcv_arrow_schema()
            .fields()
            .iter()
            .map(|f| f.as_ref().clone())
            .collect();
        renamed[5] = Field::new("vol", DataType::Float64, false);
        let mut columns: Vec<ArrayRef> = vec![Arc::new(Int64Array::from(vec![1_i64]))];
        for _ in 0..5 {
            columns.push(Arc::new(Float64Array::from(vec![1.0])));
        }
        let renamed = AnalyticalBatch::new(
            RecordBatch::try_new(Arc::new(Schema::new(renamed)), columns).unwrap(),
        );
        assert!(matches!(renamed.to_ohlcv_bars(), Err(CoreError::Arrow(_))));
    }

    #[test]
    fn stream_partition_path_is_four_safe_components() {
        let root = Path::new("data");
        let binance = ProviderId::new("binance").unwrap();
        let p = stream_partition_path(
            root,
            StreamDataset::Trades,
            AssetClass::Perp,
            &binance,
            jiff::civil::date(2026, 12, 7),
        );
        assert_eq!(
            p,
            Path::new("data")
                .join("stream_trades")
                .join("asset_class=PERP")
                .join("venue=binance")
                .join("date=2026-12-07")
        );
        let venues = [
            binance,
            ProviderId::new("kalshi").unwrap(),
            ProviderId::new("a-b_c9").unwrap(),
        ];
        let dates = [
            jiff::civil::date(2026, 1, 1),
            jiff::civil::date(1, 12, 31),
            jiff::civil::date(-5, 6, 30),
        ];
        for dataset in StreamDataset::ALL {
            for class in [AssetClass::Perp, AssetClass::Pm, AssetClass::Eq] {
                for venue in &venues {
                    for d in dates {
                        let p = stream_partition_path(root, dataset, class, venue, d);
                        let below: Vec<Component<'_>> =
                            p.strip_prefix(root).unwrap().components().collect();
                        assert_eq!(below.len(), 4, "{p:?}");
                        assert!(
                            below.iter().all(|c| matches!(c, Component::Normal(_))),
                            "{p:?}"
                        );
                    }
                }
            }
        }
    }

    struct CollectingSink(Mutex<Vec<MarketTickEnvelope>>);

    impl DataHubSink for CollectingSink {
        fn try_publish(&self, envelope: MarketTickEnvelope) -> Result<(), CoreError> {
            envelope.validate()?;
            self.0
                .lock()
                .map_err(|_| CoreError::Provider("sink poisoned".into()))?
                .push(envelope);
            Ok(())
        }
    }

    fn poll_once<F: Future>(fut: F) -> Poll<F::Output> {
        let mut fut = std::pin::pin!(fut);
        fut.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    }

    fn generic_producer<P: DataHubPublisher>(
        publisher: &P,
        env: MarketTickEnvelope,
    ) -> Poll<Result<(), CoreError>> {
        poll_once(publisher.publish(env))
    }

    #[test]
    fn sink_publisher_adapts_a_dyn_sink() {
        let sink = Arc::new(CollectingSink(Mutex::new(Vec::new())));
        let as_dyn: Arc<dyn DataHubSink> = sink.clone();
        let publisher = SinkPublisher(as_dyn);
        let topic: DataHubTopic = "perp:trade:binance:BTCUSDT".parse().unwrap();
        let env = envelope(topic.clone(), payload(Kind::Trade, &topic_key(&topic)));
        assert_eq!(
            generic_producer(&publisher.clone(), env.clone()),
            Poll::Ready(Ok(()))
        );
        let bad = envelope(
            topic,
            payload(Kind::PerpStats, &InstrumentKey::Figi(figi())),
        );
        assert!(matches!(
            generic_producer(&publisher, bad),
            Poll::Ready(Err(CoreError::InvalidTopic(_)))
        ));
        assert_eq!(*sink.0.lock().unwrap(), vec![env]);
        assert_eq!(format!("{publisher:?}"), "SinkPublisher(..)");
    }
}
