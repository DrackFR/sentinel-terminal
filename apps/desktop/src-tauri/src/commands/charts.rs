//! Chart datasets of PersonalBB parity batch J (`SEAS`, `HRH`, `GV`, `GG`, `GR`, `HMS`,
//! `CIX`, `GN`), served by `fetch_dataset_arrow` from the listings' stored raw daily bars
//! (Rule D3: every read is the bars known at `asOfUtc`). The arithmetic is the pure
//! `sentinel_core::charts` kernels; this module only reads, validates and encodes Arrow.
//! Split-like moves are neutralised by the kernels and listed in the status metadata.
//!
//! | Dataset | Key | Params | Rows |
//! |---|---|---|---|
//! | `seas.paths` | FIGI | `years` (1..=30, 10) | one per (year, session) |
//! | `seas.months` | FIGI | — | one per year + Mean / Median / % Up / Count |
//! | `seas.weekdays` | FIGI | — | Monday..Friday |
//! | `hrh.histogram` | FIGI | `freq`, `window`, `bins`, `log` | one per bin; stats in the status |
//! | `gv.vol` / `gg.panels` | FIGI | `from` | one per session |
//! | `gr.ratio` | FIGI | `other` (FIGI), `z` (5..=500, 60), `from` | one per common session |
//! | `hms.rebased` | FIGI | `others` (≤ 9 FIGIs), `from` | one per (series, session) |
//! | `cix.index` / `cix.members` | `*` | `members`, `weighting`, `weights`, `rebalance`, `from`, `base` | levels / members |
//! | `gn.markers` | FIGI | `symbol`, `exchange` | one per story on its session |
//! | `brdth.summary` / `brdth.members` | index (`SPX`, `NDX`, `DJI`, `IBOV`) | — | one row / one per member (host `market.breadth`) |

use std::sync::Arc;

use arrow_array::RecordBatch;
use arrow_schema::Schema;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use sentinel_core::charts::{
    basket_index, cix_levels_batch, cix_members_batch, composite, gg_batch, gr_batch, gv_batch,
    hms_batch, hrh_bins_batch, hrh_stats_rows, neutralise_splits, ratio_series, realized_vol,
    rebase_common, return_histogram, seas_months_batch, seas_paths_batch, seas_weekdays_batch,
    seasonal_months, seasonal_paths, session_of, weekday_profile, DayBar, Freq, Rebalance,
    Weighting,
};
use sentinel_core::returns::SplitLikeMove;
use sentinel_core::shp1::{
    is_plain_symbol, BreadthReq, BreadthResp, ControlOp, NewsBacklogResp, NewsSecurityReq,
};
use sentinel_core::{
    is_personal_use_provider_id, Figi, PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY,
};
use serde_json::{json, Value};

use crate::arrow_ipc::encode_stream;
use crate::commands::derivs::{
    batch, bools, f64s, only_params, protocol, source_json, utf8, STATUS_METADATA_KEY,
};
use crate::commands::storage::{parse_as_of, parse_date, DatasetArrowArgs};
use crate::datahub::clock::to_ns;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;
use crate::state::StorageHandles;

/// Datasets this module serves.
pub const CHART_DATASETS: [&str; 13] = [
    "seas.paths",
    "seas.months",
    "seas.weekdays",
    "hrh.histogram",
    "gv.vol",
    "gg.panels",
    "gr.ratio",
    "hms.rebased",
    "cix.index",
    "cix.members",
    "gn.markers",
    "brdth.summary",
    "brdth.members",
];
/// Most series of `hms.rebased` besides the key.
pub const MAX_HMS_OTHERS: usize = 9;
/// Most members of a `CIX` basket.
pub const MAX_CIX_MEMBERS: usize = 30;

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_chart_dataset(dataset: &str) -> bool {
    CHART_DATASETS.contains(&dataset)
}

pub(crate) fn param<'a>(args: &'a DatasetArrowArgs, name: &str) -> Option<&'a str> {
    args.params
        .get(name)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
}

pub(crate) fn figi(value: &str, field: &str) -> Result<Figi, IpcError> {
    Figi::parse(value.trim()).map_err(|_| IpcError::invalid_argument(field, "not a valid FIGI"))
}

pub(crate) fn figi_list(
    value: Option<&str>,
    field: &str,
    max: usize,
) -> Result<Vec<Figi>, IpcError> {
    let list: Vec<Figi> = value
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| figi(s, field))
        .collect::<Result<_, _>>()?;
    if list.len() > max {
        return Err(IpcError::invalid_argument(field, "too many securities"));
    }
    Ok(list)
}

pub(crate) fn bounded(
    args: &DatasetArrowArgs,
    name: &str,
    lo: usize,
    hi: usize,
    default: usize,
) -> Result<usize, IpcError> {
    match param(args, name) {
        None => Ok(default),
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| (lo..=hi).contains(n))
            .ok_or_else(|| IpcError::invalid_argument(name, "out of range")),
    }
}

pub(crate) fn from_date(args: &DatasetArrowArgs) -> Result<Option<Date>, IpcError> {
    param(args, "from")
        .map(|v| parse_date("from", v))
        .transpose()
}

/// One listing's stored bars known at `as_of`, split-neutral, with the moves found and
/// whether a personal-use source served any of them.
pub(crate) struct Series {
    pub(crate) bars: Vec<DayBar>,
    pub(crate) splits: Vec<SplitLikeMove>,
    pub(crate) personal: bool,
}

impl Series {
    pub(crate) fn closes(&self) -> Vec<(Date, f64)> {
        self.bars.iter().map(|b| (b.date, b.close)).collect()
    }
}

pub(crate) async fn read_series(
    storage: &StorageHandles,
    figi: &Figi,
    as_of: jiff::Timestamp,
    from: Option<Date>,
) -> Result<Series, IpcError> {
    let as_of_ns = to_ns(as_of);
    let batch = storage
        .analytical
        .query_raw_ohlcv_arrow(figi, i64::MIN, as_of_ns, as_of_ns)
        .await?;
    let raw = batch
        .to_ohlcv_bars()
        .map_err(|_| IpcError::internal("ohlcv_schema"))?;
    if raw.is_empty() {
        return Err(IpcError::NotReady {
            component: "ohlcv".to_owned(),
        });
    }
    let bars: Vec<DayBar> = raw
        .iter()
        .filter_map(|b| {
            let t = jiff::Timestamp::from_nanosecond(i128::from(b.timestamp_ns)).ok()?;
            Some(DayBar {
                date: t.to_zoned_datetime(TimeZone::UTC).date(),
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            })
        })
        .collect();
    let sources = storage
        .analytical
        .query_raw_ohlcv_sources(figi, i64::MIN, as_of_ns, as_of_ns)
        .await?;
    let (mut bars, splits) = neutralise_splits(&bars);
    if let Some(f) = from {
        bars.retain(|b| b.date >= f);
    }
    Ok(Series {
        bars,
        splits,
        personal: sources.iter().any(|p| is_personal_use_provider_id(p)),
    })
}

pub(crate) fn splits_json(series: &[&Series]) -> Value {
    Value::Array(
        series
            .iter()
            .flat_map(|s| s.splits.iter())
            .map(|m| json!({ "date": m.date.to_string(), "ratio": m.ratio }))
            .collect(),
    )
}

/// `batch` with the status JSON (and the personal-use label when `personal`, D5).
pub(crate) fn finish(
    batch: RecordBatch,
    status: &Value,
    personal: bool,
) -> Result<RecordBatch, IpcError> {
    let mut meta =
        std::collections::HashMap::from([(STATUS_METADATA_KEY.to_owned(), status.to_string())]);
    if personal {
        meta.insert(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        );
    }
    let schema = batch.schema().as_ref().clone().with_metadata(meta);
    batch
        .with_schema(Arc::new(schema))
        .map_err(|_| IpcError::internal("arrow_encode"))
}

pub(crate) fn arrow<E>(_: E) -> IpcError {
    IpcError::internal("arrow_encode")
}

/// `hrh.histogram` window start for `window` before `last`.
fn window_start(window: &str, last: Date) -> Result<Option<Date>, IpcError> {
    use jiff::ToSpan;
    let years = match window {
        "MAX" => return Ok(None),
        "1Y" => 1,
        "2Y" => 2,
        "3Y" => 3,
        "5Y" => 5,
        "10Y" => 10,
        _ => {
            return Err(IpcError::invalid_argument(
                "window",
                "1Y, 2Y, 3Y, 5Y, 10Y or MAX",
            ))
        }
    };
    Ok(last.checked_sub(years.years()).ok())
}

fn exchange_tz(exchange: Option<&str>) -> TimeZone {
    let name = match exchange.map(str::to_ascii_uppercase).as_deref() {
        Some("B3" | "BZ" | "BVMF") => "America/Sao_Paulo",
        Some("US" | "UN" | "UW" | "UQ" | "XNYS" | "XNAS" | "ARCX") => "America/New_York",
        _ => "UTC",
    };
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

/// Serves a chart dataset.
///
/// # Errors
///
/// `InvalidArgument` for a bad key or params, `NotReady { component: "ohlcv" }` when a
/// listing has no stored bars, a storage error, or (for `gn.markers`) the host call's
/// error.
pub async fn chart_dataset_bytes(
    storage: Result<&StorageHandles, IpcError>,
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let out = match args.dataset.as_str() {
        "cix.index" | "cix.members" => cix(storage?, args, as_of).await?,
        "gn.markers" => markers(storage?, host, args, as_of).await?,
        "brdth.summary" | "brdth.members" => breadth(host, args, as_of).await?,
        _ => single(storage?, args, as_of).await?,
    };
    encode_stream(&out).map_err(|_| IpcError::internal("arrow_encode"))
}

async fn single(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<RecordBatch, IpcError> {
    let key = figi(&args.key, "key")?;
    match args.dataset.as_str() {
        "seas.paths" | "seas.months" | "seas.weekdays" => {
            only_params(args, &["years"])?;
            let years = bounded(args, "years", 1, 30, 10)?;
            let s = read_series(storage, &key, as_of, None).await?;
            let closes = s.closes();
            let batch = match args.dataset.as_str() {
                "seas.paths" => seas_paths_batch(&seasonal_paths(&closes, years)),
                "seas.months" => seas_months_batch(&seasonal_months(&closes)),
                _ => seas_weekdays_batch(&weekday_profile(&closes)),
            }
            .map_err(arrow)?;
            finish(batch, &json!({ "splits": splits_json(&[&s]) }), s.personal)
        }
        "hrh.histogram" => {
            only_params(args, &["freq", "window", "bins", "log"])?;
            let freq = match param(args, "freq").unwrap_or("daily") {
                "daily" => Freq::Daily,
                "weekly" => Freq::Weekly,
                "monthly" => Freq::Monthly,
                _ => {
                    return Err(IpcError::invalid_argument(
                        "freq",
                        "daily, weekly or monthly",
                    ))
                }
            };
            let bins = bounded(args, "bins", 5, 200, 50)?;
            let log = matches!(param(args, "log"), Some("1" | "true"));
            let mut s = read_series(storage, &key, as_of, None).await?;
            let last = s.bars.last().map(|b| b.date);
            if let Some(start) = last
                .map(|l| window_start(param(args, "window").unwrap_or("3Y"), l))
                .transpose()?
                .flatten()
            {
                s.bars.retain(|b| b.date >= start);
            }
            let (bins, stats) = return_histogram(&s.closes(), freq, log, bins);
            let stats_json: serde_json::Map<String, Value> = hrh_stats_rows(&stats)
                .into_iter()
                .map(|(k, v)| {
                    (
                        k.to_owned(),
                        v.filter(|x| x.is_finite()).map_or(Value::Null, Value::from),
                    )
                })
                .collect();
            let status = json!({
                "splits": splits_json(&[&s]),
                "stats": stats_json,
                "last_date": stats.last_date.map(|d| d.to_string()),
                "start": s.bars.first().map(|b| b.date.to_string()),
                "end": s.bars.last().map(|b| b.date.to_string()),
            });
            finish(hrh_bins_batch(&bins).map_err(arrow)?, &status, s.personal)
        }
        "gv.vol" | "gg.panels" => {
            only_params(args, &["from"])?;
            let from = from_date(args)?;
            // Read everything so the rolling windows are warm at `from`, then cut.
            let s = read_series(storage, &key, as_of, None).await?;
            let batch = if args.dataset == "gv.vol" {
                let mut rows = realized_vol(&s.bars);
                rows.retain(|r| from.is_none_or(|f| r.date >= f));
                gv_batch(&rows)
            } else {
                let mut rows = composite(&s.bars);
                rows.retain(|r| from.is_none_or(|f| r.date >= f));
                gg_batch(&rows)
            }
            .map_err(arrow)?;
            finish(batch, &json!({ "splits": splits_json(&[&s]) }), s.personal)
        }
        "gr.ratio" => {
            only_params(args, &["other", "z", "from"])?;
            let other = figi(param(args, "other").unwrap_or_default(), "other")?;
            let z = bounded(args, "z", 5, 500, 60)?;
            let from = from_date(args)?;
            let a = read_series(storage, &key, as_of, from).await?;
            let b = read_series(storage, &other, as_of, from).await?;
            let rows = ratio_series(&a.closes(), &b.closes(), z);
            finish(
                gr_batch(&rows).map_err(arrow)?,
                &json!({ "splits": splits_json(&[&a, &b]) }),
                a.personal || b.personal,
            )
        }
        "hms.rebased" => {
            only_params(args, &["others", "from"])?;
            let others = figi_list(param(args, "others"), "others", MAX_HMS_OTHERS)?;
            let from = from_date(args)?;
            let mut keys = vec![key.as_str().to_owned()];
            let mut series = vec![read_series(storage, &key, as_of, from).await?];
            let mut missing = Vec::new();
            for f in &others {
                match read_series(storage, f, as_of, from).await {
                    Ok(s) => {
                        keys.push(f.as_str().to_owned());
                        series.push(s);
                    }
                    Err(IpcError::NotReady { .. }) => missing.push(f.as_str().to_owned()),
                    Err(e) => return Err(e),
                }
            }
            let closes: Vec<Vec<(Date, f64)>> = series.iter().map(Series::closes).collect();
            let points = rebase_common(&closes, from);
            let refs: Vec<&Series> = series.iter().collect();
            finish(
                hms_batch(&points, &keys).map_err(arrow)?,
                &json!({ "splits": splits_json(&refs), "missing": missing }),
                series.iter().any(|s| s.personal),
            )
        }
        _ => Err(IpcError::internal("dataset_dispatch")),
    }
}

async fn cix(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<RecordBatch, IpcError> {
    only_params(
        args,
        &[
            "members",
            "weighting",
            "weights",
            "rebalance",
            "from",
            "base",
        ],
    )?;
    if args.key != "*" {
        return Err(IpcError::invalid_argument("key", "must be *"));
    }
    let members = figi_list(param(args, "members"), "members", MAX_CIX_MEMBERS)?;
    if members.is_empty() {
        return Err(IpcError::invalid_argument(
            "members",
            "at least one security",
        ));
    }
    let weighting = match param(args, "weighting").unwrap_or("equal") {
        "equal" => Weighting::Equal,
        "price" => Weighting::Price,
        "inverse_vol" => Weighting::InverseVol,
        "fixed" => {
            let w: Vec<f64> = param(args, "weights")
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().parse::<f64>())
                .collect::<Result<_, _>>()
                .map_err(|_| IpcError::invalid_argument("weights", "comma-separated numbers"))?;
            if w.len() != members.len()
                || w.iter().any(|x| !x.is_finite() || *x < 0.0)
                || w.iter().sum::<f64>() <= 0.0
            {
                return Err(IpcError::invalid_argument(
                    "weights",
                    "one non-negative weight per member",
                ));
            }
            Weighting::Fixed(w)
        }
        _ => {
            return Err(IpcError::invalid_argument(
                "weighting",
                "equal, price, inverse_vol or fixed",
            ))
        }
    };
    let rebalance = match param(args, "rebalance").unwrap_or("Q") {
        "none" => Rebalance::None,
        "M" => Rebalance::Monthly,
        "Q" => Rebalance::Quarterly,
        "A" => Rebalance::Annual,
        _ => return Err(IpcError::invalid_argument("rebalance", "none, M, Q or A")),
    };
    let base = match param(args, "base") {
        None => 100.0,
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|b| b.is_finite() && *b > 0.0 && *b <= 1e9)
            .ok_or_else(|| IpcError::invalid_argument("base", "a positive number"))?,
    };
    let from = from_date(args)?;
    // Read whole histories (inverse-vol weights look back before `from`).
    let mut series = Vec::with_capacity(members.len());
    for f in &members {
        series.push(read_series(storage, f, as_of, None).await?);
    }
    let closes: Vec<Vec<(Date, f64)>> = series.iter().map(Series::closes).collect();
    let basket = basket_index(&closes, &weighting, rebalance, from, base);
    let keys: Vec<String> = members.iter().map(|f| f.as_str().to_owned()).collect();
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({
        "splits": splits_json(&refs),
        "rebalances": basket.rebalances,
        "total_return": basket.total_return,
        "cagr": basket.cagr,
        "ann_vol": basket.ann_vol,
        "max_drawdown": basket.max_drawdown,
        "start": basket.levels.first().map(|p| p.0.to_string()),
        "end": basket.levels.last().map(|p| p.0.to_string()),
    });
    let batch = if args.dataset == "cix.index" {
        cix_levels_batch(&basket)
    } else {
        cix_members_batch(&basket, &keys)
    }
    .map_err(arrow)?;
    finish(batch, &status, series.iter().any(|s| s.personal))
}

async fn markers(
    storage: &StorageHandles,
    host: &HostHandle,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<RecordBatch, IpcError> {
    only_params(args, &["symbol", "exchange"])?;
    let key = figi(&args.key, "key")?;
    let symbol = param(args, "symbol")
        .unwrap_or_default()
        .to_ascii_uppercase();
    if !is_plain_symbol(&symbol) {
        return Err(IpcError::invalid_argument(
            "symbol",
            "must be a plain symbol",
        ));
    }
    let s = read_series(storage, &key, as_of, None).await?;
    let req = NewsSecurityReq {
        symbol,
        figi: Some(key.as_str().to_owned()),
        limit: 200,
        as_of: as_of.to_string(),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("symbol", "bad symbol"))?;
    let resp: NewsBacklogResp = host.call(ControlOp::NewsSecurity, &req).await?;
    resp.validate().map_err(|_| protocol())?;
    let sessions: Vec<Date> = s.bars.iter().map(|b| b.date).collect();
    let tz = exchange_tz(param(args, "exchange"));
    let mut rows: Vec<(Date, &sentinel_core::shp1::NewsItemDto)> = resp
        .items
        .iter()
        .filter_map(|item| {
            let at = jiff::Timestamp::from_nanosecond(i128::from(item.published_ns)).ok()?;
            Some((session_of(&sessions, at, &tz)?, item))
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.published_ns.cmp(&a.1.published_ns)));
    let personal = rows.iter().any(|(_, i)| i.source_class == "personal_use")
        || resp
            .sources
            .iter()
            .any(|src| src.personal_use && src.state == "ok");
    let sources: Vec<Value> = resp
        .sources
        .iter()
        .map(|src| json!({ "provider": src.provider, "state": src.state, "reason": src.reason, "personal_use": src.personal_use }))
        .collect();
    let dates: Vec<String> = rows.iter().map(|r| r.0.to_string()).collect();
    let columns = vec![
        utf8("date", dates.iter().map(|d| Some(d.as_str())).collect()),
        f64s(
            "published_ms",
            rows.iter()
                .map(|r| Some(r.1.published_ns as f64 / 1e6))
                .collect(),
        ),
        utf8(
            "headline",
            rows.iter().map(|r| Some(r.1.headline.as_str())).collect(),
        ),
        utf8(
            "source",
            rows.iter().map(|r| Some(r.1.source.as_str())).collect(),
        ),
        utf8("url", rows.iter().map(|r| r.1.url.as_deref()).collect()),
    ];
    let (fields, arrays): (Vec<_>, Vec<_>) = columns.into_iter().unzip();
    let batch = RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).map_err(arrow)?;
    finish(
        batch,
        &json!({ "splits": splits_json(&[&s]), "sources": sources, "refreshing": resp.refreshing }),
        personal || s.personal,
    )
}

async fn breadth(
    host: &HostHandle,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<RecordBatch, IpcError> {
    only_params(args, &[])?;
    let req = BreadthReq {
        index: args.key.trim().to_ascii_uppercase(),
        as_of: as_of.to_string(),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("key", "SPX, NDX, DJI or IBOV"))?;
    let resp: BreadthResp = host.call(ControlOp::MarketBreadth, &req).await?;
    resp.validate().map_err(|_| protocol())?;
    let mut status = source_json(&resp.source);
    if let Some(obj) = status.as_object_mut() {
        obj.insert("refreshing".into(), resp.refreshing.into());
        obj.insert("index".into(), resp.index.clone().into());
    }
    let personal = resp.source.personal_use;
    if args.dataset == "brdth.summary" {
        let has = resp.summary.is_some();
        let s = resp.summary.unwrap_or_default();
        let one = |v: Option<f64>| vec![v.filter(|_| has)];
        let count = |v: u32| vec![has.then_some(f64::from(v))];
        return batch(
            vec![
                f64s("members", count(s.members)),
                f64s("advancers", count(s.advancers)),
                f64s("decliners", count(s.decliners)),
                f64s("unchanged", count(s.unchanged)),
                f64s("net_advance_ratio", one(s.net_advance_ratio)),
                f64s("above_sma20", one(s.above_sma20)),
                f64s("above_sma50", one(s.above_sma50)),
                f64s("above_sma200", one(s.above_sma200)),
                f64s("new_highs_52w", count(s.new_highs_52w)),
                f64s("new_lows_52w", count(s.new_lows_52w)),
                f64s("new_highs_1m", count(s.new_highs_1m)),
                f64s("new_lows_1m", count(s.new_lows_1m)),
                f64s("up_1m", one(s.up_1m)),
                f64s("up_3m", one(s.up_3m)),
                f64s("up_down_volume", one(s.up_down_volume)),
                f64s("trin", one(s.trin)),
                f64s("mean_change_pct", one(s.mean_change_pct)),
            ],
            &status,
            personal,
        );
    }
    let m = &resp.members;
    batch(
        vec![
            utf8(
                "ticker",
                m.iter().map(|r| Some(r.ticker.as_str())).collect(),
            ),
            utf8("name", m.iter().map(|r| r.name.as_deref()).collect()),
            utf8("sector", m.iter().map(|r| r.sector.as_deref()).collect()),
            f64s("close", m.iter().map(|r| r.close).collect()),
            f64s("change_pct", m.iter().map(|r| r.change_pct).collect()),
            f64s("perf_1m", m.iter().map(|r| r.perf_1m).collect()),
            f64s("perf_3m", m.iter().map(|r| r.perf_3m).collect()),
            f64s("vs_sma50_pct", m.iter().map(|r| r.vs_sma50_pct).collect()),
            f64s("vs_sma200_pct", m.iter().map(|r| r.vs_sma200_pct).collect()),
            bools("high_52w", m.iter().map(|r| Some(r.high_52w)).collect()),
            bools("low_52w", m.iter().map(|r| Some(r.low_52w)).collect()),
            f64s("traded_value", m.iter().map(|r| r.traded_value).collect()),
        ],
        &status,
        personal,
    )
}
