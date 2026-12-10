//! Storage health and the binary Arrow analytical commands (SPEC-0006 §4.4; Rules S3, D3,
//! D4). Results travel as Arrow IPC stream bytes in a `tauri::ipc::Response`, never JSON.
//! `fetch_dataset_arrow` serves the live C1 datasets of vertical slice 2 (`ref.profile`,
//! `ref.snapshot`, `fa.statements`) from the host-written fundamentals datasets. Vertical
//! slice 3 adds the macro reads (`fetch_macro_vintages_arrow`, `fetch_macro_monitor_arrow`,
//! `fetch_econ_calendar_arrow`, each with a mandatory `asOfUtc`) and `macro_catalog`.

use std::sync::Arc;

use arrow_array::{
    Array, ArrayRef, BooleanArray, Date32Array, Float64Array, Int32Array, ListArray, RecordBatch,
    StringArray, TimestampNanosecondArray, UInt32Array, UInt8Array,
};
use arrow_schema::{DataType, Field, Schema};
use jiff::civil::{Date, DateTime};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Response;
use tauri::State;

use sentinel_core::econ_calendar::{
    display_state, econ_calendar_arrow_schema, CalendarKnownAtBasis, CalendarScope,
    CancellationEvidence, ChangeKind, DisplayState, KeyStrength, PublicationEvidence,
    ReferencePeriod, ReleaseEventContent, ReleaseEventKey, ReleaseEventVersion, ReleaseKind,
    ReleaseObservationLink, ReleaseStatus, SchedulePrecision, ScheduledFor, TzName,
};
use sentinel_core::fundamentals::{
    build_kpis, build_metrics, build_statement, list_filings, snapshot_fields, Freq,
    FundamentalsError, IssuerId, MetricSet, Statement,
};
use sentinel_core::macro_catalog::{
    catalog_for, focus_annual_series, CalendarLink, ChartTransform, MacroFrequency, MacroRegion,
    MacroSource, FOCUS_ANNUAL_INDICATORS, FOCUS_REFERENCE_YEARS, MACRO_CATALOG,
};
use sentinel_core::returns::{return_stats, stat_batch};
use sentinel_core::{
    is_personal_use_provider_id, ohlcv_arrow_schema, AnalyticalBatch, Figi, MacroObservation,
    PointInTimeQuery, PriceAdjustmentMode, ProviderId, SeriesId, VintageId,
    PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY,
};
use sentinel_storage::export_batch_to_arrow_ipc;

use crate::arrow_ipc::{encode_stream, schema_only_stream};
use crate::datahub::clock::to_ns;
use crate::ipc_error::IpcError;
use crate::state::{AppState, StorageHandles};

const MAX_TIMESTAMP_LEN: usize = 64;

/// Storage readiness (no filesystem paths, Rule S5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StorageHealthDto {
    pub analytical_ready: bool,
    pub state_ready: bool,
    pub vault_unlocked: bool,
    pub duckdb_memory_limit_mb: Option<u32>,
}

/// Price adjustment mode on the wire (`"Raw"`, `"SplitAdjusted"`, `"TotalReturn"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum PriceAdjustmentModeDto {
    Raw,
    SplitAdjusted,
    TotalReturn,
}

impl From<PriceAdjustmentModeDto> for PriceAdjustmentMode {
    fn from(mode: PriceAdjustmentModeDto) -> Self {
        match mode {
            PriceAdjustmentModeDto::Raw => Self::Raw,
            PriceAdjustmentModeDto::SplitAdjusted => Self::SplitAdjusted,
            PriceAdjustmentModeDto::TotalReturn => Self::TotalReturn,
        }
    }
}

/// Arguments of `fetch_ohlcv_arrow` (the A2 `'ohlcv'` query; ns bounds as decimal strings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OhlcvArrowArgs {
    pub figi: String,
    pub start_ns: String,
    pub end_ns: String,
    pub mode: PriceAdjustmentModeDto,
    pub as_of_utc: String,
    /// C2 bar interval (`1d` default; `1m` | `5m` | `15m` are served by the host, display-only).
    #[serde(default)]
    pub interval: Option<String>,
    /// Intraday only: the listing ticker the host verifies against `figi` (D1).
    #[serde(default)]
    pub ticker: Option<String>,
    /// Intraday only: the listing exchange token (`B3`, `US`, …).
    #[serde(default)]
    pub exchange: Option<String>,
}

/// Arguments of `fetch_macro_pit_arrow` (the A2 `'macro_pit'` query).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroPitArrowArgs {
    pub series_id: String,
    pub as_of_utc: String,
    pub include_preliminary: bool,
    /// Optional first observation date (`YYYY-MM-DD`); prunes partitions by year.
    #[serde(default)]
    pub start_date: Option<String>,
}

/// Parses `^-?[0-9]{1,19}$` into an `i64`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for any other shape or an out-of-range value.
pub fn parse_ns(field: &str, value: &str) -> Result<i64, IpcError> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || digits.len() > 19 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(IpcError::invalid_argument(
            field,
            "must match ^-?[0-9]{1,19}$",
        ));
    }
    value
        .parse::<i64>()
        .map_err(|_| IpcError::invalid_argument(field, "out of the i64 range"))
}

/// Parses an RFC 3339 instant (with `Z` or an explicit offset).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] when empty, too long or not RFC 3339 with an offset.
pub fn parse_as_of(field: &str, value: &str) -> Result<jiff::Timestamp, IpcError> {
    if value.is_empty() || value.len() > MAX_TIMESTAMP_LEN {
        return Err(IpcError::invalid_argument(
            field,
            "required RFC 3339 timestamp",
        ));
    }
    value
        .parse::<jiff::Timestamp>()
        .map_err(|_| IpcError::invalid_argument(field, "must be RFC 3339 with Z or an offset"))
}

/// Arrow IPC stream of raw OHLCV bars for `args` that were complete at `asOfUtc`
/// (`known_at_ns <= asOfUtc`, Rule D3; SPEC-0006 A3). `startNs`/`endNs` bound the bar label.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for malformed inputs, [`IpcError::AdjustmentUnavailable`]
/// for adjusted modes (no corporate-action reader in storage yet), [`IpcError::NotReady`]
/// before storage is open, [`IpcError::Storage`] on a read failure.
pub async fn ohlcv_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &OhlcvArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let figi = Figi::parse(&args.figi)
        .map_err(|_| IpcError::invalid_argument("figi", "not a valid FIGI"))?;
    let start = parse_ns("startNs", &args.start_ns)?;
    let end = parse_ns("endNs", &args.end_ns)?;
    if start > end {
        return Err(IpcError::invalid_argument(
            "startNs",
            "must not exceed endNs",
        ));
    }
    let as_of_ns = to_ns(parse_as_of("asOfUtc", &args.as_of_utc)?);
    if args.mode != PriceAdjustmentModeDto::Raw {
        // Needs `AnalyticalStore::query_corporate_actions` (storage amendment request).
        return Err(IpcError::AdjustmentUnavailable);
    }
    let storage = storage?;
    if as_of_ns < start {
        return schema_only_stream(&ohlcv_arrow_schema())
            .map_err(|_| IpcError::internal("arrow_encode"));
    }
    // A bar's label precedes its knowable instant, so `as_of` also bounds the label range.
    let end = end.min(as_of_ns);
    let batch = storage
        .analytical
        .query_raw_ohlcv_arrow(&figi, start, end, as_of_ns)
        .await?;
    if batch.num_rows() == 0 {
        return Ok(export_batch_to_arrow_ipc(&batch).await?);
    }
    // D5: bars served by a personal-use source carry a schema label the widgets show.
    let sources = storage
        .analytical
        .query_raw_ohlcv_sources(&figi, start, end, as_of_ns)
        .await?;
    let batch = if sources.iter().any(|p| is_personal_use_provider_id(p)) {
        label_personal_use(&batch)?
    } else {
        batch
    };
    Ok(export_batch_to_arrow_ipc(&batch).await?)
}

/// `batch` with the personal-use schema label (same columns, same rows).
fn label_personal_use(batch: &AnalyticalBatch) -> Result<AnalyticalBatch, IpcError> {
    let rb = batch.record_batch();
    let schema = rb.schema().as_ref().clone().with_metadata(
        [(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        )]
        .into_iter()
        .collect::<std::collections::HashMap<String, String>>(),
    );
    rb.clone()
        .with_schema(Arc::new(schema))
        .map(AnalyticalBatch::new)
        .map_err(|_| IpcError::internal("arrow_encode"))
}

/// Arrow IPC stream of a point-in-time macro series (`asOfUtc` is mandatory, Rule D3).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a malformed series id or a missing / malformed
/// `asOfUtc`, [`IpcError::NotReady`] before storage is open, [`IpcError::Storage`] on a
/// read failure.
pub async fn macro_pit_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &MacroPitArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let series_id = SeriesId::new(args.series_id.as_str())
        .map_err(|_| IpcError::invalid_argument("seriesId", "not a valid series id"))?;
    let as_of_date = parse_as_of("asOfUtc", &args.as_of_utc)?;
    let start_observation = opt_date("startDate", args.start_date.as_deref())?;
    let storage = storage?;
    let query = PointInTimeQuery {
        series_id,
        as_of_date,
        start_observation,
        end_observation: None,
        include_preliminary: args.include_preliminary,
    };
    let batch = storage.analytical.query_macro_pit_arrow(&query).await?;
    Ok(export_batch_to_arrow_ipc(&batch).await?)
}

/// Raw OHLCV as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`ohlcv_arrow_bytes`].
#[tauri::command]
pub async fn fetch_ohlcv_arrow(
    state: State<'_, AppState>,
    args: OhlcvArrowArgs,
) -> Result<Response, IpcError> {
    // SPEC-0011 C2 Amendment: intraday intervals come from the host (display-only bars).
    if crate::commands::rates::is_intraday(&args) {
        return crate::commands::rates::intraday_arrow_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    ohlcv_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

/// Point-in-time macro series as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`macro_pit_arrow_bytes`].
#[tauri::command]
pub async fn fetch_macro_pit_arrow(
    state: State<'_, AppState>,
    args: MacroPitArrowArgs,
) -> Result<Response, IpcError> {
    macro_pit_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

// ------------------------------------------------------------- fetch_dataset_arrow

/// `ref.profile` (SPEC-0011 §4.8.4) served live from the issuer link and profile.
pub const DATASET_REF_PROFILE: &str = "ref.profile";
/// `ref.snapshot` served live from the issuer facts (`shares_out`, `revenue_ttm`, …).
pub const DATASET_REF_SNAPSHOT: &str = "ref.snapshot";
/// `fa.statements` (vertical slice 2): one statement table, params `statement`, `freq`.
pub const DATASET_FA_STATEMENTS: &str = "fa.statements";
/// `cf.filings` (`CF`, equities batch H): the stored publications, newest first.
pub const DATASET_CF_FILINGS: &str = "cf.filings";
/// `cf.view` (`CF`): the cash-flow view, params `freq`, `periods`.
pub const DATASET_CF_VIEW: &str = "cf.view";
/// `ra.ratios` (`RA`): ratio analysis over time, params `freq`, `periods`.
pub const DATASET_RA_RATIOS: &str = "ra.ratios";
/// `kpi.summary` (`KPI`): the key-metrics summary.
pub const DATASET_KPI_SUMMARY: &str = "kpi.summary";
/// `stat.returns` (`STAT`): return statistics of the stored daily closes.
pub const DATASET_STAT_RETURNS: &str = "stat.returns";
/// The datasets `fetch_dataset_arrow` serves; every other id answers `NotReady`.
pub const SERVED_DATASETS: [&str; 8] = [
    DATASET_REF_PROFILE,
    DATASET_REF_SNAPSHOT,
    DATASET_FA_STATEMENTS,
    DATASET_CF_FILINGS,
    DATASET_CF_VIEW,
    DATASET_RA_RATIOS,
    DATASET_KPI_SUMMARY,
    DATASET_STAT_RETURNS,
];
/// Default columns of `fa.statements` per frequency (brief §1: 5 fiscal years or 8 quarters).
const ANNUAL_PERIODS: usize = 5;
const QUARTERLY_PERIODS: usize = 8;
/// Largest explicit `periods` request; `all` is unbounded (a statement holds ≤ ~40 lines).
const MAX_PERIODS: usize = 200;

/// Arguments of `fetch_dataset_arrow` (the A2 `'dataset'` query). `asOfUtc` is
/// mandatory (Rule D3); it is an `Option` only so a missing value is a typed refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatasetArrowArgs {
    pub dataset: String,
    pub key: String,
    #[serde(default)]
    pub params: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub as_of_utc: Option<String>,
}

/// The stored FIGI → issuer link a dataset is served through.
struct Link {
    issuer: IssuerId,
    exchange_token: String,
    mic: Option<String>,
    share_class: Option<String>,
}

fn text_col<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a StringArray, IpcError> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<StringArray>())
        .ok_or_else(|| IpcError::internal("fundamentals_schema"))
}

fn opt_text(array: &StringArray, row: usize) -> Option<String> {
    (!array.is_null(row)).then(|| array.value(row).to_owned())
}

fn not_synced() -> IpcError {
    IpcError::NotReady {
        component: "fundamentals".to_owned(),
    }
}

fn read_link(batch: &RecordBatch) -> Result<Option<Link>, IpcError> {
    if batch.num_rows() == 0 {
        return Ok(None);
    }
    let (scheme, id) = (
        text_col(batch, "issuer_scheme")?,
        text_col(batch, "issuer_id")?,
    );
    let issuer = IssuerId::parse(scheme.value(0), id.value(0))
        .map_err(|_| IpcError::internal("issuer_link"))?;
    Ok(Some(Link {
        issuer,
        exchange_token: text_col(batch, "exchange_token")?.value(0).to_owned(),
        mic: opt_text(text_col(batch, "mic")?, 0),
        share_class: opt_text(text_col(batch, "share_class")?, 0),
    }))
}

/// Listing currency and MIC from the link's exchange token (route market).
fn market_of(link: &Link) -> (Option<&'static str>, Option<String>) {
    match link.exchange_token.as_str() {
        "US" | "XNYS" | "XNAS" | "ARCX" => (Some("USD"), link.mic.clone()),
        "B3" | "BVMF" | "BZ" => (
            Some("BRL"),
            Some(link.mic.clone().unwrap_or_else(|| "BVMF".to_owned())),
        ),
        _ => (None, link.mic.clone()),
    }
}

fn utc_text(ns: i64) -> Result<String, IpcError> {
    jiff::Timestamp::from_nanosecond(i128::from(ns))
        .map(|t| t.to_string())
        .map_err(|_| IpcError::internal("known_at"))
}

/// The `ref.profile` row (SPEC-0011 §4.8.4 columns in order), plus two trailing
/// slice-2 columns, `sector` (SEC SIC description / CVM sector) and `sic`, which the
/// desktop decoder reads by name. Unknown fields are null.
fn profile_batch(figi: &Figi, link: &Link, profile: &RecordBatch) -> Result<RecordBatch, IpcError> {
    let one = |v: Option<&str>| -> ArrayRef { Arc::new(StringArray::from(vec![v])) };
    let (currency, mic) = market_of(link);
    let known = profile
        .column_by_name("known_at")
        .and_then(|c| c.as_any().downcast_ref::<TimestampNanosecondArray>())
        .ok_or_else(|| IpcError::internal("fundamentals_schema"))?;
    let month = profile
        .column_by_name("fiscal_year_end_month")
        .and_then(|c| c.as_any().downcast_ref::<Int32Array>())
        .ok_or_else(|| IpcError::internal("fundamentals_schema"))?;
    let month = (!month.is_null(0))
        .then(|| u8::try_from(month.value(0)).ok())
        .flatten();
    let name = text_col(profile, "name")?.value(0).to_owned();
    let website = opt_text(text_col(profile, "website")?, 0);
    let address = opt_text(text_col(profile, "address")?, 0);
    let sector = opt_text(text_col(profile, "sector")?, 0);
    let sic = opt_text(text_col(profile, "sic")?, 0);
    let source = text_col(profile, "source")?.value(0).to_owned();
    let (cik, cnpj) = match &link.issuer {
        IssuerId::SecCik(cik) => (Some(cik.as_str()), None),
        IssuerId::Cnpj(cnpj) => (None, Some(cnpj.as_str())),
        _ => (None, None),
    };
    let utf8 = |n: &str, nullable: bool| Field::new(n, DataType::Utf8, nullable);
    let schema = Schema::new(vec![
        utf8("figi", false),
        utf8("name", false),
        utf8("asset_class", false),
        utf8("exchange_mic", true),
        utf8("currency", true),
        utf8("website", true),
        utf8("address", true),
        utf8("ceo", true),
        utf8("description", true),
        Field::new("employees", DataType::UInt32, true),
        Field::new("fiscal_year_end_month", DataType::UInt8, true),
        utf8("isin", true),
        utf8("lei", true),
        Field::new("lei_parent_reported", DataType::Boolean, true),
        utf8("cik", true),
        utf8("cnpj", true),
        utf8("opendata_id", true),
        utf8("source", false),
        utf8("known_at_utc", false),
        utf8("sector", true),
        utf8("sic", true),
    ]);
    let columns: Vec<ArrayRef> = vec![
        one(Some(figi.as_str())),
        one(Some(&name)),
        one(Some("EQ")),
        one(mic.as_deref()),
        one(currency),
        one(website.as_deref()),
        one(address.as_deref()),
        one(None),
        one(None),
        Arc::new(UInt32Array::from(vec![None::<u32>])),
        Arc::new(UInt8Array::from(vec![month])),
        one(None),
        one(None),
        Arc::new(BooleanArray::from(vec![None::<bool>])),
        one(cik),
        one(cnpj),
        one(None),
        one(Some(&source)),
        one(Some(&utc_text(known.value(0))?)),
        one(sector.as_deref()),
        one(sic.as_deref()),
    ];
    RecordBatch::try_new(Arc::new(schema), columns).map_err(|_| IpcError::internal("arrow_encode"))
}

/// `params.periods`: absent = the frequency's default, `all` = every stored period, or a count.
fn periods_param(
    params: &std::collections::BTreeMap<String, String>,
    freq: Freq,
) -> Result<usize, IpcError> {
    match params.get("periods").map(String::as_str) {
        None => Ok(match freq {
            Freq::Annual => ANNUAL_PERIODS,
            Freq::Quarterly => QUARTERLY_PERIODS,
        }),
        Some("all") => Ok(usize::MAX),
        Some(n) => n
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_PERIODS).contains(n))
            .ok_or_else(|| IpcError::invalid_argument("periods", "must be all or a count")),
    }
}

fn statement_params(
    params: &std::collections::BTreeMap<String, String>,
) -> Result<(Statement, Freq, usize), IpcError> {
    let statement = match params.get("statement").map(String::as_str) {
        Some("income") => Statement::Income,
        Some("balance") => Statement::Balance,
        Some("cash_flow") => Statement::CashFlow,
        _ => {
            return Err(IpcError::invalid_argument(
                "statement",
                "must be income, balance or cash_flow",
            ))
        }
    };
    let freq = match params.get("freq").map(String::as_str) {
        Some("annual") => Freq::Annual,
        Some("quarterly") => Freq::Quarterly,
        _ => {
            return Err(IpcError::invalid_argument(
                "freq",
                "must be annual or quarterly",
            ))
        }
    };
    let periods = periods_param(params, freq)?;
    Ok((statement, freq, periods))
}

fn fundamentals_error(error: &FundamentalsError) -> IpcError {
    match error {
        FundamentalsError::UnsupportedLayout => {
            IpcError::invalid_argument("issuer", "UNSUPPORTED_LAYOUT")
        }
        _ => IpcError::internal("fundamentals"),
    }
}

/// `params.freq` of the metric tables (`annual` | `quarterly`) and its column count.
fn metric_params(
    params: &std::collections::BTreeMap<String, String>,
) -> Result<(Freq, usize), IpcError> {
    let freq = match params.get("freq").map(String::as_str) {
        Some("annual") | None => Freq::Annual,
        Some("quarterly") => Freq::Quarterly,
        _ => {
            return Err(IpcError::invalid_argument(
                "freq",
                "must be annual or quarterly",
            ))
        }
    };
    Ok((freq, periods_param(params, freq)?))
}

/// The listing's raw daily closes known at `as_of` (Rule D3), oldest first, and whether a
/// personal-use source served any of them.
async fn closes_at(
    storage: &StorageHandles,
    figi: &Figi,
    as_of: jiff::Timestamp,
) -> Result<(Vec<(Date, f64)>, bool), IpcError> {
    let as_of_ns = to_ns(as_of);
    let batch = storage
        .analytical
        .query_raw_ohlcv_arrow(figi, i64::MIN, as_of_ns, as_of_ns)
        .await?;
    let bars = batch
        .to_ohlcv_bars()
        .map_err(|_| IpcError::internal("ohlcv_schema"))?;
    if bars.is_empty() {
        return Ok((Vec::new(), false));
    }
    let closes = bars
        .iter()
        .filter_map(|b| {
            let t = jiff::Timestamp::from_nanosecond(i128::from(b.timestamp_ns)).ok()?;
            Some((t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date(), b.close))
        })
        .collect();
    let sources = storage
        .analytical
        .query_raw_ohlcv_sources(figi, i64::MIN, as_of_ns, as_of_ns)
        .await?;
    Ok((
        closes,
        sources.iter().any(|p| is_personal_use_provider_id(p)),
    ))
}

/// `batch` with the personal-use schema label when `personal` (D5).
fn labelled(batch: RecordBatch, personal: bool) -> Result<RecordBatch, IpcError> {
    if !personal {
        return Ok(batch);
    }
    let schema = batch.schema().as_ref().clone().with_metadata(
        [(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        )]
        .into_iter()
        .collect::<std::collections::HashMap<String, String>>(),
    );
    batch
        .with_schema(Arc::new(schema))
        .map_err(|_| IpcError::internal("arrow_encode"))
}

/// The stored filings of the listing `figi` known at `as_of`, as `EVT` rows (newest first,
/// at most 60). Empty when storage is not open, the listing was never synced or the read
/// fails: `EVT` then shows the host's events alone.
pub async fn filing_events(
    storage: Result<&StorageHandles, IpcError>,
    figi: &str,
    as_of: Option<&str>,
) -> Vec<serde_json::Map<String, serde_json::Value>> {
    let rows = async {
        let as_of = parse_as_of("asOfUtc", as_of.unwrap_or_default()).ok()?;
        let figi = Figi::parse(figi).ok()?;
        let storage = storage.ok()?;
        let link_batch = storage
            .analytical
            .query_issuer_link_arrow(&figi, as_of)
            .await
            .ok()?;
        let link = read_link(link_batch.record_batch()).ok()??;
        let facts = storage
            .analytical
            .query_fundamental_facts_arrow(&link.issuer, &[], as_of, false)
            .await
            .ok()?;
        let filings = list_filings(&link.issuer, facts.record_batch(), as_of).ok()?;
        Some(filing_rows(&filings))
    };
    rows.await.unwrap_or_default()
}

fn filing_rows(filings: &RecordBatch) -> Vec<serde_json::Map<String, serde_json::Value>> {
    use serde_json::json;
    let col = |n: &str| {
        filings
            .column_by_name(n)
            .and_then(|c| c.as_any().downcast_ref::<StringArray>())
    };
    let (Some(form), Some(source), Some(known), Some(label), Some(end), Some(vintage)) = (
        col("form"),
        col("source"),
        col("known_at_utc"),
        col("period_label"),
        col("period_end"),
        col("vintage_id"),
    ) else {
        return Vec::new();
    };
    (0..filings.num_rows().min(60))
        .filter_map(|i| {
            let known_at = known.value(i);
            let day = known_at.get(..10)?.to_owned();
            let period = (!label.is_null(i)).then(|| label.value(i).to_owned());
            let title = match &period {
                Some(p) => format!("{} filed ({p})", form.value(i)),
                None => format!("{} filed", form.value(i)),
            };
            let mut detail = format!("Publication {}", vintage.value(i));
            if !end.is_null(i) {
                detail.push_str(&format!(" · period end {}", end.value(i)));
            }
            match json!({
                "date": day,
                "kind": "filing",
                "title": title,
                "estimated": false,
                "source": source.value(i),
                "personal_use": false,
                "known_at": known_at,
                "detail": detail,
            }) {
                serde_json::Value::Object(m) => Some(m),
                _ => None,
            }
        })
        .collect()
}

async fn encode(batch: RecordBatch) -> Result<Vec<u8>, IpcError> {
    tokio::task::spawn_blocking(move || encode_stream(&batch))
        .await
        .map_err(|_| IpcError::internal("arrow_encode"))?
        .map_err(|_| IpcError::internal("arrow_encode"))
}

/// Arrow IPC stream of a served C1 dataset for `key` (a FIGI) at `asOfUtc` (Rule D3:
/// every read filters `known_at <= asOfUtc` before any latest-row selection).
///
/// - `ref.profile`: the issuer link and profile (`NotReady` until a fundamentals sync
///   stored them, so the demo fallback stays in place);
/// - `ref.snapshot`: `sentinel_core::fundamentals::snapshot_fields` over every stored
///   fact version (`latest_per_key = false`, the multi-class share check needs them);
/// - `fa.statements`: `build_statement` for `params.statement` (`income` | `balance` |
///   `cash_flow`) and `params.freq` (`annual`: 5 columns | `quarterly`: 8 by default;
///   optional `params.periods` = a count or `all`), values "as restated" at `asOfUtc`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a missing or malformed `asOfUtc`, a key that is not
/// a FIGI or bad params; `InvalidArgument { field: "issuer", reason:
/// "UNSUPPORTED_LAYOUT" }` for an issuer whose statements this slice does not map;
/// [`IpcError::NotReady`] for any other dataset, before storage is open, or before the
/// listing was synced; [`IpcError::Storage`] on a read failure.
pub async fn dataset_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    if !SERVED_DATASETS.contains(&args.dataset.as_str()) {
        return Err(IpcError::NotReady {
            component: "fetch_dataset_arrow".to_owned(),
        });
    }
    let figi = Figi::parse(&args.key)
        .map_err(|_| IpcError::invalid_argument("key", "not a valid FIGI"))?;
    let statement = if args.dataset == DATASET_FA_STATEMENTS {
        Some(statement_params(&args.params)?)
    } else {
        None
    };
    let metric = if args.dataset == DATASET_CF_VIEW || args.dataset == DATASET_RA_RATIOS {
        Some(metric_params(&args.params)?)
    } else {
        None
    };
    let storage = storage?;
    // STAT reads the stored closes only (any priced listing, no filings needed).
    if args.dataset == DATASET_STAT_RETURNS {
        let (closes, personal) = closes_at(storage, &figi, as_of).await?;
        if closes.is_empty() {
            return Err(IpcError::NotReady {
                component: "ohlcv".to_owned(),
            });
        }
        let (stats, splits) = return_stats(&closes);
        let batch = stat_batch(&stats, &splits).map_err(|_| IpcError::internal("arrow_encode"))?;
        return encode(labelled(batch, personal)?).await;
    }
    let link_batch = storage
        .analytical
        .query_issuer_link_arrow(&figi, as_of)
        .await?;
    let link = read_link(link_batch.record_batch())?.ok_or_else(not_synced)?;
    let batch = match (args.dataset.as_str(), statement) {
        (DATASET_REF_PROFILE, _) => {
            let profile = storage
                .analytical
                .query_company_profile_arrow(&link.issuer, as_of)
                .await?;
            if profile.record_batch().num_rows() == 0 {
                return Err(not_synced());
            }
            profile_batch(&figi, &link, profile.record_batch())?
        }
        (DATASET_REF_SNAPSHOT, _) => {
            let facts = storage
                .analytical
                .query_fundamental_facts_arrow(&link.issuer, &[], as_of, false)
                .await?;
            snapshot_fields(
                &figi,
                &link.issuer,
                facts.record_batch(),
                link.share_class.as_deref(),
                as_of,
            )
            .map_err(|e| fundamentals_error(&e))?
        }
        (DATASET_CF_FILINGS, _) => {
            let facts = storage
                .analytical
                .query_fundamental_facts_arrow(&link.issuer, &[], as_of, false)
                .await?;
            list_filings(&link.issuer, facts.record_batch(), as_of)
                .map_err(|e| fundamentals_error(&e))?
        }
        (DATASET_CF_VIEW | DATASET_RA_RATIOS, _) => {
            let (freq, periods) = metric.ok_or_else(|| IpcError::internal("dataset_dispatch"))?;
            let facts = storage
                .analytical
                .query_fundamental_facts_arrow(&link.issuer, &[], as_of, false)
                .await?;
            let (set, (closes, personal)) = if args.dataset == DATASET_RA_RATIOS {
                (MetricSet::Ratios, closes_at(storage, &figi, as_of).await?)
            } else {
                (MetricSet::CashFlow, (Vec::new(), false))
            };
            let batch = build_metrics(
                &link.issuer,
                facts.record_batch(),
                set,
                freq,
                periods,
                link.share_class.as_deref(),
                &closes,
                as_of,
            )
            .map_err(|e| fundamentals_error(&e))?;
            labelled(batch, personal)?
        }
        (DATASET_KPI_SUMMARY, _) => {
            let facts = storage
                .analytical
                .query_fundamental_facts_arrow(&link.issuer, &[], as_of, false)
                .await?;
            let (closes, personal) = closes_at(storage, &figi, as_of).await?;
            let batch = build_kpis(
                &link.issuer,
                facts.record_batch(),
                link.share_class.as_deref(),
                &closes,
                as_of,
            )
            .map_err(|e| fundamentals_error(&e))?;
            labelled(batch, personal)?
        }
        (_, Some((statement, freq, periods))) => {
            let facts = storage
                .analytical
                .query_fundamental_facts_arrow(&link.issuer, &[], as_of, true)
                .await?;
            build_statement(
                &link.issuer,
                facts.record_batch(),
                statement,
                freq,
                periods,
                link.share_class.as_deref(),
                as_of,
            )
            .map_err(|e| fundamentals_error(&e))?
        }
        _ => return Err(IpcError::internal("dataset_dispatch")),
    };
    encode(batch).await
}

/// A served C1 dataset as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`dataset_arrow_bytes`].
#[tauri::command]
pub async fn fetch_dataset_arrow(
    state: State<'_, AppState>,
    args: DatasetArrowArgs,
) -> Result<Response, IpcError> {
    // SPEC-0021 A2: the market-monitor datasets come from the host, not the store.
    if crate::commands::market::is_market_dataset(&args.dataset) {
        return crate::commands::market::market_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    // Equities batch C: ANR, EE/EEG, ERN, DVD, HDS, SI and EQS come from the host.
    if crate::commands::equity::is_equity_dataset(&args.dataset) {
        // EVT adds the stored filings (official sources) to the host's dated events.
        let filings = if args.dataset == crate::commands::equity::DATASET_EVENTS {
            filing_events(state.storage(), &args.key, args.as_of_utc.as_deref()).await
        } else {
            Vec::new()
        };
        return crate::commands::equity::equity_dataset_bytes(&state.host, &args, filings)
            .await
            .map(Response::new);
    }
    // SPEC-0021 A4: CRYP, TOP/N and CENB datasets come from the host too.
    if crate::commands::monitors::is_monitor_dataset(&args.dataset) {
        return crate::commands::monitors::monitor_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    // SPEC-0021 A6: GC and WIRP curves come from the host.
    if crate::commands::rates::is_rates_dataset(&args.dataset) {
        return crate::commands::rates::rates_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    // SPEC-0021 A5: OMON/OVD/OVME, FX, HYPE/DOM/TAS and ALLQ datasets come from the host.
    if crate::commands::derivs::is_derivs_dataset(&args.dataset) {
        return crate::commands::derivs::derivs_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    // SPEC-0021 A7: KALSHI/POLY, N, IPO, HALT and TREND datasets come from the host.
    if crate::commands::events::is_events_dataset(&args.dataset) {
        return crate::commands::events::events_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    // PersonalBB parity batch K: COMM, CT, CFVL, FUTOPT, OPTA, VXC, DSET, DEFI, COT, FG.
    if crate::commands::board::is_board_dataset(&args.dataset) {
        return crate::commands::board::board_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    // Parity batch J: chart datasets over stored bars (GN adds the host's security news).
    if crate::commands::charts::is_chart_dataset(&args.dataset) {
        return crate::commands::charts::chart_dataset_bytes(state.storage(), &state.host, &args)
            .await
            .map(Response::new);
    }
    // Parity batch P: statistics datasets over stored bars (CORR, CORM, REG, SDIAG, VOLS, DRAW, ANOM, EVTS, FCST).
    if crate::commands::quant::is_quant_dataset(&args.dataset) {
        return crate::commands::quant::quant_dataset_bytes(state.storage(), &args)
            .await
            .map(Response::new);
    }
    // Parity batch Q: quant datasets over stored bars (REGM, RMAP, RRG, PAIR, TSCR, HYPO, OBT, BENCH, FCTR).
    if crate::commands::quant_q::is_quant_q_dataset(&args.dataset) {
        return crate::commands::quant_q::quant_q_dataset_bytes(state.storage(), &args)
            .await
            .map(Response::new);
    }
    // Parity batch X: QNT rule back-tester and optimiser over stored bars.
    if crate::commands::qnt::is_qnt_dataset(&args.dataset) {
        return crate::commands::qnt::qnt_dataset_bytes(state.storage(), &args)
            .await
            .map(Response::new);
    }
    // Parity batch L: fund and FII boards come from the host's `market.funds`.
    if crate::commands::funds::is_funds_dataset(&args.dataset) {
        return crate::commands::funds::funds_dataset_bytes(&state.host, &args)
            .await
            .map(Response::new);
    }
    dataset_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

// ------------------------------------------------------------- macro (vertical slice 3)

/// Parses a `YYYY-MM-DD` civil date.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for any other shape.
pub fn parse_date(field: &str, value: &str) -> Result<Date, IpcError> {
    if value.len() != 10 {
        return Err(IpcError::invalid_argument(field, "must be YYYY-MM-DD"));
    }
    value
        .parse::<Date>()
        .map_err(|_| IpcError::invalid_argument(field, "must be YYYY-MM-DD"))
}

fn opt_date(field: &str, value: Option<&str>) -> Result<Option<Date>, IpcError> {
    value.map(|v| parse_date(field, v)).transpose()
}

/// `asOfUtc` is mandatory on every macro read (Rule D3); it is an `Option` in the DTOs only
/// so a missing value is a typed refusal.
fn required_as_of(value: Option<&str>) -> Result<jiff::Timestamp, IpcError> {
    parse_as_of("asOfUtc", value.unwrap_or_default())
}

fn region_of(value: &str) -> Result<MacroRegion, IpcError> {
    MacroRegion::from_wire(value)
        .ok_or_else(|| IpcError::invalid_argument("region", "must be BR or US"))
}

/// Arguments of `fetch_macro_vintages_arrow`: every vintage of one series with an
/// observation date in `[obsFrom, obsTo]` (open ends allowed), knowable at `asOfUtc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroVintagesArrowArgs {
    pub series_id: String,
    #[serde(default)]
    pub obs_from: Option<String>,
    #[serde(default)]
    pub obs_to: Option<String>,
    #[serde(default)]
    pub as_of_utc: Option<String>,
}

/// Arguments of `fetch_macro_monitor_arrow`: the region's closed catalog (or, with
/// `focus`, the BR Focus annual ids) at `asOfUtc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroMonitorArrowArgs {
    pub region: String,
    #[serde(default)]
    pub focus: bool,
    #[serde(default)]
    pub as_of_utc: Option<String>,
}

/// Arguments of `fetch_econ_calendar_arrow`: events scheduled in `[fromUtc, toUtc)` of
/// `regions` (empty = all) as known at `asOfUtc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EconCalendarArrowArgs {
    pub from_utc: String,
    pub to_utc: String,
    #[serde(default)]
    pub regions: Vec<String>,
    #[serde(default)]
    pub as_of_utc: Option<String>,
}

/// Arrow IPC stream of every vintage of a series knowable at `asOfUtc` (the revisions
/// table; `known_at <= asOfUtc` in SQL, a later `realtime_end` reads as NULL).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a missing or malformed `asOfUtc`, a malformed series
/// id or date; [`IpcError::NotReady`] before storage is open; [`IpcError::Storage`].
pub async fn macro_vintages_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &MacroVintagesArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = required_as_of(args.as_of_utc.as_deref())?;
    let series_id = SeriesId::new(args.series_id.as_str())
        .map_err(|_| IpcError::invalid_argument("seriesId", "not a valid series id"))?;
    let from = opt_date("obsFrom", args.obs_from.as_deref())?;
    let to = opt_date("obsTo", args.obs_to.as_deref())?;
    if let (Some(from), Some(to)) = (from, to) {
        if from > to {
            return Err(IpcError::invalid_argument(
                "obsFrom",
                "must not exceed obsTo",
            ));
        }
    }
    let storage = storage?;
    let batch = storage
        .analytical
        .query_macro_vintages_arrow(&series_id, from, to, as_of)
        .await?;
    Ok(export_batch_to_arrow_ipc(&batch).await?)
}

/// The series ids of a monitor request: the region's catalog, or (BR, `focus`) the Focus
/// annual ids for reference years `Y − 1 .. Y + 2` of `asOfUtc`'s UTC year, a superset of
/// the host's São Paulo `Y .. Y + 2` around New Year.
fn monitor_series(
    region: MacroRegion,
    focus: bool,
    as_of: jiff::Timestamp,
) -> Result<Vec<SeriesId>, IpcError> {
    if !focus {
        return catalog_for(region)
            .map(|row| row.id().map_err(|_| IpcError::internal("macro_catalog")))
            .collect();
    }
    if region != MacroRegion::Br {
        return Err(IpcError::invalid_argument(
            "focus",
            "Focus expectations are BR only",
        ));
    }
    let year = jiff::tz::TimeZone::UTC.to_datetime(as_of).year();
    let mut ids = focus_annual_series(year - 1).map_err(|_| IpcError::internal("macro_catalog"))?;
    for id in focus_annual_series(year).map_err(|_| IpcError::internal("macro_catalog"))? {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// Arrow IPC stream of the `ECO` monitor at `asOfUtc` (`macro_monitor_arrow_schema()`):
/// per series, its last two observation dates knowable at `asOfUtc`, each with its
/// point-in-time vintage, first print and revision count.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a missing or malformed `asOfUtc` or a region outside
/// `BR` | `US`; [`IpcError::NotReady`] before storage is open; [`IpcError::Storage`].
pub async fn macro_monitor_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &MacroMonitorArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = required_as_of(args.as_of_utc.as_deref())?;
    let region = region_of(&args.region)?;
    let ids = monitor_series(region, args.focus, as_of)?;
    let storage = storage?;
    let batch = storage
        .analytical
        .query_macro_monitor_arrow(&ids, as_of)
        .await?;
    Ok(export_batch_to_arrow_ipc(&batch).await?)
}

fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T, IpcError> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<T>())
        .ok_or_else(|| IpcError::internal("macro_schema"))
}

fn instant(ns: i64) -> Result<jiff::Timestamp, IpcError> {
    jiff::Timestamp::from_nanosecond(i128::from(ns)).map_err(|_| IpcError::internal("instant"))
}

fn civil(days: i32) -> Result<Date, IpcError> {
    Date::constant(1970, 1, 1)
        .checked_add(jiff::Span::new().days(i64::from(days)))
        .map_err(|_| IpcError::internal("date"))
}

/// The rows of a `macro_pit_arrow_schema()` batch as core observations.
fn observations(batch: &RecordBatch) -> Result<Vec<MacroObservation>, IpcError> {
    let series = column::<StringArray>(batch, "series_id")?;
    let days = column::<Date32Array>(batch, "observation_date")?;
    let known = column::<TimestampNanosecondArray>(batch, "known_at")?;
    let ids = column::<StringArray>(batch, "vintage_id")?;
    let values = column::<Float64Array>(batch, "value")?;
    let preliminary = column::<BooleanArray>(batch, "is_preliminary")?;
    let providers = column::<StringArray>(batch, "source_provider")?;
    let bad = |_| IpcError::internal("macro_row");
    (0..batch.num_rows())
        .map(|i| {
            Ok(MacroObservation {
                series_id: SeriesId::new(series.value(i)).map_err(bad)?,
                observation_date: civil(days.value(i))?,
                known_at: instant(known.value(i))?,
                realtime_end: None,
                vintage_id: VintageId::new(ids.value(i)).map_err(bad)?,
                value: values.value(i),
                is_preliminary: preliminary.value(i),
                source_provider: ProviderId::new(providers.value(i)).map_err(bad)?,
                snapshot_sha256: None,
            })
        })
        .collect()
}

/// Rebuilds, from one stored calendar row, the fields of a version that
/// `display_state` reads (key, kind, status, change, links, reference period, schedule,
/// `known_at`).
fn calendar_version(batch: &RecordBatch, i: usize) -> Result<ReleaseEventVersion, IpcError> {
    let text =
        |name: &str| -> Result<&str, IpcError> { Ok(column::<StringArray>(batch, name)?.value(i)) };
    let opt_text = |name: &str| -> Result<Option<&str>, IpcError> {
        let col = column::<StringArray>(batch, name)?;
        Ok((!col.is_null(i)).then(|| col.value(i)))
    };
    fn bad<E>(_: E) -> IpcError {
        IpcError::internal("calendar_row")
    }
    let scheduled = instant(column::<TimestampNanosecondArray>(batch, "scheduled_utc")?.value(i))?;
    let window_ends = column::<TimestampNanosecondArray>(batch, "window_end_utc")?;
    let offsets = column::<Int32Array>(batch, "utc_offset_seconds")?;
    let previous = column::<TimestampNanosecondArray>(batch, "previous_scheduled_utc")?;
    let starts = column::<Date32Array>(batch, "reference_start")?;
    let ends = column::<Date32Array>(batch, "reference_end")?;
    let reference_period = if starts.is_null(i) || ends.is_null(i) {
        None
    } else {
        Some(ReferencePeriod::new(civil(starts.value(i))?, civil(ends.value(i))?).map_err(bad)?)
    };
    let precision = text("precision")?;
    let scheduled_for = match (
        precision,
        opt_text("local_wall")?,
        opt_text("tz")?,
        (!window_ends.is_null(i)).then(|| window_ends.value(i)),
        (!offsets.is_null(i)).then(|| offsets.value(i)),
    ) {
        ("day", Some(wall), Some(tz), Some(end_ns), _) => ScheduledFor::DateOnly {
            date: wall.parse::<Date>().map_err(bad)?,
            tz: TzName::new(tz).map_err(bad)?,
            window_start: scheduled,
            window_end: instant(end_ns)?,
        },
        (p, Some(wall), Some(tz), _, Some(offset)) if p != "day" => ScheduledFor::ZonedWallTime {
            local: wall.parse::<DateTime>().map_err(bad)?,
            tz: TzName::new(tz).map_err(bad)?,
            at: scheduled,
            utc_offset_seconds: offset,
            precision: if p == "minute" {
                SchedulePrecision::Minute
            } else {
                SchedulePrecision::Instant
            },
        },
        _ => ScheduledFor::UtcInstant { at: scheduled },
    };
    let links = column::<ListArray>(batch, "series_links")?.value(i);
    let links = links
        .as_any()
        .downcast_ref::<StringArray>()
        .ok_or_else(|| IpcError::internal("calendar_row"))?;
    let series_links = (0..links.len())
        .map(|j| SeriesId::new(links.value(j)).map_err(bad))
        .collect::<Result<Vec<_>, _>>()?;
    let kind = match text("kind")? {
        "indicator_release" => ReleaseKind::IndicatorRelease,
        "policy_decision" => ReleaseKind::PolicyDecision,
        "policy_minutes" => ReleaseKind::PolicyMinutes,
        _ => ReleaseKind::Other,
    };
    let status = match text("status")? {
        "tentative" => ReleaseStatus::Tentative,
        "cancelled" => ReleaseStatus::Cancelled {
            evidence: CancellationEvidence::CuratedEntry,
        },
        _ => ReleaseStatus::Scheduled,
    };
    let change = match text("change")? {
        "changed" => ChangeKind::Changed,
        "rescheduled" => ChangeKind::Rescheduled {
            previous: ScheduledFor::UtcInstant {
                at: if previous.is_null(i) {
                    scheduled
                } else {
                    instant(previous.value(i))?
                },
            },
        },
        "cancelled" => ChangeKind::Cancelled,
        "withdrawn" => ChangeKind::Withdrawn,
        _ => ChangeKind::Added,
    };
    Ok(ReleaseEventVersion {
        key: ReleaseEventKey {
            source_provider: ProviderId::new(text("source_provider")?).map_err(bad)?,
            scope: CalendarScope::new(text("scope")?).map_err(bad)?,
            source_event_id: text("event_id")?.to_owned(),
            strength: if text("key_strength")? == "source_stable" {
                KeyStrength::SourceStable
            } else {
                KeyStrength::Derived
            },
        },
        content: ReleaseEventContent {
            region: if text("region")? == "us" {
                MacroRegion::Us
            } else {
                MacroRegion::Br
            },
            authority: text("authority")?.to_owned(),
            kind,
            title: text("title")?.to_owned(),
            reference_period,
            scheduled_for,
            status,
            series_links,
            source_sequence: None,
        },
        known_at: instant(column::<TimestampNanosecondArray>(batch, "known_at")?.value(i))?,
        change,
        known_at_basis: CalendarKnownAtBasis::FirstCapture,
        vintage_id: VintageId::new(text("vintage_id")?).map_err(bad)?,
        snapshot_id: VintageId::new(text("snapshot_id")?).map_err(bad)?,
    })
}

/// Orders an event's stored `series_links` (which SPEC-0031 §4.3 keeps sorted by id) in
/// `MACRO_CATALOG` display order first (e.g. IPCA m/m before IPCA 12m), followed by any
/// linked series outside the catalog.
fn catalog_ordered_links(links: &[SeriesId]) -> Vec<SeriesId> {
    let mut ordered = Vec::with_capacity(links.len());
    for entry in MACRO_CATALOG {
        if let Some(found) = links.iter().find(|s| s.as_str() == entry.series_id) {
            ordered.push(found.clone());
        }
    }
    for link in links {
        if !ordered.contains(link) {
            ordered.push(link.clone());
        }
    }
    ordered
}

/// The `display_state` literal of `ECAL`.
fn state_literal(state: &DisplayState) -> &'static str {
    match state {
        DisplayState::Upcoming => "upcoming",
        DisplayState::Released(_) => "released",
        DisplayState::Tentative => "tentative",
        DisplayState::Rescheduled => "rescheduled",
        DisplayState::Cancelled => "cancelled",
        DisplayState::Withdrawn => "withdrawn",
        _ => "due",
    }
}

/// The `fetch_econ_calendar_arrow` schema: the frozen SPEC-0031 §4.6.1 columns, then
/// `display_state` (`upcoming` | `due` | `released` | `tentative` | `rescheduled` |
/// `cancelled` | `withdrawn`), `actual` (the first print that evidences the release),
/// `actual_known_at` and `actual_series_id` (the exact linked series that produced `actual`).
#[must_use]
pub fn econ_calendar_view_schema() -> Schema {
    let mut fields = econ_calendar_arrow_schema().fields().to_vec();
    fields.push(Arc::new(Field::new("display_state", DataType::Utf8, false)));
    fields.push(Arc::new(Field::new("actual", DataType::Float64, true)));
    fields.push(Arc::new(Field::new(
        "actual_known_at",
        DataType::Timestamp(arrow_schema::TimeUnit::Nanosecond, Some("UTC".into())),
        true,
    )));
    fields.push(Arc::new(Field::new(
        "actual_series_id",
        DataType::Utf8,
        true,
    )));
    Schema::new(fields)
}

/// Arrow IPC stream of the release calendar at `asOfUtc` (latest version per event, SQL
/// `known_at <= asOfUtc` first), with core's §4.5 `display_state` applied: an event is
/// `released` only when a linked catalog series has a non-preliminary first print for the
/// event's reference period, visible at `asOfUtc` and not before the schedule (a past date
/// alone never gives `released`).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a missing or malformed `asOfUtc` / window / region;
/// [`IpcError::NotReady`] before storage is open; [`IpcError::Storage`].
pub async fn econ_calendar_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &EconCalendarArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = required_as_of(args.as_of_utc.as_deref())?;
    let from = parse_as_of("fromUtc", &args.from_utc)?;
    let to = parse_as_of("toUtc", &args.to_utc)?;
    if from >= to {
        return Err(IpcError::invalid_argument("fromUtc", "must precede toUtc"));
    }
    let regions = args
        .regions
        .iter()
        .map(|r| region_of(r))
        .collect::<Result<Vec<_>, _>>()?;
    let storage = storage?;
    let stored = storage
        .analytical
        .query_econ_calendar_arrow(from, to, &regions, as_of)
        .await?;
    let stored = stored.record_batch();
    let mut states = Vec::with_capacity(stored.num_rows());
    let mut actuals: Vec<Option<f64>> = Vec::with_capacity(stored.num_rows());
    let mut actual_at: Vec<Option<i64>> = Vec::with_capacity(stored.num_rows());
    let mut actual_series: Vec<Option<String>> = Vec::with_capacity(stored.num_rows());
    let mut cache: std::collections::HashMap<(SeriesId, Date), Vec<MacroObservation>> =
        std::collections::HashMap::new();
    for i in 0..stored.num_rows() {
        let event = calendar_version(stored, i)?;
        let mut state = display_state(&event, None, &[], as_of);
        if let Some(period) = event.content.reference_period {
            for series in catalog_ordered_links(&event.content.series_links) {
                let key = (series.clone(), period.start);
                if !cache.contains_key(&key) {
                    let batch = storage
                        .analytical
                        .query_macro_vintages_arrow(
                            &series,
                            Some(period.start),
                            Some(period.start),
                            as_of,
                        )
                        .await?;
                    cache.insert(key.clone(), observations(batch.record_batch())?);
                }
                let link = ReleaseObservationLink {
                    event: event.key.clone(),
                    series_id: series,
                    observation_date: period.start,
                    known_at: event.known_at,
                };
                let found = display_state(&event, Some(&link), &cache[&key], as_of);
                if matches!(found, DisplayState::Released(_)) {
                    state = found;
                    break;
                }
            }
        }
        let (value, at, series_id) = match (&state, event.content.reference_period) {
            (
                DisplayState::Released(PublicationEvidence::FirstObservation {
                    series_id,
                    vintage_id,
                    observed_known_at,
                }),
                Some(period),
            ) => {
                let value = cache
                    .get(&(series_id.clone(), period.start))
                    .and_then(|obs| {
                        obs.iter()
                            .find(|o| &o.series_id == series_id && &o.vintage_id == vintage_id)
                    })
                    .map(|o| o.value);
                let ns = i64::try_from(observed_known_at.as_nanosecond()).ok();
                (value, ns, Some(series_id.as_str().to_owned()))
            }
            _ => (None, None, None),
        };
        states.push(state_literal(&state));
        actuals.push(value);
        actual_at.push(at);
        actual_series.push(series_id);
    }
    let schema = Arc::new(econ_calendar_view_schema());
    let mut columns: Vec<ArrayRef> = Vec::with_capacity(schema.fields().len());
    for field in econ_calendar_arrow_schema().fields() {
        columns.push(
            stored
                .column_by_name(field.name())
                .cloned()
                .ok_or_else(|| IpcError::internal("calendar_schema"))?,
        );
    }
    columns.push(Arc::new(StringArray::from(states)));
    columns.push(Arc::new(Float64Array::from(actuals)));
    columns.push(Arc::new(
        TimestampNanosecondArray::from(actual_at).with_timezone("UTC"),
    ));
    columns.push(Arc::new(StringArray::from(actual_series)));
    let batch =
        RecordBatch::try_new(schema, columns).map_err(|_| IpcError::internal("arrow_encode"))?;
    encode(batch).await
}

/// Every macro vintage of a series as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`macro_vintages_arrow_bytes`].
#[tauri::command]
pub async fn fetch_macro_vintages_arrow(
    state: State<'_, AppState>,
    args: MacroVintagesArrowArgs,
) -> Result<Response, IpcError> {
    macro_vintages_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

/// The `ECO` monitor as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`macro_monitor_arrow_bytes`].
#[tauri::command]
pub async fn fetch_macro_monitor_arrow(
    state: State<'_, AppState>,
    args: MacroMonitorArrowArgs,
) -> Result<Response, IpcError> {
    macro_monitor_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

/// The `ECAL` calendar as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`econ_calendar_arrow_bytes`].
#[tauri::command]
pub async fn fetch_econ_calendar_arrow(
    state: State<'_, AppState>,
    args: EconCalendarArrowArgs,
) -> Result<Response, IpcError> {
    econ_calendar_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

/// One closed-catalog series (`macro_catalog`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroSeriesDto {
    pub series_id: String,
    /// `BR` | `US`.
    pub region: String,
    pub label: String,
    pub unit: String,
    /// `daily` | `weekly` | `monthly` | `quarterly` | `annual`.
    pub frequency: String,
    /// `bcb_sgs` | `bcb_focus` | `ibge_sidra` | `fred_alfred`.
    pub source: String,
    /// `level` | `yoy_percent` | `period_change` | `qoq_annualized_percent`.
    pub transform: String,
    /// The IBGE calendar product that releases it, if any.
    pub calendar_product: Option<String>,
}

/// One Focus annual indicator of the `ECO BR` Expectations matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FocusIndicatorDto {
    /// The id token: `bcb.focus.anuais.<token>.<YYYY>`.
    pub token: String,
    pub label: String,
    pub unit: String,
}

/// The closed macro catalog (fewer than 50 rows: JSON is fine, Rule S3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroCatalogDto {
    pub series: Vec<MacroSeriesDto>,
    pub focus_indicators: Vec<FocusIndicatorDto>,
    /// Reference years shown per Focus indicator (`Y .. Y + n − 1`).
    pub focus_reference_years: u8,
}

/// The closed macro catalog of `ECO` / `ECAL` (static; no storage read).
#[tauri::command]
#[specta::specta]
#[must_use]
pub fn macro_catalog() -> MacroCatalogDto {
    let series = MACRO_CATALOG
        .iter()
        .map(|row| MacroSeriesDto {
            series_id: row.series_id.to_owned(),
            region: row.region.as_str().to_owned(),
            label: row.label.to_owned(),
            unit: row.unit.to_owned(),
            frequency: match row.frequency {
                MacroFrequency::Daily => "daily",
                MacroFrequency::Weekly => "weekly",
                MacroFrequency::Monthly => "monthly",
                MacroFrequency::Quarterly => "quarterly",
                _ => "annual",
            }
            .to_owned(),
            source: match row.source {
                MacroSource::BcbSgs => "bcb_sgs",
                MacroSource::BcbFocus => "bcb_focus",
                MacroSource::IbgeSidra => "ibge_sidra",
                _ => "fred_alfred",
            }
            .to_owned(),
            transform: match row.transform {
                ChartTransform::Level => "level",
                ChartTransform::YoyPercent => "yoy_percent",
                ChartTransform::PeriodChange => "period_change",
                _ => "qoq_annualized_percent",
            }
            .to_owned(),
            calendar_product: match row.calendar_link {
                Some(CalendarLink::IbgeProduct(product)) => Some(product.to_owned()),
                _ => None,
            },
        })
        .collect();
    let focus_indicators = FOCUS_ANNUAL_INDICATORS
        .iter()
        .map(|i| FocusIndicatorDto {
            token: i.token.to_owned(),
            label: i.label.to_owned(),
            unit: i.unit.to_owned(),
        })
        .collect();
    MacroCatalogDto {
        series,
        focus_indicators,
        focus_reference_years: u8::try_from(FOCUS_REFERENCE_YEARS).unwrap_or(3),
    }
}

/// Storage readiness, without paths.
///
/// # Errors
///
/// Never fails today; the `Result` keeps the wire contract stable.
#[tauri::command]
#[specta::specta]
pub async fn get_storage_health(state: State<'_, AppState>) -> Result<StorageHealthDto, IpcError> {
    // SPEC-0006 A4.1.4: from the host's last heartbeat (a test may attach a local vault).
    let vault_unlocked = state.host.status().vault_unlocked || state.vault.read().await.is_some();
    let Some(handles) = state.storage.get() else {
        return Ok(StorageHealthDto {
            analytical_ready: false,
            state_ready: false,
            vault_unlocked,
            duckdb_memory_limit_mb: None,
        });
    };
    let limit = handles.analytical.effective_memory_limit_bytes().await;
    Ok(StorageHealthDto {
        analytical_ready: limit.is_ok(),
        state_ready: true,
        vault_unlocked,
        duckdb_memory_limit_mb: limit
            .ok()
            .map(|bytes| u32::try_from(bytes / 1_000_000).unwrap_or(u32::MAX)),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn periods_param_defaults_counts_and_all() {
        let with = |v: Option<&str>| {
            let mut m = std::collections::BTreeMap::new();
            if let Some(v) = v {
                m.insert("periods".to_owned(), v.to_owned());
            }
            m
        };
        assert_eq!(periods_param(&with(None), Freq::Annual), Ok(5));
        assert_eq!(periods_param(&with(None), Freq::Quarterly), Ok(8));
        assert_eq!(periods_param(&with(Some("10")), Freq::Annual), Ok(10));
        assert_eq!(
            periods_param(&with(Some("all")), Freq::Annual),
            Ok(usize::MAX)
        );
        for bad in ["0", "-1", "201", "x", ""] {
            assert!(
                periods_param(&with(Some(bad)), Freq::Annual).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn ns_bounds_follow_the_decimal_grammar() {
        assert_eq!(parse_ns("startNs", "0"), Ok(0));
        assert_eq!(parse_ns("startNs", "-12"), Ok(-12));
        assert_eq!(parse_ns("startNs", "9223372036854775807"), Ok(i64::MAX));
        for bad in [
            "",
            "-",
            "+1",
            "1.0",
            "1e9",
            " 1",
            "12345678901234567890",
            "9223372036854775808",
            "0x10",
        ] {
            assert!(
                matches!(
                    parse_ns("startNs", bad),
                    Err(IpcError::InvalidArgument { .. })
                ),
                "{bad}"
            );
        }
    }

    fn dataset_args(dataset: &str, as_of: Option<&str>) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.to_owned(),
            key: "BBG000B9XRY4".to_owned(),
            params: [("statement", "income"), ("freq", "annual")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            as_of_utc: as_of.map(str::to_owned),
        }
    }

    /// Brief PR2 test "`fetch_dataset_arrow` rejects a missing `asOfUtc`" (Rule D3), for
    /// every dataset id, before storage or the dataset id is looked at.
    #[tokio::test]
    async fn fetch_dataset_arrow_requires_as_of_and_known_params() {
        let no_storage = || {
            Err(IpcError::NotReady {
                component: "storage".into(),
            })
        };
        for dataset in [
            DATASET_FA_STATEMENTS,
            DATASET_REF_PROFILE,
            DATASET_REF_SNAPSHOT,
            "est.eps",
        ] {
            for as_of in [None, Some(""), Some("2026-01-02")] {
                let r = dataset_arrow_bytes(no_storage(), &dataset_args(dataset, as_of)).await;
                assert!(
                    matches!(&r, Err(IpcError::InvalidArgument { field, .. }) if field == "asOfUtc"),
                    "{dataset} {as_of:?}: {r:?}"
                );
            }
        }
        let at = Some("2026-01-02T00:00:00Z");
        // Unserved ids keep the demo fallback.
        let r = dataset_arrow_bytes(no_storage(), &dataset_args("est.eps", at)).await;
        assert!(
            matches!(r, Err(IpcError::NotReady { component }) if component == "fetch_dataset_arrow")
        );
        let mut bad = dataset_args(DATASET_FA_STATEMENTS, at);
        bad.params.insert("statement".into(), "segments".into());
        let r = dataset_arrow_bytes(no_storage(), &bad).await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "statement"));
        let mut bad = dataset_args(DATASET_FA_STATEMENTS, at);
        bad.params.remove("freq");
        let r = dataset_arrow_bytes(no_storage(), &bad).await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "freq"));
        let mut bad = dataset_args(DATASET_REF_PROFILE, at);
        bad.key = "AAPL".into();
        let r = dataset_arrow_bytes(no_storage(), &bad).await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "key"));
        // Valid arguments reach storage.
        let r = dataset_arrow_bytes(no_storage(), &dataset_args(DATASET_REF_SNAPSHOT, at)).await;
        assert!(matches!(r, Err(IpcError::NotReady { component }) if component == "storage"));
    }

    /// Brief PR2 test: every `fetch_macro_*` / `fetch_econ_calendar_arrow` read without
    /// `asOfUtc` (missing, empty, or a date without a time and offset) is rejected before
    /// storage is touched (Rule D3); valid arguments reach storage.
    #[tokio::test]
    async fn macro_reads_require_as_of() {
        let no_storage = || {
            Err(IpcError::NotReady {
                component: "storage".into(),
            })
        };
        let as_of_field = |r: &Result<Vec<u8>, IpcError>| matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "asOfUtc");
        for as_of in [None, Some(""), Some("2026-12-09")] {
            let as_of = as_of.map(str::to_owned);
            let r = macro_vintages_arrow_bytes(
                no_storage(),
                &MacroVintagesArrowArgs {
                    series_id: "bcb.sgs.432".into(),
                    obs_from: None,
                    obs_to: None,
                    as_of_utc: as_of.clone(),
                },
            )
            .await;
            assert!(as_of_field(&r), "vintages {as_of:?}: {r:?}");
            let r = macro_monitor_arrow_bytes(
                no_storage(),
                &MacroMonitorArrowArgs {
                    region: "BR".into(),
                    focus: false,
                    as_of_utc: as_of.clone(),
                },
            )
            .await;
            assert!(as_of_field(&r), "monitor {as_of:?}: {r:?}");
            let r = econ_calendar_arrow_bytes(
                no_storage(),
                &EconCalendarArrowArgs {
                    from_utc: "2026-12-01T00:00:00Z".into(),
                    to_utc: "2027-01-01T00:00:00Z".into(),
                    regions: vec![],
                    as_of_utc: as_of.clone(),
                },
            )
            .await;
            assert!(as_of_field(&r), "calendar {as_of:?}: {r:?}");
            let r = macro_pit_arrow_bytes(
                no_storage(),
                &MacroPitArrowArgs {
                    series_id: "bcb.sgs.432".into(),
                    as_of_utc: as_of.clone().unwrap_or_default(),
                    include_preliminary: true,
                    start_date: None,
                },
            )
            .await;
            assert!(as_of_field(&r), "pit {as_of:?}: {r:?}");
        }
        let at = Some("2026-12-09T12:00:00Z".to_owned());
        let r = macro_monitor_arrow_bytes(
            no_storage(),
            &MacroMonitorArrowArgs {
                region: "EU".into(),
                focus: false,
                as_of_utc: at.clone(),
            },
        )
        .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "region"));
        let r = macro_monitor_arrow_bytes(
            no_storage(),
            &MacroMonitorArrowArgs {
                region: "US".into(),
                focus: true,
                as_of_utc: at.clone(),
            },
        )
        .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "focus"));
        let r = macro_vintages_arrow_bytes(
            no_storage(),
            &MacroVintagesArrowArgs {
                series_id: "bcb.sgs.432".into(),
                obs_from: Some("2026-12-02".into()),
                obs_to: Some("2026-12-01".into()),
                as_of_utc: at.clone(),
            },
        )
        .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "obsFrom"));
        let r = macro_pit_arrow_bytes(
            no_storage(),
            &MacroPitArrowArgs {
                series_id: "bcb.sgs.432".into(),
                as_of_utc: "2026-12-09T12:00:00Z".into(),
                include_preliminary: true,
                start_date: Some("2026/01/01".into()),
            },
        )
        .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "startDate"));
        // Valid arguments reach storage.
        let r = macro_monitor_arrow_bytes(
            no_storage(),
            &MacroMonitorArrowArgs {
                region: "BR".into(),
                focus: true,
                as_of_utc: at,
            },
        )
        .await;
        assert!(matches!(r, Err(IpcError::NotReady { component }) if component == "storage"));
    }

    #[test]
    fn macro_catalog_is_closed_and_focus_ids_cover_new_year() {
        let catalog = macro_catalog();
        assert_eq!(catalog.series.len(), 42);
        assert_eq!(catalog.focus_indicators.len(), 5);
        let ipca = catalog
            .series
            .iter()
            .find(|s| s.series_id == "ibge.sidra.1737.63")
            .unwrap();
        assert_eq!(ipca.region, "BR");
        assert_eq!(ipca.source, "ibge_sidra");
        assert!(ipca.calendar_product.is_some());
        let at: jiff::Timestamp = "2027-01-01T01:00:00Z".parse().unwrap();
        let ids = monitor_series(MacroRegion::Br, true, at).unwrap();
        // 2026 (the São Paulo year at that instant) .. 2029.
        for id in ["bcb.focus.anuais.IPCA.2026", "bcb.focus.anuais.IGP_M.2029"] {
            assert!(ids.iter().any(|s| s.as_str() == id), "{id}");
        }
        assert_eq!(
            monitor_series(MacroRegion::Br, false, at).unwrap().len(),
            30
        );
    }

    #[test]
    fn as_of_requires_an_offset() {
        assert!(parse_as_of("asOfUtc", "2026-01-02T03:04:05Z").is_ok());
        assert!(parse_as_of("asOfUtc", "2026-01-02T03:04:05-03:00").is_ok());
        for bad in ["", "2026-01-02", "2026-01-02T03:04:05", "yesterday"] {
            assert!(parse_as_of("asOfUtc", bad).is_err(), "{bad}");
        }
    }
}
