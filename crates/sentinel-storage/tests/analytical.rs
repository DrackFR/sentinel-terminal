#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code may write through the store's delegates.
#![allow(clippy::disallowed_methods)]

use std::fs::{self, File};
use std::path::Path;

use arrow_array::{
    Array, FixedSizeBinaryArray, Float64Array, Int64Array, RecordBatch, StringArray,
    TimestampNanosecondArray, UInt32Array,
};
use arrow_ipc::reader::StreamReader;
use jiff::civil::date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ArrowWriter;
use sentinel_core::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, parquet_partition_path, AnalyticalBatch,
    AssetClass, BarClock, CorporateActionEvent, CorporateActionKind, CurrencyCode, ExtractedKpi,
    Figi, MacroObservation, OpenDataId, PointInTimeQuery, ProviderId, RawOhlcvBar, SeriesId,
    VintageId,
};
use sentinel_storage::{
    export_batch_to_arrow_ipc, AnalyticalStore, OhlcvProvenance, StorageConfig, StorageError,
};
use sha2::{Digest, Sha256};

const FIRST_NS: i64 = 1_735_689_600_000_000_000;
/// One-second bars: the fixtures below are labelled nanoseconds apart near `FIRST_NS`.
const SECOND_BARS: BarClock = BarClock::Intraday { interval_secs: 1 };
/// An `as_of` at which every complete fixture bar is visible.
const ALL_KNOWN: i64 = i64::MAX;

fn captured_late() -> Timestamp {
    "2030-01-01T00:00:00Z".parse().unwrap()
}

/// Bars of `clock` from the `test` provider, received at `captured_at` (SA-7).
fn provenance(clock: &BarClock, captured_at: Timestamp) -> OhlcvProvenance {
    OhlcvProvenance {
        source_provider: ProviderId::new("test").unwrap(),
        clock: clock.clone(),
        captured_at,
    }
}

#[tokio::test]
async fn memory_limit() {
    let dir = tempfile::tempdir().unwrap();
    for (name, mb) in [("default", 256), ("custom", 128)] {
        let mut config = StorageConfig::for_test(dir.path().join(name));
        if mb != 256 {
            config.duckdb_memory_limit_mb = mb;
        }
        let store = AnalyticalStore::open(&config).await.unwrap();
        assert_eq!(
            store.effective_memory_limit_bytes().await.unwrap(),
            u64::from(mb) * 1_000_000
        );
        let paths = store.read_only_descriptors();
        assert_eq!(paths.duckdb_path, config.duckdb_path);
        assert_eq!(paths.parquet_root, config.parquet_root);
    }
}

fn bar(timestamp_ns: i64, value: f64) -> RawOhlcvBar {
    RawOhlcvBar {
        timestamp_ns,
        open: value,
        high: value + 1.25,
        low: value - 0.75,
        close: value + 0.5,
        volume: 25.0 * value,
    }
}

async fn read_partition(path: &Path) -> RecordBatch {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut reader = ParquetRecordBatchReaderBuilder::try_new(File::open(path).unwrap())
            .unwrap()
            .build()
            .unwrap();
        let batch = reader.next().unwrap().unwrap();
        assert!(reader.next().is_none());
        batch
    })
    .await
    .unwrap()
}

fn observation(snapshot_sha256: Option<[u8; 32]>) -> MacroObservation {
    MacroObservation {
        series_id: SeriesId::new("BR:RTN").unwrap(),
        observation_date: date(2025, 1, 1),
        known_at: "2025-01-02T10:00:00.000000123Z".parse().unwrap(),
        realtime_end: None,
        vintage_id: VintageId::new("release-1").unwrap(),
        value: 22.0,
        is_preliminary: false,
        source_provider: ProviderId::new("tesouro").unwrap(),
        snapshot_sha256,
    }
}

#[tokio::test]
async fn immutable_parquet_and_snapshot_round_trips_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let bars = [bar(FIRST_NS, 20.0), bar(FIRST_NS + 1, 24.0)];
    let ohlcv_path = store
        .write_raw_ohlcv_parquet(
            &figi,
            AssetClass::Eq,
            "us",
            &provenance(&SECOND_BARS, captured_late()),
            &bars,
        )
        .await
        .unwrap();
    let relative = ohlcv_path.strip_prefix(&config.parquet_root).unwrap();
    assert!(relative.starts_with(
        Path::new("raw_ohlcv")
            .join("asset_class=EQ")
            .join("region=US")
            .join("year=2025")
    ));
    assert_eq!(
        store
            .write_raw_ohlcv_parquet(
                &figi,
                AssetClass::Eq,
                "US",
                &provenance(&SECOND_BARS, captured_late()),
                &bars,
            )
            .await
            .unwrap(),
        ohlcv_path
    );
    let prices = read_partition(&ohlcv_path).await;
    let expected = AnalyticalBatch::from_ohlcv(&bars).unwrap();
    assert_eq!(&prices.columns()[..6], expected.record_batch().columns());
    assert_eq!(
        prices
            .column(6)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .value(1),
        figi.as_str()
    );
    // The storage-only knowable instant is the eighth column.
    assert_eq!(prices.schema().field(7).name(), "known_at_ns");
    assert_eq!(
        prices
            .column(7)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .values(),
        &[FIRST_NS + 1_000_000_000, FIRST_NS + 1_000_000_001]
    );

    let action = CorporateActionEvent {
        figi: figi.clone(),
        kind: CorporateActionKind::Dividend,
        ex_date: date(2025, 1, 8),
        record_date: Some(date(2025, 1, 9)),
        pay_date: None,
        known_at: "2025-01-03T12:00:00Z".parse().unwrap(),
        ratio_numerator: 1.0,
        ratio_denominator: 1.0,
        cash_amount: Some(2.25),
        currency: CurrencyCode::parse("USD").unwrap(),
        source_provider: ProviderId::new("test").unwrap(),
    };
    let actions = store
        .write_corporate_actions_parquet(&[action])
        .await
        .unwrap();
    let persisted = read_partition(&actions).await;
    assert_eq!(persisted.num_columns(), 11);
    assert_eq!(
        persisted
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .value(0),
        "dividend"
    );
    assert!(persisted.column(4).is_null(0));
    assert_eq!(
        persisted
            .column(8)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap()
            .value(0),
        2.25
    );

    let payload = b"tesouro reported balance v1";
    let expected_hash: [u8; 32] = Sha256::digest(payload).into();
    let (left, right) = tokio::join!(
        store.write_immutable_snapshot("rtn", payload),
        store.write_immutable_snapshot("rtn", payload),
    );
    assert_eq!(left.unwrap(), expected_hash);
    assert_eq!(right.unwrap(), expected_hash);
    let hash_2 = store
        .write_immutable_snapshot("rtn", b"revised balance v2")
        .await
        .unwrap();
    assert_ne!(expected_hash, hash_2);
    assert_eq!(
        fs::read(store.immutable_snapshot_path("rtn", expected_hash).unwrap()).unwrap(),
        payload
    );
    assert!(store
        .write_immutable_snapshot("../outside", payload)
        .await
        .is_err());

    let macro_initial = observation(Some(expected_hash));
    let macro_path = store
        .write_macro_vintages_parquet(std::slice::from_ref(&macro_initial))
        .await
        .unwrap();
    let file_before_revision = fs::read(&macro_path).unwrap();
    let table = read_partition(&macro_path).await;
    assert_eq!(table.num_columns(), 9);
    assert_eq!(
        table
            .column(8)
            .as_any()
            .downcast_ref::<FixedSizeBinaryArray>()
            .unwrap()
            .value(0),
        expected_hash
    );

    let mut revision = macro_initial.clone();
    revision.known_at = "2025-01-02T10:00:00.000000124Z".parse().unwrap();
    revision.vintage_id = VintageId::new("release-2").unwrap();
    revision.value = 32.0;
    revision.is_preliminary = true;
    revision.snapshot_sha256 = None;
    let revision_path = store
        .write_macro_vintages_parquet(&[revision.clone()])
        .await
        .unwrap();
    assert_ne!(macro_path, revision_path);
    assert_eq!(fs::read(&macro_path).unwrap(), file_before_revision);
    drop(store);

    let store = AnalyticalStore::open(&config).await.unwrap();
    let queried = store
        .query_raw_ohlcv_arrow(&figi, FIRST_NS, FIRST_NS + 1, ALL_KNOWN)
        .await
        .unwrap();
    assert_eq!(queried.record_batch(), expected.record_batch());
    let mut query = PointInTimeQuery {
        series_id: macro_initial.series_id,
        as_of_date: macro_initial.known_at,
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    let initial = store.query_macro_pit_arrow(&query).await.unwrap();
    assert_eq!(initial.num_rows(), 1);
    assert_eq!(
        initial.record_batch().schema().as_ref(),
        &macro_pit_arrow_schema()
    );
    let created = initial
        .record_batch()
        .column(2)
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    assert_eq!(
        i128::from(created.value(0)),
        macro_initial.known_at.as_nanosecond()
    );
    assert_eq!(
        initial
            .record_batch()
            .column(8)
            .as_any()
            .downcast_ref::<FixedSizeBinaryArray>()
            .unwrap()
            .value(0),
        expected_hash
    );
    query.as_of_date = revision.known_at;
    let after = store.query_macro_pit_arrow(&query).await.unwrap();
    assert!(after.record_batch().column(8).is_null(0));
    query.include_preliminary = false;
    assert_eq!(
        store
            .query_macro_pit_arrow(&query)
            .await
            .unwrap()
            .record_batch(),
        initial.record_batch()
    );
}

#[tokio::test]
async fn ohlcv_100k_arrow_ipc_preserves_all_six_columns() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let bars = (0..100_000)
        .map(|idx| bar(FIRST_NS + i64::from(idx), f64::from(idx)))
        .collect::<Vec<_>>();
    store
        .write_raw_ohlcv_parquet(
            &figi,
            AssetClass::Eq,
            "BR",
            &provenance(&SECOND_BARS, captured_late()),
            &bars,
        )
        .await
        .unwrap();
    let result = store
        .query_raw_ohlcv_arrow(&figi, FIRST_NS, FIRST_NS + 99_999, ALL_KNOWN)
        .await
        .unwrap();
    assert_eq!(result.num_rows(), 100_000);
    let bytes = export_batch_to_arrow_ipc(&result).await.unwrap();
    let mut decoded = StreamReader::try_new(bytes.as_slice(), None).unwrap();
    assert_eq!(decoded.schema().as_ref(), &ohlcv_arrow_schema());
    assert_eq!(
        decoded.next().unwrap().unwrap(),
        *AnalyticalBatch::from_ohlcv(&bars).unwrap().record_batch()
    );
    assert!(decoded.next().is_none());
}

#[tokio::test]
async fn extracted_kpi_retains_provenance_and_review_status() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let mut kpi = ExtractedKpi::auto_extracted(
        OpenDataId::parse("od:1").unwrap(),
        "net_debt",
        1.25,
        "BRL",
        [7; 32],
        "Net debt was R$1.25",
        5,
        "file:///filing.pdf",
    )
    .unwrap();
    kpi.mark_human_verified();
    let path = store.write_extracted_kpis_parquet(&[kpi]).await.unwrap();
    let batch = read_partition(&path).await;
    let strings = |index| {
        batch
            .column(index)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .value(0)
    };
    assert_eq!(
        batch
            .column(4)
            .as_any()
            .downcast_ref::<FixedSizeBinaryArray>()
            .unwrap()
            .value(0),
        [7; 32]
    );
    assert_eq!(strings(5), "Net debt was R$1.25");
    assert_eq!(
        batch
            .column(6)
            .as_any()
            .downcast_ref::<UInt32Array>()
            .unwrap()
            .value(0),
        5
    );
    assert_eq!(strings(7), "file:///filing.pdf");
    assert_eq!(strings(8), "human_verified");
}

#[tokio::test]
async fn joined_bars_use_the_same_macro_cutoff_and_span_year_partitions() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let bars = [bar(FIRST_NS - 1, 20.0), bar(FIRST_NS, 24.0)];
    for row in bars {
        store
            .write_raw_ohlcv_parquet(
                &figi,
                AssetClass::Eq,
                "US",
                &provenance(&SECOND_BARS, captured_late()),
                &[row],
            )
            .await
            .unwrap();
    }
    let observation = observation(None);
    store
        .write_macro_vintages_parquet(std::slice::from_ref(&observation))
        .await
        .unwrap();
    let mut query = PointInTimeQuery {
        series_id: observation.series_id,
        as_of_date: "2025-01-02T10:00:00.000000122Z".parse().unwrap(),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    let early = store
        .query_ohlcv_with_macro_pit_arrow(&figi, FIRST_NS - 1, FIRST_NS, &query)
        .await
        .unwrap();
    assert_eq!(early.num_rows(), 2);
    assert_eq!(early.record_batch().column(6).null_count(), 2);
    query.as_of_date = observation.known_at;
    let released = store
        .query_ohlcv_with_macro_pit_arrow(&figi, FIRST_NS - 1, FIRST_NS, &query)
        .await
        .unwrap();
    let values = released
        .record_batch()
        .column(6)
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    assert!(values.is_null(0));
    assert_eq!(values.value(1), 22.0);
}

// F-D3 (SPEC-0006 Amendment A3, SPEC-0003 Amendment A2): a stored bar is visible
// only from its knowable instant `known_at_ns`, never from its label.

const MINUTE: i64 = 60_000_000_000;
const ONE_MINUTE_BARS: BarClock = BarClock::Intraday { interval_secs: 60 };
const FIVE_MINUTE_BARS: BarClock = BarClock::Intraday { interval_secs: 300 };

fn at(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

fn ns(rfc3339: &str) -> i64 {
    i64::try_from(at(rfc3339).as_nanosecond()).unwrap()
}

/// `Daily { America/Sao_Paulo }`. The crate ships no tz database, so the zone is the
/// POSIX TZ string that matches tzdata since 2019 (no summer time).
fn b3_daily() -> BarClock {
    BarClock::Daily {
        exchange_tz: Some(TimeZone::posix("<-03>3").unwrap()),
    }
}

fn b3_figi() -> Figi {
    Figi::parse("BBG000BN5HF7").unwrap()
}

async fn write_br(
    store: &AnalyticalStore,
    clock: &BarClock,
    captured_at: &str,
    bars: &[RawOhlcvBar],
) -> Result<std::path::PathBuf, StorageError> {
    store
        .write_raw_ohlcv_parquet(
            &b3_figi(),
            AssetClass::Eq,
            "BR",
            &provenance(clock, at(captured_at)),
            bars,
        )
        .await
}

/// Rows of `query_raw_ohlcv_arrow`; every result keeps the six-column wire schema (V7).
async fn visible(store: &AnalyticalStore, start: i64, end: i64, as_of: i64) -> Vec<RawOhlcvBar> {
    let batch = store
        .query_raw_ohlcv_arrow(&b3_figi(), start, end, as_of)
        .await
        .unwrap();
    assert_eq!(
        batch.record_batch().schema().as_ref(),
        &ohlcv_arrow_schema()
    );
    batch.to_ohlcv_bars().unwrap()
}

fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return files;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// V3 fixture: 5-minute bars `13:00Z ..= 20:55Z` on 2026-03-02.
fn session_bars() -> Vec<RawOhlcvBar> {
    let first = ns("2026-03-02T13:00:00Z");
    let bars: Vec<_> = (0..96)
        .map(|k| bar(first + i64::from(k) * 5 * MINUTE, f64::from(k)))
        .collect();
    assert_eq!(bars[95].timestamp_ns, ns("2026-03-02T20:55:00Z"));
    bars
}

#[tokio::test]
async fn v1_intraday_bar_straddling_as_of_is_hidden_until_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let t0 = ns("2026-03-02T14:00:00Z");
    let bars: Vec<_> = (0..120)
        .map(|k| bar(t0 + i64::from(k) * MINUTE, f64::from(k)))
        .collect();
    write_br(&store, &ONE_MINUTE_BARS, "2026-03-02T17:00:00Z", &bars)
        .await
        .unwrap();
    let end = t0 + 119 * MINUTE;
    // Bar 50 (14:50-14:51) is still forming at 14:50:30.
    let rows = visible(&store, t0, end, t0 + 50 * MINUTE + 30_000_000_000).await;
    assert_eq!(rows, bars[..50]);
    // known_at == as_of is inclusive; the bar that opens at as_of is excluded.
    let rows = visible(&store, t0, end, t0 + 50 * MINUTE).await;
    assert_eq!(rows, bars[..50]);
    assert_eq!(rows[49].timestamp_ns, ns("2026-03-02T14:49:00Z"));
    assert_eq!(
        visible(&store, t0, end, t0 + 50 * MINUTE - 1).await.len(),
        49
    );
}

#[tokio::test]
async fn v2_daily_bar_is_hidden_until_the_next_exchange_day() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let label = ns("2026-03-02T00:00:00Z");
    let daily = [bar(label, 30.0)];
    // known_at = 2026-03-03T03:00:00Z; capture at that instant is complete.
    write_br(&store, &b3_daily(), "2026-03-03T03:00:00Z", &daily)
        .await
        .unwrap();
    for as_of in [
        "2026-03-02T15:00:00Z",
        "2026-03-02T21:30:00Z",
        "2026-03-03T00:00:00Z",
        "2026-03-03T02:59:59.999999999Z",
    ] {
        assert!(
            visible(&store, label, label, ns(as_of)).await.is_empty(),
            "{as_of}"
        );
    }
    assert_eq!(
        visible(&store, label, label, ns("2026-03-03T03:00:00Z")).await,
        daily
    );
}

#[tokio::test]
async fn v3_last_intraday_bar_of_the_session_waits_for_its_close() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let bars = session_bars();
    write_br(&store, &FIVE_MINUTE_BARS, "2026-03-02T22:00:00Z", &bars)
        .await
        .unwrap();
    let (first, last) = (bars[0].timestamp_ns, bars[95].timestamp_ns);
    let rows = visible(&store, first, last, ns("2026-03-02T20:59:59.999999999Z")).await;
    assert_eq!(rows, bars[..95]);
    let rows = visible(&store, first, last, ns("2026-03-02T21:00:00Z")).await;
    assert_eq!(rows, bars);
    let rows = visible(
        &store,
        first,
        ns("2026-03-02T23:59:59Z"),
        ns("2026-03-02T20:58:00Z"),
    )
    .await;
    assert_eq!(
        rows.last().unwrap().timestamp_ns,
        ns("2026-03-02T20:50:00Z")
    );
}

#[tokio::test]
async fn v4_a_forming_bar_is_never_stored() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let bars = session_bars();
    // Seed the partition with the complete bars so "unchanged" is not trivially empty.
    write_br(
        &store,
        &FIVE_MINUTE_BARS,
        "2026-03-02T22:00:00Z",
        &bars[..95],
    )
    .await
    .unwrap();
    let raw_ohlcv = config.parquet_root.join("raw_ohlcv");
    let before = files_under(&raw_ohlcv);
    assert_eq!(before.len(), 1);
    let rejected = [
        // The 20:55Z bar closes at 21:00Z, after its capture.
        (FIVE_MINUTE_BARS, "2026-03-02T20:57:00Z", vec![bars[95]]),
        // One forming bar rejects the whole batch, complete bars included.
        (FIVE_MINUTE_BARS, "2026-03-02T20:57:00Z", bars.clone()),
        // The V2 daily bar is knowable only at 2026-03-03T03:00Z.
        (
            b3_daily(),
            "2026-03-03T00:30:00Z",
            vec![bar(ns("2026-03-02T00:00:00Z"), 30.0)],
        ),
        // A daily label that is not 00:00:00Z (the brapi vendor epoch) has no knowable instant.
        (
            b3_daily(),
            "2026-03-04T00:00:00Z",
            vec![bar(ns("2026-03-02T13:00:00Z"), 30.0)],
        ),
        // A zero-length interval has no knowable instant either.
        (
            BarClock::Intraday { interval_secs: 0 },
            "2026-03-02T22:00:00Z",
            vec![bars[95]],
        ),
    ];
    for (clock, captured_at, rows) in rejected {
        let error = write_br(&store, &clock, captured_at, &rows)
            .await
            .unwrap_err();
        assert!(
            matches!(error, StorageError::InvalidInput(_)),
            "{clock:?} {captured_at}: {error:?}"
        );
        assert_eq!(files_under(&raw_ohlcv), before, "{clock:?} {captured_at}");
    }
    let rows = visible(
        &store,
        bars[0].timestamp_ns,
        bars[95].timestamp_ns,
        ALL_KNOWN,
    )
    .await;
    assert_eq!(rows, bars[..95]);
}

#[tokio::test]
async fn v5_macro_join_gates_bars_on_the_same_cutoff() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let label = ns("2026-03-02T00:00:00Z");
    write_br(
        &store,
        &b3_daily(),
        "2026-03-03T03:00:00Z",
        &[bar(label, 30.0)],
    )
    .await
    .unwrap();
    let observation = observation(None);
    let mut query = PointInTimeQuery {
        series_id: observation.series_id.clone(),
        as_of_date: at("2026-03-02T15:00:00Z"),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    let join = |query: PointInTimeQuery| {
        let store = store.clone();
        async move {
            store
                .query_ohlcv_with_macro_pit_arrow(&b3_figi(), label, label, &query)
                .await
                .unwrap()
        }
    };
    // No macro file: the bars-only branch.
    assert_eq!(join(query.clone()).await.num_rows(), 0);
    // With a visible macro vintage: the ASOF-join branch.
    store
        .write_macro_vintages_parquet(std::slice::from_ref(&observation))
        .await
        .unwrap();
    assert_eq!(join(query.clone()).await.num_rows(), 0);
    query.as_of_date = at("2026-03-03T03:00:00Z");
    let joined = join(query).await;
    assert_eq!(joined.num_rows(), 1);
    assert_eq!(
        joined
            .record_batch()
            .column(6)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap()
            .value(0),
        22.0
    );
}

fn fails_on_missing_known_at(result: Result<AnalyticalBatch, StorageError>) {
    let error = result.unwrap_err();
    assert!(
        matches!(error, StorageError::DuckDb(_)) && error.to_string().contains("known_at_ns"),
        "{error}"
    );
}

#[tokio::test]
async fn v6_a_legacy_file_without_known_at_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let figi = b3_figi();
    let label = ns("2026-03-02T14:00:00Z");
    // The pre-F-D3 physical schema: six bar columns plus `figi`, no `known_at_ns`.
    let legacy = AnalyticalBatch::from_ohlcv(&[bar(label, 10.0)]).unwrap();
    let mut fields = legacy.record_batch().schema().fields().to_vec();
    fields.push(std::sync::Arc::new(arrow_schema::Field::new(
        "figi",
        arrow_schema::DataType::Utf8,
        false,
    )));
    let mut columns = legacy.record_batch().columns().to_vec();
    columns.push(std::sync::Arc::new(StringArray::from(vec![figi.as_str()])));
    let legacy = RecordBatch::try_new(
        std::sync::Arc::new(arrow_schema::Schema::new(fields)),
        columns,
    )
    .unwrap();
    let partition = parquet_partition_path(
        &config.parquet_root.join("raw_ohlcv"),
        AssetClass::Eq,
        "BR",
        2026,
    );
    fs::create_dir_all(&partition).unwrap();
    let file = File::create(partition.join(format!("{figi}-legacy.parquet"))).unwrap();
    let mut writer = ArrowWriter::try_new(file, legacy.schema(), None).unwrap();
    writer.write(&legacy).unwrap();
    writer.close().unwrap();

    fails_on_missing_known_at(
        store
            .query_raw_ohlcv_arrow(&figi, label, label, ALL_KNOWN)
            .await,
    );
    let query = PointInTimeQuery {
        series_id: observation(None).series_id,
        as_of_date: captured_late(),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    fails_on_missing_known_at(
        store
            .query_ohlcv_with_macro_pit_arrow(&figi, label, label, &query)
            .await,
    );
    // Next to an F-D3 file, the scan still fails instead of skipping the legacy rows,
    // whichever of the two files is listed first.
    write_br(
        &store,
        &ONE_MINUTE_BARS,
        "2026-03-02T15:00:00Z",
        &[bar(label + MINUTE, 11.0)],
    )
    .await
    .unwrap();
    let f_d3 = fs::read_dir(&partition)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .find(|name| name != &format!("{figi}-legacy.parquet"))
        .unwrap();
    // F-D3 files are `{figi}-<hex>.parquet`: `l` sorts after every hex digit and `-`
    // before every one, so the two legacy names cover both orders of the sorted scan.
    for legacy_name in [
        format!("{figi}-legacy.parquet"),
        format!("{figi}--legacy.parquet"),
    ] {
        let current = fs::read_dir(&partition)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .find(|name| name != &f_d3)
            .unwrap();
        fs::rename(partition.join(current), partition.join(&legacy_name)).unwrap();
        assert_eq!(
            legacy_name < f_d3,
            legacy_name.starts_with(&format!("{figi}--")),
            "{legacy_name} vs {f_d3}"
        );
        fails_on_missing_known_at(
            store
                .query_raw_ohlcv_arrow(&figi, label, label + MINUTE, ALL_KNOWN)
                .await,
        );
        fails_on_missing_known_at(
            store
                .query_ohlcv_with_macro_pit_arrow(&figi, label, label + MINUTE, &query)
                .await,
        );
    }
}

/// `query_raw_ohlcv_sources` names the provider of every bar the bar query returns, with
/// the same winner per label (earliest capture) and the same `as_of` mask.
#[tokio::test]
async fn ohlcv_sources_follow_the_winning_bars() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let from = |id: &str, captured_at: &str| OhlcvProvenance {
        source_provider: ProviderId::new(id).unwrap(),
        clock: SECOND_BARS,
        captured_at: captured_at.parse().unwrap(),
    };
    // Labels 0 and 1 from `yahoo` (captured first), labels 1 and 2 from `brapi`.
    store
        .write_raw_ohlcv_parquet(
            &figi,
            AssetClass::Eq,
            "BR",
            &from("yahoo", "2029-01-01T00:00:00Z"),
            &[bar(FIRST_NS, 1.0), bar(FIRST_NS + 1, 2.0)],
        )
        .await
        .unwrap();
    store
        .write_raw_ohlcv_parquet(
            &figi,
            AssetClass::Eq,
            "BR",
            &from("brapi", "2030-01-01T00:00:00Z"),
            &[bar(FIRST_NS + 1, 3.0), bar(FIRST_NS + 2, 4.0)],
        )
        .await
        .unwrap();
    let sources = |start: i64, end: i64| {
        let store = &store;
        let figi = &figi;
        async move {
            store
                .query_raw_ohlcv_sources(figi, start, end, ALL_KNOWN)
                .await
                .unwrap()
        }
    };
    assert_eq!(sources(FIRST_NS, FIRST_NS + 2).await, ["brapi", "yahoo"]);
    assert_eq!(sources(FIRST_NS + 1, FIRST_NS + 1).await, ["yahoo"]);
    assert_eq!(sources(FIRST_NS + 2, FIRST_NS + 2).await, ["brapi"]);
    assert!(sources(FIRST_NS + 10, FIRST_NS + 20).await.is_empty());
    // A bar is not knowable before it closes (the same `known_at` mask as the bars).
    assert!(store
        .query_raw_ohlcv_sources(&figi, FIRST_NS, FIRST_NS + 2, FIRST_NS)
        .await
        .unwrap()
        .is_empty());
}
