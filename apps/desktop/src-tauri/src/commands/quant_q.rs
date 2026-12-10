//! Quant datasets of PersonalBB parity batch Q (`REGM`, `RMAP`, `RRG`, `PAIR`, `TSCR`,
//! `HYPO`, `OBT`, `BENCH`, `FCTR`), served by `fetch_dataset_arrow` from the listings'
//! stored raw daily bars known at `asOfUtc` (Rule D3), split-neutralised by the batch J
//! reader (closes are not dividend-adjusted). The arithmetic is the pure
//! `sentinel_core::quant` kernels; this module only reads, validates and encodes Arrow
//! (S4: the UI does no maths). `NEFIN` and `FAMA` are `market.board` boards.
//!
//! | Dataset | Key | Params |
//! |---|---|---|
//! | `regm.path` / `regm.states` / `regm.segments` | FIGI | `k` (2..=5), `freq` D/W, `years` |
//! | `rmap.assets` / `rmap.lanes` | `*` | `members` (1..=24), `k`, `freq`, `years`, `span` |
//! | `rrg.tails` / `rrg.summary` | `*` | `members` (1..=30), `bench`, `freq` D/W, `window`, `tail`, `from` |
//! | `pair.series` / `pair.trades` | FIGI (A) | `other` (B), `entry`, `exit`, `split`, `window`, `cost` (bps), `from` |
//! | `pair.scan` | `*` | `members` (2..=20), `from` |
//! | `tscr.scan` | `*` | `members` (1..=80), `conds` (`;`-separated, ≤ 8), `logic` AND/OR |
//! | `hypo.horizons` / `hypo.events` / `hypo.equity` / `hypo.hist` | FIGI | `conds` (`;`), `horizons`, `overlap`, `next`, `split`, `short`, `cost` (bps), `h`, `from` |
//! | `obt.nav` / `obt.rolls` | FIGI | `strategy`, `otm` (%), `delta`, `window`, `vol_mult`, `vol_add` (pp), `cost` (bps), `rate` (%), `years` |
//! | `bench.signals` / `bench.months` | `*` | `members` (5..=80), `q`, `cost` (bps), `min_names`, `signal`, `from` |
//! | `fctr.factors` / `fctr.stats` | `*` | `members` (5..=80), `bench`, `frac`, `min_names`, `from` |
//! | `fctr.loadings` / `fctr.rolling` | FIGI | `members`, `bench`, `frac`, `min_names`, `from` |

use std::collections::HashMap;

use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_core::charts::{DayBar, Freq};
use sentinel_core::quant::factors::{
    bench_months_batch, bench_signal, bench_signals_batch, factor_stats_batch, factor_table_batch,
    fctr_factors, loadings, loadings_batch, loadings_rolling_batch, monthly_returns, overfitting,
    panel, Panel, Signal,
};
use sentinel_core::quant::hypo::{
    cond_texts, equity, equity_batch, events_batch, hist_batch, horizons_batch, run, HypoCond,
    HypoSpec, Split,
};
use sentinel_core::quant::obt::{backtest, nav_batch, rolls_batch, ObtParams, Strategy};
use sentinel_core::quant::pair::{
    pair, pair_scan_batch, pair_series_batch, pair_trades_batch, scan, PairParams,
};
use sentinel_core::quant::regm::{
    min_returns, regm, regm_path_batch, regm_segments_batch, regm_states_batch, rmap_assets_batch,
    rmap_lanes_batch, rmap_vol, RegmFreq, RmapEntry,
};
use sentinel_core::quant::rrg::{rrg, rrg_summary_batch, rrg_tails_batch, RrgEntry};
use sentinel_core::quant::tscr::{screen, tscr_batch, Cond, DEFAULT_CONDS, MAX_CONDS};
use serde_json::{json, Value};

use crate::arrow_ipc::encode_stream;
use crate::commands::charts::{
    arrow, bounded, figi, figi_list, finish, from_date, param, read_series, splits_json, Series,
};
use crate::commands::derivs::only_params;
use crate::commands::storage::{parse_as_of, parse_date, DatasetArrowArgs};
use crate::ipc_error::IpcError;
use crate::state::StorageHandles;

/// Datasets this module serves.
pub const QUANT_Q_DATASETS: [&str; 24] = [
    "regm.path",
    "regm.states",
    "regm.segments",
    "rmap.assets",
    "rmap.lanes",
    "rrg.tails",
    "rrg.summary",
    "pair.series",
    "pair.trades",
    "pair.scan",
    "tscr.scan",
    "hypo.horizons",
    "hypo.events",
    "hypo.equity",
    "hypo.hist",
    "obt.nav",
    "obt.rolls",
    "bench.signals",
    "bench.months",
    "fctr.factors",
    "fctr.stats",
    "fctr.loadings",
    "fctr.rolling",
    "fctr.monthly",
];

/// Most members of each list parameter.
pub const MAX_RMAP_MEMBERS: usize = 24;
pub const MAX_RRG_MEMBERS: usize = 30;
pub const MAX_PAIR_MEMBERS: usize = 20;
pub const MAX_TSCR_MEMBERS: usize = 80;
pub const MAX_FACTOR_MEMBERS: usize = 80;

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_quant_q_dataset(dataset: &str) -> bool {
    QUANT_Q_DATASETS.contains(&dataset)
}

type Batch = arrow_array::RecordBatch;

pub(crate) fn num(v: Option<f64>) -> Value {
    v.filter(|x| x.is_finite()).map_or(Value::Null, Value::from)
}

/// A float parameter within `lo..=hi`.
pub(crate) fn real(
    args: &DatasetArrowArgs,
    name: &str,
    lo: f64,
    hi: f64,
    default: f64,
) -> Result<f64, IpcError> {
    match param(args, name) {
        None => Ok(default),
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && (lo..=hi).contains(x))
            .ok_or_else(|| IpcError::invalid_argument(name, "out of range")),
    }
}

fn flag(args: &DatasetArrowArgs, name: &str, default: bool) -> Result<bool, IpcError> {
    match param(args, name) {
        None => Ok(default),
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        Some(_) => Err(IpcError::invalid_argument(name, "0 or 1")),
    }
}

fn star(args: &DatasetArrowArgs) -> Result<(), IpcError> {
    if args.key == "*" {
        Ok(())
    } else {
        Err(IpcError::invalid_argument("key", "must be *"))
    }
}

/// Keeps the last `years` (an allowed value, or `MAX`) of `s`.
pub(crate) fn cut_years(
    s: &mut Series,
    args: &DatasetArrowArgs,
    allowed: &[i16],
    default: i16,
) -> Result<(), IpcError> {
    let years = match param(args, "years") {
        None => default,
        Some("MAX") => return Ok(()),
        Some(v) => v
            .trim_end_matches('Y')
            .parse::<i16>()
            .ok()
            .filter(|y| allowed.contains(y))
            .ok_or_else(|| IpcError::invalid_argument("years", "not an allowed window"))?,
    };
    let start = s
        .bars
        .last()
        .and_then(|l| l.date.checked_sub(i32::from(years).years()).ok());
    if let Some(f) = start {
        s.bars.retain(|b| b.date >= f);
    }
    Ok(())
}

async fn read_many(
    storage: &StorageHandles,
    list: &[sentinel_core::Figi],
    as_of: jiff::Timestamp,
    from: Option<Date>,
) -> Result<(Vec<String>, Vec<Series>, Vec<String>), IpcError> {
    let mut keys = Vec::new();
    let mut series = Vec::new();
    let mut missing = Vec::new();
    for f in list {
        match read_series(storage, f, as_of, from).await {
            Ok(s) => {
                keys.push(f.as_str().to_owned());
                series.push(s);
            }
            Err(IpcError::NotReady { .. }) => missing.push(f.as_str().to_owned()),
            Err(e) => return Err(e),
        }
    }
    Ok((keys, series, missing))
}

fn members(
    args: &DatasetArrowArgs,
    lo: usize,
    max: usize,
) -> Result<Vec<sentinel_core::Figi>, IpcError> {
    let list = figi_list(param(args, "members"), "members", max)?;
    if list.len() < lo {
        return Err(IpcError::invalid_argument("members", "too few securities"));
    }
    Ok(list)
}

fn personal(series: &[Series]) -> bool {
    series.iter().any(|s| s.personal)
}

/// Serves a batch Q quant dataset.
///
/// # Errors
///
/// `InvalidArgument` for a bad key or params, `NotReady { component: "ohlcv" }` when a
/// listing has no stored bars (or too few for the model), or a storage error.
pub async fn quant_q_dataset_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let storage = storage?;
    let out = match args.dataset.as_str() {
        "regm.path" | "regm.states" | "regm.segments" => regm_ds(storage, args, as_of).await?,
        "rmap.assets" | "rmap.lanes" => rmap_ds(storage, args, as_of).await?,
        "rrg.tails" | "rrg.summary" => rrg_ds(storage, args, as_of).await?,
        "pair.series" | "pair.trades" => pair_ds(storage, args, as_of).await?,
        "pair.scan" => pair_scan_ds(storage, args, as_of).await?,
        "tscr.scan" => tscr_ds(storage, args, as_of).await?,
        "hypo.horizons" | "hypo.events" | "hypo.equity" | "hypo.hist" => {
            hypo_ds(storage, args, as_of).await?
        }
        "obt.nav" | "obt.rolls" => obt_ds(storage, args, as_of).await?,
        "bench.signals" | "bench.months" => bench_ds(storage, args, as_of).await?,
        "fctr.factors" | "fctr.stats" | "fctr.monthly" | "fctr.loadings" | "fctr.rolling" => {
            fctr_ds(storage, args, as_of).await?
        }
        _ => return Err(IpcError::internal("dataset_dispatch")),
    };
    encode_stream(&out).map_err(|_| IpcError::internal("arrow_encode"))
}

fn regm_params(args: &DatasetArrowArgs) -> Result<(usize, RegmFreq), IpcError> {
    let k = bounded(args, "k", 2, 5, 3)?;
    let freq = match param(args, "freq").unwrap_or("D") {
        "D" => RegmFreq::Daily,
        "W" => RegmFreq::Weekly,
        _ => return Err(IpcError::invalid_argument("freq", "D or W")),
    };
    Ok((k, freq))
}

const REGM_YEARS: [i16; 6] = [2, 3, 5, 10, 20, 30];

async fn regm_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["k", "freq", "years"])?;
    let key = figi(&args.key, "key")?;
    let (k, freq) = regm_params(args)?;
    let mut s = read_series(storage, &key, as_of, None).await?;
    cut_years(&mut s, args, &REGM_YEARS, 10)?;
    let closes = s.closes();
    let Some(r) = regm(&closes, k, freq) else {
        return Err(IpcError::NotReady {
            component: format!("regm: at least {} returns", min_returns(k, freq)),
        });
    };
    let seg = r.last_segment();
    let status = json!({
        "splits": splits_json(&[&s]),
        "k": k, "n": r.n, "ll": num(Some(r.ll)), "aic": num(Some(r.aic)), "bic": num(Some(r.bic)),
        "iterations": r.iterations, "converged": r.converged,
        "current": r.current, "current_label": r.states.get(r.current).map(|x| x.label.clone()),
        "probs": r.probs.iter().map(|p| num(Some(*p))).collect::<Vec<_>>(),
        "transition": r.transition.iter().map(|row| row.iter().map(|p| num(Some(*p))).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "transition_counts": r.transition_counts,
        "since": seg.map(|x| x.from.to_string()), "periods": seg.map(|x| x.periods),
        "seg_ret": num(seg.map(|x| x.ret)),
        "start": r.path.first().map(|p| p.date.to_string()), "end": r.path.last().map(|p| p.date.to_string()),
        "adjusted": false,
    });
    let batch = match args.dataset.as_str() {
        "regm.path" => regm_path_batch(&r),
        "regm.states" => regm_states_batch(&r),
        _ => regm_segments_batch(&r),
    }
    .map_err(arrow)?;
    finish(batch, &status, s.personal)
}

async fn rmap_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["members", "k", "freq", "years", "span"])?;
    star(args)?;
    let list = members(args, 1, MAX_RMAP_MEMBERS)?;
    let (k, freq) = regm_params(args)?;
    let span_days: i64 = match param(args, "span").unwrap_or("12M") {
        "3M" => 92,
        "6M" => 183,
        "12M" => 366,
        "24M" => 731,
        "60M" => 1827,
        _ => {
            return Err(IpcError::invalid_argument(
                "span",
                "3M, 6M, 12M, 24M or 60M",
            ))
        }
    };
    let (keys, mut series, missing) = read_many(storage, &list, as_of, None).await?;
    let mut rows = Vec::with_capacity(keys.len());
    let mut last: Option<Date> = None;
    for (key, s) in keys.iter().zip(series.iter_mut()) {
        cut_years(s, args, &REGM_YEARS, 10)?;
        let closes = s.closes();
        last = last.max(closes.last().map(|c| c.0));
        rows.push(RmapEntry {
            key: key.clone(),
            regm: regm(&closes, k, freq),
            vol: rmap_vol(&closes),
        });
    }
    let since = last
        .and_then(|l| l.checked_sub(span_days.days()).ok())
        .unwrap_or(Date::MIN);
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({
        "splits": splits_json(&refs), "missing": missing, "k": k, "since": since.to_string(),
        "short": rows.iter().filter(|r| r.regm.is_none()).map(|r| r.key.clone()).collect::<Vec<_>>(),
        "adjusted": false,
    });
    let batch = if args.dataset == "rmap.assets" {
        rmap_assets_batch(&rows)
    } else {
        rmap_lanes_batch(&rows, since)
    }
    .map_err(arrow)?;
    finish(batch, &status, personal(&series))
}

async fn rrg_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &["members", "bench", "freq", "window", "tail", "from"],
    )?;
    star(args)?;
    let list = members(args, 1, MAX_RRG_MEMBERS)?;
    let bench = figi(param(args, "bench").unwrap_or_default(), "bench")?;
    let freq = match param(args, "freq").unwrap_or("W") {
        "D" => Freq::Daily,
        "W" => Freq::Weekly,
        _ => return Err(IpcError::invalid_argument("freq", "D or W")),
    };
    let window = bounded(
        args,
        "window",
        5,
        60,
        if freq == Freq::Weekly { 10 } else { 50 },
    )?;
    let tail = bounded(args, "tail", 1, 60, 8)?;
    let from = from_date(args)?;
    let b = read_series(storage, &bench, as_of, from).await?;
    let (keys, series, missing) = read_many(storage, &list, as_of, from).await?;
    let bc = b.closes();
    let rows: Vec<RrgEntry> = keys
        .iter()
        .zip(&series)
        .map(|(k, s)| RrgEntry {
            key: k.clone(),
            series: rrg(&s.closes(), &bc, freq, window),
        })
        .collect();
    let mut refs: Vec<&Series> = series.iter().collect();
    refs.push(&b);
    let status = json!({
        "splits": splits_json(&refs), "missing": missing, "bench": bench.as_str(),
        "window": window, "tail": tail, "freq": if freq == Freq::Weekly { "W" } else { "D" },
        "adjusted": false,
    });
    let batch = if args.dataset == "rrg.tails" {
        rrg_tails_batch(&rows, tail)
    } else {
        rrg_summary_batch(&rows)
    }
    .map_err(arrow)?;
    finish(batch, &status, personal(&series) || b.personal)
}

async fn pair_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &["other", "entry", "exit", "split", "window", "cost", "from"],
    )?;
    let key = figi(&args.key, "key")?;
    let other = figi(param(args, "other").unwrap_or_default(), "other")?;
    let entry = real(args, "entry", 0.5, 5.0, 2.0)?;
    let exit = real(args, "exit", 0.0, 3.0, 0.5)?;
    if exit >= entry {
        return Err(IpcError::invalid_argument("exit", "below entry"));
    }
    let p = PairParams {
        entry,
        exit,
        split: real(args, "split", 0.3, 0.95, 0.7)?,
        window: bounded(args, "window", 10, 500, 60)?,
        cost: real(args, "cost", 0.0, 500.0, 5.0)? / 10_000.0,
    };
    let from = from_date(args)?;
    let a = read_series(storage, &key, as_of, from).await?;
    let b = read_series(storage, &other, as_of, from).await?;
    let Some(r) = pair(&a.closes(), &b.closes(), &p) else {
        return Err(IpcError::NotReady {
            component: "pair: at least 120 common sessions".to_owned(),
        });
    };
    let m = |x: &sentinel_core::quant::pair::PairMetrics| {
        json!({ "total": num(x.total), "cagr": num(x.cagr), "vol": num(x.vol), "sharpe": num(x.sharpe),
                "max_dd": num(x.max_dd), "trades": x.trades, "win_rate": num(x.win_rate),
                "avg_days": num(x.avg_days), "exposure": num(x.exposure) })
    };
    let status = json!({
        "splits": splits_json(&[&a, &b]),
        "n": r.n, "k": r.k, "split_date": r.split_date.to_string(), "alpha": num(Some(r.alpha)),
        "beta": num(Some(r.beta)), "r2": num(r.r2), "tau": num(r.eg.map(|e| e.tau)),
        "lags": r.eg.map(|e| e.lags), "eg_p": num(r.eg_p),
        "crit": r.eg_crit.map(|c| c.iter().map(|x| num(Some(*x))).collect::<Vec<_>>()),
        "half_life": num(r.half_life), "z_now": num(Some(r.z_now)), "signal": r.signal,
        "rho": num(r.rho), "oos_tau": num(r.oos_adf.map(|e| e.tau)), "oos_p": num(r.oos_p),
        "ins": m(&r.ins), "oos": m(&r.oos), "adjusted": false,
    });
    let batch = if args.dataset == "pair.series" {
        pair_series_batch(&r)
    } else {
        pair_trades_batch(&r)
    }
    .map_err(arrow)?;
    finish(batch, &status, a.personal || b.personal)
}

async fn pair_scan_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["members", "from"])?;
    star(args)?;
    let list = members(args, 2, MAX_PAIR_MEMBERS)?;
    let (keys, series, missing) = read_many(storage, &list, as_of, from_date(args)?).await?;
    let closes: Vec<Vec<(Date, f64)>> = series.iter().map(Series::closes).collect();
    let rows = scan(&keys, &closes);
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({ "splits": splits_json(&refs), "missing": missing, "pairs": rows.len(), "adjusted": false });
    finish(
        pair_scan_batch(&rows).map_err(arrow)?,
        &status,
        personal(&series),
    )
}

async fn tscr_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["members", "conds", "logic"])?;
    star(args)?;
    let list = members(args, 1, MAX_TSCR_MEMBERS)?;
    let tokens: Vec<String> = match param(args, "conds") {
        None => DEFAULT_CONDS.iter().map(|s| (*s).to_owned()).collect(),
        Some(v) => v
            .split([';', ','])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    if tokens.is_empty() || tokens.len() > MAX_CONDS {
        return Err(IpcError::invalid_argument("conds", "1 to 8 conditions"));
    }
    let conds: Vec<Cond> = tokens
        .iter()
        .map(|t| {
            Cond::parse(t).map_err(|_| IpcError::invalid_argument("conds", "unknown condition"))
        })
        .collect::<Result<_, _>>()?;
    let and = match param(args, "logic").unwrap_or("AND") {
        "AND" => true,
        "OR" => false,
        _ => return Err(IpcError::invalid_argument("logic", "AND or OR")),
    };
    let (keys, series, missing) = read_many(storage, &list, as_of, None).await?;
    let universe: Vec<(String, Vec<DayBar>)> = keys
        .iter()
        .cloned()
        .zip(series.iter().map(|s| s.bars.clone()))
        .collect();
    let (rows, session) = screen(&universe, &conds, and);
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({
        "splits": splits_json(&refs), "missing": missing, "session": session.map(|d| d.to_string()),
        "conds": conds.iter().map(|c| json!({ "id": c.id(), "rule": c.rule() })).collect::<Vec<_>>(),
        "logic": if and { "AND" } else { "OR" },
        "matched": rows.iter().filter(|r| r.signal == Some(true)).count(),
    });
    finish(
        tscr_batch(&rows, conds.len()).map_err(arrow)?,
        &status,
        personal(&series),
    )
}

async fn hypo_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &[
            "conds", "horizons", "overlap", "next", "split", "short", "cost", "h", "from",
        ],
    )?;
    let key = figi(&args.key, "key")?;
    let conds: Vec<HypoCond> = param(args, "conds")
        .unwrap_or_default()
        .split(';')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            HypoCond::parse(t).map_err(|_| IpcError::invalid_argument("conds", "unknown condition"))
        })
        .collect::<Result<_, _>>()?;
    if conds.is_empty() || conds.len() > 6 {
        return Err(IpcError::invalid_argument("conds", "1 to 6 conditions"));
    }
    let horizons: Vec<usize> = param(args, "horizons")
        .unwrap_or("1,5,21")
        .split(',')
        .map(|h| {
            h.trim()
                .parse::<usize>()
                .ok()
                .filter(|h| (1..=252).contains(h))
        })
        .collect::<Option<_>>()
        .filter(|v: &Vec<usize>| !v.is_empty() && v.len() <= 6)
        .ok_or_else(|| IpcError::invalid_argument("horizons", "1 to 6 horizons in 1..=252"))?;
    let split = match param(args, "split") {
        None => Split::Share(0.7),
        Some(v) if v.contains('-') => Split::Date(parse_date("split", v)?),
        Some(_) => Split::Share(real(args, "split", 0.3, 0.95, 0.7)?),
    };
    let spec = HypoSpec {
        conds,
        horizons,
        non_overlapping: !flag(args, "overlap", false)?,
        next: flag(args, "next", true)?,
        split,
        short: flag(args, "short", false)?,
        cost: real(args, "cost", 0.0, 500.0, 0.0)? / 10_000.0,
    };
    let from = from_date(args)?;
    let s = read_series(storage, &key, as_of, from).await?;
    let mut others: HashMap<String, Vec<DayBar>> = HashMap::new();
    let mut other_series = Vec::new();
    for c in &spec.conds {
        if let Some(on) = &c.on {
            if !others.contains_key(on) {
                let f = figi(on, "conds")?;
                let o = read_series(storage, &f, as_of, from).await?;
                others.insert(on.clone(), o.bars.clone());
                other_series.push(o);
            }
        }
    }
    let Some(h) = run(&spec, &s.bars, &others) else {
        return Err(IpcError::NotReady {
            component: "hypo: at least 30 sessions".to_owned(),
        });
    };
    let hi = bounded(args, "h", 0, spec.horizons.len() - 1, 0)?;
    let (eq, ts) = equity(&spec, &s.bars, &others, spec.horizons[hi]);
    let mut refs: Vec<&Series> = vec![&s];
    refs.extend(other_series.iter());
    let status = json!({
        "splits": splits_json(&refs),
        "conds": cond_texts(&spec), "signals": h.signals, "evaluable": h.evaluable,
        "active_now": h.active_now, "last_date": h.last_date.to_string(),
        "split_date": h.split_date.map(|d| d.to_string()), "caveats": h.caveats,
        "horizon": spec.horizons[hi],
        "trades": ts.trades, "win_rate": num(ts.win_rate), "avg": num(ts.avg), "total": num(ts.total),
        "cagr": num(ts.cagr), "max_dd": num(ts.max_dd), "exposure": num(ts.exposure),
        "bh_total": num(ts.bh_total), "bh_cagr": num(ts.bh_cagr), "bh_max_dd": num(ts.bh_max_dd),
        "adjusted": false,
    });
    let batch = match args.dataset.as_str() {
        "hypo.horizons" => horizons_batch(&h),
        "hypo.events" => events_batch(&h),
        "hypo.equity" => equity_batch(&eq),
        _ => hist_batch(&spec, &s.bars, &h, hi),
    }
    .map_err(arrow)?;
    finish(batch, &status, s.personal || personal(&other_series))
}

async fn obt_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &[
            "strategy", "otm", "delta", "window", "vol_mult", "vol_add", "cost", "rate", "years",
        ],
    )?;
    let key = figi(&args.key, "key")?;
    let strategy = Strategy::parse(param(args, "strategy").unwrap_or("CC"))
        .ok_or_else(|| IpcError::invalid_argument("strategy", "CC, PP, SP or STRADDLE"))?;
    let delta = match param(args, "delta") {
        None => None,
        Some(_) => Some(real(args, "delta", 0.05, 0.95, 0.3)?),
    };
    let p = ObtParams {
        strategy,
        otm: real(args, "otm", 0.0, 50.0, 5.0)? / 100.0,
        delta,
        window: bounded(args, "window", 5, 252, 21)?,
        vol_mult: real(args, "vol_mult", 0.1, 5.0, 1.0)?,
        vol_add: real(args, "vol_add", -50.0, 50.0, 0.0)? / 100.0,
        cost: real(args, "cost", 0.0, 500.0, 10.0)? / 10_000.0,
        rate: real(args, "rate", 0.0, 100.0, 0.0)? / 100.0,
    };
    let mut s = read_series(storage, &key, as_of, None).await?;
    cut_years(&mut s, args, &[1, 2, 3, 5, 10, 20], 5)?;
    let Some(o) = backtest(&s.closes(), &p) else {
        return Err(IpcError::NotReady {
            component: "obt: too few sessions after the volatility window".to_owned(),
        });
    };
    let st = |x: &sentinel_core::quant::obt::ObtStats| json!({ "total": num(x.total), "cagr": num(x.cagr), "vol": num(x.vol), "max_dd": num(x.max_dd), "sharpe": num(x.sharpe) });
    let status = json!({
        "splits": splits_json(&[&s]), "strategy": strategy.code(), "mode": "model",
        "rolls": o.rolls.len(), "itm_share": num(o.itm_share), "win_share": num(o.win_share),
        "avg_prem_pct": num(o.avg_prem_pct), "avg_roll": num(o.avg_roll), "best_roll": num(o.best_roll),
        "worst_roll": num(o.worst_roll), "avg_sigma": num(o.avg_sigma), "costs": num(Some(o.costs)),
        "stats": { "strategy": st(&o.strategy), "hold": st(&o.hold), "cash": st(&o.cash) },
        "rate": p.rate, "adjusted": false,
    });
    let batch = if args.dataset == "obt.nav" {
        nav_batch(&o)
    } else {
        rolls_batch(&o)
    }
    .map_err(arrow)?;
    finish(batch, &status, s.personal)
}

async fn bench_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &["members", "q", "cost", "min_names", "signal", "from"],
    )?;
    star(args)?;
    let list = members(args, 5, MAX_FACTOR_MEMBERS)?;
    let q = bounded(args, "q", 2, 10, 5)?;
    let cost = real(args, "cost", 0.0, 500.0, 10.0)? / 10_000.0;
    let min_names = bounded(args, "min_names", q, 80, q.max(5))?;
    let pick = match param(args, "signal").unwrap_or("MOM") {
        "MOM" => Signal::Mom,
        "MOM6" => Signal::Mom6,
        "REV" => Signal::Rev,
        "LOWVOL" => Signal::LowVol,
        _ => {
            return Err(IpcError::invalid_argument(
                "signal",
                "MOM, MOM6, REV or LOWVOL",
            ))
        }
    };
    let from = from_date(args)?;
    let (keys, series, missing) = read_many(storage, &list, as_of, None).await?;
    let closes: Vec<Vec<(Date, f64)>> = series.iter().map(Series::closes).collect();
    let p = panel(&keys, &closes, from);
    let mut sigs: Vec<_> = Signal::ALL
        .iter()
        .map(|s| bench_signal(&p, *s, q, cost, min_names))
        .collect();
    let of = overfitting(&mut sigs);
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({
        "splits": splits_json(&refs), "missing": missing, "months": p.months.len(), "q": q,
        "live": of.live, "sr0_ann": num(of.sr0_ann), "pbo": num(of.pbo),
        "prob_oos_loss": num(of.prob_oos_loss), "cscv_splits": of.splits, "blocks": of.blocks,
        "overfit_note": of.note, "signal": pick.code(),
        "omitted": ["SIZE", "VALUE", "EP", "QUAL"], "adjusted": false,
    });
    let batch = if args.dataset == "bench.signals" {
        bench_signals_batch(&sigs)
    } else {
        let s = sigs
            .iter()
            .find(|s| s.signal == pick)
            .ok_or_else(|| IpcError::internal("bench_signal"))?;
        bench_months_batch(s)
    }
    .map_err(arrow)?;
    finish(batch, &status, personal(&series))
}

async fn fctr_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["members", "bench", "frac", "min_names", "from"])?;
    let target = match args.dataset.as_str() {
        "fctr.loadings" | "fctr.rolling" => Some(figi(&args.key, "key")?),
        _ => {
            star(args)?;
            None
        }
    };
    let list = members(args, 5, MAX_FACTOR_MEMBERS)?;
    let bench = figi(param(args, "bench").unwrap_or_default(), "bench")?;
    let frac = real(args, "frac", 0.1, 0.5, 0.3)?;
    let min_names = bounded(args, "min_names", 4, 80, 6)?;
    let from = from_date(args)?;
    let b = read_series(storage, &bench, as_of, None).await?;
    let mut all = list.clone();
    if let Some(t) = &target {
        if !all.contains(t) {
            all.push(t.clone());
        }
    }
    let (keys, series, missing) = read_many(storage, &all, as_of, None).await?;
    let closes: Vec<Vec<(Date, f64)>> = series.iter().map(Series::closes).collect();
    // One month grid for every listing; the factors use the members only (the target
    // joins the grid for its own returns).
    let cp = panel(&keys, &closes, from);
    let member_idx: Vec<usize> = (0..keys.len())
        .filter(|&i| list.iter().any(|f| f.as_str() == keys[i]))
        .collect();
    let n_members = member_idx.len();
    let mp = Panel {
        keys: member_idx.iter().map(|&i| cp.keys[i].clone()).collect(),
        months: cp.months.clone(),
        points: member_idx.iter().map(|&i| cp.points[i].clone()).collect(),
    };
    let (table, used) = fctr_factors(&mp, Some(&b.closes()), frac, min_names);
    let mut refs: Vec<&Series> = series.iter().collect();
    refs.push(&b);
    let mut status = json!({
        "splits": splits_json(&refs), "missing": missing, "members": n_members,
        "months": table.rows.len(), "bench": bench.as_str(), "frac": frac,
        "names_used": used, "rf": 0, "omitted": ["SMB", "HML"], "adjusted": false,
    });
    let batch = match args.dataset.as_str() {
        "fctr.factors" | "fctr.monthly" => factor_table_batch(&table).map_err(arrow)?,
        "fctr.stats" => factor_stats_batch(&table, 12.0).map_err(arrow)?,
        _ => {
            let t = target.ok_or_else(|| IpcError::internal("fctr_target"))?;
            let ti =
                keys.iter()
                    .position(|k| k == t.as_str())
                    .ok_or_else(|| IpcError::NotReady {
                        component: "ohlcv".to_owned(),
                    })?;
            let y = monthly_returns(&cp, ti);
            let Some(l) = loadings(&table, &y) else {
                return Err(IpcError::NotReady {
                    component: "fctr: at least 24 common months".to_owned(),
                });
            };
            if let Some(m) = status.as_object_mut() {
                m.insert("alpha_ann".into(), num(Some(l.alpha_ann)));
                m.insert("alpha_t".into(), num(l.alpha_t));
                m.insert("r2".into(), num(Some(l.r2)));
                m.insert("adj_r2".into(), num(Some(l.adj_r2)));
                m.insert("resid_vol".into(), num(Some(l.resid_vol)));
                m.insert("n".into(), json!(l.n));
            }
            if args.dataset == "fctr.loadings" {
                loadings_batch(&l).map_err(arrow)?
            } else {
                loadings_rolling_batch(&l).map_err(arrow)?
            }
        }
    };
    finish(batch, &status, personal(&series) || b.personal)
}
