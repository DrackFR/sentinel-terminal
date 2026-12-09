//! The `econ_calendar` dataset on disk and the writer-side macro/calendar heads.
//! **No SQL engine here**: the host writes and folds without opening one (a unit test
//! pins that this file never names it).
//!
//! Layout (one content-addressed file per write, never rewritten):
//! `<root>/econ_calendar/provider=<id>/<sha256>.parquet`, with the columns of
//! `sentinel_core::econ_calendar::econ_calendar_stored_schema()` (the frozen SPEC-0031
//! §4.6.1 order, then `content_sha256`, `ingested_at`, `row_sha256`). `Timestamp(ns)`
//! columns are stored as Int64 epoch nanoseconds (nanosecond precision under the SQL
//! engine's Parquet reader); readers restore the declared Arrow types.
//!
//! Generic only: rows are built and validated by core; this file stores and projects.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::types::{Int64Type, TimestampNanosecondType};
use arrow_array::{
    Array, ArrayRef, BinaryArray, BooleanArray, Date32Array, FixedSizeBinaryArray, Float64Array,
    Int32Array, Int64Array, ListArray, RecordBatch, StringArray, TimestampNanosecondArray,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use jiff::civil::{date, Date};
use jiff::{Span, Timestamp};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ProjectionMask;
use sentinel_core::econ_calendar::arrow::CONTENT_SHA256;
use sentinel_core::econ_calendar::{
    econ_calendar_stored_schema, to_record_batch, CalendarScope, ReleaseEventContent,
    ReleaseEventVersion,
};
use sentinel_core::{ProviderId, SeriesId, VintageId};
use sha2::{Digest, Sha256};

use super::partitions::{self, archived_timestamp, write_partition};
use crate::StorageError;

/// Dataset folder of the release calendar.
pub(super) const ECON_CALENDAR: &str = "econ_calendar";

/// SHA-256 of `content.canonical_bytes()`: the content identity the host compares with
/// [`EconCalendarHead::content_sha256`] (a new version only when it differs).
///
/// # Errors
/// [`StorageError::InvalidInput`] when the content cannot be encoded.
pub fn econ_calendar_content_sha256(
    content: &ReleaseEventContent,
) -> Result<[u8; 32], StorageError> {
    let bytes = content
        .canonical_bytes()
        .map_err(|_| StorageError::InvalidInput("calendar content cannot be encoded"))?;
    Ok(Sha256::digest(bytes).into())
}

/// The stored head of one calendar event: its latest version (greatest `(known_at,
/// vintage_id)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EconCalendarHead {
    pub event_id: String,
    pub content_sha256: [u8; 32],
    pub known_at: Timestamp,
    pub vintage_id: String,
}

/// The stored head of one `(series, observation_date)`: its latest vintage (greatest
/// `(known_at, vintage_id)`, the order of the point-in-time `QUALIFY`).
#[derive(Debug, Clone, PartialEq)]
pub struct MacroHead {
    pub series_id: SeriesId,
    pub observation_date: Date,
    pub value: f64,
    pub is_preliminary: bool,
    pub known_at: Timestamp,
    pub vintage_id: VintageId,
}

fn provider_dir(root: &Path, provider: &ProviderId) -> PathBuf {
    // `ProviderId` is `[a-z0-9_-]{1,64}`: safe as one path component.
    root.join(ECON_CALENDAR)
        .join(format!("provider={}", provider.as_str()))
}

fn committed(dir: &Path, paths: &mut Vec<String>) -> Result<(), StorageError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let parquet = name
            .to_str()
            .is_some_and(|name| name.ends_with(".parquet") && !name.starts_with('.'));
        if parquet && entry.file_type()?.is_file() {
            let path = entry.path();
            paths.push(
                path.to_str()
                    .ok_or(StorageError::InvalidInput("non-UTF-8 Parquet path"))?
                    .to_owned(),
            );
        }
    }
    Ok(())
}

/// Every committed `econ_calendar` file, of one provider or of all, sorted. Staging
/// files (`.sentinel-tmp-*`) never match. Listed on every call (rule W3).
pub(super) fn calendar_files(
    root: &Path,
    provider: Option<&ProviderId>,
) -> Result<Vec<String>, StorageError> {
    let mut paths = Vec::new();
    match provider {
        Some(provider) => committed(&provider_dir(root, provider), &mut paths)?,
        None => {
            let entries = match fs::read_dir(root.join(ECON_CALENDAR)) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(paths),
                Err(error) => return Err(error.into()),
            };
            for entry in entries {
                let entry = entry?;
                let partition = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("provider="));
                if partition && entry.file_type()?.is_dir() {
                    committed(&entry.path(), &mut paths)?;
                }
            }
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

/// Appends one `econ_calendar` file for the provider of `rows` (append-only).
///
/// # Errors
/// [`StorageError::InvalidInput`], with nothing written, for no rows, rows of several
/// providers, a row that fails core validation, or a row known after `ingested_at`.
pub(super) fn write(
    root: &Path,
    rows: &[ReleaseEventVersion],
    ingested_at: Timestamp,
) -> Result<PathBuf, StorageError> {
    let provider = &rows
        .first()
        .ok_or(StorageError::InvalidInput("empty partition"))?
        .key
        .source_provider;
    let mut contents = Vec::with_capacity(rows.len());
    for row in rows {
        if &row.key.source_provider != provider {
            return Err(StorageError::InvalidInput(
                "calendar rows of several providers in one write",
            ));
        }
        row.validate()
            .map_err(|_| StorageError::InvalidInput("calendar row fails validation"))?;
        if row.known_at > ingested_at {
            return Err(StorageError::InvalidInput(
                "calendar row known after its ingestion",
            ));
        }
        contents.push(econ_calendar_content_sha256(&row.content)?);
    }
    let refs: Vec<&ReleaseEventVersion> = rows.iter().collect();
    let batch = to_record_batch(&refs)
        .map_err(|_| StorageError::InvalidInput("calendar rows cannot be encoded"))?;
    let stored = econ_calendar_stored_schema();
    let mut columns = batch.columns().to_vec();
    let mut content = FixedSizeBinaryBuilder::with_capacity(rows.len(), 32);
    for hash in &contents {
        content.append_value(hash)?;
    }
    columns.push(Arc::new(content.finish()));
    let ingested = archived_timestamp(ingested_at)?;
    columns.push(Arc::new(
        TimestampNanosecondArray::from(vec![ingested; rows.len()]).with_timezone("UTC"),
    ));
    let mut sha = FixedSizeBinaryBuilder::with_capacity(rows.len(), 32);
    for hash in row_hashes(&columns, rows.len())? {
        sha.append_value(hash)?;
    }
    columns.push(Arc::new(sha.finish()));
    // Physical layout: Timestamp(ns) → Int64 nanoseconds.
    let mut fields: Vec<Field> = stored.fields().iter().map(|f| f.as_ref().clone()).collect();
    for (field, column) in fields.iter_mut().zip(columns.iter_mut()) {
        if let DataType::Timestamp(TimeUnit::Nanosecond, _) = field.data_type() {
            let ints = column
                .as_any()
                .downcast_ref::<TimestampNanosecondArray>()
                .ok_or(StorageError::InvalidData("expected a nanosecond timestamp"))?
                .reinterpret_cast::<Int64Type>();
            *column = Arc::new(ints);
            *field = Field::new(field.name(), DataType::Int64, field.is_nullable());
        }
    }
    let batch = RecordBatch::try_new(Arc::new(Schema::new(fields)), columns)?;
    write_partition(&provider_dir(root, provider), "", &batch)
}

/// SHA-256 per row over the logical columns in schema order: per column one null-flag
/// byte (`0` null, `1` present); if present, little-endian integers, dates and
/// timestamps, `u32` length + bytes for UTF-8, raw bytes for fixed-size binary, and for
/// `list<utf8>` a `u32` item count then each item as UTF-8.
fn row_hashes(columns: &[ArrayRef], rows: usize) -> Result<Vec<[u8; 32]>, StorageError> {
    fn text(hasher: &mut Sha256, value: &str) -> Result<(), StorageError> {
        let len = u32::try_from(value.len())
            .map_err(|_| StorageError::InvalidInput("string value too long"))?;
        hasher.update(len.to_le_bytes());
        hasher.update(value.as_bytes());
        Ok(())
    }
    let mut hashers: Vec<Sha256> = (0..rows).map(|_| Sha256::new()).collect();
    for column in columns {
        let any = column.as_any();
        for (row, hasher) in hashers.iter_mut().enumerate() {
            if column.is_null(row) {
                hasher.update([0u8]);
                continue;
            }
            hasher.update([1u8]);
            if let Some(a) = any.downcast_ref::<StringArray>() {
                text(hasher, a.value(row))?;
            } else if let Some(a) = any.downcast_ref::<TimestampNanosecondArray>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<Int32Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<Date32Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<FixedSizeBinaryArray>() {
                hasher.update(a.value(row));
            } else if let Some(a) = any.downcast_ref::<ListArray>() {
                let items = a.value(row);
                let items = items
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .ok_or(StorageError::InvalidInput("list column of non-text items"))?;
                let count = u32::try_from(items.len())
                    .map_err(|_| StorageError::InvalidInput("list value too long"))?;
                hasher.update(count.to_le_bytes());
                for item in items.iter() {
                    text(hasher, item.unwrap_or_default())?;
                }
            } else {
                return Err(StorageError::InvalidInput(
                    "column type without a frozen row encoding",
                ));
            }
        }
    }
    Ok(hashers.into_iter().map(|h| h.finalize().into()).collect())
}

/// Restores the declared Arrow types of an SQL-engine result over the stored schema:
/// Int64 nanoseconds back to `Timestamp(ns, "UTC")`, BLOB back to
/// `FixedSizeBinary(32)`, and the engine's list item field back to the declared one.
pub(super) fn restore(batch: &RecordBatch, stored: &Schema) -> Result<RecordBatch, StorageError> {
    if batch.num_columns() != stored.fields().len() {
        return Err(StorageError::InvalidData(
            "unexpected econ_calendar column count",
        ));
    }
    let mut columns = Vec::with_capacity(batch.num_columns());
    for (field, column) in stored.fields().iter().zip(batch.columns()) {
        let restored: ArrayRef = match (field.data_type(), column.data_type()) {
            (declared, actual) if declared == actual => Arc::clone(column),
            (DataType::Timestamp(TimeUnit::Nanosecond, _), DataType::Int64) => {
                let ints = column
                    .as_any()
                    .downcast_ref::<Int64Array>()
                    .ok_or(StorageError::InvalidData("expected Int64 nanoseconds"))?;
                Arc::new(
                    ints.reinterpret_cast::<TimestampNanosecondType>()
                        .with_timezone("UTC"),
                )
            }
            (DataType::FixedSizeBinary(size), DataType::Binary) => {
                let binary = column
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .ok_or(StorageError::InvalidData("expected hash bytes"))?;
                let mut out = FixedSizeBinaryBuilder::with_capacity(binary.len(), *size);
                for value in binary.iter() {
                    match value {
                        Some(bytes) => out.append_value(bytes)?,
                        None => out.append_null(),
                    }
                }
                Arc::new(out.finish())
            }
            (DataType::List(item), DataType::List(actual))
                if item.data_type() == actual.data_type() =>
            {
                let list = column
                    .as_any()
                    .downcast_ref::<ListArray>()
                    .ok_or(StorageError::InvalidData("expected a list column"))?;
                let (_, offsets, values, nulls) = list.clone().into_parts();
                Arc::new(ListArray::try_new(
                    Arc::clone(item),
                    offsets,
                    values,
                    nulls,
                )?)
            }
            _ => {
                return Err(StorageError::InvalidData(
                    "unexpected econ_calendar column type",
                ))
            }
        };
        columns.push(restored);
    }
    Ok(RecordBatch::try_new(Arc::new(stored.clone()), columns)?)
}

/// Reads only `names` from each file (Parquet footer + those column chunks).
fn project(files: &[String], names: &[&str]) -> Result<Vec<RecordBatch>, StorageError> {
    let mut out = Vec::new();
    for file in files {
        let builder = ParquetRecordBatchReaderBuilder::try_new(File::open(file)?)?;
        let mask = ProjectionMask::columns(builder.parquet_schema(), names.iter().copied());
        for batch in builder.with_projection(mask).build()? {
            out.push(batch?);
        }
    }
    Ok(out)
}

fn column<'a, T: 'static>(
    batch: &'a RecordBatch,
    name: &'static str,
) -> Result<&'a T, StorageError> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<T>())
        .ok_or(StorageError::InvalidData(
            "stored file without an expected column",
        ))
}

fn instant(nanoseconds: i64) -> Result<Timestamp, StorageError> {
    Ok(Timestamp::from_nanosecond(i128::from(nanoseconds))?)
}

/// The head of every event of `(provider, scope)`, sorted by `event_id`.
pub(super) fn heads(
    root: &Path,
    provider: &ProviderId,
    scope: &CalendarScope,
) -> Result<Vec<EconCalendarHead>, StorageError> {
    let names = [
        "event_id",
        "scope",
        "known_at",
        "vintage_id",
        CONTENT_SHA256,
    ];
    let files = calendar_files(root, Some(provider))?;
    let mut found: BTreeMap<String, EconCalendarHead> = BTreeMap::new();
    for batch in project(&files, &names)? {
        let ids = column::<StringArray>(&batch, "event_id")?;
        let scopes = column::<StringArray>(&batch, "scope")?;
        let known = column::<Int64Array>(&batch, "known_at")?;
        let vintages = column::<StringArray>(&batch, "vintage_id")?;
        let contents = column::<FixedSizeBinaryArray>(&batch, CONTENT_SHA256)?;
        for row in 0..batch.num_rows() {
            if scopes.value(row) != scope.as_str() {
                continue;
            }
            let head = EconCalendarHead {
                event_id: ids.value(row).to_owned(),
                content_sha256: contents
                    .value(row)
                    .try_into()
                    .map_err(|_| StorageError::InvalidData("hash is not 32 bytes"))?,
                known_at: instant(known.value(row))?,
                vintage_id: vintages.value(row).to_owned(),
            };
            match found.get(&head.event_id) {
                Some(seen)
                    if (&seen.known_at, &seen.vintage_id) >= (&head.known_at, &head.vintage_id) => {
                }
                _ => {
                    found.insert(head.event_id.clone(), head);
                }
            }
        }
    }
    Ok(found.into_values().collect())
}

/// The head of every stored `(series, observation_date)` of `series`, sorted by
/// `(series_id, observation_date)`. Reads four-to-six columns of every macro file.
pub(super) fn macro_heads(
    root: &Path,
    series: &[SeriesId],
) -> Result<Vec<MacroHead>, StorageError> {
    let names = [
        "series_id",
        "observation_date",
        "known_at",
        "vintage_id",
        "value",
        "is_preliminary",
    ];
    let files = partitions::paths(root, partitions::MACRO, i16::MIN, i16::MAX, "")?;
    let wanted: BTreeMap<&str, &SeriesId> = series.iter().map(|s| (s.as_str(), s)).collect();
    let mut found: BTreeMap<(&SeriesId, i32), (i64, String, f64, bool)> = BTreeMap::new();
    for batch in project(&files, &names)? {
        let ids = column::<StringArray>(&batch, "series_id")?;
        let dates = column::<Date32Array>(&batch, "observation_date")?;
        let known = column::<Int64Array>(&batch, "known_at")?;
        let vintages = column::<StringArray>(&batch, "vintage_id")?;
        let values = column::<Float64Array>(&batch, "value")?;
        let preliminary = column::<BooleanArray>(&batch, "is_preliminary")?;
        for row in 0..batch.num_rows() {
            let Some(id) = wanted.get(ids.value(row)) else {
                continue;
            };
            let key = (*id, dates.value(row));
            let (known_at, vintage) = (known.value(row), vintages.value(row));
            match found.get(&key) {
                Some((k, v, _, _)) if (*k, v.as_str()) >= (known_at, vintage) => {}
                _ => {
                    found.insert(
                        key,
                        (
                            known_at,
                            vintage.to_owned(),
                            values.value(row),
                            preliminary.value(row),
                        ),
                    );
                }
            }
        }
    }
    let epoch = date(1970, 1, 1);
    found
        .into_iter()
        .map(
            |((series_id, day), (known_at, vintage, value, is_preliminary))| {
                Ok(MacroHead {
                    series_id: series_id.clone(),
                    observation_date: epoch.checked_add(Span::new().try_days(i64::from(day))?)?,
                    value,
                    is_preliminary,
                    known_at: instant(known_at)?,
                    vintage_id: VintageId::new(vintage)
                        .map_err(|_| StorageError::InvalidData("stored vintage id is invalid"))?,
                })
            },
        )
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    /// Brief PR1 test: the writer-side heads open no SQL engine: outside comments,
    /// this file never names the crate.
    #[test]
    fn writer_side_heads_never_open_the_sql_engine() {
        let needle = concat!("duck", "db");
        let code = include_str!("econ_calendar.rs")
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| !line.contains("concat!("));
        for line in code {
            assert!(
                !line.to_lowercase().contains(needle),
                "econ_calendar.rs must not open the SQL engine: {line}"
            );
        }
    }
}
