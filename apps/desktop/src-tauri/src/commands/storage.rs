//! Storage health and the binary Arrow analytical commands (SPEC-0006 §4.4; Rules S3, D3,
//! D4). Results travel as Arrow IPC stream bytes in a `tauri::ipc::Response`, never JSON.
//! `fetch_dataset_arrow` serves the live C1 datasets of vertical slice 2 (`ref.profile`,
//! `ref.snapshot`, `fa.statements`) from the host-written fundamentals datasets.

use std::sync::Arc;

use arrow_array::{
    Array, ArrayRef, BooleanArray, Int32Array, RecordBatch, StringArray, TimestampNanosecondArray,
    UInt32Array, UInt8Array,
};
use arrow_schema::{DataType, Field, Schema};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Response;
use tauri::State;

use sentinel_core::fundamentals::{
    build_statement, snapshot_fields, Freq, FundamentalsError, IssuerId, Statement,
};
use sentinel_core::{ohlcv_arrow_schema, Figi, PointInTimeQuery, PriceAdjustmentMode, SeriesId};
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
}

/// Arguments of `fetch_macro_pit_arrow` (the A2 `'macro_pit'` query).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroPitArrowArgs {
    pub series_id: String,
    pub as_of_utc: String,
    pub include_preliminary: bool,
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
    Ok(export_batch_to_arrow_ipc(&batch).await?)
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
    let storage = storage?;
    let query = PointInTimeQuery {
        series_id,
        as_of_date,
        start_observation: None,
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
/// The datasets `fetch_dataset_arrow` serves; every other id answers `NotReady`.
pub const SERVED_DATASETS: [&str; 3] = [
    DATASET_REF_PROFILE,
    DATASET_REF_SNAPSHOT,
    DATASET_FA_STATEMENTS,
];
/// Columns of `fa.statements` per frequency (brief §1: 5 fiscal years or 8 quarters).
const ANNUAL_PERIODS: usize = 5;
const QUARTERLY_PERIODS: usize = 8;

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

fn statement_params(
    params: &std::collections::BTreeMap<String, String>,
) -> Result<(Statement, Freq), IpcError> {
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
    Ok((statement, freq))
}

fn fundamentals_error(error: &FundamentalsError) -> IpcError {
    match error {
        FundamentalsError::UnsupportedLayout => {
            IpcError::invalid_argument("issuer", "UNSUPPORTED_LAYOUT")
        }
        _ => IpcError::internal("fundamentals"),
    }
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
///   `cash_flow`) and `params.freq` (`annual`: 5 columns | `quarterly`: 8), values "as
///   restated" at `asOfUtc`.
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
    let storage = storage?;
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
        (_, Some((statement, freq))) => {
            let facts = storage
                .analytical
                .query_fundamental_facts_arrow(&link.issuer, &[], as_of, true)
                .await?;
            let periods = match freq {
                Freq::Annual => ANNUAL_PERIODS,
                Freq::Quarterly => QUARTERLY_PERIODS,
            };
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
    dataset_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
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

    #[test]
    fn as_of_requires_an_offset() {
        assert!(parse_as_of("asOfUtc", "2026-01-02T03:04:05Z").is_ok());
        assert!(parse_as_of("asOfUtc", "2026-01-02T03:04:05-03:00").is_ok());
        for bad in ["", "2026-01-02", "2026-01-02T03:04:05", "yesterday"] {
            assert!(parse_as_of("asOfUtc", bad).is_err(), "{bad}");
        }
    }
}
