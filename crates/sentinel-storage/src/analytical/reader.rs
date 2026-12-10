//! Read-only analytical reader over immutable Parquet partitions (SPEC-0003 Amendment
//! A3.2 / SPEC-0014 §4.11 SA-1, SA-2, SA-6).
//!
//! Opens an **in-memory** DuckDB database with external access locked down to
//! `parquet_root`, `autoinstall_known_extensions = false`, `autoload_known_extensions =
//! false` and `lock_configuration = true`. Never opens or creates `analytical.duckdb`,
//! never writes any file and never creates any directory.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use arrow_array::{Array, StringArray, TimestampNanosecondArray};
use duckdb::{params, params_from_iter, types::Value, InterruptHandle};
use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    AnalyticalBatch, CorporateActionEvent, CorporateActionKind, CurrencyCode, Figi,
    PointInTimeQuery, ProviderId,
};

use super::{partitions, query};
use crate::blocking::Connection;
use crate::{pit_guard, ReadOnlyStoragePaths, StorageError};

/// Resource limits for [`AnalyticalReader`] (SPEC-0003 A3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderConfig {
    pub memory_limit_mb: u32,
    pub threads: u16,
    /// Pool size in `1..=8`.
    pub pool_size: u8,
}

impl Default for ReaderConfig {
    fn default() -> Self {
        Self {
            memory_limit_mb: 128,
            threads: 2,
            pool_size: 2,
        }
    }
}

/// Provenance summary of one read-only analytical query (SPEC-0003 A3.2, Rule D5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadProvenance {
    /// SHA-256 of the sorted, root-relative, `/`-separated Parquet file names scanned,
    /// joined by `\n`. Contains no absolute path.
    pub dataset_fingerprint: [u8; 32],
    /// Number of Parquet files scanned.
    pub file_count: u32,
    /// Returned rows per `source_provider`, ascending by provider id.
    pub providers: Vec<(ProviderId, u64)>,
    /// Earliest `known_at` across returned rows (`None` when 0 rows).
    pub known_at_min: Option<Timestamp>,
    /// Latest `known_at` across returned rows (`None` when 0 rows).
    pub known_at_max: Option<Timestamp>,
    /// Number of distinct `vintage_id`s in returned macro rows (`0` for bars/actions).
    pub distinct_vintages: u64,
}

/// Dataset families discoverable through [`AnalyticalReader::catalog_entries`] (SA-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatalogKind {
    MacroSeries,
    OhlcvInstrument,
    CorporateActions,
    KpiEntity,
}

impl CatalogKind {
    /// Wire identifier matching SPEC-0014 §4.5 / §4.8.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacroSeries => "macro_series",
            Self::OhlcvInstrument => "ohlcv_instrument",
            Self::CorporateActions => "corporate_actions",
            Self::KpiEntity => "kpi_entity",
        }
    }

    /// Parses a wire identifier.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "macro_series" => Some(Self::MacroSeries),
            "ohlcv_instrument" => Some(Self::OhlcvInstrument),
            "corporate_actions" => Some(Self::CorporateActions),
            "kpi_entity" => Some(Self::KpiEntity),
            _ => None,
        }
    }

    /// All supported catalog kinds in deterministic order.
    pub const ALL: [Self; 4] = [
        Self::MacroSeries,
        Self::OhlcvInstrument,
        Self::CorporateActions,
        Self::KpiEntity,
    ];
}

/// Aggregate catalog metadata for one stored dataset entry (SA-6; no filesystem paths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub kind: CatalogKind,
    pub id: String,
    pub provider_ids: Vec<ProviderId>,
    pub observation_min: Option<String>,
    pub observation_max: Option<String>,
    pub known_at_min: Option<Timestamp>,
    pub known_at_max: Option<Timestamp>,
    pub rows: u64,
    pub pit_vintages: bool,
    pub dataset_fingerprint: [u8; 32],
}

/// Read-only analytical reader backed by a pooled in-memory DuckDB instance.
#[derive(Clone)]
pub struct AnalyticalReader {
    pool: Arc<Vec<Connection<duckdb::Connection>>>,
    interrupts: Arc<Vec<Arc<InterruptHandle>>>,
    next: Arc<AtomicUsize>,
    parquet_root: PathBuf,
    memory_limit_bytes: u64,
}

const CORPORATE_ACTIONS_SQL: &str = "
    SELECT DISTINCT figi, kind,
           (ex_date - DATE '1970-01-01')::INTEGER AS ex_day,
           (record_date - DATE '1970-01-01')::INTEGER AS rec_day,
           (pay_date - DATE '1970-01-01')::INTEGER AS pay_day,
           known_at, ratio_numerator, ratio_denominator,
           cash_amount, currency, source_provider
    FROM read_parquet(?, hive_partitioning = false) AS corporate_actions
    WHERE figi = ?
      AND known_at <= ?
      AND ex_date BETWEEN (DATE '1970-01-01' + ?::INTEGER)
                      AND (DATE '1970-01-01' + ?::INTEGER)
    ORDER BY ex_date, kind, known_at, source_provider";

const CATALOG_MACRO_SQL: &str = "
    SELECT series_id,
           (MIN(observation_date) - DATE '1970-01-01')::INTEGER,
           (MAX(observation_date) - DATE '1970-01-01')::INTEGER,
           MIN(known_at),
           MAX(known_at),
           COUNT(*)::BIGINT,
           STRING_AGG(DISTINCT source_provider, ',' ORDER BY source_provider)
    FROM read_parquet(?, hive_partitioning = false) AS macro_pit_vintages
    WHERE known_at <= ?
    GROUP BY series_id
    ORDER BY series_id";

const CATALOG_OHLCV_SQL: &str = "
    SELECT figi,
           MIN(timestamp_ns),
           MAX(timestamp_ns),
           MIN(known_at_ns),
           MAX(known_at_ns),
           COUNT(DISTINCT timestamp_ns)::BIGINT,
           STRING_AGG(DISTINCT source_provider, ',' ORDER BY source_provider)
    FROM read_parquet(?, hive_partitioning = false) AS raw_ohlcv
    WHERE known_at_ns <= ?
      AND source_provider IS NOT NULL
      AND captured_at_ns IS NOT NULL
    GROUP BY figi
    ORDER BY figi";

const CATALOG_ACTIONS_SQL: &str = "
    SELECT figi,
           (MIN(ex_date) - DATE '1970-01-01')::INTEGER,
           (MAX(ex_date) - DATE '1970-01-01')::INTEGER,
           MIN(known_at),
           MAX(known_at),
           COUNT(*)::BIGINT,
           STRING_AGG(DISTINCT source_provider, ',' ORDER BY source_provider)
    FROM read_parquet(?, hive_partitioning = false) AS corporate_actions
    WHERE known_at <= ?
    GROUP BY figi
    ORDER BY figi";

const CATALOG_KPI_SQL: &str = "
    SELECT entity, COUNT(*)::BIGINT
    FROM read_parquet(?, hive_partitioning = false) AS extracted_kpis
    GROUP BY entity
    ORDER BY entity";

fn sql_string_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn allowed_dir_literals(parquet_root: &Path) -> Result<String, StorageError> {
    let raw = parquet_root
        .to_str()
        .ok_or(StorageError::InvalidInput("non-UTF-8 parquet_root path"))?;
    let mut dirs = vec![raw.to_owned()];
    // Also permit the slash-normalized and canonical forms (if the folder exists), so
    // Windows backslashes or symlinked temp roots never trip DuckDB's path prefix check.
    let fwd = raw.replace('\\', "/");
    if !dirs.contains(&fwd) {
        dirs.push(fwd);
    }
    if let Ok(canon) = std::fs::canonicalize(parquet_root) {
        if let Some(s) = canon.to_str() {
            let owned = s.to_owned();
            if !dirs.contains(&owned) {
                dirs.push(owned);
            }
            let stripped = s.strip_prefix(r"\\?\").unwrap_or(s).to_owned();
            if !dirs.contains(&stripped) {
                dirs.push(stripped);
            }
        }
    }
    let items: Vec<String> = dirs.iter().map(|d| sql_string_literal(d)).collect();
    Ok(format!("[{}]", items.join(", ")))
}

fn open_locked_in_memory(
    parquet_root: &Path,
    cfg: ReaderConfig,
) -> Result<Vec<duckdb::Connection>, StorageError> {
    let allowed = allowed_dir_literals(parquet_root)?;
    let first = duckdb::Connection::open_in_memory()?;
    // SPEC-0003 A3.2 required setting order:
    // 1. memory_limit and threads
    // 2. autoinstall/autoload_known_extensions = false
    // 3. allowed_directories = [parquet_root]
    // 4. enable_external_access = false
    // 5. lock_configuration = true
    first.execute_batch(&format!(
        "PRAGMA memory_limit='{}MB';
         SET threads={};
         SET autoinstall_known_extensions=false;
         SET autoload_known_extensions=false;
         SET allowed_directories={allowed};
         SET enable_external_access=false;
         SET lock_configuration=true;",
        cfg.memory_limit_mb, cfg.threads
    ))?;
    let mut conns = Vec::with_capacity(usize::from(cfg.pool_size));
    for _ in 1..cfg.pool_size {
        conns.push(first.try_clone()?);
    }
    conns.push(first);
    Ok(conns)
}

fn empty_provenance(parquet_root: &Path, files: &[String]) -> Result<ReadProvenance, StorageError> {
    Ok(ReadProvenance {
        dataset_fingerprint: query::dataset_fingerprint(parquet_root, files),
        file_count: u32::try_from(files.len())
            .map_err(|_| StorageError::InvalidData("too many parquet files"))?,
        providers: Vec::new(),
        known_at_min: None,
        known_at_max: None,
        distinct_vintages: 0,
    })
}

fn parse_action_kind(raw: &str) -> Result<CorporateActionKind, StorageError> {
    match raw {
        "split" => Ok(CorporateActionKind::Split),
        "reverse_split" => Ok(CorporateActionKind::ReverseSplit),
        "dividend" => Ok(CorporateActionKind::Dividend),
        "jcp" => Ok(CorporateActionKind::Jcp),
        "bonus" => Ok(CorporateActionKind::Bonus),
        "subscription" => Ok(CorporateActionKind::Subscription),
        "spinoff" => Ok(CorporateActionKind::Spinoff),
        _ => Err(StorageError::InvalidData("unknown corporate action kind")),
    }
}

fn parse_provider_list(csv: &str) -> Result<Vec<ProviderId>, StorageError> {
    let mut out = Vec::new();
    for item in csv.split(',').filter(|s| !s.is_empty()) {
        out.push(ProviderId::new(item)?);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn macro_provenance(
    parquet_root: &Path,
    files: &[String],
    batch: &AnalyticalBatch,
) -> Result<ReadProvenance, StorageError> {
    let mut prov = empty_provenance(parquet_root, files)?;
    let rb = batch.record_batch();
    if rb.num_rows() == 0 {
        return Ok(prov);
    }
    let known_col = rb
        .column(2)
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .ok_or(StorageError::InvalidData("expected macro known_at column"))?;
    let vintage_col =
        rb.column(4)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or(StorageError::InvalidData(
                "expected macro vintage_id column",
            ))?;
    let provider_col =
        rb.column(7)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or(StorageError::InvalidData(
                "expected macro source_provider column",
            ))?;
    let mut counts: BTreeMap<ProviderId, u64> = BTreeMap::new();
    let mut vintages: HashSet<&str> = HashSet::new();
    let mut min_ns: Option<i64> = None;
    let mut max_ns: Option<i64> = None;
    for row in 0..rb.num_rows() {
        let known = known_col.value(row);
        min_ns = Some(min_ns.map_or(known, |m| m.min(known)));
        max_ns = Some(max_ns.map_or(known, |m| m.max(known)));
        vintages.insert(vintage_col.value(row));
        let pid = ProviderId::new(provider_col.value(row))?;
        *counts.entry(pid).or_insert(0) += 1;
    }
    prov.providers = counts.into_iter().collect();
    prov.known_at_min = min_ns.map(query::timestamp_from_ns).transpose()?;
    prov.known_at_max = max_ns.map(query::timestamp_from_ns).transpose()?;
    prov.distinct_vintages = u64::try_from(vintages.len())
        .map_err(|_| StorageError::InvalidData("vintage count overflow"))?;
    Ok(prov)
}

fn actions_provenance(
    parquet_root: &Path,
    files: &[String],
    events: &[CorporateActionEvent],
) -> Result<ReadProvenance, StorageError> {
    let mut prov = empty_provenance(parquet_root, files)?;
    if events.is_empty() {
        return Ok(prov);
    }
    let mut counts: BTreeMap<ProviderId, u64> = BTreeMap::new();
    let mut min_ts: Option<Timestamp> = None;
    let mut max_ts: Option<Timestamp> = None;
    for ev in events {
        *counts.entry(ev.source_provider.clone()).or_insert(0) += 1;
        min_ts = Some(min_ts.map_or(ev.known_at, |m| m.min(ev.known_at)));
        max_ts = Some(max_ts.map_or(ev.known_at, |m| m.max(ev.known_at)));
    }
    prov.providers = counts.into_iter().collect();
    prov.known_at_min = min_ts;
    prov.known_at_max = max_ts;
    Ok(prov)
}

impl AnalyticalReader {
    /// Opens an in-memory DuckDB reader pool locked down to `paths.parquet_root`.
    /// Never touches `paths.duckdb_path` and never creates files or directories.
    ///
    /// # Errors
    /// [`StorageError::InvalidInput`] for zero limits or `pool_size` outside `1..=8`,
    /// or [`StorageError::DuckDb`] if DuckDB initialization fails.
    pub async fn open(
        paths: &ReadOnlyStoragePaths,
        cfg: ReaderConfig,
    ) -> Result<Self, StorageError> {
        if cfg.memory_limit_mb == 0 || cfg.threads == 0 || !(1..=8).contains(&cfg.pool_size) {
            return Err(StorageError::InvalidInput(
                "reader memory_limit_mb, threads must be positive and pool_size in 1..=8",
            ));
        }
        let parquet_root = paths.parquet_root.clone();
        let root_for_open = parquet_root.clone();
        let memory_limit_bytes = u64::from(cfg.memory_limit_mb) * 1_000_000;
        let runtime = tokio::runtime::Handle::current();
        let (pool, interrupts) = tokio::task::spawn_blocking(move || {
            let conns = open_locked_in_memory(&root_for_open, cfg)?;
            let mut wrapped = Vec::with_capacity(conns.len());
            let mut handles = Vec::with_capacity(conns.len());
            for conn in conns {
                handles.push(conn.interrupt_handle());
                wrapped.push(Connection::from_open(conn, runtime.clone()));
            }
            Ok::<_, StorageError>((wrapped, handles))
        })
        .await??;
        Ok(Self {
            pool: Arc::new(pool),
            interrupts: Arc::new(interrupts),
            next: Arc::new(AtomicUsize::new(0)),
            parquet_root,
            memory_limit_bytes,
        })
    }

    fn slot(&self) -> &Connection<duckdb::Connection> {
        let idx = self.next.fetch_add(1, Ordering::Relaxed) % self.pool.len();
        &self.pool[idx]
    }

    /// Best effort: interrupts every running query on the pool. An interrupted query
    /// returns [`StorageError::DuckDb`].
    pub fn interrupt(&self) {
        for handle in self.interrupts.iter() {
            handle.interrupt();
        }
    }

    /// Verifies that DuckDB reports the configured `memory_limit_mb` ceiling.
    ///
    /// # Errors
    /// [`StorageError::MemoryLimit`] if DuckDB reports a different limit.
    pub async fn effective_memory_limit_bytes(&self) -> Result<u64, StorageError> {
        let bytes = self.memory_limit_bytes;
        self.slot()
            .run(move |db| {
                let (actual, expected): (String, String) = db.query_row(
                    "SELECT current_setting('memory_limit'), format_bytes(?::BIGINT)",
                    [bytes],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                if actual != expected {
                    return Err(StorageError::MemoryLimit(actual));
                }
                Ok(bytes)
            })
            .await
    }

    /// Returns `true` when DuckDB reports `lock_configuration = true` and
    /// `enable_external_access = false`.
    ///
    /// # Errors
    /// [`StorageError::DuckDb`] if the settings query fails.
    pub async fn is_configuration_locked(&self) -> Result<bool, StorageError> {
        self.slot()
            .run(|db| {
                let (locked, ext): (bool, bool) = db.query_row(
                    "SELECT current_setting('lock_configuration')::BOOLEAN,
                            current_setting('enable_external_access')::BOOLEAN",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                Ok(locked && !ext)
            })
            .await
    }

    /// Queries raw OHLCV bars for `figi` in `start_ns..=end_ns` knowable at `as_of_ns`,
    /// returning the exact 6-column Arrow batch and its [`ReadProvenance`].
    ///
    /// # Errors
    /// [`StorageError`] on invalid range or scan failure (legacy files fail closed).
    pub async fn query_raw_ohlcv_arrow(
        &self,
        figi: &Figi,
        start_ns: i64,
        end_ns: i64,
        as_of_ns: i64,
    ) -> Result<(AnalyticalBatch, ReadProvenance), StorageError> {
        let root = self.parquet_root.clone();
        let figi = figi.clone();
        self.slot()
            .run(move |db| {
                let paths = query::ohlcv_file_paths(&root, &figi, start_ns, end_ns)?;
                let mut prov = empty_provenance(&root, &paths)?;
                if paths.is_empty() {
                    let batch = query::empty(Arc::new(sentinel_core::ohlcv_arrow_schema()))?;
                    return Ok((batch, prov));
                }
                let file_values = query::listed(paths);
                let is_single = file_values.len() == 1;
                let batch =
                    query::run_raw_ohlcv(db, file_values.clone(), start_ns, end_ns, as_of_ns)?;
                if batch.num_rows() > 0 {
                    let prov_sql = if is_single {
                        query::RAW_BARS_PROVENANCE_ONE_FILE
                    } else {
                        query::RAW_BARS_PROVENANCE_MANY_FILES
                    };
                    let mut stmt = db.prepare_cached(prov_sql)?;
                    let rows = stmt
                        .query_map(
                            params![Value::List(file_values), start_ns, end_ns, as_of_ns],
                            |row| {
                                Ok((
                                    row.get::<_, String>(0)?,
                                    row.get::<_, i64>(1)?,
                                    row.get::<_, i64>(2)?,
                                    row.get::<_, i64>(3)?,
                                ))
                            },
                        )?
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut providers = Vec::with_capacity(rows.len());
                    let mut min_ns: Option<i64> = None;
                    let mut max_ns: Option<i64> = None;
                    for (pid, count, kmin, kmax) in rows {
                        let pid = ProviderId::new(pid)?;
                        let count = u64::try_from(count)
                            .map_err(|_| StorageError::InvalidData("negative row count"))?;
                        providers.push((pid, count));
                        min_ns = Some(min_ns.map_or(kmin, |m| m.min(kmin)));
                        max_ns = Some(max_ns.map_or(kmax, |m| m.max(kmax)));
                    }
                    providers.sort_by(|a, b| a.0.cmp(&b.0));
                    prov.providers = providers;
                    prov.known_at_min = min_ns.map(query::timestamp_from_ns).transpose()?;
                    prov.known_at_max = max_ns.map(query::timestamp_from_ns).transpose()?;
                }
                Ok((batch, prov))
            })
            .await
    }

    /// Queries bitemporal macro series via the canonical `pit_guard::SELECTION` predicate,
    /// returning the Arrow batch and its [`ReadProvenance`].
    ///
    /// # Errors
    /// [`StorageError`] on scan or conversion failure.
    pub async fn query_macro_pit_arrow(
        &self,
        q: &PointInTimeQuery,
    ) -> Result<(AnalyticalBatch, ReadProvenance), StorageError> {
        let root = self.parquet_root.clone();
        let q = q.clone();
        self.slot()
            .run(move |db| {
                let paths = query::macro_file_paths(&root, &q)?;
                if paths.is_empty() {
                    let batch = query::empty(Arc::new(sentinel_core::macro_pit_arrow_schema()))?;
                    let prov = empty_provenance(&root, &paths)?;
                    return Ok((batch, prov));
                }
                let file_values = query::listed(paths.clone());
                let batch = query::run_macro_pit(db, file_values, &q)?;
                let prov = macro_provenance(&root, &paths, &batch)?;
                Ok((batch, prov))
            })
            .await
    }

    /// Queries dated corporate actions for `figi` knowable at `as_of` (`known_at <= as_of`
    /// in SQL), optionally bounded by `[ex_start, ex_end]`, ordered by `(ex_date, kind)`
    /// (SA-2).
    ///
    /// # Errors
    /// [`StorageError::InvalidInput`] on inverted date range, or scan/parse error.
    pub async fn query_corporate_actions(
        &self,
        figi: &Figi,
        as_of: Timestamp,
        ex_start: Option<Date>,
        ex_end: Option<Date>,
    ) -> Result<(Vec<CorporateActionEvent>, ReadProvenance), StorageError> {
        if let (Some(from), Some(to)) = (ex_start, ex_end) {
            if from > to {
                return Err(StorageError::InvalidInput(
                    "inverted corporate actions ex_date range",
                ));
            }
        }
        let root = self.parquet_root.clone();
        let figi = figi.clone();
        self.slot()
            .run(move |db| {
                let paths = query::action_file_paths(&root, ex_start, ex_end)?;
                if paths.is_empty() {
                    return Ok((Vec::new(), empty_provenance(&root, &paths)?));
                }
                let file_values = query::listed(paths.clone());
                let values = [
                    Value::List(file_values),
                    Value::Text(figi.as_str().to_owned()),
                    Value::HugeInt(as_of.as_nanosecond()),
                    Value::Int(pit_guard::epoch_day(ex_start.unwrap_or(Date::MIN))),
                    Value::Int(pit_guard::epoch_day(ex_end.unwrap_or(Date::MAX))),
                ];
                let mut stmt = db.prepare_cached(CORPORATE_ACTIONS_SQL)?;
                let raw_rows = stmt
                    .query_map(params_from_iter(values), |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i32>(2)?,
                            row.get::<_, Option<i32>>(3)?,
                            row.get::<_, Option<i32>>(4)?,
                            row.get::<_, i64>(5)?,
                            row.get::<_, f64>(6)?,
                            row.get::<_, f64>(7)?,
                            row.get::<_, Option<f64>>(8)?,
                            row.get::<_, String>(9)?,
                            row.get::<_, String>(10)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut events = Vec::with_capacity(raw_rows.len());
                for (
                    figi_str,
                    kind_str,
                    ex_day,
                    rec_day,
                    pay_day,
                    known_ns,
                    ratio_numerator,
                    ratio_denominator,
                    cash_amount,
                    currency_str,
                    provider_str,
                ) in raw_rows
                {
                    events.push(CorporateActionEvent {
                        figi: Figi::parse(&figi_str)?,
                        kind: parse_action_kind(&kind_str)?,
                        ex_date: query::date_from_epoch_day(ex_day)?,
                        record_date: rec_day.map(query::date_from_epoch_day).transpose()?,
                        pay_date: pay_day.map(query::date_from_epoch_day).transpose()?,
                        known_at: query::timestamp_from_ns(known_ns)?,
                        ratio_numerator,
                        ratio_denominator,
                        cash_amount,
                        currency: CurrencyCode::parse(&currency_str)?,
                        source_provider: ProviderId::new(provider_str)?,
                    });
                }
                let prov = actions_provenance(&root, &paths, &events)?;
                Ok((events, prov))
            })
            .await
    }

    /// Lists aggregate catalog entries for `kind` knowable at `as_of` (`known_at <= as_of`
    /// in SQL for bitemporal/dated datasets; no filesystem paths emitted) (SA-6).
    ///
    /// # Errors
    /// [`StorageError`] on scan or conversion failure.
    pub async fn catalog_entries(
        &self,
        kind: CatalogKind,
        as_of: Timestamp,
    ) -> Result<Vec<CatalogEntry>, StorageError> {
        let root = self.parquet_root.clone();
        self.slot()
            .run(move |db| {
                let dataset = match kind {
                    CatalogKind::MacroSeries => partitions::MACRO,
                    CatalogKind::OhlcvInstrument => partitions::OHLCV,
                    CatalogKind::CorporateActions => partitions::ACTIONS,
                    CatalogKind::KpiEntity => partitions::KPIS,
                };
                let paths = query::all_dataset_paths(&root, dataset)?;
                if paths.is_empty() {
                    return Ok(Vec::new());
                }
                let fingerprint = query::dataset_fingerprint(&root, &paths);
                let file_values = query::listed(paths);
                match kind {
                    CatalogKind::MacroSeries => {
                        let mut stmt = db.prepare_cached(CATALOG_MACRO_SQL)?;
                        let rows = stmt
                            .query_map(
                                params![
                                    Value::List(file_values),
                                    Value::HugeInt(as_of.as_nanosecond())
                                ],
                                |row| {
                                    Ok((
                                        row.get::<_, String>(0)?,
                                        row.get::<_, i32>(1)?,
                                        row.get::<_, i32>(2)?,
                                        row.get::<_, i64>(3)?,
                                        row.get::<_, i64>(4)?,
                                        row.get::<_, i64>(5)?,
                                        row.get::<_, String>(6)?,
                                    ))
                                },
                            )?
                            .collect::<Result<Vec<_>, _>>()?;
                        let mut out = Vec::with_capacity(rows.len());
                        for (id, dmin, dmax, kmin, kmax, count, provs) in rows {
                            out.push(CatalogEntry {
                                kind,
                                id,
                                provider_ids: parse_provider_list(&provs)?,
                                observation_min: Some(
                                    query::date_from_epoch_day(dmin)?.to_string(),
                                ),
                                observation_max: Some(
                                    query::date_from_epoch_day(dmax)?.to_string(),
                                ),
                                known_at_min: Some(query::timestamp_from_ns(kmin)?),
                                known_at_max: Some(query::timestamp_from_ns(kmax)?),
                                rows: u64::try_from(count).map_err(|_| {
                                    StorageError::InvalidData("negative catalog row count")
                                })?,
                                pit_vintages: true,
                                dataset_fingerprint: fingerprint,
                            });
                        }
                        Ok(out)
                    }
                    CatalogKind::OhlcvInstrument => {
                        let mut stmt = db.prepare_cached(CATALOG_OHLCV_SQL)?;
                        let rows = stmt
                            .query_map(
                                params![
                                    Value::List(file_values),
                                    Value::HugeInt(as_of.as_nanosecond())
                                ],
                                |row| {
                                    Ok((
                                        row.get::<_, String>(0)?,
                                        row.get::<_, i64>(1)?,
                                        row.get::<_, i64>(2)?,
                                        row.get::<_, i64>(3)?,
                                        row.get::<_, i64>(4)?,
                                        row.get::<_, i64>(5)?,
                                        row.get::<_, String>(6)?,
                                    ))
                                },
                            )?
                            .collect::<Result<Vec<_>, _>>()?;
                        let mut out = Vec::with_capacity(rows.len());
                        for (id, tmin, tmax, kmin, kmax, count, provs) in rows {
                            out.push(CatalogEntry {
                                kind,
                                id,
                                provider_ids: parse_provider_list(&provs)?,
                                observation_min: Some(query::timestamp_from_ns(tmin)?.to_string()),
                                observation_max: Some(query::timestamp_from_ns(tmax)?.to_string()),
                                known_at_min: Some(query::timestamp_from_ns(kmin)?),
                                known_at_max: Some(query::timestamp_from_ns(kmax)?),
                                rows: u64::try_from(count).map_err(|_| {
                                    StorageError::InvalidData("negative catalog row count")
                                })?,
                                pit_vintages: false,
                                dataset_fingerprint: fingerprint,
                            });
                        }
                        Ok(out)
                    }
                    CatalogKind::CorporateActions => {
                        let mut stmt = db.prepare_cached(CATALOG_ACTIONS_SQL)?;
                        let rows = stmt
                            .query_map(
                                params![
                                    Value::List(file_values),
                                    Value::HugeInt(as_of.as_nanosecond())
                                ],
                                |row| {
                                    Ok((
                                        row.get::<_, String>(0)?,
                                        row.get::<_, i32>(1)?,
                                        row.get::<_, i32>(2)?,
                                        row.get::<_, i64>(3)?,
                                        row.get::<_, i64>(4)?,
                                        row.get::<_, i64>(5)?,
                                        row.get::<_, String>(6)?,
                                    ))
                                },
                            )?
                            .collect::<Result<Vec<_>, _>>()?;
                        let mut out = Vec::with_capacity(rows.len());
                        for (id, dmin, dmax, kmin, kmax, count, provs) in rows {
                            out.push(CatalogEntry {
                                kind,
                                id,
                                provider_ids: parse_provider_list(&provs)?,
                                observation_min: Some(
                                    query::date_from_epoch_day(dmin)?.to_string(),
                                ),
                                observation_max: Some(
                                    query::date_from_epoch_day(dmax)?.to_string(),
                                ),
                                known_at_min: Some(query::timestamp_from_ns(kmin)?),
                                known_at_max: Some(query::timestamp_from_ns(kmax)?),
                                rows: u64::try_from(count).map_err(|_| {
                                    StorageError::InvalidData("negative catalog row count")
                                })?,
                                pit_vintages: false,
                                dataset_fingerprint: fingerprint,
                            });
                        }
                        Ok(out)
                    }
                    CatalogKind::KpiEntity => {
                        let mut stmt = db.prepare_cached(CATALOG_KPI_SQL)?;
                        let rows = stmt
                            .query_map(params![Value::List(file_values)], |row| {
                                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                            })?
                            .collect::<Result<Vec<_>, _>>()?;
                        let mut out = Vec::with_capacity(rows.len());
                        for (id, count) in rows {
                            out.push(CatalogEntry {
                                kind,
                                id,
                                provider_ids: Vec::new(),
                                observation_min: None,
                                observation_max: None,
                                known_at_min: None,
                                known_at_max: None,
                                rows: u64::try_from(count).map_err(|_| {
                                    StorageError::InvalidData("negative catalog row count")
                                })?,
                                pit_vintages: false,
                                dataset_fingerprint: fingerprint,
                            });
                        }
                        Ok(out)
                    }
                }
            })
            .await
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn locked_connection_refuses_re_enabling_external_access() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ReadOnlyStoragePaths {
            duckdb_path: dir.path().join("analytical.duckdb"),
            parquet_root: dir.path().join("parquet"),
        };
        let reader = AnalyticalReader::open(&paths, ReaderConfig::default())
            .await
            .unwrap();
        assert!(reader.is_configuration_locked().await.unwrap());
        let err = reader
            .slot()
            .run(|db| {
                db.execute_batch("SET enable_external_access = true;")?;
                Ok(())
            })
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::DuckDb(_)), "{err}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn files_outside_the_parquet_root_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("parquet");
        std::fs::create_dir_all(&root).unwrap();
        let outside = dir.path().join("outside.csv");
        std::fs::write(&outside, "a\n1\n").unwrap();
        let paths = ReadOnlyStoragePaths {
            duckdb_path: dir.path().join("analytical.duckdb"),
            parquet_root: root,
        };
        let reader = AnalyticalReader::open(&paths, ReaderConfig::default())
            .await
            .unwrap();
        let target = outside.to_str().unwrap().replace('\\', "/");
        let err = reader
            .slot()
            .run(move |db| {
                let n: i64 = db.query_row(
                    &format!("SELECT count(*) FROM read_csv('{target}')"),
                    [],
                    |r| r.get(0),
                )?;
                Ok(n)
            })
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::DuckDb(_)), "{err}");
        let err = reader
            .slot()
            .run(|db| {
                db.execute_batch("COPY (SELECT 1) TO 'x.csv';")?;
                Ok(())
            })
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::DuckDb(_)), "{err}");
    }

    #[test]
    fn fingerprint_is_order_independent_and_relative() {
        let root = Path::new("/tmp/sentinel/parquet");
        let a = "/tmp/sentinel/parquet/raw_ohlcv/asset_class=eq/region=US/year=2026/a.parquet"
            .to_owned();
        let b = "/tmp/sentinel/parquet/raw_ohlcv/asset_class=eq/region=US/year=2026/b.parquet"
            .to_owned();
        let fp1 = query::dataset_fingerprint(root, &[a.clone(), b.clone()]);
        let fp2 = query::dataset_fingerprint(root, &[b, a.clone()]);
        assert_eq!(fp1, fp2);
        let fp3 = query::dataset_fingerprint(root, &[a]);
        assert_ne!(fp1, fp3);
    }
}
