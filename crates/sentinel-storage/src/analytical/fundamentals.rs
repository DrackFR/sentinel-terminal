//! The three fundamentals datasets on disk: layout, append-only writes and the
//! writer-side projection reads. **No DuckDB here** (the SPEC-0026 host writes and
//! classifies without opening one; a unit test pins that this file never names it).
//!
//! Layout (one content-addressed file per write, never rewritten):
//!
//! - `<root>/fundamentals_facts/scheme=<sec_cik|cnpj>/issuer=<id>/<sha256>.parquet`
//! - `<root>/company_profiles/scheme=<sec_cik|cnpj>/issuer=<id>/<sha256>.parquet`
//! - `<root>/issuer_links/figi=<FIGI>/<sha256>.parquet`
//!
//! Generic only: the schemas come from `sentinel_core::fundamentals::arrow`; the writer
//! checks the batch against them, appends `ingested_at` and `row_sha256` (SPEC-0029
//! §4.9 frozen encoding) and stores every `Timestamp(ns)` column as Int64 epoch
//! nanoseconds, so DuckDB's Parquet reader keeps nanosecond precision (`floor + 1 ns`).
//! Readers restore the declared Arrow types.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::types::{Int64Type, TimestampNanosecondType};
use arrow_array::{
    Array, ArrayRef, BinaryArray, BooleanArray, Date32Array, FixedSizeBinaryArray, Float64Array,
    Int32Array, Int64Array, RecordBatch, StringArray, TimestampNanosecondArray, UInt16Array,
    UInt32Array,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use jiff::Timestamp;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ProjectionMask;
use sentinel_core::fundamentals::{
    self, IssuerId, StoredPublication, COMPANY_PROFILES_DATASET, FACTS_DATASET, INGESTED_AT,
    ISSUER_LINKS_DATASET, ROW_SHA256,
};
use sentinel_core::Figi;
use sha2::{Digest, Sha256};

use super::partitions::{archived_timestamp, write_partition};
use crate::StorageError;

/// One of the three datasets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dataset {
    Facts,
    IssuerLinks,
    CompanyProfiles,
}

impl Dataset {
    fn name(self) -> &'static str {
        match self {
            Self::Facts => FACTS_DATASET,
            Self::IssuerLinks => ISSUER_LINKS_DATASET,
            Self::CompanyProfiles => COMPANY_PROFILES_DATASET,
        }
    }

    fn input_schema(self) -> Schema {
        match self {
            Self::Facts => fundamentals::fundamental_facts_schema(),
            Self::IssuerLinks => fundamentals::issuer_links_schema(),
            Self::CompanyProfiles => fundamentals::company_profiles_schema(),
        }
    }

    pub(super) fn stored_schema(self) -> Schema {
        fundamentals::stored_schema(&self.input_schema())
    }
}

/// The directory key of one write or read.
#[derive(Debug, Clone, Copy)]
pub(super) enum Partition<'a> {
    Issuer(&'a IssuerId),
    Figi(&'a Figi),
}

impl Partition<'_> {
    fn dir(self, root: &Path, dataset: Dataset) -> PathBuf {
        let base = root.join(dataset.name());
        match self {
            // Both values are validated registry identifiers ([0-9A-Z] only).
            Self::Issuer(issuer) => base
                .join(format!("scheme={}", issuer.scheme()))
                .join(format!("issuer={}", issuer.value())),
            Self::Figi(figi) => base.join(format!("figi={}", figi.as_str())),
        }
    }

    /// The `(column, value)` pairs every row of the partition must carry.
    fn columns(self) -> Vec<(&'static str, String)> {
        match self {
            Self::Issuer(issuer) => vec![
                ("issuer_scheme", issuer.scheme().to_owned()),
                ("issuer_id", issuer.value().to_owned()),
            ],
            Self::Figi(figi) => vec![("figi", figi.as_str().to_owned())],
        }
    }
}

/// Every committed `*.parquet` file of one partition, sorted. Staging files
/// (`.sentinel-tmp-*`) never match. Listed on every call (rule W3).
pub(super) fn files(
    root: &Path,
    dataset: Dataset,
    partition: Partition<'_>,
) -> Result<Vec<String>, StorageError> {
    let entries = match fs::read_dir(partition.dir(root, dataset)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let committed = name
            .to_str()
            .is_some_and(|name| name.ends_with(".parquet") && !name.starts_with('.'));
        if committed && entry.file_type()?.is_file() {
            let path = entry.path();
            paths.push(
                path.to_str()
                    .ok_or(StorageError::InvalidInput("non-UTF-8 Parquet path"))?
                    .to_owned(),
            );
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn same_fields(actual: &Schema, expected: &Schema) -> bool {
    actual.fields().len() == expected.fields().len()
        && actual.fields().iter().zip(expected.fields()).all(|(a, e)| {
            a.name() == e.name()
                && a.data_type() == e.data_type()
                && a.is_nullable() == e.is_nullable()
        })
}

/// Appends one batch as a new immutable file of `partition` (append-only).
///
/// # Errors
///
/// [`StorageError::InvalidInput`], with nothing written, for an empty batch, a schema
/// other than the dataset's input schema, or a row of another issuer/FIGI.
pub(super) fn write(
    root: &Path,
    dataset: Dataset,
    partition: Partition<'_>,
    batch: &RecordBatch,
    ingested_at: Timestamp,
) -> Result<PathBuf, StorageError> {
    if batch.num_rows() == 0 {
        return Err(StorageError::InvalidInput("empty partition"));
    }
    if !same_fields(&batch.schema(), &dataset.input_schema()) {
        return Err(StorageError::InvalidInput(
            "batch schema differs from the dataset input schema",
        ));
    }
    for (name, expected) in partition.columns() {
        let column = batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<StringArray>())
            .ok_or(StorageError::InvalidInput("partition column missing"))?;
        if column.null_count() > 0 || column.iter().any(|value| value != Some(expected.as_str())) {
            return Err(StorageError::InvalidInput(
                "row does not belong to the written partition",
            ));
        }
    }
    let ingested = archived_timestamp(ingested_at)?;
    let mut fields: Vec<Field> = batch
        .schema()
        .fields()
        .iter()
        .map(|f| f.as_ref().clone())
        .collect();
    let mut columns = batch.columns().to_vec();
    fields.push(Field::new(
        INGESTED_AT,
        fundamentals::arrow::timestamp_type(),
        false,
    ));
    columns.push(Arc::new(
        TimestampNanosecondArray::from(vec![ingested; batch.num_rows()]).with_timezone("UTC"),
    ));
    let hashes = row_hashes(&columns, batch.num_rows())?;
    let mut sha = FixedSizeBinaryBuilder::with_capacity(hashes.len(), 32);
    for hash in &hashes {
        sha.append_value(hash)?;
    }
    fields.push(Field::new(ROW_SHA256, DataType::FixedSizeBinary(32), false));
    columns.push(Arc::new(sha.finish()));
    // Physical layout: Timestamp(ns) → Int64 nanoseconds.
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
    write_partition(&partition.dir(root, dataset), "", &batch)
}

/// SHA-256 per row of the frozen encoding (SPEC-0029 §4.9): per column in schema order,
/// one null-flag byte (`0` null, `1` present); if present, little-endian integers, dates,
/// timestamps and booleans, `f64::to_bits` for floats, `u32` length plus bytes for
/// UTF-8, raw bytes for fixed-size binary.
fn row_hashes(columns: &[ArrayRef], rows: usize) -> Result<Vec<[u8; 32]>, StorageError> {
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
                let bytes = a.value(row).as_bytes();
                let len = u32::try_from(bytes.len())
                    .map_err(|_| StorageError::InvalidInput("string value too long"))?;
                hasher.update(len.to_le_bytes());
                hasher.update(bytes);
            } else if let Some(a) = any.downcast_ref::<TimestampNanosecondArray>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<Int64Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<Int32Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<Date32Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<UInt32Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<UInt16Array>() {
                hasher.update(a.value(row).to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<Float64Array>() {
                hasher.update(a.value(row).to_bits().to_le_bytes());
            } else if let Some(a) = any.downcast_ref::<BooleanArray>() {
                hasher.update([u8::from(a.value(row))]);
            } else if let Some(a) = any.downcast_ref::<FixedSizeBinaryArray>() {
                hasher.update(a.value(row));
            } else {
                return Err(StorageError::InvalidInput(
                    "column type without a frozen row encoding",
                ));
            }
        }
    }
    Ok(hashers.into_iter().map(|h| h.finalize().into()).collect())
}

/// Restores the declared Arrow types of a DuckDB result: Int64 nanoseconds back to
/// `Timestamp(ns, "UTC")`, BLOB back to `FixedSizeBinary(32)`.
pub(super) fn restore(batch: &RecordBatch, stored: &Schema) -> Result<RecordBatch, StorageError> {
    if batch.num_columns() != stored.fields().len() {
        return Err(StorageError::InvalidData(
            "unexpected fundamentals column count",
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
            _ => {
                return Err(StorageError::InvalidData(
                    "unexpected fundamentals column type",
                ))
            }
        };
        columns.push(restored);
    }
    Ok(RecordBatch::try_new(Arc::new(stored.clone()), columns)?)
}

/// Reads only `names` from every file of a partition (Parquet footer + those column
/// chunks), in file order.
fn project(
    root: &Path,
    dataset: Dataset,
    partition: Partition<'_>,
    names: &[&str],
) -> Result<Vec<RecordBatch>, StorageError> {
    let mut out = Vec::new();
    for file in files(root, dataset, partition)? {
        let builder = ParquetRecordBatchReaderBuilder::try_new(File::open(file)?)?;
        let mask = ProjectionMask::columns(builder.parquet_schema(), names.iter().copied());
        for batch in builder.with_projection(mask).build()? {
            out.push(batch?);
        }
    }
    Ok(out)
}

fn text<'a>(batch: &'a RecordBatch, name: &'static str) -> Result<&'a StringArray, StorageError> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<StringArray>())
        .ok_or(StorageError::InvalidData(
            "fundamentals file without a text column",
        ))
}

fn nanos<'a>(batch: &'a RecordBatch, name: &'static str) -> Result<&'a Int64Array, StorageError> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
        .ok_or(StorageError::InvalidData(
            "fundamentals file without an instant column",
        ))
}

fn hashes<'a>(
    batch: &'a RecordBatch,
    name: &'static str,
) -> Result<&'a FixedSizeBinaryArray, StorageError> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<FixedSizeBinaryArray>())
        .ok_or(StorageError::InvalidData(
            "fundamentals file without a hash column",
        ))
}

fn instant(nanoseconds: i64) -> Result<Timestamp, StorageError> {
    Ok(Timestamp::from_nanosecond(i128::from(nanoseconds))?)
}

fn sha32(array: &FixedSizeBinaryArray, row: usize) -> Result<[u8; 32], StorageError> {
    array
        .value(row)
        .try_into()
        .map_err(|_| StorageError::InvalidData("hash is not 32 bytes"))
}

/// Every stored publication of an issuer, one per `(filing_key, vintage_id)`, sorted.
pub(super) fn publications(
    root: &Path,
    issuer: &IssuerId,
) -> Result<Vec<StoredPublication>, StorageError> {
    let names = [
        "filing_key",
        "vintage_id",
        "filing_content_sha256",
        "known_at",
    ];
    let mut found: BTreeMap<(String, String), StoredPublication> = BTreeMap::new();
    for batch in project(root, Dataset::Facts, Partition::Issuer(issuer), &names)? {
        let (keys, vintages) = (text(&batch, "filing_key")?, text(&batch, "vintage_id")?);
        let (contents, known) = (
            hashes(&batch, "filing_content_sha256")?,
            nanos(&batch, "known_at")?,
        );
        for row in 0..batch.num_rows() {
            let publication = StoredPublication {
                filing_key: keys.value(row).to_owned(),
                vintage_id: vintages.value(row).to_owned(),
                filing_content_sha256: sha32(contents, row)?,
                known_at: instant(known.value(row))?,
            };
            let key = (
                publication.filing_key.clone(),
                publication.vintage_id.clone(),
            );
            match found.get_mut(&key) {
                None => {
                    found.insert(key, publication);
                }
                Some(seen) => {
                    if seen.filing_content_sha256 != publication.filing_content_sha256 {
                        return Err(StorageError::InvalidData(
                            "one publication stored with two content hashes",
                        ));
                    }
                    // Rows of one publication share their stamp; keep the latest, the
                    // conservative floor, should they ever differ.
                    seen.known_at = seen.known_at.max(publication.known_at);
                }
            }
        }
    }
    Ok(found.into_values().collect())
}

/// One stored content version (a `company_profiles` row), oldest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentVersion {
    pub known_at: Timestamp,
    pub content_sha256: [u8; 32],
}

pub(super) fn profile_versions(
    root: &Path,
    issuer: &IssuerId,
) -> Result<Vec<ContentVersion>, StorageError> {
    let names = ["known_at", "content_sha256"];
    let mut versions = Vec::new();
    for batch in project(
        root,
        Dataset::CompanyProfiles,
        Partition::Issuer(issuer),
        &names,
    )? {
        let (known, content) = (
            nanos(&batch, "known_at")?,
            hashes(&batch, "content_sha256")?,
        );
        for row in 0..batch.num_rows() {
            versions.push(ContentVersion {
                known_at: instant(known.value(row))?,
                content_sha256: sha32(content, row)?,
            });
        }
    }
    versions.sort_by_key(|version| (version.known_at, version.content_sha256));
    versions.dedup();
    Ok(versions)
}

/// One stored FIGI → issuer link, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredIssuerLink {
    pub issuer: IssuerId,
    pub ticker: String,
    pub exchange_token: String,
    pub share_class: Option<String>,
    pub cvm_code: Option<String>,
    pub known_at: Timestamp,
}

pub(super) fn link_versions(
    root: &Path,
    figi: &Figi,
) -> Result<Vec<StoredIssuerLink>, StorageError> {
    let names = [
        "issuer_scheme",
        "issuer_id",
        "ticker",
        "exchange_token",
        "share_class",
        "cvm_code",
        "known_at",
    ];
    let mut links = Vec::new();
    for batch in project(root, Dataset::IssuerLinks, Partition::Figi(figi), &names)? {
        let (scheme, id) = (text(&batch, "issuer_scheme")?, text(&batch, "issuer_id")?);
        let (ticker, token) = (text(&batch, "ticker")?, text(&batch, "exchange_token")?);
        let (class, cvm) = (text(&batch, "share_class")?, text(&batch, "cvm_code")?);
        let known = nanos(&batch, "known_at")?;
        let optional = |a: &StringArray, row| (!a.is_null(row)).then(|| a.value(row).to_owned());
        for row in 0..batch.num_rows() {
            links.push(StoredIssuerLink {
                issuer: IssuerId::parse(scheme.value(row), id.value(row))
                    .map_err(|_| StorageError::InvalidData("stored issuer id is not canonical"))?,
                ticker: ticker.value(row).to_owned(),
                exchange_token: token.value(row).to_owned(),
                share_class: optional(class, row),
                cvm_code: optional(cvm, row),
                known_at: instant(known.value(row))?,
            });
        }
    }
    links.sort_by(|a, b| (a.known_at, &a.issuer).cmp(&(b.known_at, &b.issuer)));
    links.dedup();
    Ok(links)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    /// Brief PR1 test: `fundamental_publications` (and every writer-side function) opens
    /// no DuckDB: outside comments, the writer-side files never name the crate.
    #[test]
    fn writer_side_never_opens_the_sql_engine() {
        let needle = concat!("duck", "db");
        for (name, source) in [
            ("fundamentals.rs", include_str!("fundamentals.rs")),
            ("partitions.rs", include_str!("partitions.rs")),
            ("writer.rs", include_str!("writer.rs")),
        ] {
            let code = source
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| !line.contains("concat!("));
            for line in code {
                assert!(
                    !line.to_lowercase().contains(needle),
                    "{name} must not open the SQL engine: {line}"
                );
            }
        }
    }
}
