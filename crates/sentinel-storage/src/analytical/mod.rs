//! DuckDB queries over immutable Parquet partitions, with Arrow IPC output.

mod econ_calendar;
mod fundamentals;
mod partitions;
pub mod sqq;
mod writer;

use std::path::PathBuf;
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::types::TimestampNanosecondType;
use arrow_array::{
    Array, ArrayRef, BinaryArray, BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array,
    RecordBatch, StringArray, TimestampNanosecondArray,
};
use arrow_ipc::writer::StreamWriter;
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use arrow_select::concat::concat_batches;
use duckdb::{params, params_from_iter, types::Value};
use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::econ_calendar::{count_revisions, econ_calendar_stored_schema, CalendarRegion};
use sentinel_core::fundamentals::IssuerId;
use sentinel_core::macro_catalog::macro_monitor_arrow_schema;
use sentinel_core::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, AnalyticalBatch, AssetClass, CorporateActionEvent,
    ExtractedKpi, Figi, MacroObservation, PointInTimeQuery, RawOhlcvBar, SeriesId,
};

use crate::blocking::Connection;
use crate::config::ensure_parent;
use crate::housekeeping::{damaged_reason, DbKind};
use crate::{pit_guard, ReadOnlyStoragePaths, StorageConfig, StorageError, StorageProfile};

pub use econ_calendar::{econ_calendar_content_sha256, EconCalendarHead, MacroHead};
pub use fundamentals::{ContentVersion, StoredIssuerLink};
pub use writer::{OhlcvCoverage, OhlcvProvenance, ParquetWriter};

/// Bars of **one** file whose label is in `[start, end]` and that were knowable at
/// `as_of` (Rule D3). The write rule makes labels unique inside a file, so no dedup is
/// needed. A file without `known_at_ns`, `source_provider` or `captured_at_ns` fails the
/// scan (fail closed): nothing infers them.
const RAW_BARS_ONE_FILE: &str = "
    SELECT timestamp_ns, open, high, low, close, volume
    FROM read_parquet(?, hive_partitioning = false) AS raw_ohlcv
    WHERE timestamp_ns BETWEEN ? AND ?
      AND known_at_ns <= ?
      AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL";

/// The same bars over **several** files, one row per label (SPEC-0003 A3, SA-7): the
/// earliest capture wins, then the lowest `source_provider`, then the lowest file name.
/// `WHERE` runs before `QUALIFY`, so a row not yet knowable at `as_of` never wins. A file
/// missing a column fails the scan, whichever position it has in the list.
const RAW_BARS_MANY_FILES: &str = "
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
const RAW_BAR_SOURCES: &str = "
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

/// The bar scan for this file list. Every query lists its files from disk when it runs
/// and binds that explicit list, so a file another process commits is visible to the
/// next query without a reopen or refresh (rule W3).
fn raw_bars(files: &[Value]) -> &'static str {
    if files.len() == 1 {
        RAW_BARS_ONE_FILE
    } else {
        RAW_BARS_MANY_FILES
    }
}

/// Every vintage of one series knowable at `as_of`, for the revisions table: `known_at
/// <= as_of` in SQL, **no** latest-row selection. A `realtime_end` later than `as_of` is
/// not yet knowable at `as_of` (it reveals a future revision), so it reads as NULL.
/// Bound in order: `as_of` (mask), files, series, `as_of`, first day, last day.
const MACRO_VINTAGES: &str = "
    SELECT DISTINCT series_id, observation_date, known_at,
           CASE WHEN realtime_end <= ? THEN realtime_end ELSE NULL END AS realtime_end,
           vintage_id, value, is_preliminary, source_provider, snapshot_sha256
    FROM read_parquet(?, hive_partitioning = false) AS macro_pit_vintages
    WHERE series_id = ?
      AND known_at <= ?
      AND observation_date BETWEEN (DATE '1970-01-01' + ?::INTEGER)
                               AND (DATE '1970-01-01' + ?::INTEGER)
    ORDER BY observation_date, known_at, vintage_id, value";

/// The monitor rows: for each listed series, the last two observation dates knowable at
/// `as_of` (`rank` 1, 2), each with every vintage of that date with `known_at <= as_of`,
/// oldest first, and `is_latest` on the point-in-time vintage (the `pit_guard::SELECTION`
/// order and `realtime_end` rule). `known_at <= as_of` is the first filter, before every
/// ranking. Bound in order: files, series list, `as_of`, `as_of`.
const MACRO_MONITOR: &str = "
    WITH known AS (
        SELECT series_id, observation_date, known_at, realtime_end, vintage_id, value,
               is_preliminary
        FROM read_parquet(?, hive_partitioning = false) AS macro_pit_vintages
        WHERE list_contains(?, series_id) AND known_at <= ?
    ),
    latest AS (
        SELECT series_id, observation_date, known_at, vintage_id
        FROM known
        WHERE realtime_end IS NULL OR realtime_end > ?
        QUALIFY row_number() OVER (
            PARTITION BY series_id, observation_date ORDER BY known_at DESC, vintage_id DESC
        ) = 1
    ),
    ranked AS (
        SELECT series_id, observation_date, known_at AS latest_known_at,
               vintage_id AS latest_vintage_id,
               row_number() OVER (PARTITION BY series_id ORDER BY observation_date DESC) AS rank
        FROM latest
        QUALIFY rank <= 2
    )
    SELECT k.series_id, r.rank, k.observation_date - DATE '1970-01-01' AS day, k.known_at,
           k.vintage_id, k.value, k.is_preliminary,
           (k.known_at = r.latest_known_at AND k.vintage_id = r.latest_vintage_id) AS is_latest
    FROM known AS k
    JOIN ranked AS r ON k.series_id = r.series_id AND k.observation_date = r.observation_date
    ORDER BY k.series_id, r.rank, k.known_at, k.vintage_id, k.value, k.is_preliminary";

/// Precision rank of the SPEC-0031 §4.2 display order (date-only rows lead their day).
const PRECISION_RANK: &str = "CASE precision WHEN 'day' THEN 0 WHEN 'minute' THEN 1 ELSE 2 END";

/// Local analytical store. Parquet files are the source of truth for history.
#[derive(Clone)]
pub struct AnalyticalStore {
    connection: Connection<duckdb::Connection>,
    paths: ReadOnlyStoragePaths,
    writer: ParquetWriter,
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
        // The store's own delegate writer: crate-private, so no W1 allow site is needed.
        let writer = ParquetWriter::for_store(config.parquet_root.clone());
        let config = config.clone();
        let memory_limit_bytes = u64::from(config.duckdb_memory_limit_mb) * 1_000_000;
        let connection = Connection::open(move || {
            // SPEC-0027 §4.3: isolation, the damaged-state check and the profile marker,
            // all before any folder is created.
            config.verify_isolation()?;
            if let Some(reason) = damaged_reason_after_close(&config.duckdb_path)? {
                return Err(StorageError::DamagedState(reason));
            }
            let profile = config.profile();
            let existing = std::fs::metadata(&config.duckdb_path).is_ok_and(|meta| meta.len() > 0);
            let existing = if existing {
                let connection = duckdb::Connection::open(&config.duckdb_path)?;
                check_profile(&connection, profile)?;
                Some(connection)
            } else {
                None
            };
            std::fs::create_dir_all(&config.data_root)?;
            std::fs::create_dir_all(&config.parquet_root)?;
            ensure_parent(&config.duckdb_path)?;
            let connection = match existing {
                Some(connection) => connection,
                None => duckdb::Connection::open(&config.duckdb_path)?,
            };
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS sentinel_meta (key VARCHAR PRIMARY KEY, value VARCHAR NOT NULL);",
            )?;
            connection.execute(
                "INSERT INTO sentinel_meta (key, value) VALUES ('profile', ?) ON CONFLICT DO NOTHING",
                [profile.to_string()],
            )?;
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
            writer,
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

    /// Writes one calendar-year partition through [`ParquetWriter::write_raw_ohlcv`]
    /// (SPEC-0003 A3, SA-9). Bars may be supplied in any order.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`], with nothing written, when a bar has no valid
    /// knowable instant under `provenance.clock`, is still forming
    /// (`known_at_ns > captured_at`), or shares its label with another bar of the call.
    pub async fn write_raw_ohlcv_parquet(
        &self,
        figi: &Figi,
        asset_class: AssetClass,
        region: &str,
        provenance: &OhlcvProvenance,
        bars: &[RawOhlcvBar],
    ) -> Result<PathBuf, StorageError> {
        self.writer
            .write_raw_ohlcv(figi, asset_class, region, provenance, bars)
            .await
    }

    /// Writes one ex-date-year partition through [`ParquetWriter::write_corporate_actions`].
    pub async fn write_corporate_actions_parquet(
        &self,
        events: &[CorporateActionEvent],
    ) -> Result<PathBuf, StorageError> {
        self.writer.write_corporate_actions(events).await
    }

    /// Appends one observation-year partition through [`ParquetWriter::write_macro_vintages`].
    pub async fn write_macro_vintages_parquet(
        &self,
        obs: &[MacroObservation],
    ) -> Result<PathBuf, StorageError> {
        self.writer.write_macro_vintages(obs).await
    }

    /// Delegates to [`ParquetWriter::write_extracted_kpis`].
    pub async fn write_extracted_kpis_parquet(
        &self,
        kpis: &[ExtractedKpi],
    ) -> Result<PathBuf, StorageError> {
        self.writer.write_extracted_kpis(kpis).await
    }

    /// Delegates to [`ParquetWriter::write_immutable_snapshot`].
    pub async fn write_immutable_snapshot(
        &self,
        dataset_id: &str,
        payload: &[u8],
    ) -> Result<[u8; 32], StorageError> {
        self.writer
            .write_immutable_snapshot(dataset_id, payload)
            .await
    }

    pub fn immutable_snapshot_path(
        &self,
        dataset_id: &str,
        hash: [u8; 32],
    ) -> Result<PathBuf, StorageError> {
        partitions::snapshot_path(&self.paths.parquet_root, dataset_id, hash)
    }

    /// Returns the six raw price columns for an inclusive label range `start_ns..=end_ns`,
    /// limited to bars knowable at `as_of_ns` (`known_at_ns <= as_of_ns`, Rule D3), then
    /// one row per label across files, keeping the earliest capture (SPEC-0003 A3, SA-7).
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
                    RAW_BARS_ONE_FILE.to_owned()
                } else {
                    format!("{RAW_BARS_MANY_FILES} ORDER BY timestamp_ns")
                };
                let mut stmt = db.prepare_cached(&sql)?;
                collect_arrow(
                    schema,
                    stmt.stream_arrow(params![Value::List(files), start_ns, end_ns, as_of_ns])?,
                )
            })
            .await
    }

    /// The distinct `source_provider` values of the bars [`Self::query_raw_ohlcv_arrow`]
    /// returns for the same arguments (provenance labelling, Rule D5), sorted.
    ///
    /// # Errors
    /// [`StorageError`] on a scan failure (a file missing a provenance column fails it).
    pub async fn query_raw_ohlcv_sources(
        &self,
        figi: &Figi,
        start_ns: i64,
        end_ns: i64,
        as_of_ns: i64,
    ) -> Result<Vec<String>, StorageError> {
        let root = self.paths.parquet_root.clone();
        let figi = figi.clone();
        self.connection
            .run(move |db| {
                let files = ohlcv_files(&root, &figi, start_ns, end_ns)?;
                if files.is_empty() {
                    return Ok(Vec::new());
                }
                let mut stmt = db.prepare_cached(RAW_BAR_SOURCES)?;
                let rows = stmt
                    .query_map(
                        params![Value::List(files), start_ns, end_ns, as_of_ns],
                        |row| row.get::<_, String>(0),
                    )?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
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
    /// The same cutoff gates the bars: `known_at_ns <= query.as_of_date` (Rule D3), before
    /// the one-row-per-label dedup of a multi-file scan (SPEC-0003 A3, SA-7).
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
            let raw_bars = raw_bars(&bars);
            // Same i128 binding as the macro-side PIT guard.
            let bar_args = [
                Value::List(bars),
                Value::BigInt(start_ns),
                Value::BigInt(end_ns),
                Value::HugeInt(query.as_of_date.as_nanosecond()),
            ];
            if macros.is_empty() {
                let sql = format!("SELECT b.*, NULL::DOUBLE AS macro_value FROM ({raw_bars}) b ORDER BY timestamp_ns");
                let mut stmt = db.prepare_cached(&sql)?;
                return collect_arrow(schema, stmt.stream_arrow(params_from_iter(bar_args))?);
            }
            let sql = format!("
                WITH bars AS ({raw_bars}), pit AS ({})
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

    /// `fundamentals_facts` rows of `issuer` knowable at `as_of` (Rule D3): `known_at <=
    /// as_of` is applied in SQL **before** the latest-row selection, so a row known later
    /// never wins and never hides an earlier one. `concepts` restricts the concepts
    /// (empty = all). With `latest_per_key`, one row per `(taxonomy, concept, unit,
    /// consolidation, period_start, period_end)`: the latest known (`known_at DESC,
    /// vintage_id DESC`, then `row_sha256 ASC`), i.e. the value "as restated" at `as_of`.
    /// Returns the stored schema (`fundamental_facts_schema()` + `ingested_at`,
    /// `row_sha256`); files are listed on every call (rule W3).
    pub async fn query_fundamental_facts_arrow(
        &self,
        issuer: &IssuerId,
        concepts: &[String],
        as_of: Timestamp,
        latest_per_key: bool,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let issuer = issuer.clone();
        let concepts: Vec<Value> = concepts.iter().cloned().map(Value::Text).collect();
        self.connection
            .run(move |db| {
                let dataset = fundamentals::Dataset::Facts;
                let files = fundamentals::files(&root, dataset, fundamentals::Partition::Issuer(&issuer))?;
                let mut filter = String::from("issuer_scheme = ? AND issuer_id = ?");
                let mut values = vec![
                    Value::List(listed(files)),
                    Value::HugeInt(as_of.as_nanosecond()),
                    Value::Text(issuer.scheme().to_owned()),
                    Value::Text(issuer.value().to_owned()),
                ];
                if !concepts.is_empty() {
                    filter.push_str(" AND list_contains(?, concept)");
                    values.push(Value::List(concepts));
                }
                let latest = latest_per_key.then_some(
                    "PARTITION BY taxonomy, concept, unit, consolidation, period_start, period_end                      ORDER BY known_at DESC, vintage_id DESC, row_sha256 ASC",
                );
                fundamentals_query(
                    db,
                    dataset,
                    &filter,
                    latest,
                    "taxonomy, concept, unit, consolidation NULLS FIRST, period_end,                      period_start NULLS FIRST, known_at, vintage_id, row_sha256",
                    values,
                )
            })
            .await
    }

    /// The `issuer_links` row of `figi` knowable at `as_of` (at most one row: the latest
    /// known, `known_at <= as_of` applied before the selection).
    pub async fn query_issuer_link_arrow(
        &self,
        figi: &Figi,
        as_of: Timestamp,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let figi = figi.clone();
        self.connection
            .run(move |db| {
                let dataset = fundamentals::Dataset::IssuerLinks;
                let files = fundamentals::files(&root, dataset, fundamentals::Partition::Figi(&figi))?;
                let values = vec![
                    Value::List(listed(files)),
                    Value::HugeInt(as_of.as_nanosecond()),
                    Value::Text(figi.as_str().to_owned()),
                ];
                fundamentals_query(
                    db,
                    dataset,
                    "figi = ?",
                    Some("PARTITION BY figi ORDER BY known_at DESC, ingested_at DESC, row_sha256 ASC"),
                    "figi",
                    values,
                )
            })
            .await
    }

    /// The `company_profiles` row of `issuer` knowable at `as_of` (at most one row: the
    /// latest known, `known_at <= as_of` applied before the selection).
    pub async fn query_company_profile_arrow(
        &self,
        issuer: &IssuerId,
        as_of: Timestamp,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let issuer = issuer.clone();
        self.connection
            .run(move |db| {
                let dataset = fundamentals::Dataset::CompanyProfiles;
                let files = fundamentals::files(&root, dataset, fundamentals::Partition::Issuer(&issuer))?;
                let values = vec![
                    Value::List(listed(files)),
                    Value::HugeInt(as_of.as_nanosecond()),
                    Value::Text(issuer.scheme().to_owned()),
                    Value::Text(issuer.value().to_owned()),
                ];
                fundamentals_query(
                    db,
                    dataset,
                    "issuer_scheme = ? AND issuer_id = ?",
                    Some(
                        "PARTITION BY issuer_scheme, issuer_id                          ORDER BY known_at DESC, ingested_at DESC, row_sha256 ASC",
                    ),
                    "issuer_id",
                    values,
                )
            })
            .await
    }

    /// Every vintage of `series` with `observation_date` in `[obs_from, obs_to]` (open
    /// ends allowed) knowable at `as_of` (`known_at <= as_of` in SQL; no latest-row
    /// selection): the revisions table. Ordered by `(observation_date, known_at,
    /// vintage_id)`. Returns `macro_pit_arrow_schema()`; a `realtime_end` after `as_of`
    /// reads as NULL. Files are listed on every call (rule W3), pruned by year.
    pub async fn query_macro_vintages_arrow(
        &self,
        series: &SeriesId,
        obs_from: Option<Date>,
        obs_to: Option<Date>,
        as_of: Timestamp,
    ) -> Result<AnalyticalBatch, StorageError> {
        if let (Some(from), Some(to)) = (obs_from, obs_to) {
            if from > to {
                return Err(StorageError::InvalidInput("inverted observation range"));
            }
        }
        let root = self.paths.parquet_root.clone();
        let series = series.clone();
        self.connection
            .run(move |db| {
                let schema = Arc::new(macro_pit_arrow_schema());
                let files = macro_year_files(&root, obs_from, obs_to)?;
                if files.is_empty() {
                    return empty(schema);
                }
                let as_of = Value::HugeInt(as_of.as_nanosecond());
                let values = [
                    as_of.clone(),
                    Value::List(files),
                    Value::Text(series.as_str().to_owned()),
                    as_of,
                    Value::Int(pit_guard::epoch_day(obs_from.unwrap_or(Date::MIN))),
                    Value::Int(pit_guard::epoch_day(obs_to.unwrap_or(Date::MAX))),
                ];
                let mut stmt = db.prepare_cached(MACRO_VINTAGES)?;
                let mut batches = Vec::new();
                for batch in stmt.stream_arrow(params_from_iter(values))? {
                    batches.push(canonical_macro_batch(Arc::clone(&schema), batch?)?);
                }
                collect_arrow(schema, batches.into_iter().map(Ok))
            })
            .await
    }

    /// The `ECO` monitor at `as_of`: for each of `series_ids`, its last two observation
    /// dates knowable at `as_of` (`rank` 1 = latest, 2 = prior), each with its
    /// point-in-time vintage (the `query_macro_pit_arrow` selection, preliminary rows
    /// included), the first print (`first_known_at`, `first_vintage_id`: the earliest
    /// non-preliminary vintage, else the earliest) and the SPEC-0031 §4.5 revision count
    /// (`count_revisions`: identical re-captures are not revisions). `known_at <= as_of`
    /// is applied in SQL before any ranking. Returns `macro_monitor_arrow_schema()`,
    /// ordered by `(series_id, rank)`; files are listed on every call (rule W3).
    pub async fn query_macro_monitor_arrow(
        &self,
        series_ids: &[SeriesId],
        as_of: Timestamp,
    ) -> Result<AnalyticalBatch, StorageError> {
        let root = self.paths.parquet_root.clone();
        let series: Vec<Value> = series_ids
            .iter()
            .map(|s| Value::Text(s.as_str().to_owned()))
            .collect();
        self.connection
            .run(move |db| {
                let schema = Arc::new(macro_monitor_arrow_schema());
                let files = macro_year_files(&root, None, None)?;
                if files.is_empty() || series.is_empty() {
                    return empty(schema);
                }
                let as_of = Value::HugeInt(as_of.as_nanosecond());
                let values = [
                    Value::List(files),
                    Value::List(series),
                    as_of.clone(),
                    as_of,
                ];
                let mut stmt = db.prepare_cached(MACRO_MONITOR)?;
                let rows = stmt
                    .query_map(params_from_iter(values), |row| {
                        Ok(MonitorVintage {
                            series_id: row.get(0)?,
                            rank: row.get(1)?,
                            day: row.get(2)?,
                            known_at: row.get(3)?,
                            vintage_id: row.get(4)?,
                            value: row.get(5)?,
                            is_preliminary: row.get(6)?,
                            is_latest: row.get(7)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                monitor_batch(schema, &rows)
            })
            .await
    }

    /// The release calendar at `as_of`: the latest version per event (`known_at <=
    /// as_of` applied in SQL **before** the latest-version selection; ties by
    /// `vintage_id DESC`, then `row_sha256`), kept when its schedule (`[scheduled_utc,
    /// window_end_utc)`, or the instant) overlaps `[from, to)` and its region is in
    /// `regions` (empty = all). Sorted per SPEC-0031 §4.2 (`scheduled_utc`, date-only
    /// first, then the key). Returns `econ_calendar_stored_schema()`; files are listed on
    /// every call (rule W3).
    pub async fn query_econ_calendar_arrow(
        &self,
        from: Timestamp,
        to: Timestamp,
        regions: &[CalendarRegion],
        as_of: Timestamp,
    ) -> Result<AnalyticalBatch, StorageError> {
        if from >= to {
            return Err(StorageError::InvalidInput("empty calendar window"));
        }
        let root = self.paths.parquet_root.clone();
        let regions: Vec<Value> = regions
            .iter()
            .map(|r| Value::Text(r.arrow_literal().to_owned()))
            .collect();
        self.connection
            .run(move |db| {
                let schema = Arc::new(econ_calendar_stored_schema());
                let files = econ_calendar::calendar_files(&root, None)?;
                if files.is_empty() {
                    return empty(schema);
                }
                let columns: Vec<&str> =
                    schema.fields().iter().map(|f| f.name().as_str()).collect();
                let columns = columns.join(", ");
                let region_filter = if regions.is_empty() {
                    ""
                } else {
                    "AND list_contains(?, region)"
                };
                let sql = format!(
                    "WITH latest AS (
                         SELECT {columns} FROM read_parquet(?, hive_partitioning = false)
                         WHERE known_at <= ?
                         QUALIFY row_number() OVER (
                             PARTITION BY source_provider, scope, event_id
                             ORDER BY known_at DESC, vintage_id DESC, row_sha256 ASC
                         ) = 1
                     )
                     SELECT {columns} FROM latest
                     WHERE scheduled_utc < ?
                       AND COALESCE(window_end_utc, scheduled_utc + 1) > ?
                       {region_filter}
                     ORDER BY scheduled_utc, {PRECISION_RANK}, source_provider, scope, event_id"
                );
                let mut values = vec![
                    Value::List(listed(files)),
                    Value::HugeInt(as_of.as_nanosecond()),
                    Value::HugeInt(to.as_nanosecond()),
                    Value::HugeInt(from.as_nanosecond()),
                ];
                if !regions.is_empty() {
                    values.push(Value::List(regions));
                }
                let mut stmt = db.prepare_cached(&sql)?;
                let mut batches = Vec::new();
                for batch in stmt.stream_arrow(params_from_iter(values))? {
                    batches.push(econ_calendar::restore(&batch?, &schema)?);
                }
                collect_arrow(schema, batches.into_iter().map(Ok))
            })
            .await
    }
}

/// One vintage row of [`MACRO_MONITOR`].
struct MonitorVintage {
    series_id: String,
    rank: i64,
    day: i64,
    known_at: i64,
    vintage_id: String,
    value: f64,
    is_preliminary: bool,
    is_latest: bool,
}

/// Folds the [`MACRO_MONITOR`] rows (grouped by `(series_id, rank)`, oldest vintage
/// first) into one monitor row per group. The revision rule is core's.
fn monitor_batch(
    schema: SchemaRef,
    rows: &[MonitorVintage],
) -> Result<AnalyticalBatch, StorageError> {
    let narrow = |value: i64| {
        i32::try_from(value).map_err(|_| StorageError::InvalidData("monitor value out of range"))
    };
    let (mut series, mut ranks, mut days, mut values, mut preliminary) =
        (vec![], vec![], vec![], vec![], vec![]);
    let (mut known, mut vintages, mut first_known, mut first_vintages, mut revisions) =
        (vec![], vec![], vec![], vec![], vec![]);
    for group in rows.chunk_by(|a, b| a.series_id == b.series_id && a.rank == b.rank) {
        let latest = group
            .iter()
            .find(|row| row.is_latest)
            .ok_or(StorageError::InvalidData(
                "monitor date without its point-in-time vintage",
            ))?;
        let history: Vec<(bool, f64)> = group
            .iter()
            .map(|row| (row.is_preliminary, row.value))
            .collect();
        let count = count_revisions(&history);
        let first =
            group
                .get(count.map_or(0, |c| c.first_print))
                .ok_or(StorageError::InvalidData(
                    "monitor first print out of range",
                ))?;
        series.push(latest.series_id.clone());
        ranks.push(narrow(latest.rank)?);
        days.push(narrow(latest.day)?);
        values.push(latest.value);
        preliminary.push(latest.is_preliminary);
        known.push(latest.known_at);
        vintages.push(latest.vintage_id.clone());
        first_known.push(first.known_at);
        first_vintages.push(first.vintage_id.clone());
        revisions.push(i32::from(count.map_or(0, |c| c.revisions)));
    }
    let stamps = |values: Vec<i64>| -> ArrayRef {
        Arc::new(TimestampNanosecondArray::from(values).with_timezone("UTC"))
    };
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(series)),
        Arc::new(Int32Array::from(ranks)),
        Arc::new(Date32Array::from(days)),
        Arc::new(Float64Array::from(values)),
        Arc::new(BooleanArray::from(preliminary)),
        stamps(known),
        Arc::new(StringArray::from(vintages)),
        stamps(first_known),
        Arc::new(StringArray::from(first_vintages)),
        Arc::new(Int32Array::from(revisions)),
    ];
    Ok(AnalyticalBatch::new(RecordBatch::try_new(schema, columns)?))
}

/// One point-in-time read of a fundamentals dataset. Every fragment is a constant of
/// this module; values are bound. The first two bound values are the file list and
/// `as_of`; `WHERE known_at <= as_of` runs before `QUALIFY` (Rule D3). No file: an empty
/// batch, without a scan.
fn fundamentals_query(
    db: &duckdb::Connection,
    dataset: fundamentals::Dataset,
    filter: &str,
    latest: Option<&str>,
    order_by: &str,
    values: Vec<Value>,
) -> Result<AnalyticalBatch, StorageError> {
    let schema = Arc::new(dataset.stored_schema());
    if matches!(values.first(), Some(Value::List(files)) if files.is_empty()) {
        return empty(schema);
    }
    let columns: Vec<&str> = schema.fields().iter().map(|f| f.name().as_str()).collect();
    let qualify = latest.map_or(String::new(), |window| {
        format!("QUALIFY row_number() OVER ({window}) = 1")
    });
    let sql = format!(
        "SELECT {} FROM read_parquet(?, hive_partitioning = false)          WHERE known_at <= ? AND {filter} {qualify} ORDER BY {order_by}",
        columns.join(", ")
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let mut batches = Vec::new();
    for batch in stmt.stream_arrow(params_from_iter(values))? {
        batches.push(fundamentals::restore(&batch?, &schema)?);
    }
    collect_arrow(schema, batches.into_iter().map(Ok))
}

/// [`damaged_reason`] for the DuckDB file, retried for up to 5 s while Windows reports a
/// sharing violation: a dropped store closes its connection asynchronously on the blocking
/// pool, so a drop-then-reopen may briefly find the file still held.
fn damaged_reason_after_close(path: &std::path::Path) -> Result<Option<String>, StorageError> {
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    let start = std::time::Instant::now();
    loop {
        match damaged_reason(path, DbKind::DuckDb) {
            Err(StorageError::Io(error))
                if cfg!(windows)
                    && matches!(
                        error.raw_os_error(),
                        Some(SHARING_VIOLATION | LOCK_VIOLATION)
                    )
                    && start.elapsed() < std::time::Duration::from_secs(5) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => return other,
        }
    }
}

/// Refuses a DuckDB file whose `sentinel_meta.profile` names another profile. A file
/// without the table (or the row) is adopted by the caller.
fn check_profile(
    connection: &duckdb::Connection,
    running: StorageProfile,
) -> Result<(), StorageError> {
    let has_meta: bool = connection.query_row(
        "SELECT count(*) > 0 FROM duckdb_tables() WHERE schema_name = 'main' AND table_name = 'sentinel_meta'",
        [],
        |row| row.get(0),
    )?;
    if !has_meta {
        return Ok(());
    }
    let mut stmt = connection.prepare("SELECT value FROM sentinel_meta WHERE key = 'profile'")?;
    let mut rows = stmt.query([])?;
    if let Some(row) = rows.next()? {
        let stored: String = row.get(0)?;
        if stored != running.to_string() {
            return Err(StorageError::ProfileMismatch { stored, running });
        }
    }
    Ok(())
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
    Ok(listed(partitions::paths(
        root,
        partitions::OHLCV,
        partitions::ohlcv_year(start_ns)?,
        partitions::ohlcv_year(end_ns)?,
        &format!("{figi}-"),
    )?))
}

fn macro_files(
    root: &std::path::Path,
    query: &PointInTimeQuery,
) -> Result<Vec<Value>, StorageError> {
    let year =
        |date: Option<jiff::civil::Date>, default| date.map_or(default, jiff::civil::Date::year);
    Ok(listed(partitions::paths(
        root,
        partitions::MACRO,
        year(query.start_observation, i16::MIN),
        year(query.end_observation, i16::MAX),
        "",
    )?))
}

/// The macro files of observation years `from..=to` (open ends: every year).
fn macro_year_files(
    root: &std::path::Path,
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

fn listed(paths: Vec<String>) -> Vec<Value> {
    paths.into_iter().map(Value::Text).collect()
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use duckdb::{params, types::Value};
    use sentinel_core::{AssetClass, BarClock, Figi, ProviderId, RawOhlcvBar};

    use super::{partitions, OhlcvProvenance, RAW_BARS_MANY_FILES};

    const LABEL: i64 = 1_772_460_000_000_000_000; // 2026-03-02T14:00:00Z
    const CLOCK: BarClock = BarClock::Intraday { interval_secs: 60 };

    /// Writes one single-bar file and returns its path.
    fn file(root: &std::path::Path, provider: &str, captured_s: i64, close: f64) -> String {
        let provenance = OhlcvProvenance {
            source_provider: ProviderId::new(provider).unwrap(),
            clock: CLOCK,
            captured_at: jiff::Timestamp::from_second(captured_s).unwrap(),
        };
        let bar = RawOhlcvBar {
            timestamp_ns: LABEL,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        };
        let figi = Figi::parse("BBG000B9XRY4").unwrap();
        partitions::write_ohlcv(root, &figi, AssetClass::Eq, "US", &provenance, vec![bar])
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    }

    /// The close the multi-file dedup keeps for `LABEL`, scanning `files` in this order.
    fn winner(files: &[&String]) -> f64 {
        let db = duckdb::Connection::open_in_memory().unwrap();
        // One thread: the scan follows the list order, so only the ORDER BY keys decide.
        db.execute_batch("SET threads = 1;").unwrap();
        let list = Value::List(files.iter().map(|f| Value::Text((*f).clone())).collect());
        let closes = db
            .prepare(&format!("{RAW_BARS_MANY_FILES} ORDER BY timestamp_ns"))
            .unwrap()
            .query_map(params![list, LABEL, LABEL, i64::MAX], |row| row.get(4))
            .unwrap()
            .collect::<Result<Vec<f64>, _>>()
            .unwrap();
        assert_eq!(closes.len(), 1, "one row per label");
        closes[0]
    }

    /// Each tie-break key of SA-7 decides on its own, whatever the file order: the store
    /// always lists files sorted, so the integration tests cannot reverse the scan order.
    #[test]
    fn dedup_tie_breaks_hold_for_any_file_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // After the bar's knowable instant (LABEL + 60 s).
        let capture = 1_772_470_000;

        // 1. The earliest capture wins.
        let early = file(root, "z", capture, 1.0);
        let late = file(root, "a", capture + 60, 2.0);
        assert_eq!(winner(&[&late, &early]), 1.0);
        assert_eq!(winner(&[&early, &late]), 1.0);
        // 2. On a capture tie, the lower provider id wins, even when its file name is the
        //    higher one (file names are content hashes: try closes until `y`'s sorts first).
        let x = file(root, "x", capture - 60, 3.0);
        let (y, y_close) = (0..64)
            .map(|k| 4.0 + f64::from(k))
            .map(|close| (file(root, "y", capture - 60, close), close))
            .find(|(y, _)| *y < x)
            .expect("a `y` file name below `x`'s within 64 tries");
        assert!(y < x);
        assert_ne!(y_close, 3.0);
        assert_eq!(winner(&[&y, &x]), 3.0);
        assert_eq!(winner(&[&x, &y]), 3.0);
        // 3. On a tie of both, the lower file name wins.
        let one = file(root, "w", capture - 120, 5.0);
        let two = file(root, "w", capture - 120, 6.0);
        assert_ne!(one, two);
        let (lower, higher, lower_close) = if one < two {
            (&one, &two, 5.0)
        } else {
            (&two, &one, 6.0)
        };
        assert_eq!(winner(&[higher, lower]), lower_close);
        assert_eq!(winner(&[lower, higher]), lower_close);
    }
}
