//! Market-monitor datasets of `fetch_dataset_arrow` (SPEC-0021 Amendments A2 and A3,
//! SPEC-0011 §4.8.4 Amendment): `mkt.index_snapshot` and `mkt.bars_sparse` for the
//! universes `WEI.CASH` and `GLCO.DEFAULT` (host op `market.index_snapshot`),
//! `mkt.movers` (`market.movers`), `mkt.heatmap` (`market.heatmap`) and `mkt.grid_bars`
//! (`market.bars`). Rule S4: the host owns the data; this module only routes and encodes
//! Arrow. The per-answer state (source, reason, capture time) of the screener and grid
//! datasets rides the schema metadata key `sentinel.status` (a small JSON object).

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::{
    ArrayRef, BooleanArray, Float64Array, RecordBatch, StringArray, TimestampNanosecondArray,
    UInt32Array,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use sentinel_core::shp1::{
    BarsReq, BarsResp, ControlOp, HeatmapReq, HeatmapResp, IndexRowState, IndexSnapshotReq,
    IndexSnapshotResp, MonitorSourceDto, MoversReq, MoversResp, SNAPSHOT_UNIVERSES,
};
use sentinel_core::{PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY};

use crate::arrow_ipc::encode_stream;
use crate::commands::storage::{parse_as_of, DatasetArrowArgs};
use crate::datahub::clock::to_ns;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// One row per index: level, session and reference closes, provenance and state.
pub const DATASET_INDEX_SNAPSHOT: &str = "mkt.index_snapshot";
/// Batched sparkline closes (`instrument`, `ts_ns`, `close`; SPEC-0021 §4.2).
pub const DATASET_BARS_SPARSE: &str = "mkt.bars_sparse";
/// Ranked movers of a market (`MOST`).
pub const DATASET_MOVERS: &str = "mkt.movers";
/// An index's members with sector, change and size (`IMAP`).
pub const DATASET_HEATMAP: &str = "mkt.heatmap";
/// OHLC bars of a page of instruments (`GRID`).
pub const DATASET_GRID_BARS: &str = "mkt.grid_bars";
/// Market datasets this module serves.
pub const MARKET_DATASETS: [&str; 5] = [
    DATASET_INDEX_SNAPSHOT,
    DATASET_BARS_SPARSE,
    DATASET_MOVERS,
    DATASET_HEATMAP,
    DATASET_GRID_BARS,
];
/// Schema-metadata key of the answer's state (JSON).
pub const STATUS_METADATA_KEY: &str = "sentinel.status";
/// Per-row `use_class` of an official source.
const OFFICIAL: &str = "official";

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_market_dataset(dataset: &str) -> bool {
    MARKET_DATASETS.contains(&dataset)
}

/// Validates the arguments: `asOfUtc` (D3), a snapshot universe key and no params.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn snapshot_request(args: &DatasetArrowArgs) -> Result<IndexSnapshotReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    if !SNAPSHOT_UNIVERSES.contains(&args.key.as_str()) {
        return Err(IpcError::invalid_argument(
            "key",
            "must be WEI.CASH, GLCO.DEFAULT or GMM.DEFAULT",
        ));
    }
    if let Some(name) = args
        .params
        .keys()
        .find(|k| !matches!(k.as_str(), "interval" | "sessions"))
    {
        return Err(IpcError::invalid_argument(name, "unknown parameter"));
    }
    Ok(IndexSnapshotReq {
        universe: args.key.clone(),
        as_of: as_of.to_string(),
    })
}

fn only_params(args: &DatasetArrowArgs, allowed: &[&str]) -> Result<(), IpcError> {
    match args.params.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(name) => Err(IpcError::invalid_argument(name, "unknown parameter")),
        None => Ok(()),
    }
}

fn param<'a>(args: &'a DatasetArrowArgs, name: &str, default: &'a str) -> &'a str {
    args.params.get(name).map_or(default, String::as_str)
}

/// `mkt.movers` arguments: key `MOST.<universe>`, params `market` (default `US`),
/// `window` (default `1D`), `n` (default 5). The host validates the closed sets.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn movers_request(args: &DatasetArrowArgs) -> Result<MoversReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    if !args.key.starts_with("MOST.") {
        return Err(IpcError::invalid_argument("key", "must be MOST.<universe>"));
    }
    only_params(args, &["market", "window", "n", "direction"])?;
    let n = param(args, "n", "5")
        .parse::<u32>()
        .map_err(|_| IpcError::invalid_argument("n", "must be a number"))?;
    let req = MoversReq {
        market: param(args, "market", "US").to_owned(),
        window: param(args, "window", "1D").to_owned(),
        n,
        as_of: as_of.to_string(),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("params", "unsupported market, window or n"))?;
    Ok(req)
}

/// `mkt.heatmap` arguments: key `IDX.SP500` | `IDX.NDX` | `IDX.DJI` | `IDX.IBOV`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn heatmap_request(args: &DatasetArrowArgs) -> Result<HeatmapReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    only_params(args, &[])?;
    let index = match args.key.as_str() {
        "IDX.SP500" => "SPX",
        "IDX.NDX" => "NDX",
        "IDX.DJI" => "DJI",
        "IDX.IBOV" => "IBOV",
        _ => {
            return Err(IpcError::invalid_argument(
                "key",
                "must be IDX.SP500, IDX.NDX, IDX.DJI or IDX.IBOV",
            ))
        }
    };
    Ok(HeatmapReq {
        index: index.to_owned(),
        as_of: as_of.to_string(),
    })
}

/// `mkt.grid_bars` arguments: key `GRID.<universe>`, params `ids` (comma-separated
/// instrument ids of the visible page) and `range` (default `1D`).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn grid_request(args: &DatasetArrowArgs) -> Result<BarsReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    if !args.key.starts_with("GRID.") {
        return Err(IpcError::invalid_argument("key", "must be GRID.<universe>"));
    }
    only_params(args, &["ids", "range", "interval"])?;
    let req = BarsReq {
        instruments: param(args, "ids", "")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        range: param(args, "range", "1D").to_owned(),
        as_of: as_of.to_string(),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("params", "bad ids or range"))?;
    Ok(req)
}

/// Serves a market dataset through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn market_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let protocol = |_| IpcError::host("HOST_PROTOCOL");
    let batch = match args.dataset.as_str() {
        DATASET_MOVERS => {
            let req = movers_request(args)?;
            let resp: MoversResp = host.call(ControlOp::MarketMovers, &req).await?;
            resp.validate().map_err(protocol)?;
            movers_batch(&resp)?
        }
        DATASET_HEATMAP => {
            let req = heatmap_request(args)?;
            let resp: HeatmapResp = host.call(ControlOp::MarketHeatmap, &req).await?;
            resp.validate().map_err(protocol)?;
            heatmap_batch(&resp)?
        }
        DATASET_GRID_BARS => {
            let req = grid_request(args)?;
            let resp: BarsResp = host.call(ControlOp::MarketBars, &req).await?;
            resp.validate().map_err(protocol)?;
            grid_bars_batch(&resp)?
        }
        _ => {
            let req = snapshot_request(args)?;
            let resp: IndexSnapshotResp = host.call(ControlOp::MarketIndexSnapshot, &req).await?;
            resp.validate().map_err(protocol)?;
            if args.dataset == DATASET_BARS_SPARSE {
                bars_sparse_batch(&resp)?
            } else {
                index_snapshot_batch(&resp)?
            }
        }
    };
    encode_stream(&batch).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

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

fn ts_ns() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

/// The `mkt.index_snapshot` batch. Personal-use rows are labelled per row
/// (`use_class`) and, when any row is, on the schema (`sentinel.use_class`).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn index_snapshot_batch(resp: &IndexSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.rows;
    let f64_col = |get: fn(&sentinel_core::shp1::IndexSnapshotRowDto) -> Option<f64>| -> ArrayRef {
        Arc::new(rows.iter().map(get).collect::<Float64Array>())
    };
    let columns: Vec<(Field, ArrayRef)> = vec![
        (
            Field::new("instrument", DataType::Utf8, false),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.index_id.as_str()),
            )),
        ),
        (
            Field::new("source", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.source.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("use_class", DataType::Utf8, false),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| {
                if r.personal_use {
                    PERSONAL_USE_METADATA_VALUE
                } else {
                    OFFICIAL
                }
            }))),
        ),
        (
            Field::new("state", DataType::Utf8, false),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| state_name(r.state)),
            )),
        ),
        (
            Field::new("reason", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.reason.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("last", DataType::Float64, true),
            f64_col(|r| r.last),
        ),
        (
            Field::new("last_ns", ts_ns(), true),
            Arc::new(
                rows.iter()
                    .map(|r| rfc_ns(r.last_at.as_deref()))
                    .collect::<TimestampNanosecondArray>()
                    .with_timezone("UTC"),
            ),
        ),
        (
            Field::new("session_date", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.session_date.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("prev_close", DataType::Float64, true),
            f64_col(|r| r.prev_close),
        ),
        (
            Field::new("open", DataType::Float64, true),
            f64_col(|r| r.open),
        ),
        (
            Field::new("day_high", DataType::Float64, true),
            f64_col(|r| r.day_high),
        ),
        (
            Field::new("day_low", DataType::Float64, true),
            f64_col(|r| r.day_low),
        ),
        (
            Field::new("ytd_base", DataType::Float64, true),
            f64_col(|r| r.ytd_base),
        ),
        (
            Field::new("close_5d", DataType::Float64, true),
            f64_col(|r| r.close_5d),
        ),
        (
            Field::new("close_1m", DataType::Float64, true),
            f64_col(|r| r.close_1m),
        ),
        (
            Field::new("close_3m", DataType::Float64, true),
            f64_col(|r| r.close_3m),
        ),
        (
            Field::new("close_1y", DataType::Float64, true),
            f64_col(|r| r.close_1y),
        ),
        (
            Field::new("vol_30d", DataType::Float64, true),
            f64_col(|r| r.vol_30d),
        ),
        (
            Field::new("ma_50", DataType::Float64, true),
            f64_col(|r| r.ma_50),
        ),
        (
            Field::new("ma_200", DataType::Float64, true),
            f64_col(|r| r.ma_200),
        ),
        (
            Field::new("delay_min", DataType::UInt32, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.delay_minutes)
                    .collect::<UInt32Array>(),
            ),
        ),
        (
            Field::new("known_at_ns", ts_ns(), true),
            Arc::new(
                rows.iter()
                    .map(|r| rfc_ns(r.known_at.as_deref()))
                    .collect::<TimestampNanosecondArray>()
                    .with_timezone("UTC"),
            ),
        ),
        (
            Field::new("spark_interval", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.spark_interval.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("refreshing", DataType::Boolean, false),
            Arc::new(BooleanArray::from(vec![resp.refreshing; rows.len()])),
        ),
    ];
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) = columns.into_iter().unzip();
    let mut schema = Schema::new(fields);
    if rows.iter().any(|r| r.personal_use) {
        schema = schema.with_metadata(HashMap::from([(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        )]));
    }
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

/// The `mkt.bars_sparse` batch: every row's sparkline closes, oldest first.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn bars_sparse_batch(resp: &IndexSnapshotResp) -> Result<RecordBatch, IpcError> {
    let points = resp
        .rows
        .iter()
        .flat_map(|r| r.spark.iter().map(move |p| (r.index_id.as_str(), p)));
    let (mut instrument, mut ts, mut close) = (Vec::new(), Vec::new(), Vec::new());
    for (id, p) in points {
        instrument.push(id);
        ts.push(p.at.saturating_mul(1_000_000_000));
        close.push(p.close);
    }
    let schema = Schema::new(vec![
        Field::new("instrument", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("close", DataType::Float64, false),
    ]);
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            Arc::new(StringArray::from(instrument)),
            Arc::new(arrow_array::Int64Array::from(ts)),
            Arc::new(Float64Array::from(close)),
        ],
    )
    .map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

/// The `sentinel.status` JSON of a monitor source (plus extra fields).
fn status_json(source: &MonitorSourceDto, extra: serde_json::Value) -> String {
    let mut v = serde_json::json!({
        "state": state_name(source.state),
        "reason": source.reason,
        "source": source.source,
        "personal_use": source.personal_use,
        "known_at": source.known_at,
        "delay_minutes": source.delay_minutes,
    });
    if let (Some(obj), Some(more)) = (v.as_object_mut(), extra.as_object()) {
        obj.extend(more.clone());
    }
    v.to_string()
}

fn batch_with_metadata(
    columns: Vec<(Field, ArrayRef)>,
    status: String,
    personal_use: bool,
) -> Result<RecordBatch, IpcError> {
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) = columns.into_iter().unzip();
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

fn utf8(name: &str, values: Vec<Option<&str>>) -> (Field, ArrayRef) {
    (
        Field::new(name, DataType::Utf8, true),
        Arc::new(values.into_iter().collect::<StringArray>()),
    )
}

fn f64s(name: &str, values: Vec<Option<f64>>) -> (Field, ArrayRef) {
    (
        Field::new(name, DataType::Float64, true),
        Arc::new(values.into_iter().collect::<Float64Array>()),
    )
}

/// The `mkt.movers` batch: one row per ranked mover; the per-class states ride
/// `sentinel.status` (`{"refreshing", "classes": [{asset_class, state, …}]}`).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn movers_batch(resp: &MoversResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.rows;
    let classes: Vec<serde_json::Value> = resp
        .classes
        .iter()
        .map(|c| {
            let mut v: serde_json::Value =
                serde_json::from_str(&status_json(&c.source, serde_json::json!({})))
                    .unwrap_or_default();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("asset_class".into(), c.asset_class.clone().into());
                obj.insert("universe_size".into(), c.universe_size.into());
            }
            v
        })
        .collect();
    let status = serde_json::json!({
        "market": resp.market,
        "window": resp.window,
        "refreshing": resp.refreshing,
        "classes": classes,
    })
    .to_string();
    let personal = resp.classes.iter().any(|c| c.source.personal_use);
    let columns = vec![
        utf8(
            "instrument",
            rows.iter().map(|r| Some(r.instrument.as_str())).collect(),
        ),
        utf8(
            "symbol",
            rows.iter().map(|r| Some(r.symbol.as_str())).collect(),
        ),
        utf8("name", rows.iter().map(|r| Some(r.name.as_str())).collect()),
        utf8(
            "asset_class",
            rows.iter().map(|r| Some(r.asset_class.as_str())).collect(),
        ),
        f64s("last", rows.iter().map(|r| r.last).collect()),
        f64s("chg_pct", rows.iter().map(|r| Some(r.chg_pct)).collect()),
        f64s("chg_bp", rows.iter().map(|_| None).collect()),
        (
            Field::new("rank", DataType::Int32, false),
            Arc::new(
                rows.iter()
                    .map(|r| i32::try_from(r.rank).unwrap_or(i32::MAX))
                    .collect::<arrow_array::Int32Array>(),
            ),
        ),
        utf8(
            "direction",
            rows.iter().map(|r| Some(r.direction.as_str())).collect(),
        ),
        f64s("net", rows.iter().map(|r| r.net).collect()),
        f64s("volume", rows.iter().map(|r| r.volume).collect()),
        f64s(
            "traded_value",
            rows.iter().map(|r| r.traded_value).collect(),
        ),
        f64s("mcap_usd", rows.iter().map(|r| r.mcap_usd).collect()),
        utf8(
            "currency",
            rows.iter().map(|r| r.currency.as_deref()).collect(),
        ),
        utf8("sector", rows.iter().map(|r| r.sector.as_deref()).collect()),
    ];
    batch_with_metadata(columns, status, personal)
}

/// The `mkt.heatmap` batch: one row per member; the answer's state and the index move
/// ride `sentinel.status`.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn heatmap_batch(resp: &HeatmapResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.rows;
    let status = status_json(
        &resp.source,
        serde_json::json!({
            "index": resp.index,
            "refreshing": resp.refreshing,
            "index_chg_pct": resp.index_chg_pct,
        }),
    );
    let columns = vec![
        utf8(
            "instrument",
            rows.iter().map(|r| Some(r.instrument.as_str())).collect(),
        ),
        utf8(
            "symbol",
            rows.iter().map(|r| Some(r.symbol.as_str())).collect(),
        ),
        utf8("name", rows.iter().map(|r| Some(r.name.as_str())).collect()),
        utf8(
            "sector",
            rows.iter().map(|r| Some(r.sector.as_str())).collect(),
        ),
        utf8(
            "industry",
            rows.iter().map(|r| Some(r.industry.as_str())).collect(),
        ),
        f64s("last", rows.iter().map(|r| r.last).collect()),
        f64s("chg_pct", rows.iter().map(|r| r.chg_pct).collect()),
        f64s(
            "chg_vs_index_pct",
            rows.iter().map(|r| r.chg_vs_index_pct).collect(),
        ),
        f64s("ytd_pct", rows.iter().map(|r| r.ytd_pct).collect()),
        f64s("volume", rows.iter().map(|r| r.volume).collect()),
        f64s("rel_volume", rows.iter().map(|r| r.rel_volume).collect()),
        f64s("mcap", rows.iter().map(|r| r.mcap).collect()),
        utf8(
            "currency",
            rows.iter().map(|r| r.currency.as_deref()).collect(),
        ),
    ];
    batch_with_metadata(columns, status, resp.source.personal_use)
}

/// The `mkt.grid_bars` batch: every series' bars (`instrument`, `ts_ns`, OHLC); the
/// per-series state, interval, last and change base ride `sentinel.status`
/// (`{"refreshing", "series": [{instrument, state, …}]}`).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn grid_bars_batch(resp: &BarsResp) -> Result<RecordBatch, IpcError> {
    let series: Vec<serde_json::Value> = resp
        .series
        .iter()
        .map(|s| {
            serde_json::from_str(&status_json(
                &s.source,
                serde_json::json!({
                    "instrument": s.instrument,
                    "interval": s.interval,
                    "last": s.last,
                    "base_close": s.base_close,
                    "bars": s.bars.len(),
                }),
            ))
            .unwrap_or_default()
        })
        .collect();
    let status = serde_json::json!({
        "range": resp.range,
        "refreshing": resp.refreshing,
        "series": series,
    })
    .to_string();
    let personal = resp.series.iter().any(|s| s.source.personal_use);
    let bars = resp
        .series
        .iter()
        .flat_map(|s| s.bars.iter().map(move |b| (s.instrument.as_str(), b)));
    let (mut id, mut ts, mut o, mut h, mut l, mut c) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    for (instrument, b) in bars {
        id.push(instrument);
        ts.push(b.at.saturating_mul(1_000_000_000));
        o.push(b.open);
        h.push(b.high);
        l.push(b.low);
        c.push(b.close);
    }
    let f = |name: &str, v: Vec<f64>| -> (Field, ArrayRef) {
        (
            Field::new(name, DataType::Float64, false),
            Arc::new(Float64Array::from(v)),
        )
    };
    let columns = vec![
        (
            Field::new("instrument", DataType::Utf8, false),
            Arc::new(StringArray::from(id)) as ArrayRef,
        ),
        (
            Field::new("ts_ns", DataType::Int64, false),
            Arc::new(arrow_array::Int64Array::from(ts)) as ArrayRef,
        ),
        f("open", o),
        f("high", h),
        f("low", l),
        f("close", c),
    ];
    batch_with_metadata(columns, status, personal)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use arrow_array::Array;
    use sentinel_core::shp1::{IndexSnapshotRowDto, SparkPointDto};

    fn row(id: &str, personal: bool) -> IndexSnapshotRowDto {
        IndexSnapshotRowDto {
            index_id: id.to_owned(),
            state: if personal {
                IndexRowState::Live
            } else {
                IndexRowState::Unavailable
            },
            source: personal.then(|| "yahoo".to_owned()),
            personal_use: personal,
            reason: (!personal).then(|| "NO_SOURCE".to_owned()),
            last: personal.then_some(6_000.0),
            last_at: personal.then(|| "2026-12-08T17:45:00Z".to_owned()),
            session_date: personal.then(|| "2026-12-08".to_owned()),
            prev_close: personal.then_some(5_950.0),
            open: None,
            day_high: None,
            day_low: None,
            ytd_base: personal.then_some(5_500.0),
            close_5d: None,
            close_1m: None,
            close_3m: None,
            close_1y: None,
            vol_30d: None,
            ma_50: None,
            ma_200: None,
            delay_minutes: personal.then_some(0),
            known_at: personal.then(|| "2026-12-08T18:00:00Z".to_owned()),
            spark_interval: personal.then(|| "15m".to_owned()),
            spark: if personal {
                vec![
                    SparkPointDto {
                        at: 1_765_200_000,
                        close: 5_990.0,
                    },
                    SparkPointDto {
                        at: 1_765_200_900,
                        close: 5_991.0,
                    },
                ]
            } else {
                Vec::new()
            },
        }
    }

    fn args(dataset: &str, key: &str, as_of: Option<&str>) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.to_owned(),
            key: key.to_owned(),
            params: std::collections::BTreeMap::new(),
            as_of_utc: as_of.map(str::to_owned),
        }
    }

    #[test]
    fn requests_need_the_universe_and_a_cutoff() {
        let at = Some("2026-12-08T18:00:00Z");
        assert!(matches!(
            snapshot_request(&args(DATASET_INDEX_SNAPSHOT, "WEI.CASH", None)),
            Err(IpcError::InvalidArgument { field, .. }) if field == "asOfUtc"
        ));
        assert!(matches!(
            snapshot_request(&args(DATASET_INDEX_SNAPSHOT, "WEI.FUT", at)),
            Err(IpcError::InvalidArgument { field, .. }) if field == "key"
        ));
        let mut bad = args(DATASET_BARS_SPARSE, "WEI.CASH", at);
        bad.params.insert("figi".into(), "x".into());
        assert!(snapshot_request(&bad).is_err());
        let ok = snapshot_request(&args(DATASET_BARS_SPARSE, "WEI.CASH", at)).unwrap();
        assert_eq!(ok.universe, "WEI.CASH");
        assert_eq!(ok.as_of, "2026-12-08T18:00:00Z");
        assert!(is_market_dataset("mkt.bars_sparse") && !is_market_dataset("mkt.session_ref"));
    }

    #[test]
    fn monitor_requests_map_keys_and_params() {
        let at = Some("2026-12-08T18:00:00Z");
        let glco = snapshot_request(&args(DATASET_INDEX_SNAPSHOT, "GLCO.DEFAULT", at)).unwrap();
        assert_eq!(glco.universe, "GLCO.DEFAULT");
        let mut m = args(DATASET_MOVERS, "MOST.DEFAULT", at);
        m.params.insert("market".into(), "BR".into());
        m.params.insert("window".into(), "YTD".into());
        m.params.insert("n".into(), "10".into());
        let req = movers_request(&m).unwrap();
        assert_eq!(
            (req.market.as_str(), req.window.as_str(), req.n),
            ("BR", "YTD", 10)
        );
        m.params.insert("window".into(), "2W".into());
        assert!(movers_request(&m).is_err());
        assert!(movers_request(&args(DATASET_MOVERS, "WEI.CASH", at)).is_err());
        assert_eq!(
            heatmap_request(&args(DATASET_HEATMAP, "IDX.IBOV", at))
                .unwrap()
                .index,
            "IBOV"
        );
        assert!(heatmap_request(&args(DATASET_HEATMAP, "IDX.FTSE", at)).is_err());
        let mut g = args(DATASET_GRID_BARS, "GRID.WEI", at);
        g.params.insert("ids".into(), "idx:SPX, cmd:CL".into());
        g.params.insert("range".into(), "5Y".into());
        let req = grid_request(&g).unwrap();
        assert_eq!(req.instruments, ["idx:SPX", "cmd:CL"]);
        g.params.insert("ids".into(), String::new());
        assert!(grid_request(&g).is_err());
        assert!(is_market_dataset("mkt.grid_bars") && is_market_dataset("mkt.heatmap"));
    }

    #[test]
    fn grid_batch_flattens_bars_and_carries_status() {
        use sentinel_core::shp1::{BarDto, BarSeriesDto};
        let source = MonitorSourceDto {
            state: IndexRowState::Live,
            reason: None,
            source: Some("yahoo".into()),
            personal_use: true,
            known_at: Some("2026-12-08T18:00:00Z".into()),
            delay_minutes: None,
        };
        let resp = BarsResp {
            range: "1D".into(),
            refreshing: false,
            series: vec![BarSeriesDto {
                instrument: "idx:SPX".into(),
                source,
                interval: Some("5m".into()),
                last: Some(2.0),
                base_close: Some(1.0),
                bars: vec![BarDto {
                    at: 10,
                    open: 1.0,
                    high: 2.0,
                    low: 1.0,
                    close: 2.0,
                }],
            }],
        };
        let batch = grid_bars_batch(&resp).unwrap();
        assert_eq!(batch.num_rows(), 1);
        let meta = batch.schema().metadata().clone();
        assert_eq!(
            meta.get(USE_CLASS_METADATA_KEY).map(String::as_str),
            Some(PERSONAL_USE_METADATA_VALUE)
        );
        let status: serde_json::Value =
            serde_json::from_str(meta.get(STATUS_METADATA_KEY).unwrap()).unwrap();
        assert_eq!(status["series"][0]["state"], "live");
        assert_eq!(status["series"][0]["base_close"], 1.0);
    }

    #[test]
    fn snapshot_batch_labels_personal_use_and_keeps_nulls() {
        let resp = IndexSnapshotResp {
            universe: "WEI.CASH".into(),
            refreshing: true,
            rows: vec![row("idx:SPX", true), row("idx:DAX", false)],
        };
        let batch = index_snapshot_batch(&resp).unwrap();
        assert_eq!(batch.num_rows(), 2);
        assert_eq!(
            batch
                .schema()
                .metadata()
                .get(USE_CLASS_METADATA_KEY)
                .map(String::as_str),
            Some(PERSONAL_USE_METADATA_VALUE)
        );
        let text = |name: &str| {
            batch
                .column_by_name(name)
                .unwrap()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .clone()
        };
        assert_eq!(text("use_class").value(0), "personal_use");
        assert_eq!(text("use_class").value(1), "official");
        assert_eq!(text("state").value(1), "unavailable");
        assert_eq!(text("reason").value(1), "NO_SOURCE");
        let last = batch.column_by_name("last").unwrap();
        assert!(last.is_null(1));
        let last_ns = batch
            .column_by_name("last_ns")
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap();
        assert_eq!(last_ns.value(0), 1_796_751_900_000_000_000);
        // An all-official snapshot carries no personal-use label.
        let official = IndexSnapshotResp {
            universe: "WEI.CASH".into(),
            refreshing: false,
            rows: vec![row("idx:DAX", false)],
        };
        assert!(index_snapshot_batch(&official)
            .unwrap()
            .schema()
            .metadata()
            .is_empty());
    }

    #[test]
    fn bars_sparse_batch_flattens_every_row() {
        let resp = IndexSnapshotResp {
            universe: "WEI.CASH".into(),
            refreshing: false,
            rows: vec![row("idx:SPX", true), row("idx:DAX", false)],
        };
        let batch = bars_sparse_batch(&resp).unwrap();
        assert_eq!(batch.num_rows(), 2);
        assert_eq!(batch.schema().field(1).name(), "ts_ns");
        let ts = batch
            .column(1)
            .as_any()
            .downcast_ref::<arrow_array::Int64Array>()
            .unwrap();
        assert_eq!(ts.value(1), 1_765_200_900_000_000_000);
    }
}
