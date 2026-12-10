//! Statistics datasets of PersonalBB parity batch P (`CORR`, `CORM`, `REG`, `SDIAG`,
//! `VOLS`, `DRAW`, `ANOM`, `EVTS`, `FCST`), served by `fetch_dataset_arrow` from the
//! listings' stored raw daily bars known at `asOfUtc` (Rule D3), split-neutralised by the
//! batch J reader. The arithmetic is the pure `sentinel_core::quant` kernels; this module
//! only reads, validates and encodes Arrow (S4: the UI does no maths).
//!
//! | Dataset | Key | Params |
//! |---|---|---|
//! | `corr.pair` | FIGI (A) | `other` (B), `freq` D/W/M, `window` (5..=500), `from` |
//! | `corr.matrix` / `corm.matrix` | `*` | `members` (2..=20 / 2..=40), `freq`, `from`, `linkage` (CORM) |
//! | `reg.coefs` / `reg.fit` / `reg.rolling` | FIGI (y) | `x` (1..=8 FIGIs), `transform`, `freq`, `from`, `cov`, `const`, `roll` |
//! | `sdiag.stats` / `sdiag.hist` / `sdiag.acf` | FIGI | `transform`, `from`, `k`, `lags`, `bins` |
//! | `vols.timeline` | FIGI | `years` (3, 5, 10, 20) |
//! | `draw.history` | FIGI | `years`, `h` (21, 63, 126), `dd` (5, 10, 20) |
//! | `anom.scan` | `*` | `members` (1..=80), `z`, `rv`, `gap` (%), `j` |
//! | `evts.events` / `evts.path` | `*` | `members` (1..=20), `bench`, `dates`, `window` (`a:b`), `timing`, `gap` |
//! | `fcst.path` / `fcst.models` | FIGI | `h` (1..=250), `model`, `log`, `freq`, `years` |

use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_core::charts::{hrh_bins_batch, sample, Freq};
use sentinel_core::quant::anom::{anomaly, AnomThresholds};
use sentinel_core::quant::corr::{align, cluster, corr_matrix, corr_pair, default_window, Linkage};
use sentinel_core::quant::diag::{acf_table, diagnostics, histogram, transform, Transform};
use sentinel_core::quant::evts::{aggregate, study_security};
use sentinel_core::quant::fcst::{backtest, forecast, Model};
use sentinel_core::quant::reg::{ols, rolling_ols, warnings, CovType};
use sentinel_core::quant::vol::{draw_level, stress_signal, vol_states};
use sentinel_core::quant::{
    anom_batch, best_model, corr_pair_batch, draw_batch, evts_events_batch, evts_path_batch,
    fcst_models_batch, fcst_path_batch, future_dates, matrix_batch, matrix_cells, reg_coefs_batch,
    reg_fit_batch, reg_rolling_batch, sdiag_acf_batch, sdiag_stats_batch, vols_batch, AnomEntry,
    FcstPoint,
};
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
pub const QUANT_DATASETS: [&str; 16] = [
    "corr.pair",
    "corr.matrix",
    "corm.matrix",
    "reg.coefs",
    "reg.fit",
    "reg.rolling",
    "sdiag.stats",
    "sdiag.hist",
    "sdiag.acf",
    "vols.timeline",
    "draw.history",
    "anom.scan",
    "evts.events",
    "evts.path",
    "fcst.path",
    "fcst.models",
];

/// Most members of each list parameter.
pub const MAX_CORR_MEMBERS: usize = 20;
pub const MAX_CORM_MEMBERS: usize = 40;
pub const MAX_REG_X: usize = 8;
pub const MAX_ANOM_MEMBERS: usize = 80;
pub const MAX_EVTS_MEMBERS: usize = 20;
pub const MAX_EVTS_DATES: usize = 60;

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_quant_dataset(dataset: &str) -> bool {
    QUANT_DATASETS.contains(&dataset)
}

fn freq_of(args: &DatasetArrowArgs) -> Result<Freq, IpcError> {
    match param(args, "freq").unwrap_or("D") {
        "D" => Ok(Freq::Daily),
        "W" => Ok(Freq::Weekly),
        "M" => Ok(Freq::Monthly),
        _ => Err(IpcError::invalid_argument("freq", "D, W or M")),
    }
}

fn years_start(
    args: &DatasetArrowArgs,
    allowed: &[i16],
    default: i16,
    last: Option<Date>,
) -> Result<Option<Date>, IpcError> {
    let years = match param(args, "years") {
        None => default,
        Some("MAX") => return Ok(None),
        Some(v) => v
            .trim_end_matches('Y')
            .parse::<i16>()
            .ok()
            .filter(|y| allowed.contains(y))
            .ok_or_else(|| IpcError::invalid_argument("years", "not an allowed window"))?,
    };
    Ok(last.and_then(|l| l.checked_sub(i32::from(years).years()).ok()))
}

fn cut(s: &mut Series, start: Option<Date>) {
    if let Some(f) = start {
        s.bars.retain(|b| b.date >= f);
    }
}

fn num(v: Option<f64>) -> Value {
    v.filter(|x| x.is_finite()).map_or(Value::Null, Value::from)
}

fn keys_of(list: &[sentinel_core::Figi]) -> Vec<String> {
    list.iter().map(|f| f.as_str().to_owned()).collect()
}

/// Serves a statistics dataset.
///
/// # Errors
///
/// `InvalidArgument` for a bad key or params, `NotReady { component: "ohlcv" }` when a
/// listing has no stored bars, or a storage error.
pub async fn quant_dataset_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let storage = storage?;
    let out = match args.dataset.as_str() {
        "corr.pair" => corr_pair_ds(storage, args, as_of).await?,
        "corr.matrix" | "corm.matrix" => matrix_ds(storage, args, as_of).await?,
        "reg.coefs" | "reg.fit" | "reg.rolling" => reg_ds(storage, args, as_of).await?,
        "sdiag.stats" | "sdiag.hist" | "sdiag.acf" => sdiag_ds(storage, args, as_of).await?,
        "vols.timeline" => vols_ds(storage, args, as_of).await?,
        "draw.history" => draw_ds(storage, args, as_of).await?,
        "anom.scan" => anom_ds(storage, args, as_of).await?,
        "evts.events" | "evts.path" => evts_ds(storage, args, as_of).await?,
        "fcst.path" | "fcst.models" => fcst_ds(storage, args, as_of).await?,
        _ => return Err(IpcError::internal("dataset_dispatch")),
    };
    encode_stream(&out).map_err(|_| IpcError::internal("arrow_encode"))
}

type Batch = arrow_array::RecordBatch;

async fn corr_pair_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["other", "freq", "window", "from"])?;
    let key = figi(&args.key, "key")?;
    let other = figi(param(args, "other").unwrap_or_default(), "other")?;
    let freq = freq_of(args)?;
    let window = bounded(args, "window", 5, 500, default_window(freq))?;
    let from = from_date(args)?;
    let a = read_series(storage, &key, as_of, from).await?;
    let b = read_series(storage, &other, as_of, from).await?;
    let (rows, st) = corr_pair(&a.closes(), &b.closes(), freq, window);
    let status = json!({
        "splits": splits_json(&[&a, &b]),
        "n": st.n, "corr": num(st.corr), "ci_lo": num(st.ci_lo), "ci_hi": num(st.ci_hi),
        "beta": num(st.beta), "alpha": num(st.alpha), "r2": num(st.r2), "t_beta": num(st.t_beta),
        "p_beta": num(st.p_beta), "level_corr": num(st.level_corr), "vol_a": num(st.vol_a),
        "vol_b": num(st.vol_b), "total_a": num(st.total_a), "total_b": num(st.total_b),
        "relative": num(st.relative), "window": window,
        "start": rows.first().map(|r| r.date.to_string()), "end": rows.last().map(|r| r.date.to_string()),
    });
    finish(
        corr_pair_batch(&rows).map_err(arrow)?,
        &status,
        a.personal || b.personal,
    )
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

async fn matrix_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    let corm = args.dataset == "corm.matrix";
    if corm {
        only_params(args, &["members", "freq", "from", "linkage"])?;
    } else {
        only_params(args, &["members", "freq", "from"])?;
    }
    if args.key != "*" {
        return Err(IpcError::invalid_argument("key", "must be *"));
    }
    let max = if corm {
        MAX_CORM_MEMBERS
    } else {
        MAX_CORR_MEMBERS
    };
    let members = figi_list(param(args, "members"), "members", max)?;
    if members.len() < 2 {
        return Err(IpcError::invalid_argument(
            "members",
            "at least two securities",
        ));
    }
    let linkage = match param(args, "linkage").unwrap_or("average") {
        "average" => Linkage::Average,
        "single" => Linkage::Single,
        "complete" => Linkage::Complete,
        _ => {
            return Err(IpcError::invalid_argument(
                "linkage",
                "average, single or complete",
            ))
        }
    };
    let freq = freq_of(args)?;
    let (keys, series, missing) = read_many(storage, &members, as_of, from_date(args)?).await?;
    let closes: Vec<Vec<(Date, f64)>> = series.iter().map(Series::closes).collect();
    let (m, obs) = corr_matrix(&closes, freq);
    let (order, merges) = if corm {
        cluster(&m, linkage)
    } else {
        ((0..keys.len()).collect(), Vec::new())
    };
    let cells = matrix_cells(&m, &obs, &keys, &order);
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({
        "splits": splits_json(&refs),
        "missing": missing,
        "order": order.iter().map(|&i| keys[i].clone()).collect::<Vec<_>>(),
        "merges": merges.iter().map(|g| json!({ "left": g.left, "right": g.right, "height": g.height, "size": g.size })).collect::<Vec<_>>(),
        "leaves": keys,
    });
    finish(
        matrix_batch(&cells).map_err(arrow)?,
        &status,
        series.iter().any(|s| s.personal),
    )
}

fn transform_of(args: &DatasetArrowArgs, default: &str) -> Result<Transform, IpcError> {
    match param(args, "transform").unwrap_or(default) {
        "RET" => Ok(Transform::Ret),
        "PCT" => Ok(Transform::Pct),
        "DIFF" => Ok(Transform::Diff),
        "LEVEL" => Ok(Transform::Level),
        _ => Err(IpcError::invalid_argument(
            "transform",
            "RET, PCT, DIFF or LEVEL",
        )),
    }
}

async fn reg_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &["x", "transform", "freq", "from", "cov", "const", "roll"],
    )?;
    let key = figi(&args.key, "key")?;
    let xs = figi_list(param(args, "x"), "x", MAX_REG_X)?;
    if xs.is_empty() {
        return Err(IpcError::invalid_argument("x", "at least one regressor"));
    }
    let tr = transform_of(args, "RET")?;
    let freq = freq_of(args)?;
    let cov = match param(args, "cov").unwrap_or("classic") {
        "classic" => CovType::Classic,
        "HC0" => CovType::Hc0,
        "HC1" => CovType::Hc1,
        "HC3" => CovType::Hc3,
        v if v.starts_with("HAC") => {
            let lags = if v == "HAC" {
                None
            } else {
                Some(
                    v[3..]
                        .parse::<usize>()
                        .ok()
                        .filter(|l| (1..=60).contains(l))
                        .ok_or_else(|| IpcError::invalid_argument("cov", "HAC lags 1..=60"))?,
                )
            };
            CovType::Hac(lags.unwrap_or(0))
        }
        _ => {
            return Err(IpcError::invalid_argument(
                "cov",
                "classic, HC0, HC1, HC3 or HAC<n>",
            ))
        }
    };
    let constant = !matches!(param(args, "const"), Some("0" | "false"));
    let roll = match param(args, "roll") {
        None => None,
        Some(_) => Some(bounded(args, "roll", 10, 2_000, 60)?),
    };
    let from = from_date(args)?;
    let y = read_series(storage, &key, as_of, from).await?;
    let mut xser = Vec::with_capacity(xs.len());
    for f in &xs {
        xser.push(read_series(storage, f, as_of, from).await?);
    }
    let all: Vec<Vec<(Date, f64)>> = std::iter::once(y.closes())
        .chain(xser.iter().map(Series::closes))
        .collect();
    let refs: Vec<&[(Date, f64)]> = all.iter().map(Vec::as_slice).collect();
    let joined = align(&refs);
    let dropped = all[0].len().saturating_sub(joined.len());
    // Sample each column at `freq` on the common dates, then transform.
    let cols: Vec<Vec<(Date, f64)>> = (0..all.len())
        .map(|k| {
            transform(
                &sample(
                    &joined.iter().map(|(d, v)| (*d, v[k])).collect::<Vec<_>>(),
                    freq,
                ),
                tr,
            )
        })
        .collect();
    let dates: Vec<Date> = cols[0].iter().map(|p| p.0).collect();
    let yv: Vec<f64> = cols[0].iter().map(|p| p.1).collect();
    let xv: Vec<Vec<f64>> = cols[1..]
        .iter()
        .map(|c| c.iter().map(|p| p.1).collect())
        .collect();
    let names = keys_of(&xs);
    let cov = match cov {
        CovType::Hac(0) => CovType::Hac(
            (4.0 * (yv.len() as f64 / 100.0).powf(2.0 / 9.0))
                .floor()
                .max(1.0) as usize,
        ),
        c => c,
    };
    let fit = ols(&yv, &xv, &names, constant, cov).ok_or_else(|| {
        IpcError::invalid_argument(
            "x",
            "the regression is singular or has too few observations",
        )
    })?;
    let mut all_series: Vec<&Series> = vec![&y];
    all_series.extend(xser.iter());
    let personal = all_series.iter().any(|s| s.personal);
    let status = json!({
        "splits": splits_json(&all_series),
        "n": fit.n, "k": fit.k, "df": fit.df, "r2": fit.r2, "adj_r2": fit.adj_r2,
        "f": num(fit.f), "f_p": num(fit.f_p), "sigma": fit.sigma, "loglik": fit.loglik,
        "aic": fit.aic, "bic": fit.bic, "dw": num(fit.dw), "bp": num(fit.bp), "bp_p": num(fit.bp_p),
        "jb": num(fit.jb), "jb_p": num(fit.jb_p), "cond": num(fit.cond),
        "cov": match cov { CovType::Classic => "classic".to_owned(), CovType::Hc0 => "HC0".to_owned(), CovType::Hc1 => "HC1".to_owned(), CovType::Hc3 => "HC3".to_owned(), CovType::Hac(l) => format!("HAC{l}") },
        "dropped": dropped,
        "warnings": warnings(&fit, cov, tr == Transform::Level),
        "start": dates.first().map(ToString::to_string), "end": dates.last().map(ToString::to_string),
    });
    let batch = match args.dataset.as_str() {
        "reg.coefs" => reg_coefs_batch(&fit),
        "reg.fit" => reg_fit_batch(&dates, &yv, &fit),
        _ => {
            let window = roll.unwrap_or(60);
            let mut coef_names = Vec::new();
            if constant {
                coef_names.push("const".to_owned());
            }
            coef_names.extend(names.iter().cloned());
            reg_rolling_batch(
                &dates,
                &coef_names,
                &rolling_ols(&yv, &xv, &names, constant, window),
            )
        }
    }
    .map_err(arrow)?;
    finish(batch, &status, personal)
}

async fn sdiag_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["transform", "from", "k", "lags", "bins"])?;
    let key = figi(&args.key, "key")?;
    let tr = transform_of(args, "RET")?;
    let k = match param(args, "k") {
        None => None,
        Some(_) => Some(bounded(args, "k", 20, 5_000, 50)?),
    };
    let lags = bounded(args, "lags", 1, 60, 20)?;
    let bins = bounded(args, "bins", 5, 200, 50)?;
    let s = read_series(storage, &key, as_of, from_date(args)?).await?;
    let x: Vec<(Date, f64)> = transform(&s.closes(), tr);
    let xs: Vec<f64> = x.iter().map(|p| p.1).collect();
    if xs.len() < 30 {
        return Err(IpcError::invalid_argument(
            "from",
            "fewer than 30 observations",
        ));
    }
    let status = json!({
        "splits": splits_json(&[&s]),
        "n": xs.len(),
        "transform": format!("{tr:?}").to_uppercase(),
        "start": x.first().map(|p| p.0.to_string()), "end": x.last().map(|p| p.0.to_string()),
    });
    let batch = match args.dataset.as_str() {
        "sdiag.stats" => sdiag_stats_batch(&diagnostics(&xs, k, tr != Transform::Level)),
        "sdiag.hist" => hrh_bins_batch(&histogram(&xs, bins)),
        _ => sdiag_acf_batch(&acf_table(&xs, lags)),
    }
    .map_err(arrow)?;
    finish(batch, &status, s.personal)
}

async fn vols_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["years"])?;
    let key = figi(&args.key, "key")?;
    let mut s = read_series(storage, &key, as_of, None).await?;
    let start = years_start(args, &[3, 5, 10, 20], 10, s.bars.last().map(|b| b.date))?;
    cut(&mut s, start);
    let Some((rows, sm)) = vol_states(&s.closes()) else {
        return Err(IpcError::NotReady {
            component: "ohlcv".to_owned(),
        });
    };
    let ann = sentinel_core::returns::SESSIONS_PER_YEAR.sqrt();
    let g = &sm.garch;
    let fc: Vec<f64> = g.forecast(30).iter().map(|v| v * ann).collect();
    let status = json!({
        "splits": splits_json(&[&s]),
        "state": sm.current.label(), "sigma": sm.sigma_now, "sigma_prev": num(sm.sigma_prev),
        "sigma_inf": num(sm.sigma_inf), "percentile": sm.percentile, "p50": sm.p50, "p85": sm.p85,
        "omega": g.omega, "alpha": g.alpha, "beta": g.beta, "persistence": g.persistence(),
        "half_life": num(g.half_life()), "loglik": g.loglik,
        "transition": sm.transition.iter().map(|r| r.iter().map(|v| num(*v)).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "duration": sm.duration.iter().map(|v| num(*v)).collect::<Vec<_>>(),
        "counts": sm.counts,
        "forecast": fc,
        "start": rows.first().map(|r| r.date.to_string()), "end": rows.last().map(|r| r.date.to_string()),
    });
    finish(vols_batch(&rows).map_err(arrow)?, &status, s.personal)
}

async fn draw_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["years", "h", "dd"])?;
    let key = figi(&args.key, "key")?;
    let h = match param(args, "h").unwrap_or("63") {
        "21" => 21,
        "63" => 63,
        "126" => 126,
        _ => return Err(IpcError::invalid_argument("h", "21, 63 or 126")),
    };
    let dd = match param(args, "dd").unwrap_or("10") {
        "5" => 0.05,
        "10" => 0.10,
        "20" => 0.20,
        _ => return Err(IpcError::invalid_argument("dd", "5, 10 or 20")),
    };
    let mut s = read_series(storage, &key, as_of, None).await?;
    let start = years_start(args, &[5, 10, 20], 10, s.bars.last().map(|b| b.date))?;
    cut(&mut s, start);
    let (rows, th, buckets) = stress_signal(&s.closes(), h, dd);
    let last = rows.iter().rev().find(|r| r.signal.is_some());
    let status = json!({
        "splits": splits_json(&[&s]),
        "signal": num(last.and_then(|r| r.signal)),
        "level": last.and_then(|r| r.signal).map(draw_level),
        "garch_pct": num(last.and_then(|r| r.garch_pct)),
        "momentum_pct": num(last.and_then(|r| r.momentum_pct)),
        "as_of_date": last.map(|r| r.date.to_string()),
        "components_missing": ["HMM bear/crash probability", "US high-yield spread", "DI curve slope"],
        "h": h, "dd": dd,
        "thresholds": th.iter().map(|t| json!({ "threshold": t.threshold, "signals": t.signals, "hit_rate": num(t.hit_rate), "base_rate": num(t.base_rate), "lift": num(t.lift), "coverage": num(t.coverage) })).collect::<Vec<_>>(),
        "buckets": buckets.iter().map(|b| json!({ "label": b.label, "n": b.n, "event_rate": num(b.event_rate), "mean_fwd_dd": num(b.mean_fwd_dd) })).collect::<Vec<_>>(),
    });
    finish(draw_batch(&rows).map_err(arrow)?, &status, s.personal)
}

fn positive(args: &DatasetArrowArgs, name: &str, default: f64) -> Result<f64, IpcError> {
    match param(args, name) {
        None => Ok(default),
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x > 0.0 && *x <= 1_000.0)
            .ok_or_else(|| IpcError::invalid_argument(name, "a positive number")),
    }
}

async fn anom_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["members", "z", "rv", "gap", "j"])?;
    if args.key != "*" {
        return Err(IpcError::invalid_argument("key", "must be *"));
    }
    let members = figi_list(param(args, "members"), "members", MAX_ANOM_MEMBERS)?;
    if members.is_empty() {
        return Err(IpcError::invalid_argument(
            "members",
            "at least one security",
        ));
    }
    let th = AnomThresholds {
        z: positive(args, "z", 2.5)?,
        rel_value: positive(args, "rv", 2.0)?,
        gap: positive(args, "gap", 2.0)? / 100.0,
        jump: positive(args, "j", 2.0)?,
    };
    let (keys, series, missing) = read_many(storage, &members, as_of, None).await?;
    let latest = series
        .iter()
        .filter_map(|s| s.bars.last().map(|b| b.date))
        .max();
    let mut rows: Vec<AnomEntry> = keys
        .iter()
        .zip(&series)
        .map(|(k, s)| AnomEntry {
            key: k.clone(),
            reading: anomaly(&s.bars, &th),
            stale: s.bars.last().map(|b| b.date) < latest,
        })
        .collect();
    rows.sort_by(|a, b| {
        let fa = a.reading.as_ref().map_or(0, |r| r.flags.len());
        let fb = b.reading.as_ref().map_or(0, |r| r.flags.len());
        a.stale.cmp(&b.stale).then(fb.cmp(&fa)).then(
            b.reading
                .as_ref()
                .map_or(0.0, |r| r.score)
                .total_cmp(&a.reading.as_ref().map_or(0.0, |r| r.score)),
        )
    });
    let refs: Vec<&Series> = series.iter().collect();
    let status = json!({
        "splits": splits_json(&refs),
        "missing": missing,
        "session": latest.map(|d| d.to_string()),
        "thresholds": { "z": th.z, "rv": th.rel_value, "gap": th.gap, "j": th.jump },
    });
    finish(
        anom_batch(&rows).map_err(arrow)?,
        &status,
        series.iter().any(|s| s.personal),
    )
}

fn window_of(args: &DatasetArrowArgs) -> Result<(i64, i64), IpcError> {
    let Some(v) = param(args, "window") else {
        return Ok((-2, 10));
    };
    let bad = || IpcError::invalid_argument("window", "a:b with -60 <= a <= b <= 60");
    let (a, b) = v.split_once(':').ok_or_else(bad)?;
    let (a, b) = (
        a.trim().parse::<i64>().map_err(|_| bad())?,
        b.trim().parse::<i64>().map_err(|_| bad())?,
    );
    if !(-60..=60).contains(&a) || !(a..=60).contains(&b) {
        return Err(bad());
    }
    Ok((a, b))
}

async fn evts_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(
        args,
        &["members", "bench", "dates", "window", "timing", "gap"],
    )?;
    if args.key != "*" {
        return Err(IpcError::invalid_argument("key", "must be *"));
    }
    let members = figi_list(param(args, "members"), "members", MAX_EVTS_MEMBERS)?;
    if members.is_empty() {
        return Err(IpcError::invalid_argument(
            "members",
            "at least one security",
        ));
    }
    let bench = figi(param(args, "bench").unwrap_or_default(), "bench")?;
    let dates: Vec<Date> = param(args, "dates")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| parse_date("dates", s))
        .collect::<Result<_, _>>()?;
    if dates.is_empty() || dates.len() > MAX_EVTS_DATES {
        return Err(IpcError::invalid_argument("dates", "1 to 60 event dates"));
    }
    let custom = window_of(args)?;
    let bmo = match param(args, "timing").unwrap_or("amc") {
        "amc" => false,
        "bmo" => true,
        _ => return Err(IpcError::invalid_argument("timing", "amc or bmo")),
    };
    let gap = bounded(args, "gap", 0, 60, 5)?;
    let mkt = read_series(storage, &bench, as_of, None).await?;
    let (keys, series, missing) = read_many(storage, &members, as_of, None).await?;
    let mkt_closes = mkt.closes();
    let mut rows = Vec::new();
    for (i, s) in series.iter().enumerate() {
        rows.extend(study_security(
            i,
            &s.closes(),
            &mkt_closes,
            &dates,
            bmo,
            custom,
            gap,
        ));
    }
    let (aggs, path) = aggregate(&rows, custom);
    let mut refs: Vec<&Series> = vec![&mkt];
    refs.extend(series.iter());
    let status = json!({
        "splits": splits_json(&refs),
        "missing": missing,
        "custom": [custom.0, custom.1],
        "timing": if bmo { "bmo" } else { "amc" },
        "kept": rows.iter().filter(|r| r.dropped.is_none()).count(),
        "events": rows.len(),
        "windows": aggs.iter().map(|a| json!({
            "from": a.from, "to": a.to, "n": a.n, "mean": num(a.mean), "median": num(a.median),
            "t": num(a.t), "t_p": num(a.t_p), "patell_z": num(a.patell_z), "patell_p": num(a.patell_p),
            "bmp_t": num(a.bmp_t), "bmp_p": num(a.bmp_p), "positive": num(a.positive), "sign_p": num(a.sign_p),
        })).collect::<Vec<_>>(),
    });
    let batch = if args.dataset == "evts.events" {
        evts_events_batch(&rows, &keys)
    } else {
        evts_path_batch(&path)
    }
    .map_err(arrow)?;
    finish(batch, &status, refs.iter().any(|s| s.personal))
}

async fn fcst_ds(
    storage: &StorageHandles,
    args: &DatasetArrowArgs,
    as_of: jiff::Timestamp,
) -> Result<Batch, IpcError> {
    only_params(args, &["h", "model", "log", "freq", "years"])?;
    let key = figi(&args.key, "key")?;
    let h = bounded(args, "h", 1, 250, 20)?;
    let freq = freq_of(args)?;
    let log = !matches!(param(args, "log"), Some("0" | "false"));
    let pick = match param(args, "model").unwrap_or("AUTO") {
        "AUTO" => None,
        code => Some(Model::from_code(code).ok_or_else(|| {
            IpcError::invalid_argument(
                "model",
                "AUTO, NAIVE, DRIFT, SES, HOLT, DAMPED, THETA or ENS",
            )
        })?),
    };
    let mut s = read_series(storage, &key, as_of, None).await?;
    let start = years_start(
        args,
        &[1, 2, 3, 5, 10, 20],
        5,
        s.bars.last().map(|b| b.date),
    )?;
    cut(&mut s, start);
    let pts = sample(&s.closes(), freq);
    if pts.len() < 40 {
        return Err(IpcError::invalid_argument(
            "years",
            "fewer than 40 observations",
        ));
    }
    let fwd: fn(f64) -> f64 = if log { f64::ln } else { |v| v };
    let inv: fn(f64) -> f64 = if log { f64::exp } else { |v| v };
    let y: Vec<f64> = pts.iter().map(|p| fwd(p.1)).collect();
    let accs: Vec<(Model, _)> = Model::ALL
        .iter()
        .map(|&m| (m, backtest(&y, m, h, 5, inv)))
        .collect();
    let chosen = pick.unwrap_or_else(|| best_model(&accs));
    let f = forecast(&y, chosen, h)
        .ok_or_else(|| IpcError::invalid_argument("model", "the model could not be fitted"))?;
    let last = pts.last().map(|p| p.0);
    let tail = (3 * h).max(120).min(pts.len());
    let mut rows: Vec<FcstPoint> = pts[pts.len() - tail..]
        .iter()
        .map(|p| FcstPoint {
            date: p.0,
            actual: Some(p.1),
            forecast: None,
            lo80: None,
            hi80: None,
            lo95: None,
            hi95: None,
        })
        .collect();
    if let Some(l) = rows.last_mut() {
        // The forecast line starts at the last actual value.
        l.forecast = l.actual;
    }
    for (i, d) in last
        .map(|l| future_dates(l, h, freq))
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        rows.push(FcstPoint {
            date: d,
            actual: None,
            forecast: Some(inv(f.point[i])),
            lo80: Some(inv(f.lo80[i])),
            hi80: Some(inv(f.hi80[i])),
            lo95: Some(inv(f.lo95[i])),
            hi95: Some(inv(f.hi95[i])),
        });
    }
    let status = json!({
        "splits": splits_json(&[&s]),
        "model": chosen.code(),
        "auto": pick.is_none(),
        "log": log,
        "h": h,
        "n": pts.len(),
        "sigma": f.sigma,
        "start": pts.first().map(|p| p.0.to_string()), "end": last.map(|d| d.to_string()),
    });
    let batch = if args.dataset == "fcst.path" {
        fcst_path_batch(&rows)
    } else {
        fcst_models_batch(&accs, chosen)
    }
    .map_err(arrow)?;
    finish(batch, &status, s.personal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn served_datasets() {
        for d in [
            "corr.pair",
            "corm.matrix",
            "reg.coefs",
            "sdiag.acf",
            "vols.timeline",
            "draw.history",
            "anom.scan",
            "evts.path",
            "fcst.models",
        ] {
            assert!(is_quant_dataset(d), "{d}");
        }
        assert!(!is_quant_dataset("corm.order") && !is_quant_dataset("seas.paths"));
    }
}
