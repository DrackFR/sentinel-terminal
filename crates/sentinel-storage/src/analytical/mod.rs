//! DuckDB queries over immutable Parquet partitions, with Arrow IPC output.

mod partitions;

use std::path::PathBuf;
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::types::TimestampNanosecondType;
use arrow_array::{Array, ArrayRef, BinaryArray, Int64Array, RecordBatch};
use arrow_ipc::writer::StreamWriter;
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use arrow_select::concat::concat_batches;
use duckdb::{params, params_from_iter, types::Value};
use sentinel_core::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, AnalyticalBatch, AssetClass, BarClock,
    CorporateActionEvent, ExtractedKpi, Figi, MacroObservation, PointInTimeQuery, RawOhlcvBar,
};

use crate::blocking::Connection;
use crate::config::ensure_parent;
use crate::{pit_guard, ReadOnlyStoragePaths, StorageConfig, StorageError};

/// Bars whose label is in `[start, end]` and that were knowable at `as_of` (Rule D3).
/// A file without `known_at_ns` fails the scan: nothing infers it from a label.
const RAW_BARS: &str = "
    SELECT timestamp_ns, open, high, low, close, volume
    FROM read_parquet(?, hive_partitioning = false) AS raw_ohlcv
    WHERE timestamp_ns BETWEEN ? AND ?
      AND known_at_ns <= ?";

/// Local analytical store. Parquet files are the source of truth for history.
#[derive(Clone)]
pub struct AnalyticalStore {
    connection: Connection<duckdb::Connection>,
    paths: ReadOnlyStoragePaths,
    memory_limit_bytes: u64,
}

impl AnalyticalStore {
    pub async fn open(config: &StorageConfig) -> Result<Self, StorageError> {
        if config.duckdb_memory_limit_mb == 0 || config.duckdb_threads == Some(0) {
            return Err(StorageError::InvalidInput(
                "DuckDB memory and thread limits must be positive",
            ));
        }
        let paths = ReadOnlyStoragePaths {
            duckdb_path: config.duckdb_path.clone(),
            parquet_root: config.parquet_root.clone(),
        };
        let config = config.clone();
        let memory_limit_bytes = u64::from(config.duckdb_memory_limit_mb) * 1_000_000;
        let connection = Connection::open(move || {
            std::fs::create_dir_all(&config.data_root)?;
            std::fs::create_dir_all(&config.parquet_root)?;
            ensure_parent(&config.duckdb_path)?;
            let connection = duckdb::Connection::open(config.duckdb_path)?;
            // PRAGMA assignments accept literals only. Both substitutions are validated integers.
            connection.execute_batch(&format!(
                "PRAGMA memory_limit='{}MB';",
                config.duckdb_memory_limit_mb
            ))?;
            if let Some(threads) = config.duckdb_threads {
                connection.execute_batch(&format!("SET threads={threads};"))?;
            }
            // Only use the local, bundled Parquet extension.
            connection.execute_batch(
                "SET autoinstall_known_extensions=false; SET autoload_known_extensions=false;",
            )?;
            Ok(connection)
        })
        .await?;
        Ok(Self {
            connection,
            paths,
            memory_limit_bytes,
        })
    }

    pub fn read_only_descriptors(&self) -> ReadOnlyStoragePaths {
        self.paths.clone()
    }

    pub async fn effective_memory_limit_bytes(&self) -> Result<u64, StorageError> {
        let bytes = self.memory_limit_bytes;
        self.connection
            .run(move |db| {
                let (actual, expected): (String, String) = db.query_row(
                    "SELECT current_setting('memory_limit'), format_bytes(?::BIGINT)",
                    [bytes],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                // DuckDB rounds its IEC display; compare it to the display of the
                // exact decimal byte count configured on this private connection.
                if actual != expected {
                    return Err(StorageError::MemoryLimit(actual));
                }
                Ok(bytes)
            })
            .await
    }

    /// Writes one calendar-year partition. Bars may be supplied in any order.
    ///
    /// Each row stores `known_at_ns = bar_known_at_ns(bar, clock)`. `captured_at` is the
    /// instant the vendor response was fully received.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`], with nothing written, when a bar has no valid
    /// knowable instant under `clock` or is still forming (`known_at_ns > captured_at`).
    pub async fn write_raw_ohlcv_parquet(
        &self,
        figi: &Figi,
        asset_class: AssetClass,
        region: &str,
        clock: &BarClock,
        captured_at: jiff::Timestamp,
        bars: &[RawOhlcvBar],
    ) -> Result<PathBuf, StorageError> {
        let root = self.paths.parquet_root.clone();
        let (figi, region, clock, bars) = (
            figi.clone(),
            region.to_owned(),
            clock.clone(),
            bars.to_vec(),
        );
        tokio::task::spawn_blocking(move || {
            partitions::write_ohlcv(
                &root,
                &figi,
                asset_class,
                &region,
                &clock,
                captured_at,
                bars,
            )
        })
        .await?
    }

    /// Writes one ex-date-year partition. Region is unknown in the canonical event.
    pub async fn write_corporate_actions_parquet(
        &self,
        events: &[CorporateActionEvent],
    ) -> Result<PathBuf, StorageError> {
        let (root, events) = (self.paths.parquet_root.clone(), events.to_vec());
        tokio::task::spawn_blocking(move || partitions::write_actions(&root, &events)).await?
    }

    /// Appends one observation-year partition without modifying earlier vintages.
    pub async fn write_macro_vintages_parquet(
        &self,
        obs: &[MacroObservation],
    ) -> Result<PathBuf, StorageError> {
        let (root, obs) = (self.paths.parquet_root.clone(), obs.to_vec());
        tokio::task::spawn_blocking(move || partitions::write_macro(&root, &obs)).await?
    }

    pub async fn write_extracted_kpis_parquet(
        &self,
        kpis: &[ExtractedKpi],
    ) -> Result<PathBuf, StorageError> {
        let (root, kpis) = (self.paths.parquet_root.clone(), kpis.to_vec());
        tokio::task::spawn_blocking(move || partitions::write_kpis(&root, &kpis)).await?
    }

    pub async fn write_immutable_snapshot(
        &self,
        dataset_id: &str,
        payload: &[u8],
    ) -> Result<[u8; 32], StorageError> {
        let (root, dataset_id, payload) = (
            self.paths.parquet_root.clone(),
            dataset_id.to_owned(),
            payload.to_vec(),
        );
        tokio::task::spawn_blocking(move || {
            partitions::write_snapshot(&root, &dataset_id, &payload)
        })
        .await?
    }

    pub fn immutable_snapshot_path(
        &self,
        dataset_id: &str,
        hash: [u8; 32],
    ) -> Result<PathBuf, StorageError> {
        partitions::snapshot_path(&self.paths.parquet_root, dataset_id, hash)
    }

    /// Returns the six raw price columns for an inclusive label range `start_ns..=end_ns`,
    /// limited to bars knowable at `as_of_ns` (`known_at_ns <= as_of_ns`, Rule D3).
    pub async fn query_raw_ohlcv_arrow(
        &self,
        figi: &Figi,
        start_ns: i64,
        end_ns: i64,
        as_of_ns: i64,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let figi = figi.clone();
        self.connection
            .run(move |db| {
                let schema = Arc::new(ohlcv_arrow_schema());
                let files = ohlcv_files(&root, &figi, start_ns, end_ns)?;
                if files.is_empty() {
                    return empty(schema);
                }
                // A single immutable file is already sorted and a DuckDB Parquet
                // scan preserves its row order. Multiple files need a global sort.
                let sql = if files.len() == 1 {
                    RAW_BARS.to_owned()
                } else {
                    format!("{RAW_BARS} ORDER BY timestamp_ns")
                };
                let mut stmt = db.prepare_cached(&sql)?;
                collect_arrow(
                    schema,
                    stmt.stream_arrow(params![Value::List(files), start_ns, end_ns, as_of_ns])?,
                )
            })
            .await
    }

    pub async fn query_macro_pit_arrow(
        &self,
        query: &PointInTimeQuery,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let query = query.clone();
        self.connection
            .run(move |db| {
                let schema = Arc::new(macro_pit_arrow_schema());
                let files = macro_files(&root, &query)?;
                if files.is_empty() {
                    return empty(schema);
                }
                let sql = format!("{} ORDER BY observation_date", pit_guard::SELECTION);
                let mut stmt = db.prepare_cached(&sql)?;
                let values = pit_guard::parameters(Value::List(files), &query);
                let mut batches = Vec::new();
                for batch in stmt.stream_arrow(params_from_iter(values))? {
                    batches.push(canonical_macro_batch(Arc::clone(&schema), batch?)?);
                }
                collect_arrow(schema, batches.into_iter().map(Ok))
            })
            .await
    }

    /// Joins raw bars to the latest macro observation date at or before each
    /// UTC bar date, using one fixed knowledge cutoff for the whole screen.
    /// The same cutoff gates the bars: `known_at_ns <= query.as_of_date` (Rule D3).
    /// A historical backtest must perform separate queries for its cutoffs.
    pub async fn query_ohlcv_with_macro_pit_arrow(
        &self,
        figi: &Figi,
        start_ns: i64,
        end_ns: i64,
        query: &PointInTimeQuery,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let (figi, query) = (figi.clone(), query.clone());
        self.connection.run(move |db| {
            let mut fields = ohlcv_arrow_schema().fields().to_vec();
            fields.push(Arc::new(Field::new("macro_value", DataType::Float64, true)));
            let schema = Arc::new(Schema::new(fields));
            let bars = ohlcv_files(&root, &figi, start_ns, end_ns)?;
            if bars.is_empty() {
                return empty(schema);
            }
            let macros = macro_files(&root, &query)?;
            // Same i128 binding as the macro-side PIT guard.
            let bar_args = [
                Value::List(bars),
                Value::BigInt(start_ns),
                Value::BigInt(end_ns),
                Value::HugeInt(query.as_of_date.as_nanosecond()),
            ];
            if macros.is_empty() {
                let sql = format!("SELECT b.*, NULL::DOUBLE AS macro_value FROM ({RAW_BARS}) b ORDER BY timestamp_ns");
                let mut stmt = db.prepare_cached(&sql)?;
                return collect_arrow(schema, stmt.stream_arrow(params_from_iter(bar_args))?);
            }
            let sql = format!("
                WITH bars AS ({RAW_BARS}), pit AS ({})
                SELECT bars.*, pit.value AS macro_value
                FROM bars ASOF LEFT JOIN pit
                ON DATE '1970-01-01' + (
                    timestamp_ns // 86400000000000 - (timestamp_ns % 86400000000000 < 0)::INTEGER
                )::INTEGER >= pit.observation_date
                ORDER BY timestamp_ns", pit_guard::SELECTION);
            let values = bar_args.into_iter().chain(pit_guard::parameters(Value::List(macros), &query));
            let mut stmt = db.prepare_cached(&sql)?;
            collect_arrow(schema, stmt.stream_arrow(params_from_iter(values))?)
        }).await
    }
}

fn ohlcv_files(
    root: &std::path::Path,
    figi: &Figi,
    start_ns: i64,
    end_ns: i64,
) -> Result<Vec<Value>, StorageError> {
    if start_ns > end_ns {
        return Err(StorageError::InvalidInput("inverted OHLCV query range"));
    }
    // Each immutable file belongs to the canonical FIGI in its filename.
    // Prune at the file boundary so the scan reads only the six bar columns.
    partitions::paths(
        root,
        partitions::OHLCV,
        partitions::ohlcv_year(start_ns)?,
        partitions::ohlcv_year(end_ns)?,
        &format!("{figi}-"),
    )
}

fn macro_files(
    root: &std::path::Path,
    query: &PointInTimeQuery,
) -> Result<Vec<Value>, StorageError> {
    let year =
        |date: Option<jiff::civil::Date>, default| date.map_or(default, jiff::civil::Date::year);
    partitions::paths(
        root,
        partitions::MACRO,
        year(query.start_observation, i16::MIN),
        year(query.end_observation, i16::MAX),
        "",
    )
}

fn empty(schema: SchemaRef) -> Result<AnalyticalBatch, StorageError> {
    Ok(AnalyticalBatch::new(RecordBatch::new_empty(schema)))
}

fn collect_arrow(
    schema: SchemaRef,
    batches: impl Iterator<Item = Result<RecordBatch, duckdb::Error>>,
) -> Result<AnalyticalBatch, StorageError> {
    let batches = batches.collect::<Result<Vec<_>, _>>()?;
    Ok(AnalyticalBatch::new(concat_batches(&schema, &batches)?))
}

fn canonical_macro_batch(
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

/// Encodes one analytical batch as an Arrow IPC stream.
pub async fn export_batch_to_arrow_ipc(batch: &AnalyticalBatch) -> Result<Vec<u8>, StorageError> {
    let batch = batch.record_batch().clone();
    tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::with_capacity(batch.get_array_memory_size());
        let mut writer = StreamWriter::try_new(&mut bytes, &batch.schema())?;
        writer.write(&batch)?;
        writer.finish()?;
        Ok(bytes)
    })
    .await?
}
