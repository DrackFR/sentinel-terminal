//! Recorder tests (SPEC-0007 §7): offline, in temporary roots, with a stepping clock.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::{
    Array, Float64Array, Int64Array, StringArray, UInt16Array, UInt64Array, UInt8Array,
};
use jiff::Timestamp;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::Compression;
use parquet::file::metadata::ParquetMetaData;
use sentinel_core::{
    stream_partition_path, AssetClass, BookLevel, BookSide, DataHubPublisher, DataHubTopic, Figi,
    FreshnessBadge, FundingRate, InstrumentKey, MarketTickEnvelope, MarketTickPayload,
    OrderBookDelta, OrderBookSnapshot, PerpStatsUpdate, ProviderId, StreamDataset, StreamState,
    StreamStatusUpdate, TradeSide, TradeTick, VenueInstrumentKey,
};

use super::ledger::{
    from_bytes, rel_path, sha256_hex, to_bytes, utc_date, Journal, PartKey, RecorderState,
};
use super::writer::{never_recorded, CrashPoint, Shared, Writer};
use super::*;
use crate::official::clock::Clock;
use crate::stream::test_support::CapturingPublisher;

const NS: i64 = 1_000_000_000;
/// 2026-12-07T00:00:00Z.
const T0: i64 = 1_796_601_600_000_000_000;
const DAY: i64 = 86_400 * NS;
const GRACE: i64 = 600 * NS;

// ---------------------------------------------------------------------------------
// Rig.

#[derive(Debug)]
struct StepClock(AtomicI64);

impl StepClock {
    fn at(ns: i64) -> Arc<Self> {
        Arc::new(Self(AtomicI64::new(ns)))
    }

    fn set(&self, ns: i64) {
        self.0.store(ns, Ordering::SeqCst);
    }
}

impl Clock for StepClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_nanosecond(i128::from(self.0.load(Ordering::SeqCst))).unwrap()
    }
}

/// Temporary root removed on drop.
struct TempRoot(PathBuf);

impl TempRoot {
    fn new(tag: &str) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sentinel-rec-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn config(root: &Path, clock: &Arc<StepClock>) -> RecorderConfig {
    let mut cfg = RecorderConfig::new(root.to_path_buf());
    cfg.clock = Arc::clone(clock) as Arc<dyn Clock>;
    // Flush ticks are driven explicitly; no wall-clock tick fires during a test.
    cfg.max_segment_age = Duration::from_secs(3_600);
    cfg
}

struct Rig {
    clock: Arc<StepClock>,
    tee: RecordingPublisher<CapturingPublisher>,
}

impl Rig {
    async fn spawn(
        root: &Path,
        clock: &Arc<StepClock>,
        tweak: impl FnOnce(&mut RecorderConfig),
    ) -> Result<Self, StreamError> {
        let mut cfg = config(root, clock);
        tweak(&mut cfg);
        let handle = RecorderHandle::spawn(cfg).await?;
        Ok(Self {
            clock: Arc::clone(clock),
            tee: RecordingPublisher::new(CapturingPublisher::new(), handle),
        })
    }

    fn h(&self) -> &RecorderHandle {
        self.tee.recorder()
    }

    /// Sets the clock to the envelope's capture time and publishes it through the tee.
    async fn send(&self, env: MarketTickEnvelope) {
        self.clock.set(env.received_at_ns);
        self.tee.publish(env).await.unwrap();
    }

    async fn flush_at(&self, t: i64) -> Result<(), StreamError> {
        self.clock.set(t);
        self.h().flush().await
    }

    /// Ordered barrier: every event sent before it has been processed.
    async fn barrier(&self, k: &VenueInstrumentKey) {
        self.h().watch(&book_topic(k)).await.unwrap();
    }

    async fn shutdown_at(self, t: i64) -> RecorderStats {
        self.clock.set(t);
        let (inner, handle) = self.tee.into_parts();
        let _ = inner.envelopes(); // every published envelope passed `validate()`
        handle.shutdown().await.unwrap()
    }
}

// ---------------------------------------------------------------------------------
// Envelopes.

fn vk(s: &str) -> VenueInstrumentKey {
    s.parse().unwrap()
}

fn is_pm(k: &VenueInstrumentKey) -> bool {
    matches!(k.venue.as_str(), "polymarket" | "kalshi")
}

fn ac(k: &VenueInstrumentKey) -> AssetClass {
    if is_pm(k) {
        AssetClass::Pm
    } else {
        AssetClass::Perp
    }
}

fn book_topic(k: &VenueInstrumentKey) -> DataHubTopic {
    if is_pm(k) {
        DataHubTopic::PredictionBook(k.clone())
    } else {
        DataHubTopic::PerpBook(k.clone())
    }
}

fn trade_topic(k: &VenueInstrumentKey) -> DataHubTopic {
    if is_pm(k) {
        DataHubTopic::PredictionTrade(k.clone())
    } else {
        DataHubTopic::PerpTrade(k.clone())
    }
}

fn envelope(
    k: &VenueInstrumentKey,
    topic: DataHubTopic,
    recv: i64,
    freshness: FreshnessBadge,
    payload: MarketTickPayload,
) -> MarketTickEnvelope {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    MarketTickEnvelope {
        topic,
        sequence: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        received_at_ns: recv,
        freshness,
        source_provider: k.venue.clone(),
        payload,
    }
}

fn levels(v: &[(f64, f64)]) -> Vec<BookLevel> {
    v.iter()
        .map(|&(price, size)| BookLevel { price, size })
        .collect()
}

fn snap(
    k: &VenueInstrumentKey,
    recv: i64,
    bids: &[(f64, f64)],
    asks: &[(f64, f64)],
) -> MarketTickEnvelope {
    envelope(
        k,
        book_topic(k),
        recv,
        FreshnessBadge::Live,
        MarketTickPayload::BookSnapshot(OrderBookSnapshot {
            instrument: InstrumentKey::Venue(k.clone()),
            timestamp_ns: recv - 1_000_000,
            sequence: 100,
            bids: levels(bids),
            asks: levels(asks),
        }),
    )
}

fn delta(
    k: &VenueInstrumentKey,
    recv: i64,
    seq: u64,
    side: BookSide,
    price: f64,
    size: f64,
) -> MarketTickEnvelope {
    envelope(
        k,
        book_topic(k),
        recv,
        FreshnessBadge::Live,
        MarketTickPayload::BookDelta(OrderBookDelta {
            instrument: InstrumentKey::Venue(k.clone()),
            timestamp_ns: recv - 1_000_000,
            sequence: seq,
            side,
            price,
            size,
        }),
    )
}

fn trade(k: &VenueInstrumentKey, recv: i64, price: f64, size: f64, id: &str) -> MarketTickEnvelope {
    envelope(
        k,
        trade_topic(k),
        recv,
        FreshnessBadge::Live,
        MarketTickPayload::Trade(TradeTick {
            instrument: InstrumentKey::Venue(k.clone()),
            timestamp_ns: recv - 1_000_000,
            price,
            size,
            aggressor: TradeSide::Buy,
            is_liquidation: false,
            trade_id: Some(id.to_owned()),
        }),
    )
}

fn stats(k: &VenueInstrumentKey, recv: i64) -> MarketTickEnvelope {
    envelope(
        k,
        DataHubTopic::PerpStats(k.clone()),
        recv,
        FreshnessBadge::Live,
        MarketTickPayload::PerpStats(PerpStatsUpdate {
            instrument: k.clone(),
            timestamp_ns: recv - 1_000_000,
            mark_price: Some(78_000.5),
            index_price: Some(78_001.0),
            open_interest_base: None,
            funding: Some(
                FundingRate::normalize(0.000_012_5, 3_600, Some(recv + 3_600 * NS)).unwrap(),
            ),
        }),
    )
}

fn status(
    k: &VenueInstrumentKey,
    recv: i64,
    state: StreamState,
    silent_for_ms: u64,
) -> MarketTickEnvelope {
    let freshness = if state == StreamState::Live {
        FreshnessBadge::Live
    } else {
        FreshnessBadge::Stale
    };
    envelope(
        k,
        book_topic(k),
        recv,
        freshness,
        MarketTickPayload::Status(StreamStatusUpdate {
            instrument: InstrumentKey::Venue(k.clone()),
            state,
            silent_for_ms,
        }),
    )
}

fn live(k: &VenueInstrumentKey, recv: i64) -> MarketTickEnvelope {
    status(k, recv, StreamState::Live, 0)
}

// ---------------------------------------------------------------------------------
// Readers.

fn part_dir(root: &Path, ds: StreamDataset, k: &VenueInstrumentKey, at: i64) -> PathBuf {
    stream_partition_path(root, ds, ac(k), &k.venue, utc_date(at).unwrap())
}

fn manifest(dir: &Path, version: u32) -> (PartitionManifest, Vec<u8>) {
    let bytes = fs::read(dir.join(format!("_v{version:04}.manifest.json"))).unwrap();
    (from_bytes(&bytes, "test").unwrap(), bytes)
}

fn open_ledger(dir: &Path) -> OpenLedger {
    from_bytes(&fs::read(dir.join("_open.json")).unwrap(), "test").unwrap()
}

fn footer(path: &Path) -> ParquetMetaData {
    let builder = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path).unwrap()).unwrap();
    builder.metadata().as_ref().clone()
}

fn rows_of(path: &Path) -> i64 {
    footer(path).file_metadata().num_rows()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn files_named(root: &Path, pred: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut all = Vec::new();
    walk(root, &mut all);
    all.into_iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(&pred))
        .collect()
}

/// Rows per dataset dir name, read under the §4.6.3 read rule.
fn rows_by_dataset(root: &Path) -> BTreeMap<&'static str, i64> {
    let mut out = BTreeMap::new();
    for ds in StreamDataset::ALL {
        let mut dates = Vec::new();
        walk(&root.join(ds.dir_name()), &mut dates);
        let dirs: BTreeSet<PathBuf> = dates
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        let mut n = 0;
        for d in dirs {
            for seg in partition_segments(&d).unwrap() {
                n += rows_of(&seg);
            }
        }
        out.insert(ds.dir_name(), n);
    }
    out
}

fn read_i64(path: &Path, col: &str) -> Vec<i64> {
    let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path).unwrap())
        .unwrap()
        .build()
        .unwrap();
    let mut out = Vec::new();
    for b in reader {
        let b = b.unwrap();
        let a = b
            .column_by_name(col)
            .unwrap()
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        out.extend(a.values().iter().copied());
    }
    out
}

fn gap_set(m: &PartitionManifest) -> BTreeSet<(String, i64, i64, GapReason, String)> {
    m.gaps
        .iter()
        .map(|g| {
            (
                g.instrument_key.clone(),
                g.start_ns,
                g.end_ns,
                g.reason,
                g.detail.clone(),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------------
// Rows, schemas, journal rotation, replay.

#[tokio::test]
async fn records_every_dataset_with_frozen_schemas_and_rebuilds_the_l2_book() {
    let tmp = TempRoot::new("rows");
    let root = tmp.0.as_path();
    let clock = StepClock::at(T0 + 3_600 * NS);
    let rig = Rig::spawn(root, &clock, |c| c.max_rows_per_segment = 3)
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    let pm = vk(
        "polymarket:71321045679252212594626385532706912750332728571942532289631379312455583992563",
    );
    let t = |s: i64| T0 + 3_600 * NS + s * NS;

    // A delta before any snapshot is skipped.
    rig.send(delta(&btc, t(1), 1, BookSide::Bid, 99.0, 1.0))
        .await;
    rig.send(snap(
        &btc,
        t(2),
        &[(100.0, 1.0), (99.9, 2.0)],
        &[(100.1, 1.5), (100.2, 3.0)],
    ))
    .await;
    rig.send(delta(&btc, t(3), 2, BookSide::Bid, 100.0, 0.5))
        .await;
    rig.send(delta(&btc, t(4), 3, BookSide::Ask, 100.1, 0.0))
        .await;
    rig.send(delta(&btc, t(5), 4, BookSide::Bid, 99.8, 4.0))
        .await;
    rig.send(delta(&btc, t(6), 5, BookSide::Ask, 100.3, 1.0))
        .await;
    rig.send(trade(&btc, t(7), 100.05, 0.25, "t1")).await;
    rig.send(stats(&btc, t(8))).await;
    rig.send(snap(&pm, t(9), &[(0.41, 120.0)], &[(0.43, 80.0)]))
        .await;
    rig.send(trade(&pm, t(10), 0.42, 15.0, "p1")).await;
    // Finnhub-style FIGI trades are never recorded.
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    rig.tee
        .publish(MarketTickEnvelope {
            topic: DataHubTopic::MarketTrade(figi.clone()),
            sequence: 1,
            received_at_ns: t(11),
            freshness: FreshnessBadge::Live,
            source_provider: ProviderId::new("finnhub").unwrap(),
            payload: MarketTickPayload::Trade(TradeTick {
                instrument: InstrumentKey::Figi(figi),
                timestamp_ns: t(11),
                price: 190.0,
                size: 10.0,
                aggressor: TradeSide::Unknown,
                is_liquidation: false,
                trade_id: None,
            }),
        })
        .await
        .unwrap();
    rig.flush_at(t(20)).await.unwrap();

    // No temporary segment and no pending journal survive the commit.
    assert!(files_named(root, |n| n.ends_with(".tmp")).is_empty());
    assert!(files_named(&root.join("_stream_recorder/journal"), |_| true).is_empty());
    assert!(!root.join("stream_trades/asset_class=EQ").exists());

    for ds in StreamDataset::ALL {
        let dir = part_dir(root, ds, &btc, t(0));
        let segs = partition_segments(&dir).unwrap();
        assert!(!segs.is_empty(), "{}", ds.dir_name());
        for seg in &segs {
            let builder =
                ParquetRecordBatchReaderBuilder::try_new(fs::File::open(seg).unwrap()).unwrap();
            assert_eq!(builder.schema().fields(), ds.arrow_schema().fields());
            let meta = builder.metadata();
            let kv: BTreeMap<String, String> = meta
                .file_metadata()
                .key_value_metadata()
                .unwrap()
                .iter()
                .map(|kv| (kv.key.clone(), kv.value.clone().unwrap_or_default()))
                .collect();
            assert_eq!(kv["sentinel.schema_version"], "1");
            assert_eq!(kv["sentinel.venue"], "binance");
            assert_eq!(
                kv["sentinel.tick_rule"],
                "fixed:exchangeInfo.PRICE_FILTER.tickSize"
            );
            assert_eq!(kv["sentinel.lot_multiplier"], r#"{"binance:BTCUSDT":1}"#);
            for rg in meta.row_groups() {
                for c in rg.columns() {
                    assert!(matches!(c.compression(), Compression::ZSTD(_)));
                }
            }
        }
    }
    // max_rows_per_segment = 3 rotates the 4-level snapshot and the 4 deltas.
    let snaps =
        partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &btc, t(0))).unwrap();
    let deltas =
        partition_segments(&part_dir(root, StreamDataset::BookDeltas, &btc, t(0))).unwrap();
    assert_eq!(snaps.len(), 2);
    assert_eq!(deltas.len(), 2);
    assert_eq!(deltas.iter().map(|p| rows_of(p)).sum::<i64>(), 4);
    // Every delta row points at its base snapshot; the early delta was not written.
    let mut recvs = Vec::new();
    for p in &deltas {
        let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(p).unwrap())
            .unwrap()
            .build()
            .unwrap();
        for b in reader {
            let b = b.unwrap();
            let sid = b
                .column_by_name("snapshot_id")
                .unwrap()
                .as_any()
                .downcast_ref::<UInt64Array>()
                .unwrap();
            assert!(sid
                .values()
                .iter()
                .all(|&s| s == u64::try_from(t(2)).unwrap()));
            let keys = b
                .column_by_name("instrument_key")
                .unwrap()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap();
            assert!((0..keys.len()).all(|i| keys.value(i) == "binance:BTCUSDT"));
        }
        recvs.extend(read_i64(p, "received_at_ns"));
    }
    assert!(!recvs.contains(&t(1)));
    // The PM book lives in its own partition.
    let pm_snaps =
        partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &pm, t(0))).unwrap();
    assert_eq!(pm_snaps.iter().map(|p| rows_of(p)).sum::<i64>(), 2);
    assert!(root
        .join("stream_book_snapshots/asset_class=PM/venue=polymarket")
        .is_dir());

    // Replay reproduces the exact L2 state.
    let mut both = snaps.clone();
    both.extend(deltas.iter().cloned());
    let key = InstrumentKey::Venue(btc.clone());
    let book = reconstruct_book_from_segments(&both, &key, t(20)).unwrap();
    assert_eq!(book.bids, levels(&[(100.0, 0.5), (99.9, 2.0), (99.8, 4.0)]));
    assert_eq!(book.asks, levels(&[(100.2, 3.0), (100.3, 1.0)]));
    assert_eq!(book.sequence, 5);
    let mid = reconstruct_book_from_segments(&both, &key, t(4)).unwrap();
    assert_eq!(mid.bids, levels(&[(100.0, 0.5), (99.9, 2.0)]));
    assert_eq!(mid.asks, levels(&[(100.2, 3.0)]));
    assert!(reconstruct_book_from_segments(&both, &key, t(1)).is_err());

    // Trade bars read back through the D3 filter.
    let trades = partition_segments(&part_dir(root, StreamDataset::Trades, &btc, t(0))).unwrap();
    let bars = trade_bars_from_segments(&trades, &key, T0, T0 + DAY, t(20), 60).unwrap();
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].bar.close, 100.05);
    assert!(
        trade_bars_from_segments(&trades, &key, T0, T0 + DAY, t(6), 60)
            .unwrap()
            .is_empty()
    );

    let stats = rig.h().stats();
    assert_eq!(stats.dropped_events, 0);
    assert_eq!(stats.rows_written, 4 + 4 + 1 + 1 + 2 + 1);
    let end = rig.shutdown_at(t(30)).await;
    assert_eq!(end.rows_written, 13);
}

#[tokio::test]
async fn small_ram_ceiling_rotates_segments_and_loses_nothing() {
    let tmp = TempRoot::new("ram");
    let root = tmp.0.as_path();
    let clock = StepClock::at(T0);
    let ceiling = 16 * 1024;
    let rig = Rig::spawn(root, &clock, |c| c.max_buffered_bytes = ceiling)
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    for i in 0..2_000 {
        rig.send(trade(&btc, T0 + i * 1_000_000, 100.0, 1.0, &format!("{i}")))
            .await;
    }
    rig.flush_at(T0 + 10 * NS).await.unwrap();
    assert!(rig.h().peak_buffered_bytes() <= ceiling as u64);
    assert!(rig.h().stats().segments_committed > 1);
    assert_eq!(rows_by_dataset(root)["stream_trades"], 2_000);
    rig.shutdown_at(T0 + 11 * NS).await;
}

#[tokio::test]
async fn sustained_2000_msgs_per_second_for_10_s_drops_nothing() {
    let tmp = TempRoot::new("burst");
    let root = tmp.0.as_path();
    let clock = StepClock::at(T0);
    // Real flush ticks every second while the burst runs.
    let rig = Rig::spawn(root, &clock, |c| c.max_segment_age = Duration::from_secs(1))
        .await
        .unwrap();
    let keys: Vec<VenueInstrumentKey> = ["BTCUSDT", "ETHUSDT", "SOLUSDT", "kPEPE"]
        .iter()
        .enumerate()
        .map(|(i, s)| {
            vk(&format!(
                "{}:{s}",
                if i == 3 { "hyperliquid" } else { "binance" }
            ))
        })
        .collect();
    for k in &keys {
        rig.send(snap(k, T0, &[(10.0, 1.0)], &[(10.5, 1.0)])).await;
    }
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    let mut n: i64 = 0;
    for _ in 0..100 {
        ticker.tick().await;
        for _ in 0..200 {
            n += 1;
            let k = &keys[usize::try_from(n % 4).unwrap()];
            let recv = T0 + n * 500_000;
            let env = match n % 3 {
                0 => delta(k, recv, u64::try_from(n).unwrap(), BookSide::Bid, 10.0, 2.0),
                1 => trade(k, recv, 10.25, 0.5, &format!("b{n}")),
                _ => stats(k, recv),
            };
            rig.clock.set(recv);
            rig.tee.publish(env).await.unwrap();
        }
    }
    assert_eq!(n, 20_000);
    rig.flush_at(T0 + 20 * NS).await.unwrap();
    let s = rig.h().stats();
    assert_eq!(s.dropped_events, 0);
    assert!(rig.h().peak_buffered_bytes() <= 32 * 1024 * 1024);
    assert_eq!(s.rows_written, 20_000 + 8);
    rig.shutdown_at(T0 + 21 * NS).await;
}

/// Deterministic synthetic L2 delta fixture shaped like Binance `depth@100ms`: one
/// BTCUSDT book around 78,000 on a 0.10 tick, one message per 100 ms carrying 1..=16
/// level changes that share the message's event time, capture time and final update id,
/// sizes in 0.001 lots, 20 % removals.
fn l2_delta_fixture(k: &VenueInstrumentKey, messages: i64) -> Vec<MarketTickEnvelope> {
    let mut lcg: u64 = 0x5EED_0007;
    let mut next = || {
        lcg = lcg
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        lcg >> 33
    };
    let mut out = Vec::new();
    let mut seq = 1_000_u64;
    for m in 0..messages {
        let changes = next() % 16 + 1;
        seq += changes;
        let event = T0 + 3_600 * NS + m * 100_000_000;
        let recv = event + 2_000_000 + i64::try_from(next() % 3_000_000).unwrap();
        for _ in 0..changes {
            let r = next();
            let side = if r % 2 == 0 {
                BookSide::Bid
            } else {
                BookSide::Ask
            };
            let k_ticks = i64::try_from(r % 40).unwrap() + 1;
            let ticks = if side == BookSide::Bid {
                780_000 - k_ticks
            } else {
                780_000 + k_ticks
            };
            let size = if r % 5 == 0 {
                0.0
            } else {
                ((r >> 8) % 500 + 1) as f64 / 1_000.0
            };
            let mut env = delta(k, recv, seq, side, ticks as f64 / 10.0, size);
            if let MarketTickPayload::BookDelta(d) = &mut env.payload {
                d.timestamp_ns = event;
            }
            out.push(env);
        }
    }
    out
}

#[tokio::test]
async fn l2_delta_segments_compress_at_least_3x() {
    let tmp = TempRoot::new("zstd");
    let root = tmp.0.as_path();
    let clock = StepClock::at(T0 + 3_600 * NS);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let btc = vk("binance:BTCUSDT");
    rig.send(snap(
        &btc,
        T0 + 3_600 * NS - NS,
        &[(77_999.9, 1.0)],
        &[(78_000.1, 1.0)],
    ))
    .await;
    let fixture = l2_delta_fixture(&btc, 6_000);
    let total = fixture.len();
    for (i, env) in fixture.into_iter().enumerate() {
        rig.tee.publish(env).await.unwrap();
        if i % 2_000 == 1_999 {
            rig.barrier(&btc).await;
        }
    }
    rig.flush_at(T0 + 3 * 3_600 * NS).await.unwrap();
    let segs = partition_segments(&part_dir(root, StreamDataset::BookDeltas, &btc, T0)).unwrap();
    let (mut raw, mut packed) = (0_i64, 0_i64);
    for seg in &segs {
        for rg in footer(seg).row_groups() {
            for c in rg.columns() {
                raw += c.uncompressed_size();
                packed += c.compressed_size();
            }
        }
    }
    let ratio = raw as f64 / packed as f64;
    assert!(ratio >= 3.0, "zstd ratio {ratio:.2} < 3.0");
    let s = rig.h().stats();
    assert_eq!(s.dropped_events, 0);
    assert_eq!(
        segs.iter().map(|p| rows_of(p)).sum::<i64>(),
        i64::try_from(total).unwrap()
    );
    rig.shutdown_at(T0 + 3 * 3_600 * NS).await;
}

// ---------------------------------------------------------------------------------
// A3: seal, SHA-256 and versions.

/// Scripted day: one watched PERP instrument with every dataset.
async fn scripted_day(root: &Path) -> Vec<PathBuf> {
    let clock = StepClock::at(T0 + 12 * 3_600 * NS);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let btc = vk("binance:BTCUSDT");
    let t = |s: i64| T0 + 12 * 3_600 * NS + s * NS;
    rig.h()
        .watch(&DataHubTopic::PerpBook(btc.clone()))
        .await
        .unwrap();
    rig.send(snap(&btc, t(0), &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    rig.send(delta(&btc, t(1), 2, BookSide::Bid, 100.0, 2.0))
        .await;
    rig.send(trade(&btc, t(2), 100.0, 1.0, "1")).await;
    rig.send(stats(&btc, t(3))).await;
    for s in (10..=600).step_by(10) {
        rig.send(live(&btc, t(s))).await;
    }
    rig.send(status(&btc, t(605), StreamState::Closed, 0)).await;
    rig.flush_at(t(700)).await.unwrap();
    // Not yet due one nanosecond before start(D+1) + seal_grace.
    rig.flush_at(T0 + DAY + GRACE - 1).await.unwrap();
    let dirs: Vec<PathBuf> = StreamDataset::ALL
        .iter()
        .map(|ds| part_dir(root, *ds, &btc, T0))
        .collect();
    for d in &dirs {
        assert!(!open_ledger(d).segments.is_empty());
        assert!(!d.join("_v0001.manifest.json").exists());
    }
    rig.flush_at(T0 + DAY + GRACE).await.unwrap();
    let s = rig.h().stats();
    assert_eq!(s.partitions_sealed, 4);
    rig.shutdown_at(T0 + DAY + GRACE + NS).await;
    dirs
}

#[tokio::test]
async fn sealing_writes_verified_deterministic_manifests() {
    let (a, b) = (TempRoot::new("seal-a"), TempRoot::new("seal-b"));
    let dirs_a = scripted_day(&a.0).await;
    let dirs_b = scripted_day(&b.0).await;
    for (da, db) in dirs_a.iter().zip(&dirs_b) {
        assert!(!da.join("_open.json").exists());
        let (m, bytes) = manifest(da, 1);
        assert_eq!(m.format, "sentinel.stream_partition");
        assert_eq!(m.version, 1);
        assert!(m.supersedes.is_none());
        assert_eq!(m.rows, m.segments.iter().map(|s| s.rows).sum::<u64>());
        assert_eq!(m.bytes, m.segments.iter().map(|s| s.bytes).sum::<u64>());
        for s in &m.segments {
            let file = fs::read(da.join(&s.name)).unwrap();
            assert_eq!(sha256_hex(&file), s.sha256);
            assert_eq!(file.len() as u64, s.bytes);
        }
        assert!(m.gaps.is_empty(), "{:?}", m.gaps);
        assert_eq!(verify_partition(da).unwrap(), m);
        // Same script, other root: byte-identical manifest.
        assert_eq!(fs::read(db.join("_v0001.manifest.json")).unwrap(), bytes);
    }
    // One flipped byte in a listed segment is an integrity error.
    let trades = &dirs_a[2];
    let (m, _) = manifest(trades, 1);
    let seg = trades.join(&m.segments[0].name);
    let mut bytes = fs::read(&seg).unwrap();
    bytes[8] ^= 0x01;
    fs::write(&seg, bytes).unwrap();
    match verify_partition(trades) {
        Err(StreamError::Integrity { path, reason }) => {
            assert!(path
                .starts_with("stream_trades/asset_class=PERP/venue=binance/date=2026-12-07/seg-"));
            assert_eq!(reason, "segment sha256 mismatch");
        }
        other => panic!("expected an integrity error, got {other:?}"),
    }
}

#[test]
fn golden_manifest_round_trips_byte_for_byte() {
    let golden: &[u8] = include_bytes!("../fixtures/recorder/manifest_v1.json");
    let m: PartitionManifest = from_bytes(golden, "fixtures/recorder/manifest_v1.json").unwrap();
    assert_eq!(m.gaps[0].reason, GapReason::SourceError);
    assert_eq!(m.segments.len(), 2);
    assert_eq!(to_bytes(&m).unwrap(), golden);
    // Unknown fields are rejected.
    let extra = String::from_utf8(golden.to_vec()).unwrap().replacen(
        "\"version\":1,",
        "\"version\":1,\"x\":0,",
        1,
    );
    assert!(from_bytes::<PartitionManifest>(extra.as_bytes(), "x").is_err());
}

#[tokio::test]
async fn late_rows_create_a_new_version_and_never_rewrite_the_sealed_one() {
    let tmp = TempRoot::new("late");
    let root = tmp.0.as_path();
    let t = |s: i64| T0 + 23 * 3_600 * NS + s * NS;
    let clock = StepClock::at(t(0));
    let rig = Rig::spawn(root, &clock, |c| c.retention.perp_stats = Some(0))
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    rig.h()
        .watch(&DataHubTopic::PerpBook(btc.clone()))
        .await
        .unwrap();
    rig.send(snap(&btc, t(0), &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    rig.send(trade(&btc, t(0), 100.0, 1.0, "1")).await;
    rig.send(stats(&btc, t(0))).await;
    // Silence between 30 s and 40 s: a 10 s not_served gap.
    let mut s = 40;
    while s < 3_600 {
        rig.send(live(&btc, t(s))).await;
        s += 10;
    }
    // Seal at D+1 00:10; the retention pass then drops perp_stats (keep 0 days).
    rig.flush_at(T0 + DAY + GRACE).await.unwrap();
    let trades = part_dir(root, StreamDataset::Trades, &btc, T0);
    let (v1, v1_bytes) = manifest(&trades, 1);
    let gap = (
        String::from("binance:BTCUSDT"),
        t(30),
        t(40),
        GapReason::NotServed,
        String::from("watched but not served"),
    );
    assert_eq!(gap_set(&v1), BTreeSet::from([gap]));
    let v1_segments: Vec<(PathBuf, Vec<u8>)> = v1
        .segments
        .iter()
        .map(|s| {
            (
                trades.join(&s.name),
                fs::read(trades.join(&s.name)).unwrap(),
            )
        })
        .collect();
    let perp = part_dir(root, StreamDataset::PerpStats, &btc, T0);
    assert!(perp.join("_dropped.json").is_file());

    // The clock steps back into D: one late trade (and its evidence over the gap).
    rig.clock.set(t(45));
    rig.tee
        .publish(trade(&btc, t(30), 100.5, 2.0, "late"))
        .await
        .unwrap();
    rig.flush_at(t(45)).await.unwrap();
    let (v2, _) = manifest(&trades, 2);
    assert_eq!(
        v2.supersedes,
        Some(Supersedes {
            version: 1,
            sha256: sha256_hex(&v1_bytes)
        })
    );
    assert_eq!(v2.segments.len(), v1.segments.len() + 1);
    assert!(v1.segments.iter().all(|s| v2.segments.contains(s)));
    assert_eq!(v2.rows, v1.rows + 1);
    assert_eq!(v2.gaps.len(), 1);
    assert_eq!(v2.gaps[0].reason, GapReason::NotServed);
    assert_eq!(v2.gaps[0].filled_at_ns, Some(t(45)));
    assert_eq!(
        fs::read(trades.join("_v0001.manifest.json")).unwrap(),
        v1_bytes
    );
    for (p, b) in &v1_segments {
        assert_eq!(&fs::read(p).unwrap(), b);
    }
    let listed = partition_segments(&trades).unwrap();
    assert_eq!(listed.len(), v2.segments.len());
    assert_eq!(verify_partition(&trades).unwrap(), v2);
    // Other datasets got no late row, so no version.
    for ds in [StreamDataset::BookSnapshots, StreamDataset::BookDeltas] {
        assert!(!part_dir(root, ds, &btc, T0)
            .join("_v0002.manifest.json")
            .exists());
    }
    // A late keepalive alone creates no version.
    rig.send(live(&btc, t(50))).await;
    rig.flush_at(t(55)).await.unwrap();
    assert!(!trades.join("_v0003.manifest.json").exists());
    // A late row for a dropped partition is discarded without a file.
    let before = files_named(&perp, |_| true).len();
    rig.send(stats(&btc, t(56))).await;
    rig.flush_at(t(57)).await.unwrap();
    let s = rig.h().stats();
    assert_eq!(s.late_discarded, 1);
    assert_eq!(s.versions_created, 1);
    assert_eq!(s.late_rows, 1);
    assert_eq!(files_named(&perp, |_| true).len(), before);
    rig.shutdown_at(T0 + DAY + GRACE + NS).await;
}

// ---------------------------------------------------------------------------------
// A3: coverage and gap ledger.

#[tokio::test]
async fn one_timeline_yields_every_gap_reason_with_its_detail() {
    let tmp = TempRoot::new("gaps");
    let root = tmp.0.as_path();
    let t = |s: i64| T0 + s * NS;
    let a = vk("binance:BTCUSDT");
    let n = vk("binance:SOLUSDT");
    let clock = StepClock::at(t(0));
    let r1 = Rig::spawn(root, &clock, |c| c.disk_budget_bytes = 1)
        .await
        .unwrap();
    r1.h()
        .watch(&DataHubTopic::PerpBook(a.clone()))
        .await
        .unwrap();
    r1.h()
        .watch(&DataHubTopic::PerpTrade(n.clone()))
        .await
        .unwrap();
    r1.send(trade(&a, t(0), 100.0, 1.0, "1")).await;
    r1.send(live(&n, t(10))).await;
    r1.send(status(&n, t(15), StreamState::Closed, 0)).await;
    r1.send(snap(&a, t(20), &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    for s in [30, 40, 50] {
        r1.send(live(&a, t(s))).await;
    }
    r1.send(status(&a, t(60), StreamState::Stale, 31_000)).await;
    r1.send(status(&a, t(65), StreamState::Resyncing, 0)).await;
    r1.send(snap(&a, t(70), &[(100.0, 2.0)], &[(100.1, 1.0)]))
        .await;
    for s in (80..=120).step_by(10) {
        r1.send(live(&a, t(s))).await;
    }
    r1.barrier(&a).await;
    r1.h().simulate_drops(3);
    for s in (150..=290).step_by(10) {
        r1.send(live(&a, t(s))).await;
    }
    // The first retention pass (300 s after spawn) finds the store over its 1-byte budget.
    r1.flush_at(t(300)).await.unwrap();
    assert!(r1.h().stats().over_budget);
    for s in (310..=390).step_by(10) {
        r1.send(live(&a, t(s))).await;
    }
    r1.send(trade(&a, t(350), 100.0, 1.0, "2")).await;
    let s1 = r1.shutdown_at(t(400)).await;
    assert_eq!(s1.budget_discarded, 1);
    assert_eq!(s1.dropped_events, 3);
    // A7.1: the drop broke `a`'s running chain; `n` never had one.
    assert_eq!(s1.chain_breaks, 1);

    // Down from 400 s to 500 s.
    clock.set(t(500));
    let r2 = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    assert!(!r2.h().stats().over_budget);
    r2.send(snap(&a, t(500), &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    for s in (510..=590).step_by(10) {
        r2.send(live(&a, t(s))).await;
    }
    r2.send(status(&a, t(600), StreamState::Closed, 0)).await;
    r2.flush_at(T0 + DAY + GRACE).await.unwrap();
    assert_eq!(r2.h().stats().partitions_sealed, 4);
    r2.shutdown_at(T0 + DAY + GRACE + NS).await;

    let a_key = String::from("binance:BTCUSDT");
    let n_key = String::from("binance:SOLUSDT");
    let common = |k: &String| {
        vec![
            (
                k.clone(),
                t(60),
                t(70),
                GapReason::SourceError,
                String::from("stale silent_for_ms=31000"),
            ),
            (
                k.clone(),
                t(120),
                t(150),
                GapReason::RecorderDropped,
                String::from("3 events dropped"),
            ),
            (
                k.clone(),
                t(300),
                t(400),
                GapReason::OverBudget,
                String::from("disk budget exceeded"),
            ),
            (
                k.clone(),
                t(400),
                t(500),
                GapReason::CollectorOff,
                String::from("recorder not running"),
            ),
        ]
    };
    let mut seen = BTreeSet::new();
    for ds in StreamDataset::ALL {
        let (m, _) = manifest(&part_dir(root, ds, &a, T0), 1);
        let mut expected: BTreeSet<_> = common(&a_key).into_iter().collect();
        if ds == StreamDataset::BookDeltas {
            expected.insert((
                a_key.clone(),
                t(0),
                t(20),
                GapReason::NoBaseSnapshot,
                String::from("no base snapshot"),
            ));
            // A7.1: the drop at 120 s broke the chain until the next snapshot (500 s);
            // higher-priority marks label the rest of that span.
            expected.insert((
                a_key.clone(),
                t(150),
                t(300),
                GapReason::NoBaseSnapshot,
                String::from("no base snapshot"),
            ));
            expected.insert((
                n_key.clone(),
                t(0),
                t(15),
                GapReason::NoBaseSnapshot,
                String::from("no base snapshot"),
            ));
        } else {
            expected.insert((
                n_key.clone(),
                t(0),
                t(10),
                GapReason::NotServed,
                String::from("watched but not served"),
            ));
        }
        assert_eq!(gap_set(&m), expected, "{}", ds.dir_name());
        // Nothing after Status(Closed).
        assert!(m.gaps.iter().all(|g| g.end_ns <= t(600)));
        assert!(m
            .gaps
            .iter()
            .all(|g| g.recorded_at_ns == T0 + DAY + GRACE && g.filled_at_ns.is_none()));
        seen.extend(m.gaps.iter().map(|g| g.reason));
    }
    // Trades carry no no_base_snapshot gap where deltas do.
    let (trades, _) = manifest(&part_dir(root, StreamDataset::Trades, &a, T0), 1);
    assert!(!trades
        .gaps
        .iter()
        .any(|g| g.instrument_key == a_key && g.start_ns < t(20)));
    assert_eq!(seen, GapReason::ALL.into_iter().collect());
}

#[tokio::test]
async fn keepalives_cover_quiet_instruments_and_tolerance_is_one_second() {
    let tmp = TempRoot::new("quiet");
    let root = tmp.0.as_path();
    let t = |ms: i64| T0 + ms * 1_000_000;
    let clock = StepClock::at(t(0));
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let quiet = vk("binance:ETHUSDT");
    let e999 = vk("binance:XRPUSDT");
    let e1000 = vk("binance:ADAUSDT");
    let gone = vk("binance:DOGEUSDT");
    for k in [&quiet, &e999, &e1000, &gone] {
        rig.h()
            .watch(&DataHubTopic::PerpBook(k.clone()))
            .await
            .unwrap();
    }
    rig.send(snap(&quiet, t(0), &[(1.0, 1.0)], &[(1.1, 1.0)]))
        .await;
    rig.send(snap(&gone, t(0), &[(1.0, 1.0)], &[(1.1, 1.0)]))
        .await;
    rig.send(snap(&e999, t(999), &[(1.0, 1.0)], &[(1.1, 1.0)]))
        .await;
    rig.send(snap(&e1000, t(1_000), &[(1.0, 1.0)], &[(1.1, 1.0)]))
        .await;
    let mut ms = 10_000;
    while ms <= 3_600_000 {
        for k in [&quiet, &e999, &e1000] {
            rig.send(live(k, t(ms))).await;
        }
        if ms <= 100_000 {
            rig.send(live(&gone, t(ms))).await;
        }
        if ms == 100_000 {
            rig.clock.set(t(ms));
            rig.h()
                .unwatch(&DataHubTopic::PerpBook(gone.clone()))
                .await
                .unwrap();
        }
        ms += 10_000;
    }
    for k in [&quiet, &e999, &e1000] {
        rig.send(status(k, t(3_600_001), StreamState::Closed, 0))
            .await;
    }
    rig.flush_at(T0 + DAY + GRACE).await.unwrap();
    for ds in StreamDataset::ALL {
        let (m, _) = manifest(&part_dir(root, ds, &quiet, T0), 1);
        let reason = if ds == StreamDataset::BookDeltas {
            GapReason::NoBaseSnapshot
        } else {
            GapReason::NotServed
        };
        let only: Vec<_> = m
            .gaps
            .iter()
            .map(|g| (g.instrument_key.as_str(), g.start_ns, g.end_ns, g.reason))
            .collect();
        assert_eq!(
            only,
            [("binance:ADAUSDT", t(0), t(1_000), reason)],
            "{}",
            ds.dir_name()
        );
    }
    rig.shutdown_at(T0 + DAY + GRACE + NS).await;
}

#[tokio::test]
async fn downtime_over_a_whole_date_seals_it_with_collector_off_gaps() {
    let tmp = TempRoot::new("down");
    let root = tmp.0.as_path();
    let noon = T0 + 12 * 3_600 * NS;
    let clock = StepClock::at(noon);
    let r1 = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let a = vk("binance:BTCUSDT");
    r1.h()
        .watch(&DataHubTopic::PerpBook(a.clone()))
        .await
        .unwrap();
    r1.send(snap(&a, noon, &[(1.0, 1.0)], &[(1.1, 1.0)])).await;
    r1.shutdown_at(noon).await;
    clock.set(noon + 2 * DAY);
    let r2 = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    assert_eq!(r2.h().stats().partitions_sealed, 8);
    for ds in StreamDataset::ALL {
        let (m, _) = manifest(&part_dir(root, ds, &a, T0 + DAY), 1);
        assert!(m.segments.is_empty());
        assert_eq!(m.rows, 0);
        let only: Vec<_> = m
            .gaps
            .iter()
            .map(|g| (g.start_ns, g.end_ns, g.reason, g.detail.as_str()))
            .collect();
        assert_eq!(
            only,
            [(
                T0 + DAY,
                T0 + 2 * DAY,
                GapReason::CollectorOff,
                "recorder not running"
            )],
            "{}",
            ds.dir_name()
        );
        let (d0, _) = manifest(&part_dir(root, ds, &a, T0), 1);
        assert_eq!(
            d0.gaps.last().map(|g| (g.start_ns, g.end_ns, g.reason)),
            Some((noon, T0 + DAY, GapReason::CollectorOff))
        );
    }
    r2.shutdown_at(noon + 2 * DAY + NS).await;
}

// ---------------------------------------------------------------------------------
// A3: crash safety.

struct CrashOutcome {
    report: RecoveryReport,
    rows: BTreeMap<&'static str, i64>,
    _tmp: TempRoot,
}

async fn crash_at(point: CrashPoint) -> CrashOutcome {
    let tmp = TempRoot::new("crash");
    let root = tmp.0.clone();
    let c1 = T0 + 23 * 3_600 * NS;
    let clock = StepClock::at(c1);
    let tweak = move |c: &mut RecorderConfig| {
        if point == CrashPoint::AfterTombstone {
            c.retention.trades = Some(0);
        }
    };
    let r1 = Rig::spawn(&root, &clock, tweak).await.unwrap();
    let a = vk("binance:BTCUSDT");
    r1.h()
        .watch(&DataHubTopic::PerpBook(a.clone()))
        .await
        .unwrap();
    r1.send(snap(
        &a,
        c1,
        &[(100.0, 1.0), (99.9, 1.0)],
        &[(100.1, 1.0), (100.2, 1.0)],
    ))
    .await;
    for i in 1..=3 {
        r1.send(trade(&a, c1 + i * NS, 100.0, 1.0, &i.to_string()))
            .await;
    }
    r1.flush_at(c1 + 10 * NS).await.unwrap();
    r1.h().arm_crash(point).await.unwrap();
    for i in 4..=5 {
        r1.send(trade(&a, c1 + (10 + i) * NS, 100.0, 1.0, &i.to_string()))
            .await;
    }
    r1.send(stats(&a, c1 + 16 * NS)).await;
    let seal = matches!(
        point,
        CrashPoint::AfterManifest | CrashPoint::AfterTombstone
    );
    let at = if seal { T0 + DAY + GRACE } else { c1 + 60 * NS };
    assert!(r1.flush_at(at).await.is_err());
    let (_, handle) = r1.tee.into_parts();
    handle.abandon().await;

    clock.set(at + 60 * NS);
    let r2 = Rig::spawn(&root, &clock, tweak).await.unwrap();
    let report = r2.h().stats().recovery;
    assert!(files_named(&root, |n| n.ends_with(".tmp")).is_empty());
    let journals = files_named(&root.join("_stream_recorder/journal"), |_| true);
    assert!(journals.is_empty(), "{point:?}: {journals:?}");
    // No duplicates: every trade received instant appears once.
    let mut recvs = Vec::new();
    for dir in [part_dir(&root, StreamDataset::Trades, &a, T0)] {
        for seg in partition_segments(&dir).unwrap() {
            recvs.extend(read_i64(&seg, "received_at_ns"));
        }
    }
    let unique: BTreeSet<i64> = recvs.iter().copied().collect();
    assert_eq!(unique.len(), recvs.len());
    if point == CrashPoint::AfterTmpSync {
        // The lost span becomes collector_off at seal.
        r2.flush_at(T0 + DAY + GRACE).await.unwrap();
        let (m, _) = manifest(&part_dir(&root, StreamDataset::Trades, &a, T0), 1);
        assert!(m.gaps.iter().any(|g| g.reason == GapReason::CollectorOff
            && g.start_ns == c1 + 10 * NS
            && g.end_ns == at + 60 * NS));
    }
    let rows = rows_by_dataset(&root);
    r2.shutdown_at(at + 61 * NS).await;
    CrashOutcome {
        report,
        rows,
        _tmp: tmp,
    }
}

#[tokio::test]
async fn every_crash_point_recovers_exactly_the_journaled_rows() {
    let rows = |snap: i64, trades: i64, perp: i64| {
        BTreeMap::from([
            ("stream_book_deltas", 0),
            ("stream_book_snapshots", snap),
            ("stream_perp_stats", perp),
            ("stream_trades", trades),
        ])
    };
    let r = |journals, completed, tmp, open, dropped| RecoveryReport {
        journals_replayed: journals,
        segments_completed: completed,
        segments_abandoned: 0,
        tmp_removed: tmp,
        open_ledgers_removed: open,
        dropped_files_removed: dropped,
        unreferenced_ignored: 0,
    };
    let cases = [
        (CrashPoint::AfterTmpSync, r(0, 0, 2, 0, 0), rows(4, 3, 0)),
        (CrashPoint::AfterJournal, r(1, 2, 0, 0, 0), rows(4, 5, 1)),
        (CrashPoint::AfterRename, r(1, 0, 0, 0, 0), rows(4, 5, 1)),
        (CrashPoint::AfterApply, r(1, 0, 0, 0, 0), rows(4, 5, 1)),
        (CrashPoint::AfterManifest, r(0, 0, 0, 1, 0), rows(4, 5, 1)),
        (CrashPoint::AfterTombstone, r(0, 0, 0, 0, 2), rows(4, 0, 1)),
    ];
    for (point, report, expected) in cases {
        let out = crash_at(point).await;
        assert_eq!(out.report, report, "{point:?}");
        assert_eq!(out.rows, expected, "{point:?}");
    }
}

#[tokio::test]
async fn a_held_root_lock_rejects_a_second_recorder() {
    let tmp = TempRoot::new("lock");
    let clock = StepClock::at(T0);
    let first = Rig::spawn(&tmp.0, &clock, |_| {}).await.unwrap();
    match Rig::spawn(&tmp.0, &clock, |_| {}).await {
        Err(StreamError::Recorder(reason)) => assert!(reason.contains("locked")),
        Err(other) => panic!("expected StreamError::Recorder, got {other:?}"),
        Ok(_) => panic!("a second recorder took a held lock"),
    }
    first.shutdown_at(T0 + NS).await;
    // Released on shutdown.
    let again = Rig::spawn(&tmp.0, &clock, |_| {}).await.unwrap();
    again.shutdown_at(T0 + 2 * NS).await;
}

// ---------------------------------------------------------------------------------
// A3: retention and the disk budget.

/// Five dates of every dataset for one instrument; D0..D3 sealed, D4 open.
async fn five_dates(root: &Path) -> RecorderStats {
    let clock = StepClock::at(T0 + 12 * 3_600 * NS);
    let rig = Rig::spawn(root, &clock, |c| {
        c.retention = RetentionPolicy {
            book_deltas: None,
            book_snapshots: None,
            trades: None,
            perp_stats: None,
        }
    })
    .await
    .unwrap();
    let a = vk("binance:BTCUSDT");
    for day in 0..5 {
        let t = T0 + day * DAY + 12 * 3_600 * NS;
        rig.send(snap(&a, t, &[(100.0, 1.0), (99.9, 2.0)], &[(100.1, 1.0)]))
            .await;
        for i in 1..=3 {
            rig.send(delta(
                &a,
                t + i * NS,
                u64::try_from(i).unwrap(),
                BookSide::Bid,
                99.8,
                1.0,
            ))
            .await;
        }
        rig.send(trade(&a, t + 5 * NS, 100.0, 1.0, &format!("d{day}")))
            .await;
        rig.send(stats(&a, t + 6 * NS)).await;
        rig.flush_at(t + 10 * NS).await.unwrap();
    }
    let s = rig.h().stats();
    assert_eq!(s.partitions_sealed, 16);
    rig.shutdown_at(T0 + 4 * DAY + 12 * 3_600 * NS + 20 * NS)
        .await;
    s
}

fn tombstone(dir: &Path) -> Option<DroppedTombstone> {
    fs::read(dir.join("_dropped.json"))
        .ok()
        .map(|b| from_bytes(&b, "test").unwrap())
}

#[tokio::test]
async fn age_retention_drops_only_old_delta_partitions() {
    let tmp = TempRoot::new("age");
    let root = tmp.0.as_path();
    five_dates(root).await;
    let clock = StepClock::at(T0 + 4 * DAY + 13 * 3_600 * NS);
    let rig = Rig::spawn(root, &clock, |c| {
        c.retention = RetentionPolicy {
            book_deltas: Some(2),
            book_snapshots: None,
            trades: None,
            perp_stats: None,
        };
    })
    .await
    .unwrap();
    let a = vk("binance:BTCUSDT");
    for day in 0..5 {
        for ds in StreamDataset::ALL {
            let dir = part_dir(root, ds, &a, T0 + day * DAY);
            let dropped = ds == StreamDataset::BookDeltas && day < 2;
            match tombstone(&dir) {
                Some(t) => {
                    assert!(dropped, "{} day {day}", ds.dir_name());
                    assert_eq!(t.reason, "age");
                    assert_eq!(t.format, "sentinel.stream_partition_dropped");
                    assert!(dir.join("_v0001.manifest.json").is_file());
                    assert!(partition_segments(&dir).unwrap().is_empty());
                    assert!(files_named(&dir, |n| n.starts_with("seg-")).is_empty());
                }
                None => assert!(!dropped, "{} day {day}", ds.dir_name()),
            }
        }
    }
    rig.shutdown_at(T0 + 4 * DAY + 13 * 3_600 * NS + NS).await;
}

#[tokio::test]
async fn budget_drops_sealed_partitions_in_order_and_never_trades_or_open_ones() {
    let tmp = TempRoot::new("budget");
    let root = tmp.0.as_path();
    let before = five_dates(root).await;
    let budget = before.bytes_on_disk * 6 / 10;
    let clock = StepClock::at(T0 + 4 * DAY + 13 * 3_600 * NS);
    let rig = Rig::spawn(root, &clock, |c| {
        c.disk_budget_bytes = budget;
        c.retention = RetentionPolicy {
            book_deltas: None,
            book_snapshots: None,
            trades: None,
            perp_stats: None,
        };
    })
    .await
    .unwrap();
    let a = vk("binance:BTCUSDT");
    // Candidates in §4.6.7 order: oldest date, then deltas → snapshots → perp_stats.
    let order = [
        StreamDataset::BookDeltas,
        StreamDataset::BookSnapshots,
        StreamDataset::PerpStats,
    ];
    let mut candidates = Vec::new();
    for day in 0..4 {
        for ds in order {
            candidates.push(part_dir(root, ds, &a, T0 + day * DAY));
        }
    }
    let dropped: Vec<bool> = candidates.iter().map(|d| tombstone(d).is_some()).collect();
    let k = dropped.iter().take_while(|d| **d).count();
    assert!(k > 0);
    assert!(
        dropped[k..].iter().all(|d| !d),
        "drops are not a prefix of the order: {dropped:?}"
    );
    for d in &candidates[..k] {
        assert_eq!(tombstone(d).unwrap().reason, "budget");
        assert!(d.join("_v0001.manifest.json").is_file());
    }
    let s = rig.h().stats();
    assert!(s.bytes_on_disk <= budget * 9 / 10 || k == candidates.len());
    assert_eq!(s.over_budget, s.bytes_on_disk > budget);
    for day in 0..5 {
        assert!(tombstone(&part_dir(root, StreamDataset::Trades, &a, T0 + day * DAY)).is_none());
    }
    for ds in StreamDataset::ALL {
        let open = part_dir(root, ds, &a, T0 + 4 * DAY);
        assert!(tombstone(&open).is_none());
        assert!(open.join("_open.json").is_file());
    }
    assert_eq!(files_named(root, |n| n == "_dropped.json").len(), k);
    rig.shutdown_at(T0 + 4 * DAY + 13 * 3_600 * NS + NS).await;
}

#[tokio::test]
async fn an_impossible_budget_pauses_recording_into_over_budget_gaps() {
    let tmp = TempRoot::new("impossible");
    let root = tmp.0.as_path();
    five_dates(root).await;
    let start = T0 + 4 * DAY + 13 * 3_600 * NS;
    let clock = StepClock::at(start);
    let rig = Rig::spawn(root, &clock, |c| c.disk_budget_bytes = 1)
        .await
        .unwrap();
    assert!(rig.h().stats().over_budget);
    let a = vk("binance:BTCUSDT");
    let trades = part_dir(root, StreamDataset::Trades, &a, T0 + 4 * DAY);
    let segs_before = files_named(&trades, |n| n.starts_with("seg-")).len();
    rig.send(trade(&a, start + NS, 100.0, 1.0, "paused")).await;
    rig.flush_at(start + 2 * NS).await.unwrap();
    assert_eq!(rig.h().stats().budget_discarded, 1);
    assert_eq!(
        files_named(&trades, |n| n.starts_with("seg-")).len(),
        segs_before
    );
    rig.flush_at(T0 + 5 * DAY + GRACE).await.unwrap();
    let (m, _) = manifest(&trades, 1);
    assert!(m.gaps.iter().any(|g| g.reason == GapReason::OverBudget
        && g.start_ns == start
        && g.end_ns == T0 + 5 * DAY
        && g.detail == "disk budget exceeded"));
    rig.shutdown_at(T0 + 5 * DAY + GRACE + NS).await;
}

// ---------------------------------------------------------------------------------
// API guards.

#[tokio::test]
async fn config_and_topic_guards() {
    let tmp = TempRoot::new("guards");
    let clock = StepClock::at(T0);
    let mut cfg = config(&tmp.0, &clock);
    cfg.disk_budget_bytes = 0;
    assert!(matches!(
        RecorderHandle::spawn(cfg).await,
        Err(StreamError::Recorder(_))
    ));
    let rig = Rig::spawn(&tmp.0, &clock, |_| {}).await.unwrap();
    let figi = DataHubTopic::MarketTrade(Figi::parse("BBG000B9XRY4").unwrap());
    assert!(matches!(
        rig.h().watch(&figi).await,
        Err(StreamError::Recorder(_))
    ));
    assert!(matches!(
        rig.h().unwatch(&figi).await,
        Err(StreamError::Recorder(_))
    ));
    let defaults = RecorderConfig::new(PathBuf::from("x"));
    assert_eq!(defaults.channel_capacity, 16_384);
    assert_eq!(defaults.max_buffered_bytes, 32 * 1024 * 1024);
    assert_eq!(defaults.max_rows_per_segment, 250_000);
    assert_eq!(defaults.max_segment_age, Duration::from_secs(60));
    assert_eq!(defaults.zstd_level, 3);
    assert_eq!(defaults.seal_grace, Duration::from_secs(600));
    assert_eq!(defaults.disk_budget_bytes, 8 * 1024 * 1024 * 1024);
    assert_eq!(
        defaults.retention,
        RetentionPolicy {
            book_deltas: Some(7),
            book_snapshots: Some(30),
            trades: None,
            perp_stats: None,
        }
    );
    assert_eq!(
        PartKey::parse_rel("stream_trades/asset_class=PERP/venue=binance/date=2026-12-07")
            .map(|k| k.rel()),
        Some(String::from(
            "stream_trades/asset_class=PERP/venue=binance/date=2026-12-07"
        ))
    );
    rig.shutdown_at(T0 + NS).await;
}

// ---------------------------------------------------------------------------------
// Resync replay: a REST base snapshot and a buffered WS snapshot never merge.

/// REST resync order: a WS snapshot is buffered while the REST GET is in flight, then
/// both are published from one clock reading. The recorded book replays to the WS book,
/// not to a merge of the two snapshots. Polymarket also resyncs from REST
/// (`rest_resync`); Kalshi is never recorded (SPEC-0007 A6), so this test no longer uses it.
#[tokio::test]
async fn a_buffered_ws_snapshot_after_the_rest_base_replays_to_the_ws_book() {
    use crate::stream::perps::normalize::{TickRule, Units};
    use crate::stream::ws_supervisor::{
        BookFrame, CoreVenue, InstrumentSpec, SeqRule, SnapshotOutcome, StreamCore,
        SupervisorConfig, SupervisorStats, VenueEvent,
    };

    let tmp = TempRoot::new("resync");
    let root = tmp.0.as_path();
    let at = T0 + 12 * 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let k = vk("polymarket:12345");
    let mut core = StreamCore::new(
        CoreVenue {
            venue: "polymarket",
            provider: k.venue.clone(),
            rule: SeqRule::Contiguous,
            rest_resync: true,
        },
        &[InstrumentSpec {
            key: InstrumentKey::Venue(k.clone()),
            topics: [
                Some(DataHubTopic::PredictionBook(k.clone())),
                Some(DataHubTopic::PredictionTrade(k.clone())),
                None,
            ],
            units: Units::identity(),
            tick: TickRule::Fixed { tick: 0.01 },
        }],
        Arc::clone(&clock) as Arc<dyn Clock>,
        SupervisorConfig::default(),
        Arc::new(SupervisorStats::default()),
    );
    let now = tokio::time::Instant::now();
    let actions = core.begin_session(now);
    assert_eq!(actions.fetch, [(0, 1)]);
    // The WS snapshot is buffered while the REST snapshot is in flight.
    let mut ev = vec![VenueEvent::Snapshot {
        idx: 0,
        frame: BookFrame {
            timestamp_ns: at - NS,
            sequence: 1,
            bids: vec![(0.40, 300.0)],
            asks: vec![(0.50, 80.0)],
        },
    }];
    core.on_events(&mut ev, at, now);
    core.on_snapshot(
        0,
        1,
        SnapshotOutcome::Book(BookFrame {
            timestamp_ns: at - 2 * NS,
            sequence: 0,
            bids: vec![(0.40, 300.0), (0.42, 150.0), (0.44, 120.0)],
            asks: vec![(0.48, 10.0)],
        }),
        now,
    );
    let envs: Vec<MarketTickEnvelope> = core.drain().collect();
    let snap_stamps: Vec<i64> = envs
        .iter()
        .filter(|e| matches!(e.payload, MarketTickPayload::BookSnapshot(_)))
        .map(|e| e.received_at_ns)
        .collect();
    assert_eq!(snap_stamps.len(), 2);
    assert!(snap_stamps[0] < snap_stamps[1], "{snap_stamps:?}");
    for env in envs {
        env.validate().unwrap();
        rig.tee.publish(env).await.unwrap();
    }
    rig.flush_at(at + 10 * NS).await.unwrap();

    let snaps = partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    let book =
        reconstruct_book_from_segments(&snaps, &InstrumentKey::Venue(k.clone()), at + 10 * NS)
            .unwrap();
    assert_eq!(book.bids, levels(&[(0.40, 300.0)]));
    assert_eq!(book.asks, levels(&[(0.50, 80.0)]));
    assert_eq!(book.sequence, 1);
    // At the REST snapshot's own stamp the replay still sees the REST book alone.
    let base =
        reconstruct_book_from_segments(&snaps, &InstrumentKey::Venue(k.clone()), snap_stamps[0])
            .unwrap();
    assert_eq!(base.bids.len(), 3);
    assert_eq!(base.asks, levels(&[(0.48, 10.0)]));
    rig.shutdown_at(at + 20 * NS).await;
}

/// Defense in depth: two snapshots of one instrument stamped with the same
/// `received_at_ns` are recorded as successive books, the second replacing the first.
#[tokio::test]
async fn a_snapshot_with_a_repeated_stamp_replaces_the_previous_book_on_replay() {
    let tmp = TempRoot::new("dupstamp");
    let root = tmp.0.as_path();
    let at = T0 + 6 * 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let k = vk("polymarket:12345");
    rig.send(snap(&k, at, &[(0.40, 1.0), (0.39, 2.0)], &[(0.45, 3.0)]))
        .await;
    rig.send(snap(&k, at, &[(0.41, 5.0)], &[(0.43, 6.0), (0.44, 7.0)]))
        .await;
    rig.send(delta(&k, at, 101, BookSide::Bid, 0.42, 1.5)).await;
    rig.flush_at(at + 10 * NS).await.unwrap();

    let snaps = partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    let mut both = snaps.clone();
    both.extend(partition_segments(&part_dir(root, StreamDataset::BookDeltas, &k, at)).unwrap());
    let ids: BTreeSet<i64> = snaps
        .iter()
        .flat_map(|p| read_i64(p, "received_at_ns"))
        .collect();
    assert_eq!(ids, BTreeSet::from([at, at + 1]));
    let book =
        reconstruct_book_from_segments(&both, &InstrumentKey::Venue(k.clone()), at + 10 * NS)
            .unwrap();
    assert_eq!(book.bids, levels(&[(0.42, 1.5), (0.41, 5.0)]));
    assert_eq!(book.asks, levels(&[(0.43, 6.0), (0.44, 7.0)]));
    rig.shutdown_at(at + 20 * NS).await;
}

/// An empty snapshot (a resync to an empty book) writes one marker row (A7.3) and is
/// the base of later deltas: replay starts from an empty book, not from the older one.
#[tokio::test]
async fn an_empty_snapshot_is_the_replay_base_of_its_deltas() {
    let tmp = TempRoot::new("emptysnap");
    let root = tmp.0.as_path();
    let at = T0 + 7 * 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let k = vk("polymarket:12345");
    rig.send(snap(&k, at, &[(0.40, 1.0)], &[(0.45, 3.0)])).await;
    rig.send(snap(&k, at + NS, &[], &[])).await;
    rig.send(delta(&k, at + 2 * NS, 101, BookSide::Bid, 0.30, 2.0))
        .await;
    rig.flush_at(at + 10 * NS).await.unwrap();

    let mut both =
        partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    let deltas = partition_segments(&part_dir(root, StreamDataset::BookDeltas, &k, at)).unwrap();
    let sids: BTreeSet<u64> = deltas
        .iter()
        .flat_map(|p| {
            let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(p).unwrap())
                .unwrap()
                .build()
                .unwrap();
            reader
                .flat_map(|b| {
                    let b = b.unwrap();
                    let sid = b
                        .column_by_name("snapshot_id")
                        .unwrap()
                        .as_any()
                        .downcast_ref::<UInt64Array>()
                        .unwrap()
                        .values()
                        .to_vec();
                    sid
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(sids, BTreeSet::from([u64::try_from(at + NS).unwrap()]));
    // A7.3: the empty snapshot is one marker row; the snapshot with levels has none.
    let markers: Vec<SnapRow> = both
        .iter()
        .flat_map(|p| snap_rows(p))
        .filter(|r| r.6 == u16::MAX)
        .collect();
    assert_eq!(markers, [marker_row(&k, at + NS, 100)]);
    both.extend(deltas);
    let key = InstrumentKey::Venue(k.clone());
    let book = reconstruct_book_from_segments(&both, &key, at + 10 * NS).unwrap();
    assert_eq!(
        book.bids,
        levels(&[(0.30, 2.0)]),
        "live book is one bid at 0.30"
    );
    assert!(book.asks.is_empty(), "{:?}", book.asks);
    assert_eq!(book.sequence, 101);
    // Before the empty snapshot the replay still sees the first book.
    let before = reconstruct_book_from_segments(&both, &key, at + NS / 2).unwrap();
    assert_eq!(before.bids, levels(&[(0.40, 1.0)]));
    assert_eq!(before.asks, levels(&[(0.45, 3.0)]));
    rig.shutdown_at(at + 20 * NS).await;
}

/// With no earlier non-empty snapshot, the deltas on top of an empty snapshot replay
/// from an empty book instead of failing with "no snapshot".
#[tokio::test]
async fn deltas_on_a_first_empty_snapshot_replay_from_an_empty_book() {
    let tmp = TempRoot::new("emptyfirst");
    let root = tmp.0.as_path();
    let at = T0 + 8 * 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let k = vk("polymarket:12345");
    rig.send(snap(&k, at, &[], &[])).await;
    rig.send(delta(&k, at + NS, 101, BookSide::Ask, 0.55, 4.0))
        .await;
    rig.send(delta(&k, at + 2 * NS, 102, BookSide::Bid, 0.30, 2.0))
        .await;
    rig.flush_at(at + 10 * NS).await.unwrap();

    let mut both =
        partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    // A7.3: the empty snapshot is exactly one marker row.
    let marker: Vec<SnapRow> = both.iter().flat_map(|p| snap_rows(p)).collect();
    assert_eq!(marker, [marker_row(&k, at, 100)]);
    both.extend(partition_segments(&part_dir(root, StreamDataset::BookDeltas, &k, at)).unwrap());
    let key = InstrumentKey::Venue(k.clone());
    let book = reconstruct_book_from_segments(&both, &key, at + 10 * NS).unwrap();
    assert_eq!(book.bids, levels(&[(0.30, 2.0)]));
    assert_eq!(book.asks, levels(&[(0.55, 4.0)]));
    assert_eq!(book.sequence, 102);
    let mid = reconstruct_book_from_segments(&both, &key, at + NS).unwrap();
    assert!(mid.bids.is_empty());
    assert_eq!(mid.asks, levels(&[(0.55, 4.0)]));
    rig.shutdown_at(at + 20 * NS).await;
}

/// Inner publisher that rejects every book delta, like the SPEC-0006 broker when its
/// ring discards an envelope (overflow, or a delta while the hub book waits for a
/// snapshot). Everything else goes to a [`CapturingPublisher`].
#[derive(Debug, Default)]
struct RejectingDeltas {
    inner: CapturingPublisher,
    rejected: AtomicU64,
}

impl DataHubPublisher for RejectingDeltas {
    fn publish(
        &self,
        envelope: MarketTickEnvelope,
    ) -> impl std::future::Future<Output = Result<(), sentinel_core::CoreError>> + Send {
        let reject = matches!(envelope.payload, MarketTickPayload::BookDelta(_));
        let forward = (!reject).then(|| self.inner.publish(envelope));
        async move {
            match forward {
                Some(fut) => fut.await,
                None => {
                    self.rejected.fetch_add(1, Ordering::SeqCst);
                    Err(sentinel_core::CoreError::Provider("ring dropped".into()))
                }
            }
        }
    }
}

/// An envelope the hub's ring rejects is still recorded (the inner error is returned),
/// so the recorder never claims coverage over rows it never wrote. An invalid
/// envelope is never recorded.
#[tokio::test]
async fn envelopes_rejected_by_the_hub_ring_are_still_recorded() {
    let tmp = TempRoot::new("ringreject");
    let root = tmp.0.as_path();
    let at = T0 + NS;
    let clock = StepClock::at(at);
    let handle = RecorderHandle::spawn(config(root, &clock)).await.unwrap();
    let tee = RecordingPublisher::new(RejectingDeltas::default(), handle);
    let k = vk("binance:BTCUSDT");

    clock.set(at);
    tee.publish(snap(&k, at, &[(100.0, 1.0)], &[(101.0, 1.0)]))
        .await
        .unwrap();
    for i in 1..=10_i64 {
        let t = at + i * NS;
        clock.set(t);
        let price = 99.0 - f64::from(u32::try_from(i).unwrap()) * 0.5;
        let rejected = tee
            .publish(delta(
                &k,
                t,
                100 + u64::try_from(i).unwrap(),
                BookSide::Bid,
                price,
                2.0,
            ))
            .await;
        assert_eq!(
            rejected,
            Err(sentinel_core::CoreError::Provider("ring dropped".into())),
            "the inner error reaches the caller"
        );
        let t2 = t + NS / 2;
        clock.set(t2);
        tee.publish(trade(&k, t2, 100.5, 0.1, &format!("t{i}")))
            .await
            .unwrap();
    }
    // A topic/payload mismatch fails validation and is never recorded.
    let mut bad = trade(&k, at + 11 * NS, 100.5, 0.1, "bad");
    bad.topic = book_topic(&k);
    assert!(tee.publish(bad).await.is_err());

    tee.recorder().watch(&book_topic(&k)).await.unwrap();
    clock.set(at + 20 * NS);
    tee.recorder().flush().await.unwrap();
    assert_eq!(tee.recorder().stats().dropped_events, 0);

    let (inner, handle) = tee.into_parts();
    assert_eq!(inner.rejected.load(Ordering::SeqCst), 10);
    let rows = rows_by_dataset(root);
    assert_eq!(rows[StreamDataset::BookDeltas.dir_name()], 10, "{rows:?}");
    assert_eq!(rows[StreamDataset::BookSnapshots.dir_name()], 2, "{rows:?}");
    assert_eq!(rows[StreamDataset::Trades.dir_name()], 10, "{rows:?}");

    let deltas_dir = part_dir(root, StreamDataset::BookDeltas, &k, at);
    let mut both =
        partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    both.extend(partition_segments(&deltas_dir).unwrap());
    let book =
        reconstruct_book_from_segments(&both, &InstrumentKey::Venue(k.clone()), at + 20 * NS)
            .unwrap();
    assert_eq!(book.bids.len(), 11, "{:?}", book.bids);
    assert_eq!(book.sequence, 110);
    handle.shutdown().await.unwrap();
}

// ---------------------------------------------------------------------------------
// #29 follow-ups.

#[tokio::test]
async fn recovery_never_overwrites_an_existing_segment_with_a_bad_hash() {
    let tmp = TempRoot::new("nooverwrite");
    let root = tmp.0.clone();
    let c1 = T0 + 3_600 * NS;
    let clock = StepClock::at(c1);
    let r1 = Rig::spawn(&root, &clock, |_| {}).await.unwrap();
    let a = vk("binance:BTCUSDT");
    r1.h()
        .watch(&DataHubTopic::PerpBook(a.clone()))
        .await
        .unwrap();
    r1.send(snap(&a, c1, &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    r1.h().arm_crash(CrashPoint::AfterJournal).await.unwrap();
    for i in 1..=3 {
        r1.send(trade(&a, c1 + i * NS, 100.0, 1.0, &i.to_string()))
            .await;
    }
    assert!(r1.flush_at(c1 + 10 * NS).await.is_err());
    let (_, handle) = r1.tee.into_parts();
    handle.abandon().await;

    // Corruption: every journaled segment name now holds junk, next to a matching .tmp.
    let tmps = files_named(&root, |n| n.ends_with(".parquet.tmp"));
    assert!(!tmps.is_empty());
    let junk = b"not the journaled segment".to_vec();
    let mut finals = Vec::new();
    for t in &tmps {
        let fin = t.with_extension(""); // strips `.tmp`
        assert!(fin.to_string_lossy().ends_with(".parquet"));
        fs::write(&fin, &junk).unwrap();
        finals.push(fin);
    }
    let journals = || files_named(&root.join("_stream_recorder/journal"), |_| true);
    assert_eq!(journals().len(), 1);

    clock.set(c1 + 60 * NS);
    match Rig::spawn(&root, &clock, |_| {}).await {
        Err(StreamError::Integrity { reason, .. }) => {
            assert_eq!(reason, "rename target already exists");
        }
        Err(other) => panic!("expected StreamError::Integrity, got {other:?}"),
        Ok(_) => panic!("recovery overwrote an existing segment"),
    }
    // Nothing was overwritten, and recovery stopped before deleting anything.
    for fin in &finals {
        assert_eq!(fs::read(fin).unwrap(), junk, "{}", fin.display());
    }
    for t in &tmps {
        assert!(t.is_file(), "{}", t.display());
    }
    assert_eq!(journals().len(), 1);
}

#[tokio::test]
async fn long_live_run_claims_only_the_new_window() {
    let tmp = TempRoot::new("longrun");
    let root = tmp.0.as_path();
    let clock = StepClock::at(T0);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let a = vk("binance:BTCUSDT");
    rig.h()
        .watch(&DataHubTopic::PerpBook(a.clone()))
        .await
        .unwrap();
    rig.send(snap(&a, T0, &[(1.0, 1.0)], &[(1.1, 1.0)])).await;
    // One `Live` run of 3 days, flushed every hour.
    let end = T0 + 3 * DAY;
    let mut t = T0;
    while t <= end {
        rig.send(live(&a, t)).await;
        if (t - T0) % (3_600 * NS) == 0 {
            rig.flush_at(t).await.unwrap();
        }
        t += 10 * NS;
    }
    rig.flush_at(end + 30 * NS + GRACE).await.unwrap();
    assert_eq!(rig.h().stats().dropped_events, 0);
    for day in 0..3 {
        let d0 = T0 + day * DAY;
        for ds in StreamDataset::ALL {
            let (m, _) = manifest(&part_dir(root, ds, &a, d0), 1);
            let coverage: Vec<_> = m
                .coverage
                .iter()
                .map(|c| (c.instrument_key.as_str(), c.start_ns, c.end_ns))
                .collect();
            assert_eq!(
                coverage,
                [("binance:BTCUSDT", d0, d0 + DAY)],
                "day {day} {}",
                ds.dir_name()
            );
            assert!(
                m.gaps.is_empty(),
                "day {day} {}: {:?}",
                ds.dir_name(),
                m.gaps
            );
        }
    }
    rig.shutdown_at(end + 31 * NS + GRACE).await;
}

#[tokio::test(start_paused = true)]
async fn timer_flush_ingests_queued_events_before_claiming() {
    let tmp = TempRoot::new("drain");
    let clock = StepClock::at(T0);
    let period = Duration::from_secs(60);
    let rig = Rig::spawn(&tmp.0, &clock, |c| c.max_segment_age = period)
        .await
        .unwrap();
    let a = vk("binance:BTCUSDT");
    rig.h().watch(&trade_topic(&a)).await.unwrap();
    let mut sent = 0_u64;
    let mut recv = T0;
    // Queues `n` trades without yielding. Called right after `advance`, whose yield let
    // the timer driver fire the due tick: the writer then wakes with both the queued
    // trades and the tick ready, and either select arm must leave them on disk.
    let queue = |rig: &Rig, n: i64, recv: &mut i64| {
        let mut envs = Vec::new();
        for i in 0..n {
            *recv += NS;
            envs.push(trade(&a, *recv, 100.0, 1.0, &i.to_string()));
        }
        rig.clock.set(*recv);
        for env in envs {
            rig.tee.recorder().record(env);
        }
    };
    // Rows on disk once the writer went idle (well before the next tick).
    async fn settle(rig: &Rig, expected: u64) -> u64 {
        for _ in 0..100 {
            if rig.h().stats().rows_written >= expected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        rig.h().stats().rows_written
    }
    for _ in 0..8 {
        tokio::time::advance(period).await;
        queue(&rig, 5, &mut recv);
        sent += 5;
        assert_eq!(settle(&rig, sent).await, sent);
    }
    // A `Flush` caught by the drain is still answered.
    tokio::time::advance(period).await;
    queue(&rig, 5, &mut recv);
    sent += 5;
    {
        let mut flush = std::pin::pin!(rig.h().flush());
        assert!(futures_util::FutureExt::now_or_never(&mut flush).is_none());
        flush.await.unwrap();
    }
    assert_eq!(settle(&rig, sent).await, sent);
    // A `Shutdown` caught by the drain is answered and stops the writer.
    tokio::time::advance(period).await;
    queue(&rig, 5, &mut recv);
    sent += 5;
    let (_, handle) = rig.tee.into_parts();
    let mut shutdown = std::pin::pin!(handle.shutdown());
    assert!(futures_util::FutureExt::now_or_never(&mut shutdown).is_none());
    let stats = shutdown.await.unwrap();
    assert_eq!(stats.rows_written, sent);
}

// ---------------------------------------------------------------------------------
// A6: venue `kalshi` is never recorded (owner decision #45, SPEC-0036 A1).

const KALSHI_KEY: &str = "kalshi:KXBTCD-26DEC07-T100000";

fn is_kalshi_refusal(err: &StreamError) -> bool {
    matches!(err, StreamError::Recorder(m) if m == KALSHI_NEVER_RECORDED)
}

/// Every file below `root`, by relative path, with its bytes.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = Vec::new();
    walk(root, &mut all);
    all.into_iter()
        .map(|p| (rel_path(root, &p), fs::read(&p).unwrap()))
        .collect()
}

/// Every directory and file below `dir` (directories included, unlike `walk`).
fn every_path(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries {
        let p = e.unwrap().path();
        out.push(p.clone());
        if p.is_dir() {
            every_path(&p, out);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// No directory or file name below `root` names Kalshi, and no file holds a Kalshi
/// venue or key, except `skip` (a pre-existing partition left untouched), its contents
/// and the directories that contain it.
fn assert_no_kalshi(root: &Path, skip: Option<&Path>) {
    let mut paths = Vec::new();
    every_path(root, &mut paths);
    for p in paths {
        if skip.is_some_and(|s| p.starts_with(s) || s.starts_with(&p)) {
            continue;
        }
        let rel = rel_path(root, &p);
        assert!(!rel.to_ascii_lowercase().contains("kalshi"), "{rel}");
        if p.is_file() {
            let bytes = fs::read(&p).unwrap();
            assert!(!contains(&bytes, b"kalshi"), "{rel} holds a Kalshi venue");
            assert!(!contains(&bytes, b"KXBTCD"), "{rel} holds a Kalshi key");
        }
    }
}

/// Kalshi book, trade and status traffic, plus one Polymarket-topic trade whose
/// `source_provider` is `kalshi` (refused too: the partition path uses it).
fn kalshi_traffic(
    kx: &VenueInstrumentKey,
    pm: &VenueInstrumentKey,
    at: i64,
) -> Vec<MarketTickEnvelope> {
    let mut mixed = trade(pm, at + 3 * NS, 0.41, 2.0, "mixed");
    mixed.source_provider = kx.venue.clone();
    vec![
        live(kx, at),
        snap(kx, at + NS, &[(0.40, 10.0)], &[(0.45, 5.0)]),
        delta(kx, at + 2 * NS, 101, BookSide::Bid, 0.41, 3.0),
        trade(kx, at + 2 * NS, 0.42, 1.0, "k1"),
        status(kx, at + 4 * NS, StreamState::Stale, 31_000),
        status(kx, at + 5 * NS, StreamState::Resyncing, 0),
        mixed,
        status(kx, at + 6 * NS, StreamState::Closed, 0),
    ]
}

/// Publishes the Kalshi traffic through the tee without moving the clock, so a run with
/// it reads the same clock at every writer step as a run without it.
async fn publish_kalshi(
    rig: &Rig,
    kx: &VenueInstrumentKey,
    pm: &VenueInstrumentKey,
    at: i64,
) -> usize {
    let envs = kalshi_traffic(kx, pm, at);
    let n = envs.len();
    for env in envs {
        rig.tee.publish(env).await.unwrap();
    }
    n
}

/// One Polymarket script (watch, rows, flush, seal, shutdown). With `with_kalshi`, the
/// Kalshi traffic is interleaved through every host-facing entry point. Returns the
/// stats, the Kalshi envelopes published and the Kalshi envelopes `inner` received.
async fn a6_script(root: &Path, with_kalshi: bool) -> (RecorderStats, usize, usize) {
    let at = T0 + 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let pm = vk("polymarket:12345");
    let kx = vk(KALSHI_KEY);
    rig.h().watch(&book_topic(&pm)).await.unwrap();
    rig.h().watch(&trade_topic(&pm)).await.unwrap();
    if with_kalshi {
        for topic in [book_topic(&kx), trade_topic(&kx)] {
            let err = rig.h().watch(&topic).await.unwrap_err();
            assert!(is_kalshi_refusal(&err), "{err:?}");
            assert!(!err.to_string().contains("KXBTCD"));
            let err = rig.h().unwatch(&topic).await.unwrap_err();
            assert!(is_kalshi_refusal(&err), "{err:?}");
        }
    }
    let mut published = 0;
    rig.send(snap(&pm, at, &[(0.40, 1.0)], &[(0.45, 2.0)]))
        .await;
    if with_kalshi {
        published += publish_kalshi(&rig, &kx, &pm, at + NS).await;
    }
    rig.send(delta(&pm, at + 10 * NS, 101, BookSide::Bid, 0.41, 3.0))
        .await;
    rig.send(trade(&pm, at + 11 * NS, 0.42, 1.0, "p1")).await;
    rig.send(live(&pm, at + 20 * NS)).await;
    rig.flush_at(at + 30 * NS).await.unwrap();
    if with_kalshi {
        published += publish_kalshi(&rig, &kx, &pm, at + 31 * NS).await;
    }
    rig.send(trade(&pm, at + 50 * NS, 0.43, 1.0, "p2")).await;
    // Seal the day.
    rig.flush_at(T0 + DAY + GRACE).await.unwrap();
    clock.set(T0 + DAY + GRACE + NS);
    let (inner, handle) = rig.tee.into_parts();
    let forwarded = inner
        .envelopes()
        .iter()
        .filter(|e| e.source_provider == kx.venue)
        .count();
    let stats = handle.shutdown().await.unwrap();
    (stats, published, forwarded)
}

/// A6 at the host-facing entry points (`watch`, `unwatch`, the tee) and through the
/// writer's flush, seal and shutdown: the Kalshi traffic reaches `inner` and nothing
/// else, so the tree is byte-identical to the Polymarket-only run.
#[tokio::test]
async fn kalshi_is_refused_at_every_entry_point_and_writes_zero_bytes() {
    let only_pm = TempRoot::new("a6-pm");
    let with_kx = TempRoot::new("a6-kx");
    let (stats_pm, published_pm, forwarded_pm) = a6_script(&only_pm.0, false).await;
    let (stats_kx, published_kx, forwarded_kx) = a6_script(&with_kx.0, true).await;
    assert_eq!((published_pm, forwarded_pm), (0, 0));
    assert_eq!(published_kx, 16);
    // Live display is unaffected: every Kalshi envelope reached the inner publisher.
    assert_eq!(forwarded_kx, published_kx);
    // A refusal is not a loss.
    assert_eq!(stats_kx.dropped_events, 0);
    assert_eq!(stats_kx, stats_pm);
    assert!(stats_pm.rows_written > 0 && stats_pm.partitions_sealed > 0);

    let (a, b) = (tree(&only_pm.0), tree(&with_kx.0));
    assert!(a.keys().any(|k| k.ends_with(".parquet")));
    assert!(a.keys().any(|k| k.ends_with("_v0001.manifest.json")));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (path, bytes) in &a {
        assert!(b[path] == *bytes, "{path} differs");
    }
    assert_no_kalshi(&with_kx.0, None);
}

/// A6 defensive guards, each on its own: `RecorderHandle::record`, `Writer::watch`,
/// `Writer::ingest` and `PartKey::dir`.
#[tokio::test]
async fn kalshi_defensive_guards_hold_on_their_own() {
    let at = T0 + 3_600 * NS;
    let clock = StepClock::at(at);
    let pm = vk("polymarket:12345");
    let kx = vk(KALSHI_KEY);

    // `RecorderHandle::record` (the tee's crate-internal target).
    let tmp = TempRoot::new("a6-record");
    let root = tmp.0.as_path();
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    for env in kalshi_traffic(&kx, &pm, at) {
        rig.h().record(env);
    }
    rig.barrier(&pm).await;
    rig.flush_at(at + 10 * NS).await.unwrap();
    let stats = rig.shutdown_at(at + 20 * NS).await;
    assert_eq!((stats.rows_written, stats.dropped_events), (0, 0));
    assert_no_kalshi(root, None);

    // `Writer::watch` and `Writer::ingest`, driven directly.
    let tmp = TempRoot::new("a6-writer");
    let root = tmp.0.as_path();
    clock.set(at);
    let (mut w, _) = Writer::open(&config(root, &clock), Arc::new(Shared::default())).unwrap();
    w.watch(&kx, AssetClass::Pm);
    w.watch(&pm, AssetClass::Pm);
    for env in kalshi_traffic(&kx, &pm, at) {
        w.ingest(env, 0).unwrap();
    }
    clock.set(at + 10 * NS);
    w.flush_tick().unwrap();
    clock.set(T0 + DAY + GRACE);
    w.flush_tick().unwrap();
    drop(w);
    let state: RecorderState = from_bytes(
        &fs::read(root.join("_stream_recorder/state.json")).unwrap(),
        "test",
    )
    .unwrap();
    assert_eq!(state.spans.len(), 1);
    assert_eq!(state.spans[0].venue, "polymarket");
    assert!(files_named(root, |n| n.ends_with(".parquet")).is_empty());
    assert_no_kalshi(root, None);

    // `PartKey::dir`: the segment-open choke point fails closed and creates nothing.
    for ds in StreamDataset::ALL {
        let rel = format!(
            "{}/asset_class=PM/venue=kalshi/date=2026-12-07",
            ds.dir_name()
        );
        let pk = PartKey::parse_rel(&rel).unwrap();
        let err = pk.dir(root).unwrap_err();
        assert!(is_kalshi_refusal(&err), "{err:?}");
    }
    assert_no_kalshi(root, None);
    // The guard names the connector's venue id, and only that one.
    assert!(never_recorded(crate::stream::kalshi::VENUE));
    assert!(never_recorded("kalshi"));
    // Disk-parsed venues are not validated, so case is ignored (N1).
    assert!(never_recorded("KALSHI") && never_recorded("Kalshi"));
    for other in ["polymarket", "binance", "hyperliquid", "finnhub"] {
        assert!(!never_recorded(other), "{other}");
    }
}

/// A6 recovery: a restored Kalshi watch span is dropped, a pre-existing `venue=kalshi`
/// partition is never sealed, counted or written, and nothing else names Kalshi.
#[tokio::test]
async fn recovery_drops_kalshi_spans_and_never_writes_kalshi_partitions() {
    let tmp = TempRoot::new("a6-recovery");
    let root = tmp.0.clone();
    let at = T0 + 3_600 * NS;
    let clock = StepClock::at(at);
    let pm = vk("polymarket:12345");
    let kx = vk(KALSHI_KEY);
    let r1 = Rig::spawn(&root, &clock, |_| {}).await.unwrap();
    r1.h().watch(&book_topic(&pm)).await.unwrap();
    r1.send(snap(&pm, at + NS, &[(0.40, 1.0)], &[(0.45, 2.0)]))
        .await;
    r1.flush_at(at + 10 * NS).await.unwrap();
    r1.shutdown_at(at + 20 * NS).await;

    // A root as an earlier recorder could have left it: a Kalshi watch span in
    // `state.json` and a Kalshi partition with a ledger and a segment.
    let state_path = root.join("_stream_recorder/state.json");
    let mut state: RecorderState = from_bytes(&fs::read(&state_path).unwrap(), "test").unwrap();
    let mut span = state
        .spans
        .iter()
        .find(|s| s.venue == "polymarket")
        .unwrap()
        .clone();
    // By venue; by the instrument key's venue only (N4); in upper case (N1).
    let mut by_key = span.clone();
    by_key.instrument_key = format!("{KALSHI_KEY}-B");
    let mut upper = span.clone();
    upper.instrument_key = "KALSHI:KXBTCD-C".into();
    upper.venue = "KALSHI".into();
    span.instrument_key = kx.to_string();
    span.venue = kx.venue.to_string();
    state.spans.extend([span, by_key, upper]);
    state.spans.sort();
    fs::write(&state_path, to_bytes(&state).unwrap()).unwrap();
    let pm_dir = part_dir(&root, StreamDataset::BookSnapshots, &pm, at);
    let kx_dir = part_dir(&root, StreamDataset::BookSnapshots, &kx, at);
    fs::create_dir_all(&kx_dir).unwrap();
    fs::copy(pm_dir.join("_open.json"), kx_dir.join("_open.json")).unwrap();
    fs::write(
        kx_dir.join("seg-00000000000000000001-000001.parquet"),
        b"earlier bytes",
    )
    .unwrap();
    let before = tree(&kx_dir);
    // Leftover temporary data is removed by recovery step 2, like every `*.tmp`.
    let kx_tmp = kx_dir.join("seg-00000000000000000002-000002.parquet.tmp");
    fs::write(&kx_tmp, b"earlier temporary bytes").unwrap();

    // Restart after the day ended: downtime marks, seal and retention all run.
    let restart = T0 + DAY + GRACE + 3_600 * NS;
    clock.set(restart);
    let r2 = Rig::spawn(&root, &clock, |_| {}).await.unwrap();
    assert!(!kx_tmp.exists());
    assert_eq!(r2.h().stats().recovery.tmp_removed, 1);
    // `spawn` rewrote `state.json` at once, before any flush.
    let state_bytes = fs::read(&state_path).unwrap();
    assert!(!contains(&state_bytes, b"KXBTCD"));
    assert!(!contains(&state_bytes.to_ascii_lowercase(), b"kalshi"));
    let stats = r2.h().stats();
    // The Kalshi segment is skipped, not even counted as unreferenced.
    assert_eq!(stats.recovery.unreferenced_ignored, 0);
    let pm_bytes: u64 = files_named(&root, |n| n.starts_with("seg-") && n.ends_with(".parquet"))
        .iter()
        .filter(|p| !p.starts_with(&kx_dir))
        .map(|p| fs::metadata(p).unwrap().len())
        .sum();
    assert!(pm_bytes > 0);
    assert_eq!(stats.bytes_on_disk, pm_bytes);
    r2.flush_at(restart + NS).await.unwrap();
    r2.shutdown_at(restart + 2 * NS).await;

    // The Polymarket day was sealed; the Kalshi partition's other files are untouched.
    assert!(pm_dir.join("_v0001.manifest.json").exists());
    assert_eq!(tree(&kx_dir), before);
    let state: RecorderState = from_bytes(&fs::read(&state_path).unwrap(), "test").unwrap();
    assert!(!state.spans.is_empty());
    assert!(state.spans.iter().all(|s| s.venue == "polymarket"));
    assert_no_kalshi(&root, Some(&kx_dir));
}

/// A6 recovery: a pending journal naming a Kalshi partition fails `spawn` with the
/// refusal, naming the journal (N5), before any file is touched.
#[tokio::test]
async fn a_pending_journal_naming_a_kalshi_partition_fails_spawn() {
    let tmp = TempRoot::new("a6-journal");
    let root = tmp.0.clone();
    let c1 = T0 + 3_600 * NS;
    let clock = StepClock::at(c1);
    let pm = vk("polymarket:12345");
    let r1 = Rig::spawn(&root, &clock, |_| {}).await.unwrap();
    r1.h().watch(&book_topic(&pm)).await.unwrap();
    r1.send(snap(&pm, c1, &[(0.40, 1.0)], &[(0.45, 2.0)])).await;
    r1.h().arm_crash(CrashPoint::AfterJournal).await.unwrap();
    assert!(r1.flush_at(c1 + 10 * NS).await.is_err());
    let (_, handle) = r1.tee.into_parts();
    handle.abandon().await;

    let journals = files_named(&root.join("_stream_recorder/journal"), |_| true);
    assert_eq!(journals.len(), 1);
    let text = fs::read_to_string(&journals[0]).unwrap();
    assert!(text.contains("venue=polymarket"));
    fs::write(
        &journals[0],
        text.replace("venue=polymarket", "venue=kalshi"),
    )
    .unwrap();
    let before = tree(&root);
    let journal_rel = rel_path(&root, &journals[0]);
    assert!(!journal_rel.to_ascii_lowercase().contains("kalshi"));

    clock.set(c1 + 60 * NS);
    match Rig::spawn(&root, &clock, |_| {}).await {
        Err(StreamError::Recorder(m)) => {
            assert_eq!(
                m,
                format!("{KALSHI_NEVER_RECORDED}: pending journal {journal_rel}")
            );
            assert!(m.starts_with(KALSHI_NEVER_RECORDED) && !m.contains("KXBTCD"));
        }
        Err(other) => panic!("expected the A6 refusal, got {other:?}"),
        Ok(_) => panic!("recovery replayed a Kalshi journal"),
    }
    assert_eq!(tree(&root), before);
}

/// A6 recovery (F1): a Polymarket journal whose `state` holds Kalshi watch spans is
/// replayed, and the `state.json` that its apply writes holds no Kalshi span.
#[tokio::test]
async fn a_replayed_journal_never_writes_a_kalshi_span_into_state() {
    let tmp = TempRoot::new("a6-journal-state");
    let root = tmp.0.clone();
    let c1 = T0 + 3_600 * NS;
    let clock = StepClock::at(c1);
    let pm = vk("polymarket:12345");
    let r1 = Rig::spawn(&root, &clock, |_| {}).await.unwrap();
    r1.h().watch(&book_topic(&pm)).await.unwrap();
    r1.send(snap(&pm, c1, &[(0.40, 1.0)], &[(0.45, 2.0)])).await;
    r1.h().arm_crash(CrashPoint::AfterJournal).await.unwrap();
    assert!(r1.flush_at(c1 + 10 * NS).await.is_err());
    let (_, handle) = r1.tee.into_parts();
    handle.abandon().await;

    let journals = files_named(&root.join("_stream_recorder/journal"), |_| true);
    assert_eq!(journals.len(), 1);
    let mut j: Journal = from_bytes(&fs::read(&journals[0]).unwrap(), "test").unwrap();
    let mut span = j.state.spans[0].clone();
    let mut by_key = span.clone();
    by_key.instrument_key = format!("{KALSHI_KEY}-B");
    span.instrument_key = KALSHI_KEY.into();
    span.venue = "kalshi".into();
    j.state.spans.extend([span, by_key]);
    j.state.spans.sort();
    fs::write(&journals[0], to_bytes(&j).unwrap()).unwrap();

    clock.set(c1 + 60 * NS);
    let r2 = Rig::spawn(&root, &clock, |_| {}).await.unwrap();
    assert_eq!(r2.h().stats().recovery.journals_replayed, 1);
    let state_path = root.join("_stream_recorder/state.json");
    let check = || {
        let bytes = fs::read(&state_path).unwrap();
        assert!(!contains(&bytes, b"KXBTCD"));
        let state: RecorderState = from_bytes(&bytes, "test").unwrap();
        assert_eq!(state.spans.len(), 1);
        assert_eq!(state.spans[0].venue, "polymarket");
    };
    check();
    r2.flush_at(c1 + 70 * NS).await.unwrap();
    r2.shutdown_at(c1 + 80 * NS).await;
    check();
    assert_no_kalshi(&root, None);
}

/// A6 (F2): leftover never-recorded partitions are counted and reported in ONE `warn`
/// with the count and a fixed remediation only; they are not purged or counted in
/// `bytes_on_disk`.
#[test]
fn leftover_kalshi_partitions_get_one_count_only_warning() {
    let tmp = TempRoot::new("a6-warn");
    let root = tmp.0.as_path();
    let kx = vk(KALSHI_KEY);
    let at = T0 + 3_600 * NS;
    let mut dirs = vec![
        part_dir(root, StreamDataset::BookSnapshots, &kx, at),
        part_dir(root, StreamDataset::Trades, &kx, at),
    ];
    // Upper case, as a disk path may hold it (N1).
    dirs.push(root.join("stream_book_deltas/asset_class=PM/venue=KALSHI/date=2026-12-07"));
    for d in &dirs {
        fs::create_dir_all(d).unwrap();
        fs::write(
            d.join("seg-00000000000000000001-000001.parquet"),
            b"earlier bytes",
        )
        .unwrap();
    }
    let before = tree(root);
    let clock = StepClock::at(at);
    let shared = Arc::new(Shared::default());
    let (logs, w) = {
        let (_guard, buf) = crate::stream::test_support::capture_logs();
        let w = Writer::open(&config(root, &clock), Arc::clone(&shared)).unwrap();
        (crate::stream::test_support::logged(&buf), w)
    };
    drop(w);
    let warnings: Vec<&str> = logs
        .lines()
        .filter(|l| l.contains("never-recorded venue"))
        .collect();
    assert_eq!(warnings.len(), 1, "{logs}");
    assert!(warnings[0].contains("WARN"), "{}", warnings[0]);
    assert!(
        warnings[0].contains(
            "3 partitions of a never-recorded venue under parquet_root; delete them (#45)"
        ),
        "{}",
        warnings[0]
    );
    assert!(warnings[0].contains("partitions=3"), "{}", warnings[0]);
    assert!(!logs.to_ascii_lowercase().contains("kalshi"), "{logs}");
    assert!(!logs.contains("KXBTCD"), "{logs}");
    // Not purged, not counted.
    assert_eq!(shared.bytes_on_disk.load(Ordering::Relaxed), 0);
    let after = tree(root);
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{path}");
    }
}

/// A6 (F3): the `RecorderHandle::record` guard on its own. With the writer stopped,
/// `try_send` fails, so an unguarded envelope would count a drop; a Kalshi envelope
/// does not, while a Polymarket one does (the control).
#[tokio::test]
async fn the_record_guard_alone_keeps_kalshi_off_the_drop_count() {
    let tmp = TempRoot::new("a6-record-alone");
    let root = tmp.0.as_path();
    let at = T0 + 3_600 * NS;
    let clock = StepClock::at(at);
    let pm = vk("polymarket:12345");
    let kx = vk(KALSHI_KEY);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    rig.h().watch(&book_topic(&pm)).await.unwrap();
    rig.send(snap(&pm, at, &[(0.40, 1.0)], &[(0.45, 2.0)]))
        .await;
    rig.h().arm_crash(CrashPoint::AfterJournal).await.unwrap();
    assert!(rig.flush_at(at + 10 * NS).await.is_err());
    // The writer task ends after the failed flush and drops its receiver.
    for _ in 0..1_000 {
        if rig.h().tx.is_closed() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(rig.h().tx.is_closed());
    for env in kalshi_traffic(&kx, &pm, at + 20 * NS) {
        rig.h().record(env);
    }
    assert_eq!(rig.h().stats().dropped_events, 0);
    rig.h()
        .record(trade(&pm, at + 30 * NS, 0.42, 1.0, "control"));
    assert_eq!(rig.h().stats().dropped_events, 1);
    let (_, handle) = rig.tee.into_parts();
    handle.abandon().await;
}

/// A6: no recorder source file (write paths included) carries a `"kalshi"` literal or
/// the old Kalshi tick rule; the only Kalshi name is the connector's `VENUE`.
#[test]
fn recorder_sources_carry_no_kalshi_literal() {
    for (name, src) in [
        ("mod.rs", include_str!("mod.rs")),
        ("writer.rs", include_str!("writer.rs")),
        ("ledger.rs", include_str!("ledger.rs")),
        ("segment.rs", include_str!("segment.rs")),
        ("rollup.rs", include_str!("rollup.rs")),
    ] {
        assert!(!src.contains("\"kalshi\""), "{name}");
        assert!(!src.contains("fixed:0.01"), "{name}");
    }
}

// ---------------------------------------------------------------------------------
// A7: book-chain breaks on recorder loss, and the empty-book marker row (synthetic
// polymarket and binance keys only).

/// `(instrument_key, timestamp_ns, received_at_ns, snapshot_id, sequence, side, level,
/// price, size)` of a `stream_book_snapshots` row.
type SnapRow = (String, i64, i64, u64, u64, u8, u16, f64, f64);

fn batches(path: &Path) -> Vec<arrow::array::RecordBatch> {
    ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path).unwrap())
        .unwrap()
        .build()
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn column<'a, T: 'static>(b: &'a arrow::array::RecordBatch, name: &str) -> &'a T {
    b.column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<T>()
        .unwrap()
}

/// Every row of a `stream_book_snapshots` segment, every column.
fn snap_rows(path: &Path) -> Vec<SnapRow> {
    let mut out = Vec::new();
    for b in batches(path) {
        let key: &StringArray = column(&b, "instrument_key");
        let ts: &Int64Array = column(&b, "timestamp_ns");
        let recv: &Int64Array = column(&b, "received_at_ns");
        let sid: &UInt64Array = column(&b, "snapshot_id");
        let seq: &UInt64Array = column(&b, "sequence");
        let side: &UInt8Array = column(&b, "side");
        let level: &UInt16Array = column(&b, "level");
        let price: &Float64Array = column(&b, "price");
        let size: &Float64Array = column(&b, "size");
        for i in 0..b.num_rows() {
            out.push((
                key.value(i).to_owned(),
                ts.value(i),
                recv.value(i),
                sid.value(i),
                seq.value(i),
                side.value(i),
                level.value(i),
                price.value(i),
                size.value(i),
            ));
        }
    }
    out
}

/// `(instrument_key, received_at_ns, snapshot_id)` of every row of the delta segments
/// of a partition, in segment then row order.
fn delta_rows(dir: &Path) -> Vec<(String, i64, u64)> {
    let mut out = Vec::new();
    for seg in partition_segments(dir).unwrap() {
        for b in batches(&seg) {
            let key: &StringArray = column(&b, "instrument_key");
            let recv: &Int64Array = column(&b, "received_at_ns");
            let sid: &UInt64Array = column(&b, "snapshot_id");
            for i in 0..b.num_rows() {
                out.push((key.value(i).to_owned(), recv.value(i), sid.value(i)));
            }
        }
    }
    out
}

/// The A7.3 marker row of an empty [`snap`] received at `recv`.
fn marker_row(k: &VenueInstrumentKey, recv: i64, seq: u64) -> SnapRow {
    (
        k.to_string(),
        recv - 1_000_000,
        recv,
        u64::try_from(recv).unwrap(),
        seq,
        0,
        u16::MAX,
        0.0,
        0.0,
    )
}

fn id(ns: i64) -> u64 {
    u64::try_from(ns).unwrap()
}

/// `(instrument_key, start_ns, end_ns)` of the `no_base_snapshot` marks of a ledger.
fn no_base_marks(ledger: &OpenLedger) -> Vec<(Option<String>, i64, i64)> {
    ledger
        .marks
        .iter()
        .filter(|m| m.reason == GapReason::NoBaseSnapshot)
        .map(|m| (m.instrument_key.clone(), m.start_ns, m.end_ns))
        .collect()
}

fn coverage_of(ledger: &OpenLedger) -> Vec<(String, i64, i64)> {
    ledger
        .coverage
        .iter()
        .map(|c| (c.instrument_key.clone(), c.start_ns, c.end_ns))
        .collect()
}

/// A7.1 (i), A7.5: a full channel between a recorded snapshot and later deltas breaks
/// every running chain at the start of the `recorder_dropped` mark. Later deltas are
/// skipped until the next snapshot, the sealed ledger shows `recorder_dropped` then
/// `no_base_snapshot`, and replay inside the span returns the pre-drop book.
#[tokio::test]
async fn a_full_channel_breaks_every_running_chain_until_the_next_snapshot() {
    let tmp = TempRoot::new("a7-drop");
    let root = tmp.0.as_path();
    let t = |s: i64| T0 + 3_600 * NS + s * NS;
    let clock = StepClock::at(t(0));
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let btc = vk("binance:BTCUSDT");
    let pm = vk("polymarket:12345");
    let both = [&btc, &pm];
    for k in both {
        rig.h().watch(&book_topic(k)).await.unwrap();
    }
    for k in both {
        rig.send(snap(k, t(0), &[(0.40, 1.0)], &[(0.45, 1.0)]))
            .await;
        rig.send(delta(k, t(1), 101, BookSide::Bid, 0.40, 2.0))
            .await;
        rig.send(live(k, t(10))).await;
    }
    rig.barrier(&btc).await;
    rig.h().simulate_drops(2);
    for k in both {
        rig.send(delta(k, t(20), 102, BookSide::Bid, 0.39, 5.0))
            .await;
        rig.send(live(k, t(20))).await;
        rig.send(live(k, t(30))).await;
    }
    rig.send(snap(&btc, t(40), &[(0.41, 1.0)], &[(0.46, 1.0)]))
        .await;
    rig.send(delta(&btc, t(41), 103, BookSide::Bid, 0.41, 3.0))
        .await;
    rig.send(snap(&pm, t(45), &[(0.41, 1.0)], &[(0.46, 1.0)]))
        .await;
    rig.send(delta(&pm, t(46), 103, BookSide::Bid, 0.41, 3.0))
        .await;
    for s in (50..=90).step_by(10) {
        for k in both {
            rig.send(live(k, t(s))).await;
        }
    }
    for k in both {
        rig.send(status(k, t(95), StreamState::Closed, 0)).await;
    }
    // The flush is the ordering point here: a `watch` barrier would reopen the spans.
    rig.flush_at(T0 + DAY + GRACE).await.unwrap();
    let s = rig.h().stats();
    assert_eq!((s.dropped_events, s.chain_breaks), (2, 2));

    for (k, restart) in [(&btc, t(40)), (&pm, t(45))] {
        let key = k.to_string();
        let deltas = part_dir(root, StreamDataset::BookDeltas, k, T0);
        // No recorded delta after the drop carries the pre-drop snapshot_id.
        assert_eq!(
            delta_rows(&deltas),
            [
                (key.clone(), t(1), id(t(0))),
                (key.clone(), restart + NS, id(restart)),
            ]
        );
        let (m, _) = manifest(&deltas, 1);
        assert_eq!(
            gap_set(&m),
            BTreeSet::from([
                (
                    key.clone(),
                    t(10),
                    t(20),
                    GapReason::RecorderDropped,
                    String::from("2 events dropped"),
                ),
                (
                    key.clone(),
                    t(20),
                    restart,
                    GapReason::NoBaseSnapshot,
                    String::from("no base snapshot"),
                ),
            ])
        );
        let mut segs =
            partition_segments(&part_dir(root, StreamDataset::BookSnapshots, k, T0)).unwrap();
        segs.extend(partition_segments(&deltas).unwrap());
        let ik = InstrumentKey::Venue(k.clone());
        // Inside the span: the pre-drop book, stale but never mis-chained.
        let stale = reconstruct_book_from_segments(&segs, &ik, t(30)).unwrap();
        assert_eq!(stale.bids, levels(&[(0.40, 2.0)]));
        assert_eq!(stale.asks, levels(&[(0.45, 1.0)]));
        // After the next snapshot: the new book.
        let fresh = reconstruct_book_from_segments(&segs, &ik, t(90)).unwrap();
        assert_eq!(fresh.bids, levels(&[(0.41, 3.0)]));
        assert_eq!(fresh.asks, levels(&[(0.46, 1.0)]));
    }
    rig.shutdown_at(T0 + DAY + GRACE + NS).await;
}

/// A7.1 (ii), A7.5: a delta discarded over budget breaks its own instrument's chain
/// only; the other instrument's chain and delta coverage are unchanged.
#[tokio::test]
async fn a_delta_discarded_over_budget_breaks_only_its_own_chain() {
    let tmp = TempRoot::new("a7-budget");
    let root = tmp.0.as_path();
    let s0 = T0 + DAY - 400 * NS;
    let d1 = T0 + DAY;
    let u = |s: i64| d1 + GRACE + s * NS;
    let clock = StepClock::at(s0);
    let rig = Rig::spawn(root, &clock, |c| c.disk_budget_bytes = 1)
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    let eth = vk("binance:ETHUSDT");
    for k in [&btc, &eth] {
        rig.h().watch(&book_topic(k)).await.unwrap();
    }
    for k in [&btc, &eth] {
        rig.send(snap(k, s0 + NS, &[(100.0, 1.0)], &[(100.1, 1.0)]))
            .await;
        rig.send(delta(k, s0 + 2 * NS, 101, BookSide::Bid, 100.0, 2.0))
            .await;
    }
    // The retention pass 300 s after spawn finds the open partitions over budget.
    rig.flush_at(s0 + 300 * NS).await.unwrap();
    assert!(rig.h().stats().over_budget);
    rig.send(delta(&btc, s0 + 310 * NS, 102, BookSide::Ask, 100.1, 0.0))
        .await;
    // Once broken, a later paused delta is skipped by the no-base rule before the
    // budget check: it is not a recordable row, so `budget_discarded` stays 1.
    rig.send(delta(&btc, s0 + 320 * NS, 103, BookSide::Ask, 100.1, 1.0))
        .await;
    rig.barrier(&btc).await;
    let s = rig.h().stats();
    assert_eq!((s.budget_discarded, s.chain_breaks), (1, 1));
    // Date D seals at D+1 00:10; dropping its partitions resumes recording.
    rig.flush_at(d1 + GRACE).await.unwrap();
    assert!(!rig.h().stats().over_budget);
    rig.send(delta(&eth, u(1), 102, BookSide::Bid, 99.9, 1.0))
        .await;
    rig.send(delta(&btc, u(2), 103, BookSide::Bid, 99.9, 1.0))
        .await;
    rig.send(snap(&btc, u(3), &[(101.0, 1.0)], &[(101.1, 1.0)]))
        .await;
    rig.send(delta(&btc, u(4), 104, BookSide::Bid, 101.0, 2.0))
        .await;
    rig.flush_at(u(10)).await.unwrap();
    let s = rig.h().stats();
    assert_eq!((s.budget_discarded, s.chain_breaks), (1, 1));

    let (b, e) = (btc.to_string(), eth.to_string());
    let deltas = part_dir(root, StreamDataset::BookDeltas, &btc, d1);
    // `eth` still chains to its pre-pause snapshot; `btc` restarts at its next one.
    assert_eq!(
        delta_rows(&deltas),
        [(e.clone(), u(1), id(s0 + NS)), (b.clone(), u(4), id(u(3)))]
    );
    let ledger = open_ledger(&deltas);
    assert_eq!(no_base_marks(&ledger), [(Some(b.clone()), d1, u(3))]);
    assert_eq!(coverage_of(&ledger), [(b, u(3), u(10)), (e, u(1), u(10))]);
    rig.shutdown_at(u(20)).await;
}

/// A7.1 (iii), A7.5: a late snapshot discarded for a dropped partition breaks its own
/// instrument's chain only.
#[tokio::test]
async fn a_snapshot_discarded_for_a_dropped_partition_breaks_only_its_own_chain() {
    let tmp = TempRoot::new("a7-dropped");
    let root = tmp.0.as_path();
    let s0 = T0 + DAY - 120 * NS;
    let d1 = T0 + DAY;
    let u = |s: i64| d1 + GRACE + s * NS;
    let clock = StepClock::at(s0);
    let rig = Rig::spawn(root, &clock, |c| c.retention.book_snapshots = Some(0))
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    let eth = vk("binance:ETHUSDT");
    for k in [&btc, &eth] {
        rig.h().watch(&book_topic(k)).await.unwrap();
    }
    for k in [&btc, &eth] {
        rig.send(snap(k, s0 + NS, &[(100.0, 1.0)], &[(100.1, 1.0)]))
            .await;
        rig.send(delta(k, s0 + 2 * NS, 101, BookSide::Bid, 100.0, 2.0))
            .await;
    }
    // Date D seals at D+1 00:10, and the age pass drops its snapshots (keep 0 days).
    rig.flush_at(d1 + GRACE).await.unwrap();
    assert!(part_dir(root, StreamDataset::BookSnapshots, &btc, T0)
        .join("_dropped.json")
        .is_file());
    // A late `btc` snapshot, stamped in D after its last one, is discarded.
    rig.clock.set(u(0));
    rig.tee
        .publish(snap(&btc, s0 + 10 * NS, &[(100.5, 1.0)], &[(100.6, 1.0)]))
        .await
        .unwrap();
    rig.barrier(&btc).await;
    let s = rig.h().stats();
    assert_eq!((s.late_discarded, s.chain_breaks), (2, 1));
    rig.send(delta(&eth, u(1), 102, BookSide::Bid, 99.9, 1.0))
        .await;
    rig.send(delta(&btc, u(2), 102, BookSide::Bid, 99.9, 1.0))
        .await;
    rig.send(snap(&btc, u(3), &[(101.0, 1.0)], &[(101.1, 1.0)]))
        .await;
    rig.send(delta(&btc, u(4), 103, BookSide::Bid, 101.0, 2.0))
        .await;
    rig.flush_at(u(10)).await.unwrap();
    assert_eq!(rig.h().stats().chain_breaks, 1);

    let (b, e) = (btc.to_string(), eth.to_string());
    let deltas = part_dir(root, StreamDataset::BookDeltas, &btc, d1);
    assert_eq!(
        delta_rows(&deltas),
        [(e.clone(), u(1), id(s0 + NS)), (b.clone(), u(4), id(u(3)))]
    );
    let ledger = open_ledger(&deltas);
    assert_eq!(no_base_marks(&ledger), [(Some(b.clone()), d1, u(3))]);
    assert_eq!(coverage_of(&ledger), [(b, u(3), u(10)), (e, u(1), u(10))]);
    rig.shutdown_at(u(20)).await;
}

/// A7.1, A7.5: a lost trade breaks nothing, and a channel drop counts only the
/// instruments whose chain is running.
#[tokio::test]
async fn a_lost_trade_breaks_nothing_and_a_chainless_instrument_is_not_counted() {
    let tmp = TempRoot::new("a7-trade");
    let root = tmp.0.as_path();
    let s0 = T0 + DAY - 120 * NS;
    let d1 = T0 + DAY;
    let u = |s: i64| d1 + GRACE + s * NS;
    let clock = StepClock::at(s0);
    let rig = Rig::spawn(root, &clock, |c| c.retention.trades = Some(0))
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    let sol = vk("binance:SOLUSDT");
    rig.h().watch(&book_topic(&btc)).await.unwrap();
    rig.h().watch(&trade_topic(&sol)).await.unwrap();
    rig.send(snap(&btc, s0 + NS, &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    rig.send(delta(&btc, s0 + 2 * NS, 101, BookSide::Bid, 100.0, 2.0))
        .await;
    rig.send(trade(&btc, s0 + 3 * NS, 100.0, 1.0, "b1")).await;
    rig.send(trade(&sol, s0 + 4 * NS, 20.0, 1.0, "s1")).await;
    // Date D seals at D+1 00:10, and the age pass drops its trades (keep 0 days).
    rig.flush_at(d1 + GRACE).await.unwrap();
    assert!(part_dir(root, StreamDataset::Trades, &btc, T0)
        .join("_dropped.json")
        .is_file());
    // A late `btc` trade for the dropped partition is lost: the chain still runs.
    rig.clock.set(u(0));
    rig.tee
        .publish(trade(&btc, s0 + 10 * NS, 100.0, 1.0, "late"))
        .await
        .unwrap();
    rig.send(delta(&btc, u(1), 102, BookSide::Bid, 99.9, 1.0))
        .await;
    rig.barrier(&btc).await;
    let s = rig.h().stats();
    assert_eq!((s.late_discarded, s.chain_breaks), (1, 0));
    // A channel drop breaks `btc`'s running chain; `sol` has none and is not counted.
    rig.h().simulate_drops(1);
    rig.send(delta(&btc, u(2), 103, BookSide::Bid, 99.8, 1.0))
        .await;
    rig.barrier(&btc).await;
    assert_eq!(rig.h().stats().chain_breaks, 1);
    // A second drop finds no running chain at all.
    rig.h().simulate_drops(1);
    rig.send(trade(&sol, u(3), 20.0, 1.0, "s2")).await;
    rig.barrier(&btc).await;
    let s = rig.h().stats();
    assert_eq!((s.dropped_events, s.chain_breaks), (2, 1));
    rig.flush_at(u(10)).await.unwrap();
    assert_eq!(
        delta_rows(&part_dir(root, StreamDataset::BookDeltas, &btc, d1)),
        [(btc.to_string(), u(1), id(s0 + NS))]
    );
    rig.shutdown_at(u(20)).await;
}

/// A7.3, A7.5: an empty snapshot with no later delta writes exactly one marker row and
/// replays to an empty book; a snapshot with levels writes no marker.
#[tokio::test]
async fn an_empty_snapshot_writes_one_marker_row_and_replays_to_an_empty_book() {
    let tmp = TempRoot::new("a7-marker");
    let root = tmp.0.as_path();
    let at = T0 + 9 * 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let k = vk("polymarket:12345");
    rig.send(snap(&k, at, &[(0.40, 1.0)], &[(0.45, 3.0)])).await;
    rig.send(snap(&k, at + NS, &[], &[])).await;
    rig.flush_at(at + 10 * NS).await.unwrap();

    let segs = partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    let rows: Vec<SnapRow> = segs.iter().flat_map(|p| snap_rows(p)).collect();
    let key = k.to_string();
    assert_eq!(
        rows,
        [
            (
                key.clone(),
                at - 1_000_000,
                at,
                id(at),
                100,
                0,
                0,
                0.40,
                1.0
            ),
            (key, at - 1_000_000, at, id(at), 100, 1, 0, 0.45, 3.0),
            marker_row(&k, at + NS, 100),
        ]
    );
    // The marker counts as one row.
    assert_eq!(rig.h().stats().rows_written, 3);
    let ik = InstrumentKey::Venue(k.clone());
    let empty = reconstruct_book_from_segments(&segs, &ik, at + 10 * NS).unwrap();
    assert!(empty.bids.is_empty() && empty.asks.is_empty(), "{empty:?}");
    assert_eq!(
        (empty.timestamp_ns, empty.sequence),
        (at + NS - 1_000_000, 100)
    );
    // Before the empty snapshot the replay still sees the first book.
    let before = reconstruct_book_from_segments(&segs, &ik, at + NS / 2).unwrap();
    assert_eq!(before.bids, levels(&[(0.40, 1.0)]));
    assert_eq!(before.asks, levels(&[(0.45, 3.0)]));
    rig.shutdown_at(at + 20 * NS).await;
}

/// A7.1 under sustained overflow: every snapshot restarts the chain and the next drop
/// breaks it again at that snapshot (Hyperliquid sends only snapshots). The touching
/// no-base spans stay one entry and one mark instead of growing per cycle.
#[tokio::test]
async fn back_to_back_breaks_keep_one_merged_no_base_span() {
    let tmp = TempRoot::new("a7-merge");
    let root = tmp.0.as_path();
    let at = T0 + 3_600 * NS;
    let ms = 1_000_000;
    let r = |i: i64| at + i * ms;
    let clock = StepClock::at(at);
    let shared = Arc::new(Shared::default());
    let (mut w, _) = Writer::open(&config(root, &clock), Arc::clone(&shared)).unwrap();
    let hl = vk("hyperliquid:BTC");
    let btc = vk("binance:BTCUSDT");
    w.watch(&hl, AssetClass::Perp);
    let cycles: i64 = 1_000;
    // Each envelope carries the drop count read before it was queued, as `record` does.
    let drop_one = || shared.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
    for i in 0..cycles {
        let dropped = drop_one();
        w.ingest(snap(&hl, r(i), &[(100.0, 1.0)], &[(100.1, 1.0)]), dropped)
            .unwrap();
        let dropped = drop_one();
        w.ingest(trade(&btc, r(i) + ms / 2, 100.0, 1.0, "t"), dropped)
            .unwrap();
    }
    assert_eq!(
        shared.chain_breaks.load(Ordering::Relaxed),
        u64::try_from(cycles).unwrap()
    );
    assert_eq!(w.no_base_len(&hl), 1);
    clock.set(at + 10 * NS);
    w.flush_tick().unwrap();
    let ledger = open_ledger(&part_dir(root, StreamDataset::BookDeltas, &hl, at));
    let marks = no_base_marks(&ledger);
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert_eq!(
        (marks[0].0.as_deref(), marks[0].1),
        (Some(hl.to_string().as_str()), r(0))
    );
}

/// A7.1 with the stamp rule: a break clears `snapshot_id` but not the newest recorded
/// id, so a restarting snapshot stamped at or before the pre-break one (a repeated
/// stamp, a clock step) is still recorded one nanosecond after it. Replay then returns
/// that book and its deltas only, never a merge with the pre-break book.
#[tokio::test]
async fn a_snapshot_after_a_break_is_stamped_after_the_pre_break_snapshot() {
    let tmp = TempRoot::new("a7-stamp");
    let root = tmp.0.as_path();
    let at = T0 + 10 * 3_600 * NS;
    let clock = StepClock::at(at);
    let rig = Rig::spawn(root, &clock, |_| {}).await.unwrap();
    let k = vk("binance:ETHUSDT");
    rig.send(snap(&k, at, &[(100.0, 1.0), (99.9, 2.0)], &[(100.1, 3.0)]))
        .await;
    rig.send(delta(&k, at + NS, 101, BookSide::Bid, 100.0, 1.5))
        .await;
    rig.barrier(&k).await;
    // A drop breaks the chain; the restarting snapshot repeats the pre-break stamp.
    rig.h().simulate_drops(1);
    rig.send(snap(&k, at, &[(101.0, 5.0)], &[(101.2, 6.0)]))
        .await;
    rig.send(delta(&k, at + 2 * NS, 102, BookSide::Bid, 100.9, 4.0))
        .await;
    rig.barrier(&k).await;
    // A second drop, and a restarting snapshot stamped before both (a clock step).
    rig.h().simulate_drops(1);
    rig.send(snap(&k, at - NS, &[(102.0, 7.0)], &[(102.2, 8.0)]))
        .await;
    rig.send(delta(&k, at + 3 * NS, 103, BookSide::Ask, 102.3, 9.0))
        .await;
    rig.flush_at(at + 10 * NS).await.unwrap();
    assert_eq!(rig.h().stats().chain_breaks, 2);

    let snaps = partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, at)).unwrap();
    let ids: BTreeSet<u64> = snaps
        .iter()
        .flat_map(|p| snap_rows(p))
        .map(|r| r.3)
        .collect();
    assert_eq!(ids, BTreeSet::from([id(at), id(at + 1), id(at + 2)]));
    let deltas = part_dir(root, StreamDataset::BookDeltas, &k, at);
    let key = k.to_string();
    assert_eq!(
        delta_rows(&deltas),
        [
            (key.clone(), at + NS, id(at)),
            (key.clone(), at + 2 * NS, id(at + 1)),
            (key, at + 3 * NS, id(at + 2)),
        ]
    );
    let mut segs = snaps;
    segs.extend(partition_segments(&deltas).unwrap());
    let ik = InstrumentKey::Venue(k.clone());
    // At its own stamp the second snapshot is a book of its own, not merged with the first.
    let second = reconstruct_book_from_segments(&segs, &ik, at + 1).unwrap();
    assert_eq!(second.bids, levels(&[(101.0, 5.0)]));
    assert_eq!(second.asks, levels(&[(101.2, 6.0)]));
    let third = reconstruct_book_from_segments(&segs, &ik, at + 10 * NS).unwrap();
    assert_eq!(third.bids, levels(&[(102.0, 7.0)]));
    assert_eq!(third.asks, levels(&[(102.2, 8.0), (102.3, 9.0)]));
    rig.shutdown_at(at + 20 * NS).await;
}

/// A7.1 (i) on a real full channel: a snapshot still queued when the drop happens was
/// published before the loss, so it must not restart the chain. The chain breaks at the
/// first envelope queued after the drop; no delta queued after the drop is stamped with
/// the queued pre-drop snapshot, and replay never applies it to that base.
#[tokio::test]
async fn a_snapshot_queued_before_a_drop_does_not_restart_the_chain() {
    let tmp = TempRoot::new("a7-queued");
    let root = tmp.0.as_path();
    let t = |s: i64| T0 + 11 * 3_600 * NS + s * NS;
    let clock = StepClock::at(t(0));
    let rig = Rig::spawn(root, &clock, |c| c.channel_capacity = 3)
        .await
        .unwrap();
    let k = vk("binance:BTCUSDT");
    let other = vk("hyperliquid:ETH");
    for x in [&k, &other] {
        rig.h().watch(&book_topic(x)).await.unwrap();
    }
    rig.send(snap(&k, t(0), &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    rig.send(snap(&other, t(0), &[(10.0, 1.0)], &[(10.1, 1.0)]))
        .await;
    rig.barrier(&k).await;
    // The writer is idle and the test does not yield: the first three envelopes fill the
    // channel, the fourth (a delta) is dropped.
    clock.set(t(4));
    rig.h()
        .record(snap(&k, t(1), &[(101.0, 1.0)], &[(101.1, 1.0)]));
    rig.h()
        .record(delta(&k, t(2), 101, BookSide::Bid, 101.0, 2.0));
    rig.h()
        .record(delta(&k, t(3), 102, BookSide::Bid, 100.9, 3.0));
    rig.h()
        .record(delta(&k, t(4), 103, BookSide::Bid, 101.0, 0.0));
    assert_eq!(rig.h().stats().dropped_events, 1);
    // The barrier waits for room and lets the writer drain the queued envelopes.
    rig.barrier(&k).await;
    // Queued after the drop: skipped, because the chain is broken.
    rig.send(delta(&k, t(5), 104, BookSide::Ask, 101.2, 4.0))
        .await;
    rig.send(delta(&other, t(5), 11, BookSide::Bid, 10.0, 2.0))
        .await;
    // At most two envelopes and a barrier at a time: the small channel never fills again.
    rig.barrier(&k).await;
    rig.send(snap(&k, t(6), &[(102.0, 1.0)], &[(102.1, 1.0)]))
        .await;
    rig.send(delta(&k, t(7), 105, BookSide::Bid, 102.0, 5.0))
        .await;
    rig.flush_at(t(10)).await.unwrap();
    let s = rig.h().stats();
    // Both running chains break once, at the first envelope queued after the drop.
    assert_eq!((s.dropped_events, s.chain_breaks), (1, 2));

    let key = k.to_string();
    let deltas = part_dir(root, StreamDataset::BookDeltas, &k, t(0));
    let rows: Vec<_> = delta_rows(&deltas)
        .into_iter()
        .filter(|r| r.0 == key)
        .collect();
    // The deltas queued before the drop chain to the queued snapshot; the one queued
    // after it is skipped, and the chain restarts at the next snapshot.
    assert_eq!(
        rows,
        [
            (key.clone(), t(2), id(t(1))),
            (key.clone(), t(3), id(t(1))),
            (key.clone(), t(7), id(t(6))),
        ]
    );
    let ledger = open_ledger(&deltas);
    let dropped: Vec<_> = ledger
        .marks
        .iter()
        .filter(|m| m.reason == GapReason::RecorderDropped)
        .map(|m| (m.start_ns, m.end_ns))
        .collect();
    assert_eq!(dropped, [(t(3), t(5))]);
    assert!(no_base_marks(&ledger).contains(&(Some(key.clone()), t(3), t(6))));
    let mut segs =
        partition_segments(&part_dir(root, StreamDataset::BookSnapshots, &k, t(0))).unwrap();
    segs.extend(partition_segments(&deltas).unwrap());
    let ik = InstrumentKey::Venue(k.clone());
    // Inside the span: the book before the loss, never the queued snapshot plus a delta
    // queued after the drop.
    let stale = reconstruct_book_from_segments(&segs, &ik, t(5)).unwrap();
    assert_eq!(stale.bids, levels(&[(101.0, 2.0), (100.9, 3.0)]));
    assert_eq!(stale.asks, levels(&[(101.1, 1.0)]));
    let fresh = reconstruct_book_from_segments(&segs, &ik, t(8)).unwrap();
    assert_eq!(fresh.bids, levels(&[(102.0, 5.0)]));
    assert_eq!(fresh.asks, levels(&[(102.1, 1.0)]));
    rig.shutdown_at(t(20)).await;
}

/// A7.1 (iii) with a stale row: a late delta discarded for a dropped partition breaks
/// the chain where it is processed, not at its own old `received_at_ns`. Deltas already
/// recorded on the running chain in the same flush window keep their coverage.
#[tokio::test]
async fn a_stale_discarded_row_keeps_the_coverage_of_deltas_recorded_before_it() {
    let tmp = TempRoot::new("a7-stale");
    let root = tmp.0.as_path();
    let s0 = T0 + DAY - 120 * NS;
    let d1 = T0 + DAY;
    let u = |s: i64| d1 + GRACE + s * NS;
    let clock = StepClock::at(s0);
    let rig = Rig::spawn(root, &clock, |c| c.retention.book_deltas = Some(0))
        .await
        .unwrap();
    let btc = vk("binance:BTCUSDT");
    rig.h().watch(&book_topic(&btc)).await.unwrap();
    rig.send(snap(&btc, s0 + NS, &[(100.0, 1.0)], &[(100.1, 1.0)]))
        .await;
    rig.send(delta(&btc, s0 + 2 * NS, 101, BookSide::Bid, 100.0, 2.0))
        .await;
    // Date D seals at D+1 00:10, and the age pass drops its deltas (keep 0 days).
    rig.flush_at(d1 + GRACE).await.unwrap();
    assert!(part_dir(root, StreamDataset::BookDeltas, &btc, T0)
        .join("_dropped.json")
        .is_file());
    // Deltas recorded on the running chain, then a late delta stamped in D is discarded.
    for (s, seq) in (1..=5).zip(102..) {
        rig.send(delta(&btc, u(s), seq, BookSide::Bid, 99.9, 1.0))
            .await;
    }
    rig.clock.set(u(6));
    rig.tee
        .publish(delta(&btc, s0 + 10 * NS, 200, BookSide::Ask, 100.1, 2.0))
        .await
        .unwrap();
    rig.send(snap(&btc, u(8), &[(101.0, 1.0)], &[(101.1, 1.0)]))
        .await;
    rig.flush_at(u(10)).await.unwrap();
    let s = rig.h().stats();
    assert_eq!((s.late_discarded, s.chain_breaks), (1, 1));

    let b = btc.to_string();
    let ledger = open_ledger(&part_dir(root, StreamDataset::BookDeltas, &btc, d1));
    // The span starts at the newest processed envelope, not on date D.
    assert_eq!(no_base_marks(&ledger), [(Some(b.clone()), u(5), u(8))]);
    assert_eq!(
        coverage_of(&ledger),
        [(b.clone(), u(1), u(5)), (b, u(8), u(10))]
    );
    rig.shutdown_at(u(20)).await;
}
