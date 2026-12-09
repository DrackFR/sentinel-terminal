//! Monitor datasets of `fetch_dataset_arrow` for `CRYP`, `TOP`/`N` and `CENB`
//! (SPEC-0021 Amendment A4), served by the host's `market.crypto_snapshot`,
//! `news.backlog` and `cb.snapshot` ops (Rule S4: the host owns the data; this module
//! only validates, routes and encodes Arrow).
//!
//! | Dataset | Key | Columns |
//! |---|---|---|
//! | `crypto.snapshot` | `CRYP.DEFAULT` | one row per instrument (A4, additive) |
//! | `crypto.session_ref` | `CRYP.DEFAULT` | SPEC-0021 §4.2 (frozen) |
//! | `crypto.bars` | `CRYP.DEFAULT`; `interval` `15m` \| `1d` | SPEC-0021 §4.2 (frozen) |
//! | `news.backlog` | channel or `*`; `category`, `region`, `coverage`, `query`, `limit` | C6 |
//! | `news.sources` | `*` | one row per news source (A4, additive) |
//! | `cb.metrics` / `cb.forecasts` | `BCB` \| `FED` \| `ECB` | A4, additive |
//! | `cb.decisions` / `cb.calendar` | bank | SPEC-0021 §4.2 (frozen) |

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::{
    ArrayRef, BooleanArray, Float64Array, Int16Array, Int64Array, RecordBatch, StringArray,
    TimestampNanosecondArray, UInt32Array, UInt8Array,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use sentinel_core::news::news_item_arrow_schema;
use sentinel_core::shp1::{
    CbSnapshotReq, CbSnapshotResp, ControlOp, CryptoRowKind, CryptoSnapshotReq, CryptoSnapshotResp,
    IndexRowState, NewsBacklogReq, NewsBacklogResp, CB_BANKS, MAX_NEWS_BACKLOG_LIMIT,
    UNIVERSE_CRYP_DEFAULT,
};
use sentinel_core::{PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY};

use crate::arrow_ipc::encode_stream;
use crate::commands::storage::{parse_as_of, DatasetArrowArgs};
use crate::datahub::clock::to_ns;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// Datasets this module serves.
pub const MONITOR_DATASETS: [&str; 9] = [
    "crypto.snapshot",
    "crypto.session_ref",
    "crypto.bars",
    "news.backlog",
    "news.sources",
    "cb.metrics",
    "cb.decisions",
    "cb.calendar",
    "cb.forecasts",
];

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_monitor_dataset(dataset: &str) -> bool {
    MONITOR_DATASETS.contains(&dataset)
}

fn protocol() -> IpcError {
    IpcError::host("HOST_PROTOCOL")
}

fn no_params(args: &DatasetArrowArgs, allowed: &[&str]) -> Result<(), IpcError> {
    match args.params.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(name) => Err(IpcError::invalid_argument(name, "unknown parameter")),
        None => Ok(()),
    }
}

fn as_of(args: &DatasetArrowArgs) -> Result<String, IpcError> {
    parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default()).map(|t| t.to_string())
}

/// Serves a monitor dataset through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn monitor_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let batch = match args.dataset.split('.').next() {
        Some("crypto") => {
            let req = crypto_request(args)?;
            let resp: CryptoSnapshotResp = host.call(ControlOp::MarketCryptoSnapshot, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            match args.dataset.as_str() {
                "crypto.session_ref" => crypto_session_ref_batch(&resp),
                "crypto.bars" => {
                    crypto_bars_batch(&resp, args.params.get("interval").map(String::as_str))
                }
                _ => crypto_snapshot_batch(&resp),
            }?
        }
        Some("news") => {
            let req = news_request(args)?;
            let resp: NewsBacklogResp = host.call(ControlOp::NewsBacklog, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            if args.dataset == "news.sources" {
                news_sources_batch(&resp)?
            } else {
                news_backlog_batch(&resp)?
            }
        }
        _ => {
            let req = cb_request(args)?;
            let resp: CbSnapshotResp = host.call(ControlOp::CbSnapshot, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            match args.dataset.as_str() {
                "cb.decisions" => cb_decisions_batch(&resp),
                "cb.calendar" => cb_calendar_batch(&resp),
                "cb.forecasts" => cb_forecasts_batch(&resp),
                _ => cb_metrics_batch(&resp),
            }?
        }
    };
    encode_stream(&batch).map_err(|_| protocol())
}

// ------------------------------------------------------------------- requests

/// `CRYP.DEFAULT`, `asOfUtc` (D3); `crypto.bars` takes `interval` (`15m` | `1d`) and
/// `sessions` (accepted, the host decides the window).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn crypto_request(args: &DatasetArrowArgs) -> Result<CryptoSnapshotReq, IpcError> {
    let as_of = as_of(args)?;
    if args.key != UNIVERSE_CRYP_DEFAULT {
        return Err(IpcError::invalid_argument("key", "must be CRYP.DEFAULT"));
    }
    if args.dataset == "crypto.bars" {
        no_params(args, &["interval", "sessions"])?;
        if let Some(i) = args.params.get("interval") {
            if !matches!(i.as_str(), "15m" | "1d") {
                return Err(IpcError::invalid_argument("interval", "must be 15m or 1d"));
            }
        }
    } else {
        no_params(args, &[])?;
    }
    Ok(CryptoSnapshotReq {
        universe: UNIVERSE_CRYP_DEFAULT.to_owned(),
        as_of,
    })
}

/// Channel (`*` = all), `category`, `region`, `coverage` (comma-separated FIGIs),
/// `query`, `limit` (1..=500, default 200), `asOfUtc` (D3).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn news_request(args: &DatasetArrowArgs) -> Result<NewsBacklogReq, IpcError> {
    let as_of = as_of(args)?;
    no_params(args, &["category", "region", "coverage", "query", "limit"])?;
    let get = |k: &str| {
        args.params
            .get(k)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let limit = match get("limit") {
        Some(l) => l
            .parse::<u32>()
            .ok()
            .filter(|l| (1..=MAX_NEWS_BACKLOG_LIMIT).contains(l))
            .ok_or_else(|| IpcError::invalid_argument("limit", "must be 1..=500"))?,
        None => 200,
    };
    let channel = match args.key.as_str() {
        "" | "*" => None,
        c => Some(c.to_owned()),
    };
    let req = NewsBacklogReq {
        channel,
        category: get("category"),
        region: get("region"),
        query: get("query"),
        figis: get("coverage").map(|c| c.split(',').map(|f| f.trim().to_owned()).collect()),
        limit,
        as_of,
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("params", "bad news.backlog request"))?;
    Ok(req)
}

/// `BCB` | `FED` | `ECB`, `asOfUtc` (D3), no params.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn cb_request(args: &DatasetArrowArgs) -> Result<CbSnapshotReq, IpcError> {
    let as_of = as_of(args)?;
    no_params(args, &[])?;
    if !CB_BANKS.contains(&args.key.as_str()) {
        return Err(IpcError::invalid_argument("key", "must be BCB, FED or ECB"));
    }
    Ok(CbSnapshotReq {
        bank: args.key.clone(),
        as_of,
    })
}

// -------------------------------------------------------------------- helpers

fn state_name(state: IndexRowState) -> &'static str {
    match state {
        IndexRowState::Live => "live",
        IndexRowState::Eod => "eod",
        IndexRowState::Pending => "pending",
        IndexRowState::Unavailable => "unavailable",
    }
}

fn rfc_ns(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|v| v.parse::<jiff::Timestamp>().ok())
        .map(to_ns)
}

fn ts_col(values: impl Iterator<Item = Option<i64>>) -> ArrayRef {
    Arc::new(
        values
            .collect::<TimestampNanosecondArray>()
            .with_timezone("UTC"),
    )
}

fn ts_type() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

fn f64s(values: impl Iterator<Item = Option<f64>>) -> ArrayRef {
    Arc::new(values.collect::<Float64Array>())
}

fn strs<'a>(values: impl Iterator<Item = Option<&'a str>>) -> ArrayRef {
    Arc::new(values.collect::<StringArray>())
}

fn batch(columns: Vec<(Field, ArrayRef)>, personal_use: bool) -> Result<RecordBatch, IpcError> {
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) = columns.into_iter().unzip();
    let mut schema = Schema::new(fields);
    if personal_use {
        schema = schema.with_metadata(HashMap::from([(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        )]));
    }
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| protocol())
}

fn field(name: &str, ty: DataType, nullable: bool) -> Field {
    Field::new(name, ty, nullable)
}

// --------------------------------------------------------------------- crypto

/// `crypto.snapshot`: one row per instrument of `CRYP.DEFAULT`.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn crypto_snapshot_batch(resp: &CryptoSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.rows;
    let f = |get: fn(&sentinel_core::shp1::CryptoRowDto) -> Option<f64>| f64s(rows.iter().map(get));
    batch(
        vec![
            (
                field("instrument", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.instrument.as_str()))),
            ),
            (
                field("kind", DataType::Utf8, false),
                strs(rows.iter().map(|r| {
                    Some(match r.kind {
                        CryptoRowKind::Coin => "coin",
                        CryptoRowKind::Perp => "perp",
                    })
                })),
            ),
            (
                field("state", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(state_name(r.state)))),
            ),
            (
                field("reason", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.reason.as_deref())),
            ),
            (field("last", DataType::Float64, true), f(|r| r.last)),
            (
                field("last_ns", ts_type(), true),
                ts_col(rows.iter().map(|r| rfc_ns(r.last_at.as_deref()))),
            ),
            (
                field("index_price", DataType::Float64, true),
                f(|r| r.index_price),
            ),
            (
                field("mark_price", DataType::Float64, true),
                f(|r| r.mark_price),
            ),
            (
                field("funding_rate", DataType::Float64, true),
                f(|r| r.funding_rate),
            ),
            (
                field("funding_interval_h", DataType::Float64, true),
                f(|r| r.funding_interval_hours),
            ),
            (
                field("funding_8h", DataType::Float64, true),
                f(|r| r.funding_8h),
            ),
            (
                field("funding_apr", DataType::Float64, true),
                f(|r| r.funding_apr),
            ),
            (
                field("open_interest_base", DataType::Float64, true),
                f(|r| r.open_interest_base),
            ),
            (
                field("open_interest_usd", DataType::Float64, true),
                f(|r| r.open_interest_usd),
            ),
            (
                field("open_utc", DataType::Float64, true),
                f(|r| r.open_utc),
            ),
            (
                field("prev_close", DataType::Float64, true),
                f(|r| r.prev_close),
            ),
            (field("hi_24h", DataType::Float64, true), f(|r| r.hi_24h)),
            (field("lo_24h", DataType::Float64, true), f(|r| r.lo_24h)),
            (
                field("close_24h_ago", DataType::Float64, true),
                f(|r| r.close_24h_ago),
            ),
            (
                field("known_at_ns", ts_type(), true),
                ts_col(rows.iter().map(|r| rfc_ns(r.known_at.as_deref()))),
            ),
            (
                field("refreshing", DataType::Boolean, false),
                Arc::new(BooleanArray::from(vec![resp.refreshing; rows.len()])),
            ),
        ],
        false,
    )
}

/// `crypto.session_ref` (SPEC-0021 §4.2 frozen columns).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn crypto_session_ref_batch(resp: &CryptoSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.rows;
    let f = |get: fn(&sentinel_core::shp1::CryptoRowDto) -> Option<f64>| f64s(rows.iter().map(get));
    batch(
        vec![
            (
                field("instrument", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.instrument.as_str()))),
            ),
            (
                field("open_utc", DataType::Float64, true),
                f(|r| r.open_utc),
            ),
            (
                field("prev_close", DataType::Float64, true),
                f(|r| r.prev_close),
            ),
            (field("hi_24h", DataType::Float64, true), f(|r| r.hi_24h)),
            (field("lo_24h", DataType::Float64, true), f(|r| r.lo_24h)),
            (
                field("close_24h_ago", DataType::Float64, true),
                f(|r| r.close_24h_ago),
            ),
        ],
        false,
    )
}

/// `crypto.bars` (frozen columns): the 15-minute sparkline (`interval=15m`, default) or
/// the closed daily closes (`interval=1d`), oldest first per instrument.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn crypto_bars_batch(
    resp: &CryptoSnapshotResp,
    interval: Option<&str>,
) -> Result<RecordBatch, IpcError> {
    let daily = interval == Some("1d");
    let (mut instrument, mut ts, mut close) = (Vec::new(), Vec::new(), Vec::new());
    for r in &resp.rows {
        let points = if daily { &r.daily } else { &r.spark };
        for p in points {
            instrument.push(Some(r.instrument.as_str()));
            ts.push(p.at.saturating_mul(1_000_000_000));
            close.push(Some(p.close));
        }
    }
    batch(
        vec![
            (
                field("instrument", DataType::Utf8, false),
                strs(instrument.into_iter()),
            ),
            (
                field("ts_ns", DataType::Int64, false),
                Arc::new(Int64Array::from(ts)),
            ),
            (
                field("close", DataType::Float64, false),
                f64s(close.into_iter()),
            ),
        ],
        false,
    )
}

// ----------------------------------------------------------------------- news

/// `news.backlog`: the C6 schema (SPEC-0032 §4.3), newest first as the host selected.
/// Personal-use rows carry `export_class = personal_use`; the schema is labelled when
/// any row is.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn news_backlog_batch(resp: &NewsBacklogResp) -> Result<RecordBatch, IpcError> {
    let items = &resp.items;
    let s = |get: fn(&sentinel_core::shp1::NewsItemDto) -> &str| -> ArrayRef {
        Arc::new(StringArray::from_iter_values(items.iter().map(get)))
    };
    let o = |get: fn(&sentinel_core::shp1::NewsItemDto) -> Option<&str>| -> ArrayRef {
        strs(items.iter().map(get))
    };
    let arrays: Vec<ArrayRef> = vec![
        s(|i| &i.id),
        Arc::new(Int64Array::from_iter_values(
            items.iter().map(|i| i.published_ns),
        )),
        Arc::new(Int64Array::from_iter_values(
            items.iter().map(|i| i.received_ns),
        )),
        s(|i| &i.source),
        s(|i| &i.source_class),
        s(|i| &i.headline),
        o(|i| i.summary.as_deref()),
        o(|i| i.url.as_deref()),
        s(|i| &i.tickers),
        s(|i| &i.figis),
        s(|i| &i.category),
        o(|i| i.region.as_deref()),
        o(|i| i.sector.as_deref()),
        s(|i| &i.lang),
        Arc::new(
            items
                .iter()
                .map(|i| i.severity_hint)
                .collect::<UInt8Array>(),
        ),
        s(|i| &i.provider),
        Arc::new(UInt32Array::from_iter_values(
            items.iter().map(|i| i.version),
        )),
        s(|i| &i.published_basis),
        s(|i| &i.export_class),
        o(|i| i.attribution.as_deref()),
    ];
    let mut schema = news_item_arrow_schema();
    if items.iter().any(|i| i.personal_use) {
        schema = schema.with_metadata(HashMap::from([(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        )]));
    }
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| protocol())
}

/// `news.sources`: one row per news source (state, reason, personal use, last poll).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn news_sources_batch(resp: &NewsBacklogResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.sources;
    batch(
        vec![
            (
                field("provider", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.provider.as_str()))),
            ),
            (
                field("channel", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.channel.as_str()))),
            ),
            (
                field("state", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.state.as_str()))),
            ),
            (
                field("reason", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.reason.as_deref())),
            ),
            (
                field("personal_use", DataType::Boolean, false),
                Arc::new(BooleanArray::from(
                    rows.iter().map(|r| r.personal_use).collect::<Vec<_>>(),
                )),
            ),
            (
                field("last_ok_ns", ts_type(), true),
                ts_col(rows.iter().map(|r| rfc_ns(r.last_ok_at.as_deref()))),
            ),
            (
                field("items", DataType::UInt32, false),
                Arc::new(UInt32Array::from_iter_values(rows.iter().map(|r| r.items))),
            ),
            (
                field("refreshing", DataType::Boolean, false),
                Arc::new(BooleanArray::from(vec![resp.refreshing; rows.len()])),
            ),
        ],
        false,
    )
}

// ------------------------------------------------------------------------- cb

/// `cb.metrics`: the key figures of a bank (value or the reason it has none).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn cb_metrics_batch(resp: &CbSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.metrics;
    batch(
        vec![
            (
                field("key", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.key.as_str()))),
            ),
            (
                field("label", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.label.as_str()))),
            ),
            (
                field("value", DataType::Float64, true),
                f64s(rows.iter().map(|r| r.value)),
            ),
            (
                field("unit", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.unit.as_str()))),
            ),
            (
                field("date", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.date.as_deref())),
            ),
            (
                field("source", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.source.as_deref())),
            ),
            (
                field("reason", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.reason.as_deref())),
            ),
            (
                field("known_at_ns", ts_type(), true),
                ts_col(rows.iter().map(|r| rfc_ns(r.known_at.as_deref()))),
            ),
            (
                field("instrument", DataType::Utf8, false),
                strs(rows.iter().map(|_| Some(resp.instrument.as_str()))),
            ),
            (
                field("refreshing", DataType::Boolean, false),
                Arc::new(BooleanArray::from(vec![resp.refreshing; rows.len()])),
            ),
        ],
        false,
    )
}

/// `cb.decisions` (SPEC-0021 §4.2 frozen columns), newest first.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn cb_decisions_batch(resp: &CbSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.decisions;
    batch(
        vec![
            (
                field("decision_date", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.decision_date.as_str()))),
            ),
            (
                field("rate", DataType::Float64, false),
                f64s(rows.iter().map(|r| Some(r.rate))),
            ),
            (
                field("change_bp", DataType::Float64, false),
                f64s(rows.iter().map(|r| Some(r.change_bp))),
            ),
            (
                field("lower", DataType::Float64, true),
                f64s(rows.iter().map(|r| r.lower)),
            ),
            (
                field("upper", DataType::Float64, true),
                f64s(rows.iter().map(|r| r.upper)),
            ),
            (
                field("deposit", DataType::Float64, true),
                f64s(rows.iter().map(|r| r.deposit)),
            ),
            (
                field("lending", DataType::Float64, true),
                f64s(rows.iter().map(|r| r.lending)),
            ),
            (
                field("vote", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.vote.as_deref())),
            ),
        ],
        false,
    )
}

/// `cb.calendar` (SPEC-0021 §4.2 frozen columns), oldest first.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn cb_calendar_batch(resp: &CbSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.calendar;
    batch(
        vec![
            (
                field("event_ts_utc", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.event_ts_utc.as_str()))),
            ),
            (
                field("kind", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.kind.as_str()))),
            ),
            (
                field("title", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.title.as_str()))),
            ),
            (
                field("status", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.status.as_str()))),
            ),
        ],
        false,
    )
}

/// `cb.forecasts`: the actual / projection grid (`row`, `year`, `value`, `projection`).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn cb_forecasts_batch(resp: &CbSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.forecasts;
    batch(
        vec![
            (
                field("row", DataType::Utf8, false),
                strs(rows.iter().map(|r| Some(r.row.as_str()))),
            ),
            (
                field("year", DataType::Int16, false),
                Arc::new(Int16Array::from_iter_values(rows.iter().map(|r| r.year))),
            ),
            (
                field("value", DataType::Float64, true),
                f64s(rows.iter().map(|r| r.value)),
            ),
            (
                field("projection", DataType::Boolean, false),
                Arc::new(BooleanArray::from(
                    rows.iter().map(|r| r.projection).collect::<Vec<_>>(),
                )),
            ),
            (
                field("source", DataType::Utf8, true),
                strs(rows.iter().map(|r| r.source.as_deref())),
            ),
        ],
        false,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::BTreeMap;

    use super::*;
    use sentinel_core::shp1::{
        CbEventDto, CbMetricDto, CryptoRowDto, NewsItemDto, NewsSourceStatusDto, SparkPointDto,
    };

    fn args(dataset: &str, key: &str, params: &[(&str, &str)]) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.to_owned(),
            key: key.to_owned(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            as_of_utc: Some("2026-12-08T18:00:00Z".to_owned()),
        }
    }

    #[test]
    fn requests_validate_keys_params_and_the_cutoff() {
        assert!(crypto_request(&args("crypto.snapshot", "CRYP.DEFAULT", &[])).is_ok());
        assert!(crypto_request(&args("crypto.snapshot", "WEI.CASH", &[])).is_err());
        assert!(
            crypto_request(&args("crypto.bars", "CRYP.DEFAULT", &[("interval", "1d")])).is_ok()
        );
        assert!(
            crypto_request(&args("crypto.bars", "CRYP.DEFAULT", &[("interval", "1h")])).is_err()
        );
        assert!(crypto_request(&args("crypto.snapshot", "CRYP.DEFAULT", &[("x", "1")])).is_err());
        let news = news_request(&args(
            "news.backlog",
            "cb.fed",
            &[
                ("category", "Central banks"),
                ("limit", "50"),
                ("coverage", ""),
            ],
        ))
        .unwrap();
        assert_eq!(news.channel.as_deref(), Some("cb.fed"));
        assert_eq!(news.limit, 50);
        assert!(news.figis.is_none());
        assert!(news_request(&args("news.backlog", "*", &[]))
            .unwrap()
            .channel
            .is_none());
        assert!(news_request(&args("news.backlog", "*", &[("limit", "501")])).is_err());
        assert!(news_request(&args("news.backlog", "*", &[("sector", "Tech")])).is_err());
        assert!(cb_request(&args("cb.metrics", "FED", &[])).is_ok());
        assert!(cb_request(&args("cb.metrics", "BOJ", &[])).is_err());
        let mut no_cutoff = args("cb.metrics", "FED", &[]);
        no_cutoff.as_of_utc = None;
        assert!(cb_request(&no_cutoff).is_err());
        assert!(is_monitor_dataset("cb.calendar") && !is_monitor_dataset("mkt.index_snapshot"));
    }

    fn crypto_row() -> CryptoRowDto {
        CryptoRowDto {
            instrument: "spot:BTC".to_owned(),
            kind: CryptoRowKind::Coin,
            state: IndexRowState::Live,
            reason: None,
            last: Some(90_000.0),
            last_at: Some("2026-12-08T17:59:55Z".to_owned()),
            index_price: Some(90_000.0),
            mark_price: None,
            funding_rate: None,
            funding_interval_hours: None,
            funding_8h: None,
            funding_apr: None,
            open_interest_base: None,
            open_interest_usd: None,
            open_utc: Some(89_500.0),
            prev_close: Some(89_400.0),
            hi_24h: Some(91_000.0),
            lo_24h: Some(88_000.0),
            close_24h_ago: Some(89_000.0),
            known_at: Some("2026-12-08T18:00:00Z".to_owned()),
            spark: vec![SparkPointDto {
                at: 1_765_216_800,
                close: 90_000.0,
            }],
            daily: vec![
                SparkPointDto {
                    at: 1_765_065_600,
                    close: 89_000.0,
                },
                SparkPointDto {
                    at: 1_765_152_000,
                    close: 89_400.0,
                },
            ],
        }
    }

    #[test]
    fn crypto_batches_follow_the_frozen_columns() {
        let resp = CryptoSnapshotResp {
            universe: UNIVERSE_CRYP_DEFAULT.to_owned(),
            refreshing: false,
            rows: vec![crypto_row()],
        };
        let refs = crypto_session_ref_batch(&resp).unwrap();
        let names: Vec<&str> = refs
            .schema_ref()
            .fields()
            .iter()
            .map(|f| f.name().as_str())
            .collect();
        assert_eq!(
            names,
            [
                "instrument",
                "open_utc",
                "prev_close",
                "hi_24h",
                "lo_24h",
                "close_24h_ago"
            ]
        );
        let bars = crypto_bars_batch(&resp, Some("1d")).unwrap();
        assert_eq!(bars.num_rows(), 2);
        assert_eq!(crypto_bars_batch(&resp, None).unwrap().num_rows(), 1);
        let snap = crypto_snapshot_batch(&resp).unwrap();
        assert_eq!(snap.num_rows(), 1);
        assert!(snap.schema_ref().field_with_name("funding_8h").is_ok());
    }

    #[test]
    fn news_and_cb_batches_encode() {
        let item = NewsItemDto {
            id: "n1".to_owned(),
            published_ns: 1,
            received_ns: 2,
            source: "Synthetic".to_owned(),
            source_class: "Central bank".to_owned(),
            headline: "Synthetic headline".to_owned(),
            summary: None,
            url: Some("https://example.org/a".to_owned()),
            tickers: String::new(),
            figis: String::new(),
            category: "Central banks".to_owned(),
            region: Some("EMEA".to_owned()),
            sector: None,
            lang: "en".to_owned(),
            severity_hint: None,
            provider: "ecb_press".to_owned(),
            version: 1,
            published_basis: "source".to_owned(),
            export_class: "personal_use".to_owned(),
            attribution: None,
            personal_use: true,
        };
        let resp = NewsBacklogResp {
            refreshing: false,
            sources: vec![NewsSourceStatusDto {
                provider: "ecb_press".to_owned(),
                channel: "cb.ecb".to_owned(),
                state: "ok".to_owned(),
                reason: None,
                personal_use: true,
                last_ok_at: Some("2026-12-08T18:00:00Z".to_owned()),
                items: 1,
            }],
            items: vec![item],
        };
        let b = news_backlog_batch(&resp).unwrap();
        assert_eq!(b.schema_ref().fields(), news_item_arrow_schema().fields());
        assert_eq!(
            b.schema_ref()
                .metadata()
                .get(USE_CLASS_METADATA_KEY)
                .map(String::as_str),
            Some(PERSONAL_USE_METADATA_VALUE)
        );
        assert_eq!(news_sources_batch(&resp).unwrap().num_rows(), 1);
        let cb = CbSnapshotResp {
            bank: "FED".to_owned(),
            refreshing: false,
            instrument: "Fed funds target range".to_owned(),
            metrics: vec![CbMetricDto {
                key: "policy_rate".to_owned(),
                label: "Fed funds target (upper)".to_owned(),
                value: None,
                unit: "%".to_owned(),
                date: None,
                source: None,
                reason: Some("MISSING_CREDENTIAL".to_owned()),
                known_at: None,
            }],
            decisions: Vec::new(),
            calendar: vec![CbEventDto {
                event_ts_utc: "2026-12-09T19:00:00Z".to_owned(),
                kind: "decision".to_owned(),
                title: "FOMC".to_owned(),
                status: "scheduled".to_owned(),
            }],
            forecasts: Vec::new(),
        };
        let cal = cb_calendar_batch(&cb).unwrap();
        let names: Vec<&str> = cal
            .schema_ref()
            .fields()
            .iter()
            .map(|f| f.name().as_str())
            .collect();
        assert_eq!(names, ["event_ts_utc", "kind", "title", "status"]);
        assert_eq!(cb_metrics_batch(&cb).unwrap().num_rows(), 1);
        assert_eq!(cb_decisions_batch(&cb).unwrap().num_rows(), 0);
        assert_eq!(cb_forecasts_batch(&cb).unwrap().num_rows(), 0);
    }
}
