//! SPEC-0003 Amendment A3.1: OHLCV provenance (SA-7), the single writer `ParquetWriter`
//! (SA-9) and its rules W1-W4.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code constructs writers and writes through the store's delegates.
#![allow(clippy::disallowed_methods)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::{Array, Int64Array, RecordBatch, StringArray};
use arrow_ipc::reader::StreamReader;
use arrow_schema::{DataType, Field, Schema};
use jiff::civil::date;
use jiff::Timestamp;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ArrowWriter;
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use parquet::file::reader::{FileReader, SerializedFileReader};
use sentinel_core::{
    ohlcv_arrow_schema, parquet_partition_path, AnalyticalBatch, AssetClass, BarClock,
    CorporateActionEvent, CorporateActionKind, CurrencyCode, ExtractedKpi, Figi, MacroObservation,
    OpenDataId, PointInTimeQuery, ProviderId, RawOhlcvBar, SeriesId, VintageId,
};
use sentinel_storage::{
    export_batch_to_arrow_ipc, AnalyticalStore, OhlcvCoverage, OhlcvProvenance, ParquetWriter,
    StorageConfig, StorageError,
};

const MINUTE: i64 = 60_000_000_000;
const ONE_MINUTE_BARS: BarClock = BarClock::Intraday { interval_secs: 60 };
const FIVE_MINUTE_BARS: BarClock = BarClock::Intraday { interval_secs: 300 };
/// Every complete fixture bar is knowable at this `as_of`.
const ALL_KNOWN: i64 = i64::MAX;
/// The ten physical columns of a `raw_ohlcv` file written from A3.1 on.
const PHYSICAL: [(&str, DataType); 10] = [
    ("timestamp_ns", DataType::Int64),
    ("open", DataType::Float64),
    ("high", DataType::Float64),
    ("low", DataType::Float64),
    ("close", DataType::Float64),
    ("volume", DataType::Float64),
    ("figi", DataType::Utf8),
    ("known_at_ns", DataType::Int64),
    ("source_provider", DataType::Utf8),
    ("captured_at_ns", DataType::Int64),
];

fn at(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

fn ns(rfc3339: &str) -> i64 {
    i64::try_from(at(rfc3339).as_nanosecond()).unwrap()
}

fn figi() -> Figi {
    Figi::parse("BBG000B9XRY4").unwrap()
}

fn other_figi() -> Figi {
    Figi::parse("BBG000BN5HF7").unwrap()
}

/// 14:00Z on 2026-03-02, the first fixture label.
fn l0() -> i64 {
    ns("2026-03-02T14:00:00Z")
}

fn bar(timestamp_ns: i64, close: f64) -> RawOhlcvBar {
    RawOhlcvBar {
        timestamp_ns,
        open: close - 0.5,
        high: close + 1.0,
        low: close - 1.0,
        close,
        volume: 100.0 * close,
    }
}

/// One-minute bars at `l0() + k` minutes for each `k`, all closing at `close`.
fn minute_bars(minutes: impl IntoIterator<Item = i64>, close: f64) -> Vec<RawOhlcvBar> {
    minutes
        .into_iter()
        .map(|k| bar(l0() + k * MINUTE, close))
        .collect()
}

fn provenance(provider: &str, clock: BarClock, captured_at: &str) -> OhlcvProvenance {
    OhlcvProvenance {
        source_provider: ProviderId::new(provider).unwrap(),
        clock,
        captured_at: at(captured_at),
    }
}

async fn write(
    writer: &ParquetWriter,
    figi: &Figi,
    region: &str,
    provenance: &OhlcvProvenance,
    bars: &[RawOhlcvBar],
) -> PathBuf {
    writer
        .write_raw_ohlcv(figi, AssetClass::Eq, region, provenance, bars)
        .await
        .unwrap()
}

async fn bars(store: &AnalyticalStore, start: i64, end: i64, as_of: i64) -> Vec<RawOhlcvBar> {
    let batch = store
        .query_raw_ohlcv_arrow(&figi(), start, end, as_of)
        .await
        .unwrap();
    assert_eq!(
        batch.record_batch().schema().as_ref(),
        &ohlcv_arrow_schema()
    );
    batch.to_ohlcv_bars().unwrap()
}

fn macro_query(as_of: Timestamp) -> PointInTimeQuery {
    PointInTimeQuery {
        series_id: SeriesId::new("BR:RTN").unwrap(),
        as_of_date: as_of,
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    }
}

fn observation() -> MacroObservation {
    MacroObservation {
        series_id: SeriesId::new("BR:RTN").unwrap(),
        observation_date: date(2026, 3, 1),
        known_at: at("2026-03-02T10:00:00Z"),
        realtime_end: None,
        vintage_id: VintageId::new("release-1").unwrap(),
        value: 22.0,
        is_preliminary: false,
        source_provider: ProviderId::new("tesouro").unwrap(),
        snapshot_sha256: None,
    }
}

/// The bar side of `query_ohlcv_with_macro_pit_arrow`: its six price columns.
async fn joined_bars(
    store: &AnalyticalStore,
    start: i64,
    end: i64,
    as_of: Timestamp,
) -> Vec<RawOhlcvBar> {
    let joined = store
        .query_ohlcv_with_macro_pit_arrow(&figi(), start, end, &macro_query(as_of))
        .await
        .unwrap();
    let batch = joined.record_batch();
    let schema = batch.schema();
    assert_eq!(schema.fields().len(), 7);
    assert_eq!(
        &schema.fields()[..6],
        ohlcv_arrow_schema().fields().as_ref()
    );
    assert_eq!(schema.field(6).name(), "macro_value");
    let six = batch.project(&[0, 1, 2, 3, 4, 5]).unwrap();
    AnalyticalBatch::new(six).to_ohlcv_bars().unwrap()
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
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

fn read_file(path: &Path) -> RecordBatch {
    let mut reader = ParquetRecordBatchReaderBuilder::try_new(File::open(path).unwrap())
        .unwrap()
        .build()
        .unwrap();
    let batch = reader.next().unwrap().unwrap();
    assert!(reader.next().is_none());
    batch
}

/// Writes `columns` of `rows` as `{figi}-{name}.parquet` in `region` of 2026, the way a
/// file from before A3.1 (or a foreign writer) would look.
fn write_raw_file(
    root: &Path,
    figi: &Figi,
    region: &str,
    name: &str,
    columns: &[&str],
    rows: &[RawOhlcvBar],
    properties: Option<WriterProperties>,
) -> PathBuf {
    let current = AnalyticalBatch::from_ohlcv(rows).unwrap();
    let mut fields = current.record_batch().schema().fields().to_vec();
    let mut arrays = current.record_batch().columns().to_vec();
    let count = rows.len();
    for &column in columns {
        let (field, array): (Field, Arc<dyn Array>) = match column {
            "figi" => (
                Field::new("figi", DataType::Utf8, false),
                Arc::new(StringArray::from(vec![figi.as_str(); count])),
            ),
            "known_at_ns" => (
                Field::new("known_at_ns", DataType::Int64, false),
                Arc::new(Int64Array::from_iter_values(
                    rows.iter().map(|row| row.timestamp_ns + MINUTE),
                )),
            ),
            "source_provider" => (
                Field::new("source_provider", DataType::Utf8, false),
                Arc::new(StringArray::from(vec!["legacy"; count])),
            ),
            "captured_at_ns" => (
                Field::new("captured_at_ns", DataType::Int64, false),
                Arc::new(Int64Array::from(vec![0; count])),
            ),
            other => panic!("unknown column {other}"),
        };
        fields.push(Arc::new(field));
        arrays.push(array);
    }
    let batch = RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).unwrap();
    let dir = parquet_partition_path(&root.join("raw_ohlcv"), AssetClass::Eq, region, 2026);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{figi}-{name}.parquet"));
    let mut writer =
        ArrowWriter::try_new(File::create(&path).unwrap(), batch.schema(), properties).unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();
    path
}

#[tokio::test]
async fn provenance_columns_written_but_never_returned() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let writer = ParquetWriter::new(config.parquet_root.clone());
    let captured = "2026-03-02T15:00:00.000000007Z";
    let first = minute_bars(0..3, 10.0);
    let path = write(
        &writer,
        &figi(),
        "US",
        &provenance("brapi", ONE_MINUTE_BARS, captured),
        &first,
    )
    .await;

    let physical = read_file(&path);
    let schema = physical.schema();
    let names: Vec<_> = schema
        .fields()
        .iter()
        .map(|field| (field.name().as_str(), field.data_type().clone()))
        .collect();
    assert_eq!(names, PHYSICAL.to_vec());
    assert!(schema.fields().iter().all(|field| !field.is_nullable()));
    let strings = |index: usize| {
        physical
            .column(index)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .iter()
            .map(|value| value.unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let ints = |index: usize| {
        physical
            .column(index)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .values()
            .to_vec()
    };
    assert_eq!(strings(8), ["brapi"; 3]);
    assert_eq!(ints(9), [ns(captured); 3]);
    assert_eq!(
        ints(7),
        [l0() + MINUTE, l0() + 2 * MINUTE, l0() + 3 * MINUTE]
    );

    let store = AnalyticalStore::open(&config).await.unwrap();
    let end = l0() + 10 * MINUTE;
    // Single-file path.
    assert_eq!(bars(&store, l0(), end, ALL_KNOWN).await, first);
    // Multi-file path (dedup window), plus both branches of the macro join.
    let second = minute_bars(3..5, 11.0);
    write(
        &writer,
        &figi(),
        "BR",
        &provenance("tiingo", ONE_MINUTE_BARS, captured),
        &second,
    )
    .await;
    let all = [first.clone(), second].concat();
    assert_eq!(bars(&store, l0(), end, ALL_KNOWN).await, all);
    let late = at("2030-01-01T00:00:00Z");
    assert_eq!(joined_bars(&store, l0(), end, late).await, all);
    store
        .write_macro_vintages_parquet(&[observation()])
        .await
        .unwrap();
    assert_eq!(joined_bars(&store, l0(), end, late).await, all);
    // The Arrow IPC wire form carries exactly the six price columns.
    let batch = store
        .query_raw_ohlcv_arrow(&figi(), l0(), end, ALL_KNOWN)
        .await
        .unwrap();
    let bytes = export_batch_to_arrow_ipc(&batch).await.unwrap();
    let mut decoded = StreamReader::try_new(bytes.as_slice(), None).unwrap();
    assert_eq!(decoded.schema().as_ref(), &ohlcv_arrow_schema());
    assert_eq!(decoded.next().unwrap().unwrap().num_rows(), 5);
}

#[tokio::test]
async fn duplicate_label_in_one_write_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let writer = ParquetWriter::new(config.parquet_root.clone());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let provenance = provenance("brapi", ONE_MINUTE_BARS, "2026-03-02T15:00:00Z");
    // Same label twice, out of order and with different values.
    let rows = [bar(l0(), 10.0), bar(l0() + MINUTE, 11.0), bar(l0(), 12.0)];
    let from_writer = writer
        .write_raw_ohlcv(&figi(), AssetClass::Eq, "US", &provenance, &rows)
        .await
        .unwrap_err();
    let from_store = store
        .write_raw_ohlcv_parquet(&figi(), AssetClass::Eq, "US", &provenance, &rows)
        .await
        .unwrap_err();
    for error in [from_writer, from_store] {
        assert!(
            matches!(error, StorageError::InvalidInput("duplicate bar label")),
            "{error:?}"
        );
    }
    assert!(files_under(&config.parquet_root).is_empty());
    assert!(bars(&store, l0(), l0() + MINUTE, ALL_KNOWN)
        .await
        .is_empty());
}

fn fails_closed(result: Result<AnalyticalBatch, StorageError>, missing: &str) {
    let error = result.unwrap_err();
    assert!(
        matches!(error, StorageError::DuckDb(_)) && error.to_string().contains(missing),
        "expected a DuckDB error naming {missing}: {error}"
    );
}

#[tokio::test]
async fn legacy_file_without_provenance_fails_closed() {
    let late = at("2030-01-01T00:00:00Z");
    // A2-era files (no provenance), and files missing only one of the two columns.
    let legacies: [(&[&str], &str); 3] = [
        (&["figi", "known_at_ns"], "source_provider"),
        (
            &["figi", "known_at_ns", "captured_at_ns"],
            "source_provider",
        ),
        (
            &["figi", "known_at_ns", "source_provider"],
            "captured_at_ns",
        ),
    ];
    for (columns, missing) in legacies {
        // Alone.
        let dir = tempfile::tempdir().unwrap();
        let config = StorageConfig::new(dir.path());
        let store = AnalyticalStore::open(&config).await.unwrap();
        let rows = minute_bars(0..2, 10.0);
        write_raw_file(
            &config.parquet_root,
            &figi(),
            "MM",
            "legacy",
            columns,
            &rows,
            None,
        );
        let end = l0() + 10 * MINUTE;
        fails_closed(
            store
                .query_raw_ohlcv_arrow(&figi(), l0(), end, ALL_KNOWN)
                .await,
            missing,
        );
        fails_closed(
            store
                .query_ohlcv_with_macro_pit_arrow(&figi(), l0(), end, &macro_query(late))
                .await,
            missing,
        );
        // Next to a current file, listed before it (`region=AA`) and after it (`region=ZZ`).
        let writer = ParquetWriter::new(config.parquet_root.clone());
        write(
            &writer,
            &figi(),
            "MM",
            &provenance("brapi", ONE_MINUTE_BARS, "2026-03-02T15:00:00Z"),
            &minute_bars(5..7, 11.0),
        )
        .await;
        let legacy = files_under(&config.parquet_root)
            .into_iter()
            .find(|path| path.to_string_lossy().ends_with("-legacy.parquet"))
            .unwrap();
        for region in ["AA", "ZZ"] {
            let dir = parquet_partition_path(
                &config.parquet_root.join("raw_ohlcv"),
                AssetClass::Eq,
                region,
                2026,
            );
            fs::create_dir_all(&dir).unwrap();
            let moved = dir.join(legacy.file_name().unwrap());
            let source = files_under(&config.parquet_root)
                .into_iter()
                .find(|path| path.to_string_lossy().ends_with("-legacy.parquet"))
                .unwrap();
            fs::rename(source, &moved).unwrap();
            let listed = files_under(&config.parquet_root.join("raw_ohlcv"));
            assert_eq!(listed.len(), 2);
            assert_eq!(listed[0] == moved, region == "AA", "{listed:?}");
            fails_closed(
                store
                    .query_raw_ohlcv_arrow(&figi(), l0(), end, ALL_KNOWN)
                    .await,
                missing,
            );
            fails_closed(
                store
                    .query_ohlcv_with_macro_pit_arrow(&figi(), l0(), end, &macro_query(late))
                    .await,
                missing,
            );
        }
    }
}

#[tokio::test]
async fn overlapping_files_keep_the_earliest_capture() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let writer = ParquetWriter::new(config.parquet_root.clone());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let label = l0() + 2 * MINUTE;
    // Provider `b` (later capture) is written first, so write order is not the reason.
    write(
        &writer,
        &figi(),
        "US",
        &provenance("b", ONE_MINUTE_BARS, "2026-03-02T16:00:00Z"),
        &[bar(l0() + MINUTE, 1.0), bar(label, 99.0)],
    )
    .await;
    write(
        &writer,
        &figi(),
        "US",
        &provenance("a", ONE_MINUTE_BARS, "2026-03-02T15:00:00Z"),
        &[bar(label, 20.0), bar(l0() + 3 * MINUTE, 3.0)],
    )
    .await;
    let expected = vec![
        bar(l0() + MINUTE, 1.0),
        bar(label, 20.0),
        bar(l0() + 3 * MINUTE, 3.0),
    ];
    let end = l0() + 10 * MINUTE;
    let late = at("2030-01-01T00:00:00Z");
    assert_eq!(bars(&store, l0(), end, ALL_KNOWN).await, expected);
    assert_eq!(joined_bars(&store, l0(), end, late).await, expected);
    // As of just before L's knowable instant (its end), neither version is returned.
    let known_at_l = label + MINUTE;
    let early = bars(&store, l0(), end, known_at_l - 1).await;
    assert_eq!(early, [bar(l0() + MINUTE, 1.0)]);
    let early_as_of = Timestamp::from_nanosecond(i128::from(known_at_l - 1)).unwrap();
    assert_eq!(joined_bars(&store, l0(), end, early_as_of).await, early);
    store
        .write_macro_vintages_parquet(&[observation()])
        .await
        .unwrap();
    assert_eq!(joined_bars(&store, l0(), end, late).await, expected);
    assert_eq!(joined_bars(&store, l0(), end, early_as_of).await, early);

    // The capture instant beats the provider order: `z` captured before `a` wins.
    write(
        &writer,
        &figi(),
        "BR",
        &provenance("z", ONE_MINUTE_BARS, "2026-03-02T14:30:00Z"),
        &[bar(label, 30.0)],
    )
    .await;
    assert_eq!(
        bars(&store, label, label, ALL_KNOWN).await,
        [bar(label, 30.0)]
    );
    // A tie on capture goes to the lower provider id, even though `y`'s file is listed
    // (and scanned) first: `region=BR` sorts before `region=US`.
    let tie = "2026-03-02T14:10:00Z";
    write(
        &writer,
        &figi(),
        "BR",
        &provenance("y", ONE_MINUTE_BARS, tie),
        &[bar(label, 50.0)],
    )
    .await;
    write(
        &writer,
        &figi(),
        "US",
        &provenance("x", ONE_MINUTE_BARS, tie),
        &[bar(label, 40.0)],
    )
    .await;
    assert_eq!(
        bars(&store, label, label, ALL_KNOWN).await,
        [bar(label, 40.0)]
    );
    // ... and a tie on both to the lower file name. `filename` is the full path and the
    // store always lists files sorted, so here the lower name is also scanned first; the
    // unit test `dedup_tie_breaks_hold_for_any_file_order` in `src/analytical/mod.rs`
    // runs the same SQL over reversed lists, where only the ORDER BY keys can decide.
    let earliest = "2026-03-02T14:05:00Z";
    let left = write(
        &writer,
        &figi(),
        "US",
        &provenance("w", ONE_MINUTE_BARS, earliest),
        &[bar(label, 60.0)],
    )
    .await;
    let right = write(
        &writer,
        &figi(),
        "US",
        &provenance("w", ONE_MINUTE_BARS, earliest),
        &[bar(label, 70.0)],
    )
    .await;
    let winner = if left < right { 60.0 } else { 70.0 };
    assert_eq!(
        bars(&store, label, label, ALL_KNOWN).await,
        [bar(label, winner)]
    );
    assert_eq!(
        joined_bars(&store, label, label, late).await,
        [bar(label, winner)]
    );
}

#[tokio::test]
async fn dedup_respects_visibility() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let writer = ParquetWriter::new(config.parquet_root.clone());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let label = l0();
    // Earliest capture, but as a 5-minute bar it is knowable only at 14:05Z.
    write(
        &writer,
        &figi(),
        "US",
        &provenance("early", FIVE_MINUTE_BARS, "2026-03-02T14:05:00Z"),
        &[bar(label, 5.0)],
    )
    .await;
    // Later capture of a 1-minute bar with the same label, knowable at 14:01Z.
    write(
        &writer,
        &figi(),
        "US",
        &provenance("late", ONE_MINUTE_BARS, "2026-03-02T14:10:00Z"),
        &[bar(label, 1.0)],
    )
    .await;
    let as_of = ns("2026-03-02T14:02:00Z");
    // The unknowable earlier capture never displaces the knowable row.
    assert_eq!(bars(&store, label, label, as_of).await, [bar(label, 1.0)]);
    let as_of_ts = at("2026-03-02T14:02:00Z");
    assert_eq!(
        joined_bars(&store, label, label, as_of_ts).await,
        [bar(label, 1.0)]
    );
    // Nothing is knowable before 14:01Z.
    assert!(bars(&store, label, label, ns("2026-03-02T14:00:59Z"))
        .await
        .is_empty());
    // Once both are knowable, the earliest capture wins.
    let both = ns("2026-03-02T14:05:00Z");
    assert_eq!(bars(&store, label, label, both).await, [bar(label, 5.0)]);
    assert_eq!(
        joined_bars(&store, label, label, at("2026-03-02T14:05:00Z")).await,
        [bar(label, 5.0)]
    );
}

#[tokio::test]
async fn coverage_spans_all_files_of_a_figi() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let writer = ParquetWriter::new(config.parquet_root.clone());
    assert_eq!(writer.ohlcv_coverage(&figi()).await.unwrap(), None);
    let late = provenance("brapi", ONE_MINUTE_BARS, "2030-01-01T00:00:00Z");
    let first = ns("2025-06-02T13:00:00Z");
    let last = ns("2026-11-30T20:59:00Z");
    // Two years and two regions, with labels out of order inside a call.
    write(
        &writer,
        &figi(),
        "US",
        &late,
        &[bar(first + MINUTE, 1.0), bar(first, 1.0)],
    )
    .await;
    write(&writer, &figi(), "BR", &late, &[bar(l0(), 2.0)]).await;
    write(
        &writer,
        &figi(),
        "US",
        &late,
        &[bar(last, 3.0), bar(l0() + MINUTE, 3.0)],
    )
    .await;
    // Another FIGI with a wider range is ignored.
    write(
        &writer,
        &other_figi(),
        "US",
        &late,
        &[bar(ns("2024-01-02T13:00:00Z"), 4.0)],
    )
    .await;
    write(
        &writer,
        &other_figi(),
        "US",
        &late,
        &[bar(ns("2027-01-04T13:00:00Z"), 4.0)],
    )
    .await;
    assert_eq!(
        writer.ohlcv_coverage(&figi()).await.unwrap(),
        Some(OhlcvCoverage {
            min_label_ns: first,
            max_label_ns: last,
            files: 3,
        })
    );
    assert_eq!(
        writer.ohlcv_coverage(&other_figi()).await.unwrap(),
        Some(OhlcvCoverage {
            min_label_ns: ns("2024-01-02T13:00:00Z"),
            max_label_ns: ns("2027-01-04T13:00:00Z"),
            files: 2,
        })
    );
    let unknown = Figi::parse("BBG000BLNNH6").unwrap();
    assert_eq!(writer.ohlcv_coverage(&unknown).await.unwrap(), None);
    // Coverage never opens DuckDB.
    assert!(!config.duckdb_path.exists());
}

#[tokio::test]
async fn coverage_reads_the_labels_when_a_footer_has_no_statistics() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let writer = ParquetWriter::new(config.parquet_root.clone());
    let rows = [bar(l0() + 7 * MINUTE, 1.0), bar(l0() - 3 * MINUTE, 1.0)];
    let no_statistics = WriterProperties::builder()
        .set_statistics_enabled(EnabledStatistics::None)
        .build();
    let path = write_raw_file(
        &config.parquet_root,
        &figi(),
        "US",
        "nostats",
        &["figi", "known_at_ns", "source_provider", "captured_at_ns"],
        &rows,
        Some(no_statistics),
    );
    let footer = SerializedFileReader::new(File::open(&path).unwrap()).unwrap();
    let group = footer.metadata().row_group(0);
    assert!(group
        .columns()
        .iter()
        .all(|column| column.statistics().is_none()));
    assert_eq!(
        writer.ohlcv_coverage(&figi()).await.unwrap(),
        Some(OhlcvCoverage {
            min_label_ns: l0() - 3 * MINUTE,
            max_label_ns: l0() + 7 * MINUTE,
            files: 1,
        })
    );
    // A footer with statistics and one without combine.
    write(
        &writer,
        &figi(),
        "BR",
        &provenance("brapi", ONE_MINUTE_BARS, "2030-01-01T00:00:00Z"),
        &[bar(l0() + 20 * MINUTE, 2.0)],
    )
    .await;
    assert_eq!(
        writer.ohlcv_coverage(&figi()).await.unwrap(),
        Some(OhlcvCoverage {
            min_label_ns: l0() - 3 * MINUTE,
            max_label_ns: l0() + 20 * MINUTE,
            files: 2,
        })
    );
}

/// Only Parquet files and snapshot payloads under the Parquet root, nothing else.
fn assert_only_parquet_and_snapshots(config: &StorageConfig) {
    for path in files_under(&config.data_root) {
        let snapshot = path.starts_with(config.parquet_root.join("snapshots"));
        let parquet = path.starts_with(&config.parquet_root)
            && path.extension().is_some_and(|ext| ext == "parquet");
        assert!(snapshot || parquet, "unexpected file {}", path.display());
    }
    assert!(!config.duckdb_path.exists());
    assert!(!config.sqlite_path.exists());
}

#[tokio::test]
async fn writer_never_creates_a_duckdb_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path().join("data"));
    let writer = ParquetWriter::from_config(&config).await.unwrap();
    // Construction does no I/O.
    assert!(!config.data_root.exists());
    let plain = ParquetWriter::new(config.parquet_root.clone());
    assert!(!config.data_root.exists());
    let figi = figi();
    for writer in [&writer, &plain] {
        write(
            writer,
            &figi,
            "US",
            &provenance("brapi", ONE_MINUTE_BARS, "2026-03-02T15:00:00Z"),
            &minute_bars(0..3, 10.0),
        )
        .await;
        assert_only_parquet_and_snapshots(&config);
        let action = CorporateActionEvent {
            figi: figi.clone(),
            kind: CorporateActionKind::Dividend,
            ex_date: date(2026, 3, 9),
            record_date: None,
            pay_date: None,
            known_at: at("2026-03-02T12:00:00Z"),
            ratio_numerator: 1.0,
            ratio_denominator: 1.0,
            cash_amount: Some(0.5),
            currency: CurrencyCode::parse("USD").unwrap(),
            source_provider: ProviderId::new("test").unwrap(),
        };
        writer.write_corporate_actions(&[action]).await.unwrap();
        assert_only_parquet_and_snapshots(&config);
        writer.write_macro_vintages(&[observation()]).await.unwrap();
        assert_only_parquet_and_snapshots(&config);
        let kpi = ExtractedKpi::auto_extracted(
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
        writer.write_extracted_kpis(&[kpi]).await.unwrap();
        assert_only_parquet_and_snapshots(&config);
        writer
            .write_immutable_snapshot("rtn", b"tesouro balance")
            .await
            .unwrap();
        assert_only_parquet_and_snapshots(&config);
        assert!(writer.ohlcv_coverage(&figi).await.unwrap().is_some());
        assert_only_parquet_and_snapshots(&config);
    }
    // Both writers wrote identical content, so the idempotent path kept one file each.
    assert_eq!(files_under(&config.data_root).len(), 5);
}

#[tokio::test]
async fn committed_file_is_visible_to_an_open_store_without_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    let late = |provider| provenance(provider, ONE_MINUTE_BARS, "2026-03-02T16:00:00Z");
    // 1. Two files for one FIGI.
    store
        .write_raw_ohlcv_parquet(
            &figi(),
            AssetClass::Eq,
            "US",
            &late("a"),
            &minute_bars(0..2, 1.0),
        )
        .await
        .unwrap();
    store
        .write_raw_ohlcv_parquet(
            &figi(),
            AssetClass::Eq,
            "US",
            &late("b"),
            &minute_bars(2..4, 2.0),
        )
        .await
        .unwrap();
    // 2. The multi-file query runs once, so `prepare_cached` holds its statement.
    let end = l0() + 10 * MINUTE;
    let before = bars(&store, l0(), end, ALL_KNOWN).await;
    assert_eq!(
        before,
        [minute_bars(0..2, 1.0), minute_bars(2..4, 2.0)].concat()
    );
    // 3. A separate writer commits a third file: new labels 4..6, and label 3 again,
    //    captured earlier than the stored row.
    let other = ParquetWriter::new(config.parquet_root.clone());
    let third = minute_bars(3..6, 3.0);
    write(
        &other,
        &figi(),
        "US",
        &provenance("c", ONE_MINUTE_BARS, "2026-03-02T14:30:00Z"),
        &third,
    )
    .await;
    // 4. The same store, never reopened, sees it on its next query.
    let after = bars(&store, l0(), end, ALL_KNOWN).await;
    assert_eq!(
        after,
        [minute_bars(0..2, 1.0), minute_bars(2..3, 2.0), third].concat()
    );
}

/// Set in the child process of `writer_in_child_process_while_store_open`.
const CHILD_PARQUET_ROOT: &str = "SENTINEL_A3_1_CHILD_PARQUET_ROOT";

fn child_bars() -> Vec<RawOhlcvBar> {
    minute_bars(10..13, 42.0)
}

#[tokio::test]
async fn writer_in_child_process_while_store_open() {
    if let Some(root) = std::env::var_os(CHILD_PARQUET_ROOT) {
        // The child: writes through a `ParquetWriter` and never opens DuckDB.
        let writer = ParquetWriter::new(PathBuf::from(root));
        write(
            &writer,
            &figi(),
            "US",
            &provenance("child", ONE_MINUTE_BARS, "2026-03-02T16:00:00Z"),
            &child_bars(),
        )
        .await;
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    // The parent holds `analytical.duckdb` (and its exclusive file lock) open throughout.
    let store = AnalyticalStore::open(&config).await.unwrap();
    let parent = minute_bars(0..2, 1.0);
    store
        .write_raw_ohlcv_parquet(
            &figi(),
            AssetClass::Eq,
            "US",
            &provenance("parent", ONE_MINUTE_BARS, "2026-03-02T16:00:00Z"),
            &parent,
        )
        .await
        .unwrap();
    let end = l0() + 20 * MINUTE;
    assert_eq!(bars(&store, l0(), end, ALL_KNOWN).await, parent);
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "writer_in_child_process_while_store_open",
            "--test-threads=1",
        ])
        .env(CHILD_PARQUET_ROOT, &config.parquet_root)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    // The filter matched exactly this test, so the child really ran the write.
    assert!(stdout.contains("1 passed"), "{stdout}");
    assert!(!stderr.to_lowercase().contains("lock"), "{stderr}");
    assert_eq!(
        bars(&store, l0(), end, ALL_KNOWN).await,
        [parent, child_bars()].concat()
    );
}

/// W1 proof (issue #90): each disallowed path is resolved by clippy. Every call below
/// carries `#[expect(clippy::disallowed_methods)]`, so if clippy stops resolving a path,
/// the expectation goes unfulfilled and `cargo clippy -- -D warnings` fails.
#[tokio::test]
async fn w1_clippy_resolves_every_disallowed_path() {
    use sentinel_storage::ParquetWriter as Aliased;

    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    #[expect(clippy::disallowed_methods, reason = "W1 path 1")]
    let plain = ParquetWriter::new(config.parquet_root.clone());
    #[expect(clippy::disallowed_methods, reason = "W1 path 1 through an alias")]
    let aliased = Aliased::new(config.parquet_root.clone());
    #[expect(clippy::disallowed_methods, reason = "W1 path 1 as a function value")]
    let make = ParquetWriter::new;
    let _made: ParquetWriter = make(config.parquet_root.clone());
    #[expect(clippy::disallowed_methods, reason = "W1 path 2")]
    let host = ParquetWriter::from_config(&config).await.unwrap();
    let store = AnalyticalStore::open(&config).await.unwrap();
    #[expect(clippy::disallowed_methods, reason = "W1 path 3")]
    let ohlcv = store
        .write_raw_ohlcv_parquet(
            &figi(),
            AssetClass::Eq,
            "US",
            &provenance("brapi", ONE_MINUTE_BARS, "2026-03-02T15:00:00Z"),
            &minute_bars(0..2, 1.0),
        )
        .await
        .unwrap();
    let action = CorporateActionEvent {
        figi: figi(),
        kind: CorporateActionKind::Split,
        ex_date: date(2026, 3, 9),
        record_date: None,
        pay_date: None,
        known_at: at("2026-03-02T12:00:00Z"),
        ratio_numerator: 2.0,
        ratio_denominator: 1.0,
        cash_amount: None,
        currency: CurrencyCode::parse("USD").unwrap(),
        source_provider: ProviderId::new("test").unwrap(),
    };
    #[expect(clippy::disallowed_methods, reason = "W1 path 4")]
    let actions = store
        .write_corporate_actions_parquet(&[action])
        .await
        .unwrap();
    #[expect(clippy::disallowed_methods, reason = "W1 path 5")]
    let vintages = store
        .write_macro_vintages_parquet(&[observation()])
        .await
        .unwrap();
    let kpi = ExtractedKpi::auto_extracted(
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
    #[expect(clippy::disallowed_methods, reason = "W1 path 6")]
    let kpis = store.write_extracted_kpis_parquet(&[kpi]).await.unwrap();
    #[expect(clippy::disallowed_methods, reason = "W1 path 7, called as a path")]
    let hash = AnalyticalStore::write_immutable_snapshot(&store, "rtn", b"payload")
        .await
        .unwrap();
    for path in [ohlcv, actions, vintages, kpis] {
        assert!(path.starts_with(&config.parquet_root));
    }
    assert!(store.immutable_snapshot_path("rtn", hash).unwrap().exists());
    // The non-delegate writer methods are not on the list: no lint, no expectation.
    for writer in [plain, aliased, host] {
        assert!(writer.ohlcv_coverage(&figi()).await.unwrap().is_some());
    }
}
