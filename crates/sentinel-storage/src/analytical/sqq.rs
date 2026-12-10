//! Read-only SQL execution over the Parquet store for SQQ (SQuant batch SQ-2).
//!
//! Generic, no domain logic: the caller (the host) supplies the SQL. Each run opens a
//! fresh **in-memory** DuckDB connection (never `analytical.duckdb`), registers
//!
//! 1. one raw view `sq_raw_<dataset>` per requested dataset directory that holds files,
//!    over the explicit list of committed `*.parquet` files found when the run starts
//!    (rule W3: a file committed later is seen by the next run),
//! 2. the caller's input tables (Arrow batches, copied in with an appender),
//! 3. the caller's views (SQL over 1 and 2),
//!
//! then runs one parameterised statement and returns its Arrow result. External file
//! access is limited to the Parquet root and the configuration is locked before the
//! caller's SQL runs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::{
    Array, BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, RecordBatch,
    StringArray,
};
use arrow_schema::{DataType, Schema};
use arrow_select::concat::concat_batches;
use duckdb::types::Value;
use duckdb::{appender_params_from_iter, params_from_iter, Connection};
use jiff::Timestamp;
use sentinel_core::fundamentals::{IssuerId, ISSUER_LINKS_DATASET};
use sentinel_core::Figi;

use super::{fundamentals, fundamentals_query, StoredIssuerLink};
use crate::StorageError;

/// A raw dataset directory under the Parquet root to expose as `sq_raw_<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqqRawDataset {
    /// Directory name (`raw_ohlcv`, `issuer_links`, …): `[a-z_]+`.
    pub name: String,
    /// Read `key=value` directories as columns.
    pub hive: bool,
}

/// A bound parameter (`$1..$n`, in order).
#[derive(Debug, Clone, PartialEq)]
pub enum SqqArg {
    Int64(i64),
    Float64(f64),
    Text(String),
    Bool(bool),
}

/// One read-only run.
#[derive(Debug, Clone, Default)]
pub struct SqqJob {
    pub raw: Vec<SqqRawDataset>,
    /// `(table name, rows)`; names `[a-z_0-9]+`.
    pub inputs: Vec<(String, RecordBatch)>,
    /// `(view name, SELECT …)`, created in order; names `[a-z_0-9]+`.
    pub views: Vec<(String, String)>,
    pub sql: String,
    pub args: Vec<SqqArg>,
    /// DuckDB memory limit (MB); 0 = 512.
    pub memory_limit_mb: u32,
    /// DuckDB threads; 0 = 2.
    pub threads: u32,
}

/// Read-only executor over one Parquet root.
#[derive(Debug, Clone)]
pub struct SqqReader {
    parquet_root: PathBuf,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Every committed `*.parquet` file under `dir` (recursive, sorted).
fn parquet_files(dir: &Path) -> Result<Vec<String>, StorageError> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = match fs::read_dir(&d) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() && name.ends_with(".parquet") {
                out.push(
                    entry
                        .path()
                        .to_str()
                        .ok_or(StorageError::InvalidInput("non-UTF-8 Parquet path"))?
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    Ok(out)
}

fn duck_type(dt: &DataType) -> Result<&'static str, StorageError> {
    Ok(match dt {
        DataType::Int32 => "INTEGER",
        DataType::Int64 => "BIGINT",
        DataType::Float64 => "DOUBLE",
        DataType::Utf8 => "VARCHAR",
        DataType::Boolean => "BOOLEAN",
        DataType::Date32 => "DATE",
        _ => return Err(StorageError::InvalidInput("unsupported SQQ input column type")),
    })
}

fn cell(column: &dyn Array, row: usize) -> Result<Value, StorageError> {
    if column.is_null(row) {
        return Ok(Value::Null);
    }
    let bad = || StorageError::InvalidInput("SQQ input column type mismatch");
    Ok(match column.data_type() {
        DataType::Int32 => Value::Int(
            column
                .as_any()
                .downcast_ref::<Int32Array>()
                .ok_or_else(bad)?
                .value(row),
        ),
        DataType::Int64 => Value::BigInt(
            column
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(bad)?
                .value(row),
        ),
        DataType::Float64 => Value::Double(
            column
                .as_any()
                .downcast_ref::<Float64Array>()
                .ok_or_else(bad)?
                .value(row),
        ),
        DataType::Utf8 => Value::Text(
            column
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(bad)?
                .value(row)
                .to_owned(),
        ),
        DataType::Boolean => Value::Boolean(
            column
                .as_any()
                .downcast_ref::<BooleanArray>()
                .ok_or_else(bad)?
                .value(row),
        ),
        DataType::Date32 => Value::Date32(
            column
                .as_any()
                .downcast_ref::<Date32Array>()
                .ok_or_else(bad)?
                .value(row),
        ),
        _ => return Err(bad()),
    })
}

fn register_input(db: &Connection, name: &str, batch: &RecordBatch) -> Result<(), StorageError> {
    let schema = batch.schema();
    let mut cols = Vec::with_capacity(schema.fields().len());
    for f in schema.fields() {
        if !valid_name(f.name()) {
            return Err(StorageError::InvalidInput("bad SQQ input column name"));
        }
        cols.push(format!("{} {}", f.name(), duck_type(f.data_type())?));
    }
    db.execute_batch(&format!("CREATE TEMP TABLE {name} ({});", cols.join(", ")))?;
    let mut appender = db.appender(name)?;
    for row in 0..batch.num_rows() {
        let values = batch
            .columns()
            .iter()
            .map(|c| cell(c.as_ref(), row))
            .collect::<Result<Vec<_>, _>>()?;
        appender.append_row(appender_params_from_iter(values))?;
    }
    appender.flush()?;
    Ok(())
}

fn run_job(root: &Path, job: &SqqJob) -> Result<RecordBatch, StorageError> {
    let db = Connection::open_in_memory()?;
    let memory = if job.memory_limit_mb == 0 {
        512
    } else {
        job.memory_limit_mb
    };
    let threads = if job.threads == 0 { 2 } else { job.threads };
    // Literals only: both are validated integers.
    db.execute_batch(&format!(
        "SET memory_limit='{memory}MB'; SET threads={threads}; \
         SET autoinstall_known_extensions=false; SET autoload_known_extensions=false;"
    ))?;
    for raw in &job.raw {
        if !valid_name(&raw.name) {
            return Err(StorageError::InvalidInput("bad SQQ dataset name"));
        }
        let files = parquet_files(&root.join(&raw.name))?;
        if files.is_empty() {
            continue;
        }
        let list: Vec<String> = files.iter().map(|f| quote(f)).collect();
        db.execute_batch(&format!(
            "CREATE TEMP VIEW sq_raw_{} AS SELECT * FROM read_parquet([{}], hive_partitioning = {}, union_by_name = true, filename = true);",
            raw.name,
            list.join(", "),
            raw.hive
        ))?;
    }
    for (name, batch) in &job.inputs {
        if !valid_name(name) {
            return Err(StorageError::InvalidInput("bad SQQ input name"));
        }
        register_input(&db, name, batch)?;
    }
    for (name, select) in &job.views {
        if !valid_name(name) {
            return Err(StorageError::InvalidInput("bad SQQ view name"));
        }
        db.execute_batch(&format!("CREATE TEMP VIEW {name} AS {select};"))?;
    }
    // Defence in depth: nothing outside the Parquet root, no configuration change.
    let root_text = root.to_string_lossy().replace('\\', "/");
    let _ = db.execute_batch(&format!(
        "SET allowed_directories=[{}]; SET enable_external_access=false;",
        quote(&root_text)
    ));
    let _ = db.execute_batch("SET lock_configuration=true;");
    let values: Vec<Value> = job
        .args
        .iter()
        .map(|a| match a {
            SqqArg::Int64(v) => Value::BigInt(*v),
            SqqArg::Float64(v) => Value::Double(*v),
            SqqArg::Text(v) => Value::Text(v.clone()),
            SqqArg::Bool(v) => Value::Boolean(*v),
        })
        .collect();
    let mut stmt = db.prepare(&job.sql)?;
    let arrow = stmt.query_arrow(params_from_iter(values))?;
    let schema = arrow.get_schema();
    let batches: Vec<RecordBatch> = arrow.collect();
    Ok(concat_batches(&schema, &batches)?)
}

impl SqqReader {
    /// A reader over `parquet_root` (the store's canonical root).
    #[must_use]
    pub fn new(parquet_root: impl Into<PathBuf>) -> Self {
        Self {
            parquet_root: parquet_root.into(),
        }
    }

    /// The Parquet root.
    #[must_use]
    pub fn parquet_root(&self) -> &Path {
        &self.parquet_root
    }

    /// Whether `<root>/<name>` holds at least one committed Parquet file.
    ///
    /// # Errors
    /// I/O failures other than a missing directory.
    pub async fn has_files(&self, name: &str) -> Result<bool, StorageError> {
        if !valid_name(name) {
            return Err(StorageError::InvalidInput("bad SQQ dataset name"));
        }
        let dir = self.parquet_root.join(name);
        tokio::task::spawn_blocking(move || Ok(!parquet_files(&dir)?.is_empty())).await?
    }

    /// Runs one job (see the module docs).
    ///
    /// # Errors
    /// Invalid names or input types, DuckDB errors, I/O.
    pub async fn run(&self, job: SqqJob) -> Result<RecordBatch, StorageError> {
        let root = self.parquet_root.clone();
        tokio::task::spawn_blocking(move || run_job(&root, &job)).await?
    }

    /// Every `fundamentals_facts` row of `issuer` with `known_at <= as_of` (all versions;
    /// the declared Arrow types restored).
    ///
    /// # Errors
    /// DuckDB errors, I/O.
    pub async fn fundamental_facts(
        &self,
        issuer: &IssuerId,
        as_of: Timestamp,
    ) -> Result<RecordBatch, StorageError> {
        let root = self.parquet_root.clone();
        let issuer = issuer.clone();
        tokio::task::spawn_blocking(move || {
            let db = Connection::open_in_memory()?;
            db.execute_batch(
                "SET autoinstall_known_extensions=false; SET autoload_known_extensions=false;",
            )?;
            let dataset = fundamentals::Dataset::Facts;
            let files = fundamentals::files(&root, dataset, fundamentals::Partition::Issuer(&issuer))?;
            let values = vec![
                Value::List(files.into_iter().map(Value::Text).collect()),
                Value::HugeInt(as_of.as_nanosecond()),
                Value::Text(issuer.scheme().to_owned()),
                Value::Text(issuer.value().to_owned()),
            ];
            let batch = fundamentals_query(
                &db,
                dataset,
                "issuer_scheme = ? AND issuer_id = ?",
                None,
                "known_at, concept, period_end, vintage_id, row_sha256",
                values,
            )?;
            Ok(batch.record_batch().clone())
        })
        .await?
    }
}

impl SqqReader {
    /// Every stored `issuer_links` row of `figi`, oldest first. Never opens DuckDB.
    ///
    /// # Errors
    /// I/O, invalid stored data.
    pub async fn issuer_links(&self, figi: &Figi) -> Result<Vec<StoredIssuerLink>, StorageError> {
        let (root, figi) = (self.parquet_root.clone(), figi.clone());
        tokio::task::spawn_blocking(move || fundamentals::link_versions(&root, &figi)).await?
    }

    /// FIGIs with at least one `issuer_links` partition (`issuer_links/figi=<FIGI>`),
    /// sorted. Never opens DuckDB.
    ///
    /// # Errors
    /// I/O.
    pub async fn linked_figis(&self) -> Result<Vec<String>, StorageError> {
        let dir = self.parquet_root.join(ISSUER_LINKS_DATASET);
        tokio::task::spawn_blocking(move || {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(e) => return Err(e.into()),
            };
            let mut out = Vec::new();
            for entry in entries {
                let name = entry?.file_name();
                if let Some(figi) = name.to_str().and_then(|n| n.strip_prefix("figi=")) {
                    if Figi::parse(figi).is_ok() {
                        out.push(figi.to_owned());
                    }
                }
            }
            out.sort();
            Ok(out)
        })
        .await?
    }
}

/// An empty batch with `schema` (helper for callers that build inputs).
#[must_use]
pub fn empty_batch(schema: Schema) -> RecordBatch {
    RecordBatch::new_empty(Arc::new(schema))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use arrow_schema::Field;

    #[tokio::test]
    async fn runs_sql_over_inputs_views_and_raw_files() {
        let dir = tempfile::tempdir().unwrap();
        let reader = SqqReader::new(dir.path());
        let schema = Arc::new(Schema::new(vec![
            Field::new("k", DataType::Utf8, false),
            Field::new("v", DataType::Float64, true),
            Field::new("d", DataType::Date32, false),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(StringArray::from(vec!["a", "b"])),
                Arc::new(Float64Array::from(vec![Some(1.5), None])),
                Arc::new(Date32Array::from(vec![19_000, 19_001])),
            ],
        )
        .unwrap();
        let job = SqqJob {
            raw: vec![SqqRawDataset {
                name: "raw_ohlcv".into(),
                hive: true,
            }],
            inputs: vec![("t_in".into(), batch)],
            views: vec![("v_in".into(), "SELECT k, v, d FROM t_in".into())],
            sql: "SELECT k, v FROM v_in WHERE k = $1::VARCHAR".into(),
            args: vec![SqqArg::Text("a".into())],
            ..SqqJob::default()
        };
        let out = reader.run(job).await.unwrap();
        assert_eq!(out.num_rows(), 1);
        assert!(!reader.has_files("raw_ohlcv").await.unwrap());
        // A raw dataset with no files creates no view.
        let missing = SqqJob {
            raw: vec![SqqRawDataset {
                name: "raw_ohlcv".into(),
                hive: true,
            }],
            sql: "SELECT * FROM sq_raw_raw_ohlcv".into(),
            ..SqqJob::default()
        };
        assert!(reader.run(missing).await.is_err());
        let bad = SqqJob {
            views: vec![("Bad-Name".into(), "SELECT 1".into())],
            sql: "SELECT 1".into(),
            ..SqqJob::default()
        };
        assert!(reader.run(bad).await.is_err());
    }
}
