//! Equity datasets of `fetch_dataset_arrow` (equities batch C): `eq.analyst` (`ANR`),
//! `eq.estimates` (`EE`/`EEG`), `eq.earnings` (`ERN`), `eq.dividends` (`DVD`),
//! `eq.holders` (`HDS`) and `eq.short` (`SI`) from the host op `equity.summary`, and
//! `eq.screen` (`EQS`) from `equity.screen`. Rule S4: the host owns the data; this module
//! only routes and encodes Arrow. A dataset with several row shapes carries a `kind`
//! column; the answer's state (source, reason, capture time, name, currency) rides the
//! schema metadata key `sentinel.status` (a small JSON object), as for the monitors.

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::{ArrayRef, BooleanArray, Float64Array, RecordBatch, StringArray, UInt32Array};
use arrow_schema::{DataType, Field, Schema};
use sentinel_core::equity::{
    EquityScreenReq, EquityScreenResp, EquitySummaryReq, EquitySummaryResp, SECTION_ANALYST,
    SECTION_DIVIDENDS, SECTION_EARNINGS, SECTION_ESTIMATES, SECTION_EVENTS, SECTION_HOLDERS,
    SECTION_MODEL, SECTION_SHORT,
};
use sentinel_core::shp1::{ControlOp, IndexRowState, MonitorSourceDto};
use sentinel_core::{PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY};
use serde_json::{json, Map, Value};

use crate::arrow_ipc::encode_stream;
use crate::commands::market::STATUS_METADATA_KEY;
use crate::commands::storage::{parse_as_of, DatasetArrowArgs};
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

pub const DATASET_ANALYST: &str = "eq.analyst";
pub const DATASET_ESTIMATES: &str = "eq.estimates";
pub const DATASET_EARNINGS: &str = "eq.earnings";
pub const DATASET_DIVIDENDS: &str = "eq.dividends";
pub const DATASET_HOLDERS: &str = "eq.holders";
pub const DATASET_SHORT: &str = "eq.short";
pub const DATASET_SCREEN: &str = "eq.screen";
/// `EM`: the earnings model (equities batch H).
pub const DATASET_MODEL: &str = "eq.model";
/// `EVT`: corporate events; the host's dated events plus the stored filings.
pub const DATASET_EVENTS: &str = "eq.events";
/// `GICS`: the screener's sector / industry groups (not the licensed GICS).
pub const DATASET_SECTORS: &str = "eq.sectors";
/// Equity datasets this module serves.
pub const EQUITY_DATASETS: [&str; 10] = [
    DATASET_ANALYST,
    DATASET_ESTIMATES,
    DATASET_EARNINGS,
    DATASET_DIVIDENDS,
    DATASET_HOLDERS,
    DATASET_SHORT,
    DATASET_SCREEN,
    DATASET_MODEL,
    DATASET_EVENTS,
    DATASET_SECTORS,
];

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_equity_dataset(dataset: &str) -> bool {
    EQUITY_DATASETS.contains(&dataset)
}

fn section_of(dataset: &str) -> Option<&'static str> {
    match dataset {
        DATASET_ANALYST => Some(SECTION_ANALYST),
        DATASET_ESTIMATES => Some(SECTION_ESTIMATES),
        DATASET_EARNINGS => Some(SECTION_EARNINGS),
        DATASET_DIVIDENDS => Some(SECTION_DIVIDENDS),
        DATASET_HOLDERS => Some(SECTION_HOLDERS),
        DATASET_SHORT => Some(SECTION_SHORT),
        DATASET_MODEL => Some(SECTION_MODEL),
        DATASET_EVENTS => Some(SECTION_EVENTS),
        _ => None,
    }
}

fn only_params(args: &DatasetArrowArgs, allowed: &[&str]) -> Result<(), IpcError> {
    match args.params.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(name) => Err(IpcError::invalid_argument(name, "unknown parameter")),
        None => Ok(()),
    }
}

/// A security dataset's request: key is the panel's FIGI (cache identity only), params
/// `ticker` and `exchange` name the listing (`PETR4`, `B3`).
///
/// # Errors
/// [`IpcError::InvalidArgument`].
pub fn summary_request(args: &DatasetArrowArgs) -> Result<EquitySummaryReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let section = section_of(&args.dataset)
        .ok_or_else(|| IpcError::invalid_argument("dataset", "not an equity section"))?;
    only_params(args, &["ticker", "exchange"])?;
    let get = |name: &str| args.params.get(name).cloned().unwrap_or_default();
    let req = EquitySummaryReq {
        ticker: get("ticker").to_ascii_uppercase(),
        exchange: get("exchange").to_ascii_uppercase(),
        section: section.to_owned(),
        as_of: as_of.to_string(),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("params", "bad ticker or exchange"))?;
    Ok(req)
}

fn opt_f64(args: &DatasetArrowArgs, name: &str) -> Result<Option<f64>, IpcError> {
    match args.params.get(name).map(|v| v.trim()) {
        None | Some("") => Ok(None),
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(Some)
            .ok_or_else(|| IpcError::invalid_argument(name, "must be a number")),
    }
}

/// `eq.screen` request: key `EQS.<market>` (`US` | `BR`), params `sector`, the bounds
/// `mcap_min`, `mcap_max`, `pe_min`, `pe_max`, `div_yield_min`, `chg_min`, `chg_max`,
/// `volume_min`, and `sort`, `desc` (`1`/`0`), `limit`.
///
/// # Errors
/// [`IpcError::InvalidArgument`].
pub fn screen_request(args: &DatasetArrowArgs) -> Result<EquityScreenReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let market = args
        .key
        .strip_prefix("EQS.")
        .ok_or_else(|| IpcError::invalid_argument("key", "must be EQS.<market>"))?;
    only_params(
        args,
        &[
            "sector",
            "mcap_min",
            "mcap_max",
            "pe_min",
            "pe_max",
            "div_yield_min",
            "chg_min",
            "chg_max",
            "volume_min",
            "sort",
            "desc",
            "limit",
        ],
    )?;
    let limit = args
        .params
        .get("limit")
        .map_or(Ok(200), |v| v.parse::<u32>())
        .map_err(|_| IpcError::invalid_argument("limit", "must be a number"))?;
    let req = EquityScreenReq {
        market: market.to_owned(),
        sector: args
            .params
            .get("sector")
            .filter(|s| !s.trim().is_empty())
            .cloned(),
        mcap_min: opt_f64(args, "mcap_min")?,
        mcap_max: opt_f64(args, "mcap_max")?,
        pe_min: opt_f64(args, "pe_min")?,
        pe_max: opt_f64(args, "pe_max")?,
        div_yield_min: opt_f64(args, "div_yield_min")?,
        chg_min: opt_f64(args, "chg_min")?,
        chg_max: opt_f64(args, "chg_max")?,
        volume_min: opt_f64(args, "volume_min")?,
        sort: args
            .params
            .get("sort")
            .cloned()
            .unwrap_or_else(|| "mcap".to_owned()),
        descending: args.params.get("desc").is_none_or(|v| v != "0"),
        limit,
        as_of: as_of.to_string(),
        groups: false,
        focus: None,
    };
    req.validate().map_err(|_| {
        IpcError::invalid_argument("params", "unsupported market, sort, limit or bound")
    })?;
    Ok(req)
}

/// `eq.sectors` request: key `GICS.<market>` (`US` | `BR`), optional param `focus` (a
/// ticker whose sector and industry the answer names).
///
/// # Errors
/// [`IpcError::InvalidArgument`].
pub fn sectors_request(args: &DatasetArrowArgs) -> Result<EquityScreenReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let market = args
        .key
        .strip_prefix("GICS.")
        .ok_or_else(|| IpcError::invalid_argument("key", "must be GICS.<market>"))?;
    only_params(args, &["focus"])?;
    let req = EquityScreenReq {
        market: market.to_owned(),
        sector: None,
        mcap_min: None,
        mcap_max: None,
        pe_min: None,
        pe_max: None,
        div_yield_min: None,
        chg_min: None,
        chg_max: None,
        volume_min: None,
        sort: "mcap".to_owned(),
        descending: true,
        limit: 1,
        as_of: as_of.to_string(),
        groups: true,
        focus: args
            .params
            .get("focus")
            .map(|t| t.trim().to_ascii_uppercase().replace(['.', '/'], "-"))
            .filter(|t| !t.is_empty()),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("params", "bad market or focus"))?;
    Ok(req)
}

/// Serves an equity dataset through the host. `filings` are the stored filings of the
/// listing as `EVT` rows (only `eq.events` reads them).
///
/// # Errors
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn equity_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
    filings: Vec<Map<String, Value>>,
) -> Result<Vec<u8>, IpcError> {
    let protocol = |_| IpcError::host("HOST_PROTOCOL");
    let batch = if args.dataset == DATASET_SCREEN {
        let req = screen_request(args)?;
        let resp: EquityScreenResp = host.call(ControlOp::EquityScreen, &req).await?;
        resp.validate().map_err(protocol)?;
        screen_batch(&resp)?
    } else if args.dataset == DATASET_SECTORS {
        let req = sectors_request(args)?;
        let resp: EquityScreenResp = host.call(ControlOp::EquityScreen, &req).await?;
        resp.validate().map_err(protocol)?;
        sectors_batch(&resp)?
    } else if args.dataset == DATASET_EVENTS {
        let req = summary_request(args)?;
        // Personal use off (or the host down): the stored filings still answer.
        let resp: Result<EquitySummaryResp, IpcError> =
            host.call(ControlOp::EquitySummary, &req).await;
        match resp {
            Ok(resp) => {
                resp.validate().map_err(protocol)?;
                events_batch(Some(&resp), filings)?
            }
            Err(err) if filings.is_empty() => return Err(err),
            Err(_) => events_batch(None, filings)?,
        }
    } else {
        let req = summary_request(args)?;
        let resp: EquitySummaryResp = host.call(ControlOp::EquitySummary, &req).await?;
        resp.validate().map_err(protocol)?;
        summary_batch(&args.dataset, &resp)?
    };
    encode_stream(&batch).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

// ------------------------------------------------------------------ Arrow building

/// Column type of a schema entry.
#[derive(Clone, Copy)]
enum T {
    Utf8,
    F64,
    U32,
    Bool,
}

const KIND: (&str, T) = ("kind", T::Utf8);

const ANALYST: &[(&str, T)] = &[
    KIND,
    ("period", T::Utf8),
    ("date", T::Utf8),
    ("firm", T::Utf8),
    ("to_grade", T::Utf8),
    ("from_grade", T::Utf8),
    ("action", T::Utf8),
    ("price_target", T::F64),
    ("prior_price_target", T::F64),
    ("strong_buy", T::U32),
    ("buy", T::U32),
    ("hold", T::U32),
    ("sell", T::U32),
    ("strong_sell", T::U32),
    ("price", T::F64),
    ("target_mean", T::F64),
    ("target_median", T::F64),
    ("target_high", T::F64),
    ("target_low", T::F64),
    ("analysts", T::U32),
    ("rec_key", T::Utf8),
    ("rec_mean", T::F64),
];

const ESTIMATES: &[(&str, T)] = &[
    ("period", T::Utf8),
    ("end_date", T::Utf8),
    ("growth", T::F64),
    ("eps_avg", T::F64),
    ("eps_low", T::F64),
    ("eps_high", T::F64),
    ("eps_year_ago", T::F64),
    ("eps_analysts", T::U32),
    ("eps_growth", T::F64),
    ("rev_avg", T::F64),
    ("rev_low", T::F64),
    ("rev_high", T::F64),
    ("rev_year_ago", T::F64),
    ("rev_analysts", T::U32),
    ("rev_growth", T::F64),
    ("eps_trend_current", T::F64),
    ("eps_trend_7d", T::F64),
    ("eps_trend_30d", T::F64),
    ("eps_trend_60d", T::F64),
    ("eps_trend_90d", T::F64),
    ("up_7d", T::U32),
    ("up_30d", T::U32),
    ("down_7d", T::U32),
    ("down_30d", T::U32),
];

const EARNINGS: &[(&str, T)] = &[
    KIND,
    ("quarter_end", T::Utf8),
    ("eps_actual", T::F64),
    ("eps_estimate", T::F64),
    ("eps_difference", T::F64),
    ("surprise_pct", T::F64),
    ("label", T::Utf8),
    ("freq", T::Utf8),
    ("revenue", T::F64),
    ("earnings", T::F64),
    ("date", T::Utf8),
    ("date_end", T::Utf8),
    ("estimated", T::Bool),
    ("eps_avg", T::F64),
    ("eps_low", T::F64),
    ("eps_high", T::F64),
    ("rev_avg", T::F64),
    ("rev_low", T::F64),
    ("rev_high", T::F64),
];

const DIVIDENDS: &[(&str, T)] = &[
    KIND,
    ("ex_date", T::Utf8),
    ("amount", T::F64),
    ("price", T::F64),
    ("rate_fwd", T::F64),
    ("yield_fwd", T::F64),
    ("rate_ttm", T::F64),
    ("yield_ttm", T::F64),
    ("payout_ratio", T::F64),
    ("yield_5y_avg_pct", T::F64),
    ("next_ex_date", T::Utf8),
    ("next_pay_date", T::Utf8),
];

const HOLDERS: &[(&str, T)] = &[
    KIND,
    ("name", T::Utf8),
    ("pct_held", T::F64),
    ("position", T::F64),
    ("value", T::F64),
    ("report_date", T::Utf8),
    ("pct_change", T::F64),
    ("relation", T::Utf8),
    ("date", T::Utf8),
    ("transaction", T::Utf8),
    ("insiders_pct", T::F64),
    ("institutions_pct", T::F64),
    ("institutions_float_pct", T::F64),
    ("institutions_count", T::U32),
];

const SHORT: &[(&str, T)] = &[
    ("shares_short", T::F64),
    ("shares_short_prior", T::F64),
    ("short_ratio", T::F64),
    ("short_pct_float", T::F64),
    ("short_pct_out", T::F64),
    ("settlement_date", T::Utf8),
    ("prior_date", T::Utf8),
    ("float_shares", T::F64),
    ("shares_out", T::F64),
];

const MODEL: &[(&str, T)] = &[
    ("period", T::Utf8),
    ("kind", T::Utf8),
    ("status", T::Utf8),
    ("code", T::Utf8),
    ("end_date", T::Utf8),
    ("eps_actual", T::F64),
    ("eps_estimate", T::F64),
    ("eps_low", T::F64),
    ("eps_high", T::F64),
    ("surprise_pct", T::F64),
    ("revenue_actual", T::F64),
    ("earnings_actual", T::F64),
    ("revenue_estimate", T::F64),
    ("revenue_low", T::F64),
    ("revenue_high", T::F64),
    ("eps_growth", T::F64),
    ("revenue_growth", T::F64),
    ("analysts", T::U32),
    ("eps_30d_ago", T::F64),
];

/// `EVT` rows: the host's dated events (`source = yahoo`, personal use) and the stored
/// filings (`source = sec_edgar | cvm_dados_abertos`, `date` = the day they became public).
const EVENTS: &[(&str, T)] = &[
    ("date", T::Utf8),
    ("end_date", T::Utf8),
    ("kind", T::Utf8),
    ("title", T::Utf8),
    ("value", T::F64),
    ("estimated", T::Bool),
    ("source", T::Utf8),
    ("personal_use", T::Bool),
    ("known_at", T::Utf8),
    ("detail", T::Utf8),
];

const SECTORS: &[(&str, T)] = &[
    ("sector", T::Utf8),
    ("industry", T::Utf8),
    ("members", T::U32),
    ("mcap_usd", T::F64),
    ("chg_pct", T::F64),
    ("perf_ytd_pct", T::F64),
    ("pe_median", T::F64),
    ("leaders", T::Utf8),
];

const SCREEN: &[(&str, T)] = &[
    ("ticker", T::Utf8),
    ("exchange", T::Utf8),
    ("vendor_symbol", T::Utf8),
    ("name", T::Utf8),
    ("sector", T::Utf8),
    ("industry", T::Utf8),
    ("currency", T::Utf8),
    ("last", T::F64),
    ("chg_pct", T::F64),
    ("volume", T::F64),
    ("mcap_usd", T::F64),
    ("pe", T::F64),
    ("div_yield_pct", T::F64),
    ("perf_ytd_pct", T::F64),
];

/// The DTO's fields as a row object, with a `kind` when given.
fn row<S: serde::Serialize>(kind: Option<&str>, dto: &S) -> Map<String, Value> {
    let mut obj = match serde_json::to_value(dto) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    if let Some(kind) = kind {
        obj.insert("kind".to_owned(), Value::String(kind.to_owned()));
    }
    obj
}

/// Builds the batch: every schema column read by name from every row (absent = null).
fn build(
    schema: &[(&str, T)],
    rows: &[Map<String, Value>],
    status: String,
    personal_use: bool,
) -> Result<RecordBatch, IpcError> {
    let mut fields = Vec::with_capacity(schema.len());
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(schema.len());
    for (name, ty) in schema {
        let cell = |r: &Map<String, Value>| r.get(*name).filter(|v| !v.is_null()).cloned();
        let (dt, array): (DataType, ArrayRef) = match ty {
            T::Utf8 => (
                DataType::Utf8,
                Arc::new(
                    rows.iter()
                        .map(|r| cell(r).and_then(|v| v.as_str().map(str::to_owned)))
                        .collect::<StringArray>(),
                ),
            ),
            T::F64 => (
                DataType::Float64,
                Arc::new(
                    rows.iter()
                        .map(|r| cell(r).and_then(|v| v.as_f64()).filter(|x| x.is_finite()))
                        .collect::<Float64Array>(),
                ),
            ),
            T::U32 => (
                DataType::UInt32,
                Arc::new(
                    rows.iter()
                        .map(|r| {
                            cell(r)
                                .and_then(|v| v.as_u64())
                                .and_then(|x| u32::try_from(x).ok())
                        })
                        .collect::<UInt32Array>(),
                ),
            ),
            T::Bool => (
                DataType::Boolean,
                Arc::new(
                    rows.iter()
                        .map(|r| cell(r).and_then(|v| v.as_bool()))
                        .collect::<BooleanArray>(),
                ),
            ),
        };
        fields.push(Field::new(*name, dt, true));
        arrays.push(array);
    }
    let mut meta = HashMap::from([(STATUS_METADATA_KEY.to_owned(), status)]);
    if personal_use {
        meta.insert(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        );
    }
    let schema = Schema::new(fields).with_metadata(meta);
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

fn state_name(state: IndexRowState) -> &'static str {
    match state {
        IndexRowState::Live => "live",
        IndexRowState::Eod => "eod",
        IndexRowState::Pending => "pending",
        IndexRowState::Unavailable => "unavailable",
    }
}

fn status_json(source: &MonitorSourceDto, refreshing: bool, extra: Value) -> String {
    let mut v = json!({
        "state": state_name(source.state),
        "reason": source.reason,
        "source": source.source,
        "personal_use": source.personal_use,
        "known_at": source.known_at,
        "delay_minutes": source.delay_minutes,
        "refreshing": refreshing,
    });
    if let (Some(obj), Some(more)) = (v.as_object_mut(), extra.as_object()) {
        obj.extend(more.clone());
    }
    v.to_string()
}

/// The batch of one `equity.summary` dataset.
///
/// # Errors
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn summary_batch(dataset: &str, resp: &EquitySummaryResp) -> Result<RecordBatch, IpcError> {
    let status = status_json(
        &resp.source,
        resp.refreshing,
        json!({
            "symbol": resp.symbol,
            "name": resp.name,
            "currency": resp.currency,
            "financial_currency": resp.financial_currency,
        }),
    );
    let personal = resp.source.personal_use;
    let mut rows = Vec::new();
    let schema = match dataset {
        DATASET_ANALYST => {
            if let Some(a) = &resp.analyst {
                let mut target = row(Some("target"), a);
                target.remove("trend");
                target.remove("actions");
                rows.push(target);
                rows.extend(a.trend.iter().map(|t| row(Some("trend"), t)));
                rows.extend(a.actions.iter().map(|t| row(Some("action"), t)));
            }
            ANALYST
        }
        DATASET_ESTIMATES => {
            rows.extend(resp.estimates.iter().flatten().map(|e| row(None, e)));
            ESTIMATES
        }
        DATASET_EARNINGS => {
            if let Some(e) = &resp.earnings {
                if let Some(n) = &e.next {
                    let mut next = row(Some("next"), n);
                    next.remove("dates");
                    next.insert("date".to_owned(), json!(n.dates.first()));
                    next.insert("date_end".to_owned(), json!(n.dates.get(1)));
                    rows.push(next);
                }
                rows.extend(e.history.iter().map(|h| row(Some("report"), h)));
                rows.extend(e.periods.iter().map(|p| row(Some("period"), p)));
            }
            EARNINGS
        }
        DATASET_DIVIDENDS => {
            if let Some(d) = &resp.dividends {
                let mut summary = row(Some("summary"), d);
                summary.remove("history");
                rows.push(summary);
                rows.extend(d.history.iter().map(|h| row(Some("dividend"), h)));
            }
            DIVIDENDS
        }
        DATASET_HOLDERS => {
            if let Some(h) = &resp.holders {
                let mut breakdown = row(Some("breakdown"), h);
                for list in ["institutions", "funds", "insiders"] {
                    breakdown.remove(list);
                }
                rows.push(breakdown);
                rows.extend(h.institutions.iter().map(|r| row(Some("institution"), r)));
                rows.extend(h.funds.iter().map(|r| row(Some("fund"), r)));
                rows.extend(h.insiders.iter().map(|r| row(Some("insider"), r)));
            }
            HOLDERS
        }
        DATASET_MODEL => {
            rows.extend(resp.model.iter().flatten().map(|m| row(None, m)));
            MODEL
        }
        _ => {
            rows.extend(resp.short.iter().map(|s| row(None, s)));
            SHORT
        }
    };
    build(schema, &rows, status, personal)
}

/// The `eq.events` batch: the host's events (when it answered) then the stored filings,
/// newest first. The schema carries the personal-use label only when a host row is shown.
///
/// # Errors
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn events_batch(
    resp: Option<&EquitySummaryResp>,
    filings: Vec<Map<String, Value>>,
) -> Result<RecordBatch, IpcError> {
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    let (status, personal) = match resp {
        Some(resp) => {
            let known = resp.source.known_at.clone();
            let source = resp.source.source.clone();
            for e in resp.events.iter().flatten() {
                let mut r = row(None, e);
                r.insert("source".to_owned(), json!(source));
                r.insert("personal_use".to_owned(), json!(resp.source.personal_use));
                r.insert("known_at".to_owned(), json!(known));
                rows.push(r);
            }
            (
                status_json(
                    &resp.source,
                    resp.refreshing,
                    json!({ "symbol": resp.symbol, "name": resp.name, "currency": resp.currency,
                        "financial_currency": resp.financial_currency, "filings": filings.len() }),
                ),
                resp.source.personal_use && resp.events.as_ref().is_some_and(|e| !e.is_empty()),
            )
        }
        None => (
            json!({ "state": "unavailable", "reason": "HOST_UNAVAILABLE", "refreshing": false,
                "personal_use": false, "filings": filings.len() })
            .to_string(),
            false,
        ),
    };
    rows.extend(filings);
    rows.sort_by(|a, b| {
        let d = |r: &Map<String, Value>| {
            r.get("date")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        d(b).cmp(&d(a))
    });
    build(EVENTS, &rows, status, personal)
}

/// The `eq.sectors` batch (`GICS`): the groups, leaders joined by `, `; the focus
/// listing's sector and industry ride the status.
///
/// # Errors
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn sectors_batch(resp: &EquityScreenResp) -> Result<RecordBatch, IpcError> {
    let status = status_json(
        &resp.source,
        resp.refreshing,
        json!({ "market": resp.market, "focus_sector": resp.focus_sector,
            "focus_industry": resp.focus_industry, "taxonomy": "screener" }),
    );
    let rows: Vec<_> = resp
        .groups
        .iter()
        .map(|g| {
            let mut r = row(None, g);
            r.insert("leaders".to_owned(), json!(g.leaders.join(", ")));
            r
        })
        .collect();
    build(SECTORS, &rows, status, resp.source.personal_use)
}

/// The `eq.screen` batch.
///
/// # Errors
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn screen_batch(resp: &EquityScreenResp) -> Result<RecordBatch, IpcError> {
    let status = status_json(
        &resp.source,
        resp.refreshing,
        json!({ "market": resp.market, "total": resp.total, "sectors": resp.sectors }),
    );
    let rows: Vec<_> = resp.rows.iter().map(|r| row(None, r)).collect();
    build(SCREEN, &rows, status, resp.source.personal_use)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use arrow_array::Array;
    use sentinel_core::equity::{AnalystDto, RecTrendDto};
    use std::collections::BTreeMap;

    fn args(dataset: &str, key: &str, params: &[(&str, &str)]) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.to_owned(),
            key: key.to_owned(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            as_of_utc: Some("2026-12-09T12:00:00Z".to_owned()),
        }
    }

    #[test]
    fn requests_are_validated_before_the_host() {
        let ok = summary_request(&args(
            "eq.analyst",
            "BBG000B9XRY4",
            &[("ticker", "petr4"), ("exchange", "b3")],
        ))
        .unwrap();
        assert_eq!((ok.ticker.as_str(), ok.exchange.as_str()), ("PETR4", "B3"));
        assert_eq!(ok.section, "analyst");
        assert!(summary_request(&args(
            "eq.analyst",
            "x",
            &[("ticker", "A.B"), ("exchange", "US")]
        ))
        .is_err());
        assert!(summary_request(&args(
            "eq.analyst",
            "x",
            &[("ticker", "A"), ("exchange", "US"), ("x", "1")]
        ))
        .is_err());
        let screen = screen_request(&args(
            "eq.screen",
            "EQS.BR",
            &[
                ("pe_max", "15"),
                ("desc", "0"),
                ("limit", "50"),
                ("sector", "Finance"),
            ],
        ))
        .unwrap();
        assert_eq!(screen.market, "BR");
        assert_eq!(screen.pe_max, Some(15.0));
        assert!(!screen.descending);
        assert_eq!(screen.sector.as_deref(), Some("Finance"));
        assert!(screen_request(&args("eq.screen", "EQS.US", &[("pe_max", "abc")])).is_err());
        assert!(screen_request(&args("eq.screen", "SCREEN", &[])).is_err());
    }

    #[test]
    fn analyst_rows_carry_kind_and_status_metadata() {
        let resp = EquitySummaryResp {
            ticker: "AAPL".into(),
            exchange: "US".into(),
            section: "analyst".into(),
            symbol: Some("AAPL".into()),
            name: Some("Synthetic".into()),
            currency: Some("USD".into()),
            financial_currency: None,
            refreshing: false,
            source: MonitorSourceDto {
                state: IndexRowState::Live,
                reason: None,
                source: Some("yahoo".into()),
                personal_use: true,
                known_at: Some("2026-12-09T12:00:00Z".into()),
                delay_minutes: None,
            },
            analyst: Some(AnalystDto {
                target_mean: Some(10.0),
                analysts: Some(3),
                trend: vec![RecTrendDto {
                    period: "0m".into(),
                    strong_buy: 1,
                    buy: 2,
                    hold: 0,
                    sell: 0,
                    strong_sell: 0,
                }],
                ..Default::default()
            }),
            estimates: None,
            earnings: None,
            dividends: None,
            holders: None,
            short: None,
            model: None,
            events: None,
        };
        let batch = summary_batch(DATASET_ANALYST, &resp).unwrap();
        assert_eq!(batch.num_rows(), 2);
        let kind = batch
            .column_by_name("kind")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        assert_eq!((kind.value(0), kind.value(1)), ("target", "trend"));
        let target = batch
            .column_by_name("target_mean")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert_eq!(target.value(0), 10.0);
        assert!(target.is_null(1));
        let meta = batch.schema().metadata().clone();
        assert_eq!(meta.get(USE_CLASS_METADATA_KEY).unwrap(), "personal_use");
        let status: Value = serde_json::from_str(meta.get(STATUS_METADATA_KEY).unwrap()).unwrap();
        assert_eq!(status["state"], "live");
        assert_eq!(status["name"], "Synthetic");
    }
}
