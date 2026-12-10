//! SPEC-0003 Amendment A3.2 (SA-1) and SPEC-0014 §4.11 (SA-2, SA-6): the read-only
//! `AnalyticalReader` over the same Parquet partitions the host writes.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code constructs writers to build fixtures.
#![allow(clippy::disallowed_methods)]

use std::path::Path;

use jiff::civil::date;
use jiff::Timestamp;
use sentinel_core::{
    ohlcv_arrow_schema, AssetClass, BarClock, CorporateActionEvent, CorporateActionKind,
    CurrencyCode, Figi, MacroObservation, PointInTimeQuery, ProviderId, RawOhlcvBar, SeriesId,
    VintageId,
};
use sentinel_storage::{
    export_batch_to_arrow_ipc, AnalyticalReader, AnalyticalStore, CatalogKind, OhlcvProvenance,
    ParquetWriter, ReadOnlyStoragePaths, ReaderConfig, StorageConfig,
};

const MINUTE: i64 = 60_000_000_000;
const CLOCK: BarClock = BarClock::Intraday { interval_secs: 60 };

fn at(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

fn ns(rfc3339: &str) -> i64 {
    i64::try_from(at(rfc3339).as_nanosecond()).unwrap()
}

fn figi() -> Figi {
    Figi::parse("BBG000B9XRY4").unwrap()
}

fn l0() -> i64 {
    ns("2026-03-02T14:00:00Z")
}

fn bars(minutes: impl IntoIterator<Item = i64>, close: f64) -> Vec<RawOhlcvBar> {
    minutes
        .into_iter()
        .map(|k| RawOhlcvBar {
            timestamp_ns: l0() + k * MINUTE,
            open: close - 0.5,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 100.0,
        })
        .collect()
}

fn prov(provider: &str, captured_at: &str) -> OhlcvProvenance {
    OhlcvProvenance {
        source_provider: ProviderId::new(provider).unwrap(),
        clock: CLOCK,
        captured_at: at(captured_at),
    }
}

fn paths(config: &StorageConfig) -> ReadOnlyStoragePaths {
    ReadOnlyStoragePaths {
        duckdb_path: config.duckdb_path.clone(),
        parquet_root: config.parquet_root.clone(),
    }
}

async fn reader(config: &StorageConfig) -> AnalyticalReader {
    AnalyticalReader::open(&paths(config), ReaderConfig::default())
        .await
        .unwrap()
}

fn obs(day: i8, known: &str, vintage: &str, value: f64, provider: &str) -> MacroObservation {
    MacroObservation {
        series_id: SeriesId::new("US:CPI").unwrap(),
        observation_date: date(2025, 1, day),
        known_at: at(known),
        realtime_end: None,
        vintage_id: VintageId::new(vintage).unwrap(),
        value,
        is_preliminary: false,
        source_provider: ProviderId::new(provider).unwrap(),
        snapshot_sha256: None,
    }
}

fn macro_query(as_of: &str) -> PointInTimeQuery {
    PointInTimeQuery {
        series_id: SeriesId::new("US:CPI").unwrap(),
        as_of_date: at(as_of),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    }
}

fn action(kind: CorporateActionKind, ex: (i16, i8, i8), known: &str) -> CorporateActionEvent {
    CorporateActionEvent {
        figi: figi(),
        kind,
        ex_date: date(ex.0, ex.1, ex.2),
        record_date: None,
        pay_date: None,
        known_at: at(known),
        ratio_numerator: if kind == CorporateActionKind::Split {
            2.0
        } else {
            1.0
        },
        ratio_denominator: 1.0,
        cash_amount: (kind == CorporateActionKind::Dividend).then_some(0.5),
        currency: CurrencyCode::parse("USD").unwrap(),
        source_provider: ProviderId::new("sec_edgar").unwrap(),
    }
}

/// Two overlapping OHLCV files (A3.1 dedup fixture) plus a macro file with a revision.
async fn fixtures(config: &StorageConfig) {
    let writer = ParquetWriter::new(config.parquet_root.clone());
    writer
        .write_raw_ohlcv(
            &figi(),
            AssetClass::Eq,
            "US",
            &prov("alpha", "2026-03-02T15:00:00Z"),
            &bars(0..10, 10.0),
        )
        .await
        .unwrap();
    writer
        .write_raw_ohlcv(
            &figi(),
            AssetClass::Eq,
            "US",
            &prov("beta", "2026-03-02T16:00:00Z"),
            &bars(5..20, 20.0),
        )
        .await
        .unwrap();
    writer
        .write_macro_vintages(&[
            obs(1, "2025-02-12T13:30:00Z", "first", 3.0, "fred"),
            obs(1, "2025-03-12T13:30:00Z", "revised", 3.1, "fred"),
            obs(2, "2025-02-12T13:30:00Z", "first", 4.0, "bls"),
        ])
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_never_touches_duckdb_path() {
    let dir = tempfile::tempdir().unwrap();
    // No duckdb file at all: none is created, and a missing parquet root reads empty.
    let config = StorageConfig::new(dir.path().join("fresh"));
    let r = reader(&config).await;
    let (batch, prov) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    assert_eq!(batch.num_rows(), 0);
    assert_eq!(prov.file_count, 0);
    assert!(!config.duckdb_path.exists());
    assert!(
        !config.parquet_root.exists(),
        "the reader creates no directory"
    );

    // An existing duckdb file keeps its bytes and mtime.
    let config = StorageConfig::new(dir.path().join("used"));
    std::fs::create_dir_all(config.duckdb_path.parent().unwrap()).unwrap();
    std::fs::write(&config.duckdb_path, b"not really duckdb").unwrap();
    let before = std::fs::metadata(&config.duckdb_path)
        .unwrap()
        .modified()
        .unwrap();
    fixtures(&config).await;
    let r = reader(&config).await;
    let (batch, _) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    assert_eq!(batch.num_rows(), 20);
    assert_eq!(
        std::fs::read(&config.duckdb_path).unwrap(),
        b"not really duckdb"
    );
    assert_eq!(
        std::fs::metadata(&config.duckdb_path)
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_matches_store() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let store = AnalyticalStore::open(&config).await.unwrap();
    let r = reader(&config).await;
    for (start, end, as_of) in [
        (0, i64::MAX, i64::MAX),
        (l0(), l0() + 4 * MINUTE, i64::MAX),
        (0, i64::MAX, l0() + 8 * MINUTE),
    ] {
        let from_store = store
            .query_raw_ohlcv_arrow(&figi(), start, end, as_of)
            .await
            .unwrap();
        let (from_reader, _) = r
            .query_raw_ohlcv_arrow(&figi(), start, end, as_of)
            .await
            .unwrap();
        assert_eq!(
            from_reader.record_batch().schema().as_ref(),
            &ohlcv_arrow_schema()
        );
        assert_eq!(
            export_batch_to_arrow_ipc(&from_store).await.unwrap(),
            export_batch_to_arrow_ipc(&from_reader).await.unwrap()
        );
    }
    for as_of in [
        "2025-02-01T00:00:00Z",
        "2025-02-20T00:00:00Z",
        "2026-01-01T00:00:00Z",
    ] {
        let q = macro_query(as_of);
        let from_store = store.query_macro_pit_arrow(&q).await.unwrap();
        let (from_reader, _) = r.query_macro_pit_arrow(&q).await.unwrap();
        // Logical equality: the value buffer under a null `realtime_end` slot is
        // unspecified, so IPC bytes may differ there while every value is equal.
        assert_eq!(from_store.record_batch(), from_reader.record_batch());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_enforces_point_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let r = reader(&config).await;

    // Macro: nothing before the first release, the first vintage between, the revision after.
    let (b, p) = r
        .query_macro_pit_arrow(&macro_query("2025-02-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!((b.num_rows(), p.known_at_max), (0, None));
    let (b, p) = r
        .query_macro_pit_arrow(&macro_query("2025-02-20T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(b.num_rows(), 2);
    assert_eq!(p.known_at_max, Some(at("2025-02-12T13:30:00Z")));
    assert_eq!(p.distinct_vintages, 1);
    let (b, p) = r
        .query_macro_pit_arrow(&macro_query("2026-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(b.num_rows(), 2);
    assert_eq!(p.known_at_max, Some(at("2025-03-12T13:30:00Z")));
    assert_eq!(p.distinct_vintages, 2);

    // Bars: a one-minute bar labelled L is knowable at L + 1 minute.
    let (b, _) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, l0())
        .await
        .unwrap();
    assert_eq!(b.num_rows(), 0);
    let (b, p) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, l0() + 3 * MINUTE)
        .await
        .unwrap();
    assert_eq!(b.num_rows(), 3);
    assert_eq!(
        p.known_at_max.unwrap().as_nanosecond(),
        i128::from(l0() + 3 * MINUTE)
    );

    // Corporate actions: `known_at <= as_of` in SQL, ordered by (ex_date, kind).
    let writer = ParquetWriter::new(config.parquet_root.clone());
    writer
        .write_corporate_actions(&[
            action(
                CorporateActionKind::Split,
                (2026, 6, 1),
                "2026-05-01T00:00:00Z",
            ),
            action(
                CorporateActionKind::Dividend,
                (2026, 3, 1),
                "2026-02-01T00:00:00Z",
            ),
        ])
        .await
        .unwrap();
    let (events, p) = r
        .query_corporate_actions(&figi(), at("2026-04-01T00:00:00Z"), None, None)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, CorporateActionKind::Dividend);
    assert_eq!(p.file_count, 1);
    let (events, _) = r
        .query_corporate_actions(&figi(), at("2026-12-01T00:00:00Z"), None, None)
        .await
        .unwrap();
    let kinds: Vec<_> = events.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [CorporateActionKind::Dividend, CorporateActionKind::Split]
    );
    let (events, _) = r
        .query_corporate_actions(
            &figi(),
            at("2026-12-01T00:00:00Z"),
            Some(date(2026, 5, 1)),
            None,
        )
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert!(r
        .query_corporate_actions(
            &figi(),
            at("2026-12-01T00:00:00Z"),
            Some(date(2026, 5, 1)),
            Some(date(2026, 4, 1)),
        )
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_memory_limit_is_applied() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let cfg = ReaderConfig {
        memory_limit_mb: 96,
        threads: 1,
        pool_size: 3,
    };
    let r = AnalyticalReader::open(&paths(&config), cfg).await.unwrap();
    assert_eq!(r.effective_memory_limit_bytes().await.unwrap(), 96_000_000);
    for bad in [
        ReaderConfig {
            pool_size: 0,
            ..cfg
        },
        ReaderConfig {
            pool_size: 9,
            ..cfg
        },
        ReaderConfig {
            memory_limit_mb: 0,
            ..cfg
        },
    ] {
        assert!(AnalyticalReader::open(&paths(&config), bad).await.is_err());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_configuration_is_locked() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let r = reader(&config).await;
    assert!(r.is_configuration_locked().await.unwrap());
    // Locked down to the parquet root, the reader still scans its own files.
    let (b, _) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    assert_eq!(b.num_rows(), 20);
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_and_store_coexist() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let store = AnalyticalStore::open(&config).await.unwrap();
    let r1 = reader(&config).await;
    let r2 = reader(&config).await;
    let a = store
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    let (b, _) = r1
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    let (c, _) = r2
        .query_macro_pit_arrow(&macro_query("2026-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!((a.num_rows(), b.num_rows(), c.num_rows()), (20, 20, 2));
}

#[tokio::test(flavor = "multi_thread")]
async fn fingerprint_is_order_independent_and_changes_with_a_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let r = reader(&config).await;
    let (_, p1) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    let (_, p2) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    assert_eq!(p1.dataset_fingerprint, p2.dataset_fingerprint);
    assert_eq!(p1.file_count, 2);
    ParquetWriter::new(config.parquet_root.clone())
        .write_raw_ohlcv(
            &figi(),
            AssetClass::Eq,
            "US",
            &prov("gamma", "2026-03-02T17:00:00Z"),
            &bars(30..32, 30.0),
        )
        .await
        .unwrap();
    // Visible to the open reader on the next query (rule W3).
    let (b, p3) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    assert_eq!((b.num_rows(), p3.file_count), (22, 3));
    assert_ne!(p1.dataset_fingerprint, p3.dataset_fingerprint);
}

#[tokio::test(flavor = "multi_thread")]
async fn provenance_counts_rows_per_provider() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let r = reader(&config).await;
    let (b, p) = r
        .query_raw_ohlcv_arrow(&figi(), 0, i64::MAX, i64::MAX)
        .await
        .unwrap();
    // alpha keeps 0..10 (earliest capture), beta adds 10..20 only.
    let id = |s: &str| ProviderId::new(s).unwrap();
    assert_eq!(p.providers, vec![(id("alpha"), 10), (id("beta"), 10)]);
    let total: u64 = p.providers.iter().map(|(_, n)| n).sum();
    assert_eq!(total, u64::try_from(b.num_rows()).unwrap());
    assert_eq!(p.distinct_vintages, 0);

    let (b, p) = r
        .query_macro_pit_arrow(&macro_query("2026-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(b.num_rows(), 2);
    assert_eq!(p.providers, vec![(id("bls"), 1), (id("fred"), 1)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_lists_known_datasets_without_paths() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    fixtures(&config).await;
    let r = reader(&config).await;
    let macros = r
        .catalog_entries(CatalogKind::MacroSeries, at("2026-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(macros.len(), 1);
    assert_eq!(macros[0].id, "US:CPI");
    assert_eq!(macros[0].rows, 3);
    assert!(macros[0].pit_vintages);
    // Before any release, the series is not listed.
    assert!(r
        .catalog_entries(CatalogKind::MacroSeries, at("2025-01-01T00:00:00Z"))
        .await
        .unwrap()
        .is_empty());
    let ohlcv = r
        .catalog_entries(CatalogKind::OhlcvInstrument, Timestamp::MAX)
        .await
        .unwrap();
    assert_eq!(ohlcv.len(), 1);
    assert_eq!(ohlcv[0].id, figi().as_str());
    assert_eq!(ohlcv[0].rows, 20);
    assert_eq!(ohlcv[0].provider_ids.len(), 2);
    let text = format!("{macros:?}{ohlcv:?}");
    let root = config.parquet_root.display().to_string();
    assert!(!text.contains(&root) && !text.contains(".parquet"));
    assert!(path_free(&text, dir.path()));
}

fn path_free(text: &str, root: &Path) -> bool {
    !text.contains(&root.display().to_string())
}
