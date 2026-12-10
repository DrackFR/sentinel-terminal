//! Shared analytical SQL queries, file listing, Arrow canonicalization and
//! provenance fingerprinting used by both [`super::AnalyticalStore`] and
//! [`super::AnalyticalReader`] (SPEC-0003 Amendment A3.2).

use std::path::Path;
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::types::TimestampNanosecondType;
use arrow_array::{Array, ArrayRef, BinaryArray, Int64Array, RecordBatch};
use arrow_schema::SchemaRef;
use arrow_select::concat::concat_batches;
use duckdb::{params, params_from_iter, types::Value};
use jiff::civil::{date, Date};
use jiff::{Span, Timestamp};
use sentinel_core::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, AnalyticalBatch, Figi, PointInTimeQuery,
};
use sha2::{Digest, Sha256};

use super::partitions;
use crate::{pit_guard, StorageError};

/// Bars of **one** file whose label is in `[start, end]` and that were knowable at
/// `as_of` (Rule D3). The write rule makes labels unique inside a file, so no dedup is
/// needed. A file without `known_at_ns`, `source_provider` or `captured_at_ns` fails the
/// scan (fail closed): nothing infers them.
pub(super) const RAW_BARS_ONE_FILE: &str = "
    SELECT timestamp_ns, open, high, low, close, volume
    FROM read_parquet(?, hive_partitioning = false) AS raw_ohlcv
    WHERE timestamp_ns BETWEEN ? AND ?
      AND known_at_ns <= ?
      AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL";

/// The same bars over **several** files, one row per label (SPEC-0003 A3, SA-7): the
/// earliest capture wins, then the lowest `source_provider`, then the lowest file name.
/// `WHERE` runs before `QUALIFY`, so a row not yet knowable at `as_of` never wins. A file
/// missing a column fails the scan, whichever position it has in the list.
pub(super) const RAW_BARS_MANY_FILES: &str = "
    SELECT timestamp_ns, open, high, low, close, volume
    FROM read_parquet(?, hive_partitioning = false, filename = true) AS raw_ohlcv
    WHERE timestamp_ns BETWEEN ? AND ?
      AND known_at_ns <= ?
      AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL
    QUALIFY row_number() OVER (
        PARTITION BY timestamp_ns ORDER BY captured_at_ns, source_provider, filename
    ) = 1";

/// The `source_provider` of every bar [`RAW_BARS_MANY_FILES`] would return (same
/// predicates, same winner per label), distinct and sorted. Valid for one file too.
pub(super) const RAW_BAR_SOURCES: &str = "
    SELECT DISTINCT source_provider FROM (
        SELECT source_provider
        FROM read_parquet(?, hive_partitioning = false, filename = true) AS raw_ohlcv
        WHERE timestamp_ns BETWEEN ? AND ?
          AND known_at_ns <= ?
          AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL
        QUALIFY row_number() OVER (
            PARTITION BY timestamp_ns ORDER BY captured_at_ns, source_provider, filename
        ) = 1
    ) ORDER BY source_provider";

/// Provenance aggregate over a single `raw_ohlcv` file, matching [`RAW_BARS_ONE_FILE`].
pub(super) const RAW_BARS_PROVENANCE_ONE_FILE: &str = "
    SELECT source_provider, COUNT(*)::BIGINT, MIN(known_at_ns), MAX(known_at_ns)
    FROM read_parquet(?, hive_partitioning = false) AS raw_ohlcv
    WHERE timestamp_ns BETWEEN ? AND ?
      AND known_at_ns <= ?
      AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL
    GROUP BY source_provider
    ORDER BY source_provider";

/// Provenance aggregate over multiple `raw_ohlcv` files, matching [`RAW_BARS_MANY_FILES`].
pub(super) const RAW_BARS_PROVENANCE_MANY_FILES: &str = "
    SELECT source_provider, COUNT(*)::BIGINT, MIN(known_at_ns), MAX(known_at_ns)
    FROM (
        SELECT source_provider, known_at_ns
        FROM read_parquet(?, hive_partitioning = false, filename = true) AS raw_ohlcv
        WHERE timestamp_ns BETWEEN ? AND ?
          AND known_at_ns <= ?
          AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL
        QUALIFY row_number() OVER (
            PARTITION BY timestamp_ns ORDER BY captured_at_ns, source_provider, filename
        ) = 1
    )
    GROUP BY source_provider
    ORDER BY source_provider";

/// The bar scan for this file list. Every query lists its files from disk when it runs
/// and binds that explicit list, so a file another process commits is visible to the
/// next query without a reopen or refresh (rule W3).
pub(super) fn raw_bars(files: &[Value]) -> &'static str {
    if files.len() == 1 {
        RAW_BARS_ONE_FILE
    } else {
        RAW_BARS_MANY_FILES
    }
}

pub(super) fn ohlcv_file_paths(
    root: &Path,
    figi: &Figi,
    start_ns: i64,
    end_ns: i64,
) -> Result<Vec<String>, StorageError> {
    if start_ns > end_ns {
        return Err(StorageError::InvalidInput("inverted OHLCV query range"));
    }
    partitions::paths(
        root,
        partitions::OHLCV,
        partitions::ohlcv_year(start_ns)?,
        partitions::ohlcv_year(end_ns)?,
        &format!("{figi}-"),
    )
}

pub(super) fn ohlcv_files(
    root: &Path,
    figi: &Figi,
    start_ns: i64,
    end_ns: i64,
) -> Result<Vec<Value>, StorageError> {
    Ok(listed(ohlcv_file_paths(root, figi, start_ns, end_ns)?))
}

pub(super) fn macro_file_paths(
    root: &Path,
    query: &PointInTimeQuery,
) -> Result<Vec<String>, StorageError> {
    let year = |d: Option<Date>, default| d.map_or(default, Date::year);
    partitions::paths(
        root,
        partitions::MACRO,
        year(query.start_observation, i16::MIN),
        year(query.end_observation, i16::MAX),
        "",
    )
}

pub(super) fn macro_files(
    root: &Path,
    query: &PointInTimeQuery,
) -> Result<Vec<Value>, StorageError> {
    Ok(listed(macro_file_paths(root, query)?))
}

/// The macro files of observation years `from..=to` (open ends: every year).
pub(super) fn macro_year_files(
    root: &Path,
    from: Option<Date>,
    to: Option<Date>,
) -> Result<Vec<Value>, StorageError> {
    Ok(listed(partitions::paths(
        root,
        partitions::MACRO,
        from.map_or(i16::MIN, Date::year),
        to.map_or(i16::MAX, Date::year),
        "",
    )?))
}

pub(super) fn action_file_paths(
    root: &Path,
    ex_start: Option<Date>,
    ex_end: Option<Date>,
) -> Result<Vec<String>, StorageError> {
    if let (Some(from), Some(to)) = (ex_start, ex_end) {
        if from > to {
            return Err(StorageError::InvalidInput(
                "inverted corporate actions ex_date range",
            ));
        }
    }
    partitions::paths(
        root,
        partitions::ACTIONS,
        ex_start.map_or(i16::MIN, Date::year),
        ex_end.map_or(i16::MAX, Date::year),
        "",
    )
}

pub(super) fn all_dataset_paths(root: &Path, dataset: &str) -> Result<Vec<String>, StorageError> {
    partitions::paths(root, dataset, i16::MIN, i16::MAX, "")
}

pub(super) fn listed(paths: Vec<String>) -> Vec<Value> {
    paths.into_iter().map(Value::Text).collect()
}

pub(super) fn empty(schema: SchemaRef) -> Result<AnalyticalBatch, StorageError> {
    Ok(AnalyticalBatch::new(RecordBatch::new_empty(schema)))
}

pub(super) fn collect_arrow(
    schema: SchemaRef,
    batches: impl Iterator<Item = Result<RecordBatch, duckdb::Error>>,
) -> Result<AnalyticalBatch, StorageError> {
    let batches = batches.collect::<Result<Vec<_>, _>>()?;
    Ok(AnalyticalBatch::new(concat_batches(&schema, &batches)?))
}

pub(super) fn canonical_macro_batch(
    schema: SchemaRef,
    batch: RecordBatch,
) -> Result<RecordBatch, StorageError> {
    let mut columns = batch.columns().to_vec();
    for column in &mut columns[2..=3] {
        let ints =
            column
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or(StorageError::InvalidData(
                    "expected macro timestamp nanoseconds",
                ))?;
        *column = Arc::new(
            ints.reinterpret_cast::<TimestampNanosecondType>()
                .with_timezone("UTC"),
        );
    }
    let binary =
        columns[8]
            .as_any()
            .downcast_ref::<BinaryArray>()
            .ok_or(StorageError::InvalidData(
                "expected macro snapshot hash bytes",
            ))?;
    let mut hashes = FixedSizeBinaryBuilder::with_capacity(binary.len(), 32);
    for value in binary.iter() {
        match value {
            Some(hash) => hashes.append_value(hash)?,
            None => hashes.append_null(),
        }
    }
    columns[8] = Arc::new(hashes.finish()) as ArrayRef;
    Ok(RecordBatch::try_new(schema, columns)?)
}

/// Executes the raw OHLCV query on `db` over an explicit pre-listed file slice.
pub(super) fn run_raw_ohlcv(
    db: &duckdb::Connection,
    files: Vec<Value>,
    start_ns: i64,
    end_ns: i64,
    as_of_ns: i64,
) -> Result<AnalyticalBatch, StorageError> {
    let schema = Arc::new(ohlcv_arrow_schema());
    if files.is_empty() {
        return empty(schema);
    }
    let sql = if files.len() == 1 {
        RAW_BARS_ONE_FILE.to_owned()
    } else {
        format!("{RAW_BARS_MANY_FILES} ORDER BY timestamp_ns")
    };
    let mut stmt = db.prepare_cached(&sql)?;
    collect_arrow(
        schema,
        stmt.stream_arrow(params![Value::List(files), start_ns, end_ns, as_of_ns])?,
    )
}

/// Executes the point-in-time macro query on `db` over an explicit pre-listed file slice.
pub(super) fn run_macro_pit(
    db: &duckdb::Connection,
    files: Vec<Value>,
    query: &PointInTimeQuery,
) -> Result<AnalyticalBatch, StorageError> {
    let schema = Arc::new(macro_pit_arrow_schema());
    if files.is_empty() {
        return empty(schema);
    }
    let sql = format!("{} ORDER BY observation_date", pit_guard::SELECTION);
    let mut stmt = db.prepare_cached(&sql)?;
    let values = pit_guard::parameters(Value::List(files), query);
    let mut batches = Vec::new();
    for batch in stmt.stream_arrow(params_from_iter(values))? {
        batches.push(canonical_macro_batch(Arc::clone(&schema), batch?)?);
    }
    collect_arrow(schema, batches.into_iter().map(Ok))
}

/// SHA-256 of the sorted, `parquet_root`-relative, `/`-separated file names joined by `\n`.
/// Contains no absolute path and is independent of input order (SPEC-0003 A3.2).
pub(super) fn dataset_fingerprint(parquet_root: &Path, files: &[String]) -> [u8; 32] {
    let mut relative: Vec<String> = files
        .iter()
        .map(|file| {
            let path = Path::new(file);
            let stripped = path.strip_prefix(parquet_root).unwrap_or(path);
            stripped
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    relative.sort_unstable();
    let joined = relative.join("\n");
    Sha256::digest(joined.as_bytes()).into()
}

/// Converts a UTC epoch-day offset (`1970-01-01 == 0`) back to a civil [`Date`].
pub(super) fn date_from_epoch_day(days: i32) -> Result<Date, StorageError> {
    date(1970, 1, 1)
        .checked_add(Span::new().days(days))
        .map_err(|_| StorageError::InvalidData("epoch day out of civil date range"))
}

/// Converts stored UTC epoch nanoseconds back to a [`Timestamp`].
pub(super) fn timestamp_from_ns(ns: i64) -> Result<Timestamp, StorageError> {
    Timestamp::from_nanosecond(i128::from(ns))
        .map_err(|_| StorageError::InvalidData("stored timestamp nanoseconds out of range"))
}
