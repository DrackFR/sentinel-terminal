use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::{
    ArrayRef, BooleanArray, Date32Array, Float64Array, Int64Array, RecordBatch, StringArray,
    UInt32Array,
};
use arrow_schema::{DataType, Field, Schema};
use jiff::{tz::TimeZone, Timestamp};
use parquet::{arrow::ArrowWriter, file::properties::WriterProperties};
use sentinel_core::{
    bar_known_at_ns, macro_pit_arrow_schema, parquet_partition_path, AnalyticalBatch, AssetClass,
    CorporateActionEvent, CorporateActionKind, ExtractedKpi, Figi, KpiReviewStatus,
    MacroObservation, RawOhlcvBar,
};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::OhlcvProvenance;
use crate::{pit_guard::epoch_day, StorageError};

pub(super) const OHLCV: &str = "raw_ohlcv";
/// Storage-only column of `raw_ohlcv`: the bar's knowable instant (Rule D3, SPEC-0003 A2).
pub(super) const KNOWN_AT_NS: &str = "known_at_ns";
/// Storage-only columns of `raw_ohlcv`: who delivered the bars and when (SPEC-0003 A3, SA-7).
pub(super) const SOURCE_PROVIDER: &str = "source_provider";
pub(super) const CAPTURED_AT_NS: &str = "captured_at_ns";
pub(super) const MACRO: &str = "macro_pit_vintages";
pub(super) const ACTIONS: &str = "corporate_actions";
pub(super) const KPIS: &str = "extracted_kpis";

pub(super) fn ohlcv_year(nanoseconds: i64) -> Result<i16, StorageError> {
    Ok(Timestamp::from_nanosecond(i128::from(nanoseconds))?
        .to_zoned_datetime(TimeZone::UTC)
        .date()
        .year())
}

fn single_year(years: impl IntoIterator<Item = i16>) -> Result<i32, StorageError> {
    let mut years = years.into_iter();
    let first = years
        .next()
        .ok_or(StorageError::InvalidInput("empty partition"))?;
    if years.any(|year| year != first) {
        return Err(StorageError::InvalidInput(
            "partition batch spans multiple years",
        ));
    }
    Ok(first.into())
}

pub(super) fn archived_timestamp(timestamp: Timestamp) -> Result<i64, StorageError> {
    i64::try_from(timestamp.as_nanosecond())
        .map_err(|_| StorageError::InvalidInput("timestamp outside the Arrow nanosecond range"))
}

/// Every temp file starts with this prefix, so the SPEC-0027 garbage collector can find
/// leftovers without ever matching a `*.parquet` file.
const TMP_PREFIX: &str = ".sentinel-tmp-";

fn temp_in(dir: &Path) -> Result<NamedTempFile, StorageError> {
    fs::create_dir_all(dir)?;
    Ok(tempfile::Builder::new()
        .prefix(TMP_PREFIX)
        .tempfile_in(dir)?)
}

fn file_hash(file: &mut File) -> Result<[u8; 32], StorageError> {
    let mut hash = Sha256::new();
    file.rewind()?;
    let mut buffer = [0; 16 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().into())
}

fn commit_file(temp: NamedTempFile, path: &Path, hash: [u8; 32]) -> Result<(), StorageError> {
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            // A concurrent or retried write of identical content is idempotent.
            if file_hash(&mut File::open(path)?)? != hash {
                return Err(StorageError::InvalidData("immutable file hash mismatch"));
            }
            Ok(())
        }
        Err(error) => Err(error.error.into()),
    }
}

fn hex(hash: [u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(64);
    for byte in hash {
        // Writing to a String is infallible.
        let _ = write!(result, "{byte:02x}");
    }
    result
}

/// Writes `batch` as one content-addressed file in `dir` (temp file + no-clobber rename;
/// an identical batch is a no-op). Never overwrites a file (rules W3 and W4).
pub(super) fn write_partition(
    dir: &Path,
    prefix: &str,
    batch: &RecordBatch,
) -> Result<PathBuf, StorageError> {
    let mut temp = temp_in(dir)?;
    let properties = WriterProperties::builder()
        .set_dictionary_enabled(false)
        .build();
    let mut writer = ArrowWriter::try_new(temp.as_file_mut(), batch.schema(), Some(properties))?;
    writer.write(batch)?;
    writer.close()?;
    let hash = file_hash(temp.as_file_mut())?;
    let path = dir.join(format!("{prefix}{}.parquet", hex(hash)));
    commit_file(temp, &path, hash)?;
    Ok(path)
}

/// Writes one `raw_ohlcv` partition with each bar's knowable instant and its provenance.
///
/// Every check runs before any file is created: a bar without a valid knowable
/// instant, a forming bar (`known_at_ns > captured_at`) or two bars with the same
/// label write nothing.
pub(super) fn write_ohlcv(
    root: &Path,
    figi: &Figi,
    asset_class: AssetClass,
    region: &str,
    provenance: &OhlcvProvenance,
    mut bars: Vec<RawOhlcvBar>,
) -> Result<PathBuf, StorageError> {
    bars.sort_by_key(|bar| bar.timestamp_ns);
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return Err(StorageError::InvalidInput("empty partition"));
    };
    let year = single_year([
        ohlcv_year(first.timestamp_ns)?,
        ohlcv_year(last.timestamp_ns)?,
    ])?;
    // Labels are unique inside a file, so a single-file query needs no dedup (SA-7).
    if bars
        .windows(2)
        .any(|pair| pair[0].timestamp_ns == pair[1].timestamp_ns)
    {
        return Err(StorageError::InvalidInput("duplicate bar label"));
    }
    let captured_at_ns = archived_timestamp(provenance.captured_at)?;
    let mut known_at = Vec::with_capacity(bars.len());
    for bar in &bars {
        let instant = bar_known_at_ns(bar, &provenance.clock).map_err(|_| {
            StorageError::InvalidInput("bar has no valid knowable instant for its clock")
        })?;
        if instant > captured_at_ns {
            return Err(StorageError::InvalidInput(
                "forming bar: known_at_ns is later than captured_at",
            ));
        }
        known_at.push(instant);
    }
    let dir = parquet_partition_path(&root.join(OHLCV), asset_class, region, year);
    let batch = AnalyticalBatch::from_ohlcv(&bars)?;
    let mut fields = batch.record_batch().schema().fields().to_vec();
    fields.push(Arc::new(Field::new("figi", DataType::Utf8, false)));
    fields.push(Arc::new(Field::new(KNOWN_AT_NS, DataType::Int64, false)));
    fields.push(Arc::new(Field::new(SOURCE_PROVIDER, DataType::Utf8, false)));
    fields.push(Arc::new(Field::new(CAPTURED_AT_NS, DataType::Int64, false)));
    let mut columns = batch.record_batch().columns().to_vec();
    columns.push(Arc::new(StringArray::from_iter_values(
        std::iter::repeat_n(figi.as_str(), bars.len()),
    )));
    columns.push(Arc::new(Int64Array::from(known_at)));
    columns.push(Arc::new(StringArray::from_iter_values(
        std::iter::repeat_n(provenance.source_provider.as_str(), bars.len()),
    )));
    columns.push(Arc::new(Int64Array::from(vec![captured_at_ns; bars.len()])));
    let batch = RecordBatch::try_new(Arc::new(Schema::new(fields)), columns)?;
    write_partition(&dir, &format!("{figi}-"), &batch)
}

pub(super) fn write_macro(root: &Path, rows: &[MacroObservation]) -> Result<PathBuf, StorageError> {
    let year = single_year(rows.iter().map(|row| row.observation_date.year()))?;
    let dir = parquet_partition_path(&root.join(MACRO), AssetClass::Mac, "UNKNOWN", year);
    let mut hashes = FixedSizeBinaryBuilder::with_capacity(rows.len(), 32);
    let mut known_at = Vec::with_capacity(rows.len());
    let mut realtime_end = Vec::with_capacity(rows.len());
    for row in rows {
        match row.snapshot_sha256 {
            Some(hash) => hashes.append_value(hash)?,
            None => hashes.append_null(),
        }
        known_at.push(archived_timestamp(row.known_at)?);
        realtime_end.push(row.realtime_end.map(archived_timestamp).transpose()?);
    }
    let schema = macro_pit_arrow_schema();
    let mut fields = schema.fields().to_vec();
    // Store epoch nanoseconds as integers so DuckDB's Parquet reader preserves
    // sub-microsecond precision on UTC values. The query restores Arrow metadata.
    fields[2] = Arc::new(Field::new("known_at", DataType::Int64, false));
    fields[3] = Arc::new(Field::new("realtime_end", DataType::Int64, true));
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.series_id.as_str()),
        )),
        Arc::new(Date32Array::from_iter_values(
            rows.iter().map(|r| epoch_day(r.observation_date)),
        )),
        Arc::new(Int64Array::from(known_at)),
        Arc::new(Int64Array::from(realtime_end)),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.vintage_id.as_str()),
        )),
        Arc::new(Float64Array::from_iter_values(rows.iter().map(|r| r.value))),
        Arc::new(BooleanArray::from_iter(
            rows.iter().map(|r| Some(r.is_preliminary)),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.source_provider.as_str()),
        )),
        Arc::new(hashes.finish()),
    ];
    write_partition(
        &dir,
        "",
        &RecordBatch::try_new(Arc::new(Schema::new(fields)), columns)?,
    )
}

pub(super) fn write_actions(
    root: &Path,
    rows: &[CorporateActionEvent],
) -> Result<PathBuf, StorageError> {
    let year = single_year(rows.iter().map(|row| row.ex_date.year()))?;
    let dir = parquet_partition_path(&root.join(ACTIONS), AssetClass::Eq, "UNKNOWN", year);
    let kind = |value| match value {
        CorporateActionKind::Split => "split",
        CorporateActionKind::ReverseSplit => "reverse_split",
        CorporateActionKind::Dividend => "dividend",
        CorporateActionKind::Jcp => "jcp",
        CorporateActionKind::Bonus => "bonus",
        CorporateActionKind::Subscription => "subscription",
        CorporateActionKind::Spinoff => "spinoff",
    };
    let schema = Schema::new(vec![
        Field::new("figi", DataType::Utf8, false),
        Field::new("kind", DataType::Utf8, false),
        Field::new("ex_date", DataType::Date32, false),
        Field::new("record_date", DataType::Date32, true),
        Field::new("pay_date", DataType::Date32, true),
        Field::new("known_at", DataType::Int64, false),
        Field::new("ratio_numerator", DataType::Float64, false),
        Field::new("ratio_denominator", DataType::Float64, false),
        Field::new("cash_amount", DataType::Float64, true),
        Field::new("currency", DataType::Utf8, false),
        Field::new("source_provider", DataType::Utf8, false),
    ]);
    let known_at = rows
        .iter()
        .map(|r| archived_timestamp(r.known_at))
        .collect::<Result<Vec<_>, _>>()?;
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.figi.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| kind(r.kind)),
        )),
        Arc::new(Date32Array::from_iter_values(
            rows.iter().map(|r| epoch_day(r.ex_date)),
        )),
        Arc::new(Date32Array::from_iter(
            rows.iter().map(|r| r.record_date.map(epoch_day)),
        )),
        Arc::new(Date32Array::from_iter(
            rows.iter().map(|r| r.pay_date.map(epoch_day)),
        )),
        Arc::new(Int64Array::from(known_at)),
        Arc::new(Float64Array::from_iter_values(
            rows.iter().map(|r| r.ratio_numerator),
        )),
        Arc::new(Float64Array::from_iter_values(
            rows.iter().map(|r| r.ratio_denominator),
        )),
        Arc::new(Float64Array::from_iter(rows.iter().map(|r| r.cash_amount))),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.currency.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.source_provider.as_str()),
        )),
    ];
    write_partition(&dir, "", &RecordBatch::try_new(Arc::new(schema), columns)?)
}

pub(super) fn write_kpis(root: &Path, rows: &[ExtractedKpi]) -> Result<PathBuf, StorageError> {
    if rows.is_empty() {
        return Err(StorageError::InvalidInput("empty partition"));
    }
    // Core KPI records carry no reporting year, asset class or region.
    let dir = parquet_partition_path(&root.join(KPIS), AssetClass::Eq, "UNKNOWN", 0);
    let mut hashes = FixedSizeBinaryBuilder::with_capacity(rows.len(), 32);
    for row in rows {
        hashes.append_value(row.source_file_hash)?;
    }
    let schema = Schema::new(vec![
        Field::new("entity", DataType::Utf8, false),
        Field::new("metric", DataType::Utf8, false),
        Field::new("value", DataType::Float64, false),
        Field::new("unit", DataType::Utf8, false),
        Field::new("source_file_hash", DataType::FixedSizeBinary(32), false),
        Field::new("literal_quote", DataType::Utf8, false),
        Field::new("page_number", DataType::UInt32, false),
        Field::new("document_uri", DataType::Utf8, false),
        Field::new("review_status", DataType::Utf8, false),
    ]);
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.entity.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.metric.as_str()),
        )),
        Arc::new(Float64Array::from_iter_values(rows.iter().map(|r| r.value))),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.unit.as_str()),
        )),
        Arc::new(hashes.finish()),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.literal_quote.as_str()),
        )),
        Arc::new(UInt32Array::from_iter_values(
            rows.iter().map(|r| r.page_number),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| r.document_uri.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(rows.iter().map(
            |r| match r.review_status {
                KpiReviewStatus::AutoExtracted => "auto_extracted",
                KpiReviewStatus::HumanVerified => "human_verified",
            },
        ))),
    ];
    write_partition(&dir, "", &RecordBatch::try_new(Arc::new(schema), columns)?)
}

pub(super) fn snapshot_path(
    root: &Path,
    dataset_id: &str,
    hash: [u8; 32],
) -> Result<PathBuf, StorageError> {
    if dataset_id.is_empty()
        || dataset_id.len() > 100
        || !dataset_id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err(StorageError::InvalidInput(
            "invalid snapshot dataset identifier",
        ));
    }
    Ok(root
        .join("snapshots")
        .join(format!("dataset={dataset_id}"))
        .join(hex(hash)))
}

pub(super) fn write_snapshot(
    root: &Path,
    dataset_id: &str,
    payload: &[u8],
) -> Result<[u8; 32], StorageError> {
    let hash = Sha256::digest(payload).into();
    let path = snapshot_path(root, dataset_id, hash)?;
    let dir = path.parent().ok_or(StorageError::InvalidInput(
        "snapshot has no parent directory",
    ))?;
    let mut temp = temp_in(dir)?;
    temp.write_all(payload)?;
    commit_file(temp, &path, hash)?;
    Ok(hash)
}

/// Select exact Parquet paths, skipping unrelated instruments and years before opening files.
pub(super) fn paths(
    root: &Path,
    dataset: &str,
    first_year: i16,
    last_year: i16,
    prefix: &str,
) -> Result<Vec<String>, StorageError> {
    let root = root.join(dataset);
    let assets = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut paths = Vec::new();
    for asset in directories(assets, "asset_class=") {
        for region in directories(fs::read_dir(asset?)?, "region=") {
            for year in directories(fs::read_dir(region?)?, "year=") {
                let year = year?;
                let number = year
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix("year="))
                    .and_then(|number| number.parse::<i16>().ok());
                if !number.is_some_and(|number| (first_year..=last_year).contains(&number)) {
                    continue;
                }
                for file in fs::read_dir(year)? {
                    let file = file?;
                    if file.file_type()?.is_file()
                        && file.file_name().to_str().is_some_and(|name| {
                            name.starts_with(prefix) && name.ends_with(".parquet")
                        })
                    {
                        let path = file.path();
                        let path = path
                            .to_str()
                            .ok_or(StorageError::InvalidInput("non-UTF-8 Parquet path"))?;
                        paths.push(path.to_owned());
                    }
                }
            }
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn directories(
    entries: fs::ReadDir,
    prefix: &str,
) -> impl Iterator<Item = io::Result<PathBuf>> + '_ {
    entries.filter_map(move |entry| {
        let result = entry.and_then(|entry| {
            let valid = entry.file_type()?.is_dir()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(prefix));
            Ok(valid.then(|| entry.path()))
        });
        result.transpose()
    })
}
