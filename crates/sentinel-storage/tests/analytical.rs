#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs::{self, File};
use std::path::Path;

use arrow_array::{
    Array, FixedSizeBinaryArray, Float64Array, RecordBatch, StringArray, TimestampNanosecondArray,
    UInt32Array,
};
use arrow_ipc::reader::StreamReader;
use jiff::civil::date;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use sentinel_core::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, AnalyticalBatch, AssetClass, CorporateActionEvent,
    CorporateActionKind, CurrencyCode, ExtractedKpi, Figi, MacroObservation, OpenDataId,
    PointInTimeQuery, ProviderId, RawOhlcvBar, SeriesId, VintageId,
};
use sentinel_storage::{export_batch_to_arrow_ipc, AnalyticalStore, StorageConfig};
use sha2::{Digest, Sha256};

const FIRST_NS: i64 = 1_735_689_600_000_000_000;

#[tokio::test]
async fn memory_limit() {
    let dir = tempfile::tempdir().unwrap();
    for (name, mb) in [("default", 256), ("custom", 128)] {
        let mut config = StorageConfig::new(dir.path().join(name));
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
    let config = StorageConfig::new(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let bars = [bar(FIRST_NS, 20.0), bar(FIRST_NS + 1, 24.0)];
    let ohlcv_path = store
        .write_raw_ohlcv_parquet(&figi, AssetClass::Eq, "us", &bars)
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
            .write_raw_ohlcv_parquet(&figi, AssetClass::Eq, "US", &bars)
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
        .query_raw_ohlcv_arrow(&figi, FIRST_NS, FIRST_NS + 1)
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
    let store = AnalyticalStore::open(&StorageConfig::new(dir.path()))
        .await
        .unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let bars = (0..100_000)
        .map(|idx| bar(FIRST_NS + i64::from(idx), f64::from(idx)))
        .collect::<Vec<_>>();
    store
        .write_raw_ohlcv_parquet(&figi, AssetClass::Eq, "BR", &bars)
        .await
        .unwrap();
    let result = store
        .query_raw_ohlcv_arrow(&figi, FIRST_NS, FIRST_NS + 99_999)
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
    let store = AnalyticalStore::open(&StorageConfig::new(dir.path()))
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
    let store = AnalyticalStore::open(&StorageConfig::new(dir.path()))
        .await
        .unwrap();
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let bars = [bar(FIRST_NS - 1, 20.0), bar(FIRST_NS, 24.0)];
    for row in bars {
        store
            .write_raw_ohlcv_parquet(&figi, AssetClass::Eq, "US", &[row])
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
