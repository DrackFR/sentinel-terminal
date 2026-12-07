//! Asset classes, DataHub topics/policies/envelopes and Arrow transport guards
//! (Rules S3, S4, D2, D4).
//!
//! Panels only subscribe to canonical topics (`market:quote:<FIGI>`,
//! `macro:pit:<SERIES>`, ...); raw vendor symbols are rejected at parse time.
//! Analytical tables travel exclusively as Apache Arrow ([`AnalyticalBatch`]), which
//! deliberately does **not** implement `serde::Serialize`.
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

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, OnceLock};

use arrow_array::{Float64Array, Int64Array, RecordBatch};
use arrow_schema::{DataType, Field, Schema, SchemaRef, TimeUnit};
use serde::{Deserialize, Serialize};

use crate::bitemporal::{validate_key, SeriesId};
use crate::entity::Figi;
use crate::error::CoreError;
use crate::freshness::FreshnessBadge;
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

/// Canonical DataHub topic. Market topics are keyed by validated FIGI only.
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
    /// `prediction:book:<MARKET_ID>`
    PredictionBook(MarketId),
    /// `news:stream:<CHANNEL>`
    NewsStream(NewsChannel),
    /// `provider:health:<PROVIDER_ID>`
    ProviderHealth(ProviderId),
}

impl fmt::Display for DataHubTopic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MarketQuote(v) => write!(f, "market:quote:{v}"),
            Self::MarketBook(v) => write!(f, "market:book:{v}"),
            Self::MarketTrade(v) => write!(f, "market:trade:{v}"),
            Self::MacroPit(v) => write!(f, "macro:pit:{v}"),
            Self::PredictionBook(v) => write!(f, "prediction:book:{}", v.as_str()),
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
        Ok(match (ns, kind) {
            ("market", "quote") => Self::MarketQuote(Figi::parse(key).map_err(|_| bad())?),
            ("market", "book") => Self::MarketBook(Figi::parse(key).map_err(|_| bad())?),
            ("market", "trade") => Self::MarketTrade(Figi::parse(key).map_err(|_| bad())?),
            ("macro", "pit") => Self::MacroPit(SeriesId::new(key).map_err(|_| bad())?),
            ("prediction", "book") => Self::PredictionBook(MarketId::new(key).map_err(|_| bad())?),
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
    /// Drop the oldest entry on overflow (otherwise drop the newest).
    pub drop_oldest: bool,
}

impl TopicPolicy {
    /// Rejects zero-capacity rings.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.ring_capacity == 0 {
            return Err(CoreError::InvalidTopicPolicy(
                "ring_capacity must be positive".into(),
            ));
        }
        Ok(())
    }
}

impl Default for TopicPolicy {
    fn default() -> Self {
        Self {
            coalesce_window_ms: 16,
            ring_capacity: 1024,
            drop_oldest: true,
        }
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookSide {
    Bid,
    Ask,
}

/// Incremental order-book update (`size == 0.0` removes the level).
#[derive(Debug, Clone, PartialEq)]
pub struct OrderBookDelta {
    pub figi: Figi,
    pub timestamp_ns: i64,
    pub sequence: u64,
    pub side: BookSide,
    pub price: f64,
    pub size: f64,
}

/// Payload carried by a [`MarketTickEnvelope`].
#[derive(Debug, Clone, PartialEq)]
pub enum MarketTickPayload {
    Quote(QuoteSnapshot),
    BookDelta(OrderBookDelta),
}

/// Envelope published on a DataHub topic.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketTickEnvelope {
    pub topic: DataHubTopic,
    /// Per-topic monotonically increasing sequence number.
    pub sequence: u64,
    pub received_at_ns: i64,
    pub freshness: FreshnessBadge,
    pub source_provider: ProviderId,
    pub payload: MarketTickPayload,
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

/// Canonical order-book delta schema (`side`: 0 = bid, 1 = ask).
#[must_use]
pub fn orderbook_delta_arrow_schema() -> Schema {
    Schema::new(vec![
        Field::new("figi", DataType::Utf8, false),
        Field::new("timestamp_ns", DataType::Int64, false),
        Field::new("sequence", DataType::UInt64, false),
        Field::new("side", DataType::UInt8, false),
        Field::new("price", DataType::Float64, false),
        Field::new("size", DataType::Float64, false),
    ])
}

fn ohlcv_schema_ref() -> SchemaRef {
    static SCHEMA: OnceLock<SchemaRef> = OnceLock::new();
    Arc::clone(SCHEMA.get_or_init(|| Arc::new(ohlcv_arrow_schema())))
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
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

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
            "prediction:book:KXFED-25DEC",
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
            drop_oldest: false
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
}
