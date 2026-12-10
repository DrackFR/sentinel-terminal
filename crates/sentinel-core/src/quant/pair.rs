//! `PAIR`: hedge ratio, Engle–Granger cointegration test, spread z-score and a z-band
//! back-test of two securities (PersonalBB `pairs.py`).
//!
//! Log prices, in-sample OLS `ln A = α + β ln B`; ADF on the in-sample residuals without
//! constant (AIC lag choice, `p_max = ⌈12(n/100)^¼⌉`), MacKinnon (2010) critical values and
//! MacKinnon (1994) p-values; half-life from `Δs = a + b s₋₁`; positions open beyond
//! `±entry` and close inside `±exit`.

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;

use crate::charts::{dates, normal_cdf, nums, table};
use crate::quant::corr::align;
use crate::quant::math::{invert, pearson, sd};
use crate::quant::{ints, strs};

/// Plain OLS of `y` on the rows `x`: coefficients, their classical SEs and the SSR.
fn ols_rows(y: &[f64], x: &[Vec<f64>]) -> Option<(Vec<f64>, Vec<f64>, f64)> {
    let n = y.len();
    let k = x.first()?.len();
    if n <= k || x.len() != n {
        return None;
    }
    let mut xtx = vec![vec![0.0; k]; k];
    let mut xty = vec![0.0; k];
    for (row, yi) in x.iter().zip(y) {
        for i in 0..k {
            xty[i] += row[i] * yi;
            for j in 0..k {
                xtx[i][j] += row[i] * row[j];
            }
        }
    }
    let inv = invert(&xtx)?;
    let b: Vec<f64> = (0..k)
        .map(|i| (0..k).map(|j| inv[i][j] * xty[j]).sum())
        .collect();
    let ssr: f64 = x
        .iter()
        .zip(y)
        .map(|(row, yi)| (yi - row.iter().zip(&b).map(|(a, c)| a * c).sum::<f64>()).powi(2))
        .sum();
    let s2 = ssr / (n - k) as f64;
    let se = (0..k).map(|i| (s2 * inv[i][i]).max(0.0).sqrt()).collect();
    Some((b, se, ssr))
}

/// An ADF test: the statistic, its lag and the observations used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adf {
    pub tau: f64,
    pub lags: usize,
    pub nobs: usize,
}

fn adf_design(e: &[f64], p: usize, from: usize, constant: bool) -> (Vec<f64>, Vec<Vec<f64>>) {
    let dy: Vec<f64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    let mut y = Vec::new();
    let mut x = Vec::new();
    for t in from.max(p)..dy.len() {
        y.push(dy[t]);
        let mut row = Vec::with_capacity(p + 2);
        if constant {
            row.push(1.0);
        }
        row.push(e[t]);
        for i in 1..=p {
            row.push(dy[t - i]);
        }
        x.push(row);
    }
    (y, x)
}

/// ADF of `e` (with a constant when `constant`), lag by AIC on a common sample.
#[must_use]
pub fn adf_aic(e: &[f64], constant: bool) -> Option<Adf> {
    let n = e.len();
    let ntrend = usize::from(constant);
    let pmax = ((12.0 * (n as f64 / 100.0).powf(0.25)).ceil() as usize)
        .min((n / 2).saturating_sub(ntrend + 1));
    let mut best: Option<(f64, usize)> = None;
    for p in 0..=pmax {
        let (y, x) = adf_design(e, p, pmax, constant);
        let m = y.len() as f64;
        let Some((_, _, ssr)) = ols_rows(&y, &x) else {
            continue;
        };
        let k = (p + 1 + ntrend) as f64;
        let llf = -m / 2.0 * ((2.0 * std::f64::consts::PI).ln() + (ssr / m).ln() + 1.0);
        let aic = -2.0 * llf + 2.0 * k;
        if best.is_none_or(|(a, _)| aic < a) {
            best = Some((aic, p));
        }
    }
    let (_, p) = best?;
    let (y, x) = adf_design(e, p, 0, constant);
    if y.len() < 20 {
        return None;
    }
    let (b, se, _) = ols_rows(&y, &x)?;
    let g = usize::from(constant);
    (se[g] > 0.0).then(|| Adf {
        tau: b[g] / se[g],
        lags: p,
        nobs: y.len(),
    })
}

/// MacKinnon (1994) p-value of `tau` for `n` series (1 = ADF with constant, 2 = EG).
#[must_use]
pub fn mackinnon_p(tau: f64, n: usize) -> f64 {
    let (star, lo, hi, small, large): (f64, f64, f64, [f64; 3], [f64; 4]) = if n >= 2 {
        (
            -2.62,
            -18.86,
            0.92,
            [2.92, 1.5012, 0.039_796],
            [2.1945, 0.64695, -0.29198, -0.042_377],
        )
    } else {
        (
            -1.61,
            -18.83,
            2.74,
            [2.1659, 1.4412, 0.038_269],
            [1.7339, 0.93202, -0.12745, -0.010_368],
        )
    };
    if tau > hi {
        return 1.0;
    }
    if tau < lo {
        return 0.0;
    }
    let poly = if tau <= star {
        small[0] + small[1] * tau + small[2] * tau * tau
    } else {
        large[0] + large[1] * tau + large[2] * tau * tau + large[3] * tau.powi(3)
    };
    normal_cdf(poly)
}

/// MacKinnon (2010) critical values (1 %, 5 %, 10 %) with constant, `t` observations.
#[must_use]
pub fn mackinnon_crit(n: usize, t: f64) -> [f64; 3] {
    let rows: [[f64; 4]; 3] = if n >= 2 {
        [
            [-3.89644, -10.9519, -33.527, 0.0],
            [-3.33613, -6.1101, -6.823, 0.0],
            [-3.04445, -4.2412, -2.720, 0.0],
        ]
    } else {
        [
            [-3.43035, -6.5393, -16.786, -79.433],
            [-2.86154, -2.8903, -4.234, -40.040],
            [-2.56677, -1.5384, -2.809, 0.0],
        ]
    };
    rows.map(|r| r[0] + r[1] / t + r[2] / (t * t) + r[3] / t.powi(3))
}

/// Back-test metrics of one sample.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PairMetrics {
    pub total: Option<f64>,
    pub cagr: Option<f64>,
    pub vol: Option<f64>,
    pub sharpe: Option<f64>,
    pub max_dd: Option<f64>,
    pub trades: usize,
    pub win_rate: Option<f64>,
    pub avg_days: Option<f64>,
    pub exposure: Option<f64>,
}

/// A closed trade.
#[derive(Debug, Clone, PartialEq)]
pub struct PairTrade {
    pub entry: Date,
    pub exit: Date,
    /// +1 long spread, −1 short spread.
    pub side: i8,
    pub days: usize,
    pub ret: f64,
    pub forced: bool,
    pub sample: &'static str,
}

/// One date of `pair.series`.
#[derive(Debug, Clone, PartialEq)]
pub struct PairRow {
    pub date: Date,
    pub a: f64,
    pub b: f64,
    pub spread: f64,
    pub z: f64,
    pub roll_beta: Option<f64>,
    /// Chained in-sample then out-of-sample equity (1 at the start).
    pub equity: Option<f64>,
    pub position: i8,
}

/// The `PAIR` answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub n: usize,
    /// In-sample length.
    pub k: usize,
    pub split_date: Date,
    pub alpha: f64,
    pub beta: f64,
    pub r2: Option<f64>,
    pub eg: Option<Adf>,
    pub eg_p: Option<f64>,
    pub eg_crit: Option<[f64; 3]>,
    pub half_life: Option<f64>,
    pub z_now: f64,
    pub signal: &'static str,
    pub rho: Option<f64>,
    pub oos_adf: Option<Adf>,
    pub oos_p: Option<f64>,
    pub ins: PairMetrics,
    pub oos: PairMetrics,
    pub rows: Vec<PairRow>,
    pub trades: Vec<PairTrade>,
}

/// Back-test parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairParams {
    pub entry: f64,
    pub exit: f64,
    /// In-sample share (0.3..=0.95).
    pub split: f64,
    pub window: usize,
    /// Cost per side, as a fraction.
    pub cost: f64,
}

/// Simple OLS `y = a + b x` with R².
fn line(x: &[f64], y: &[f64]) -> Option<(f64, f64, Option<f64>)> {
    let n = x.len() as f64;
    if x.len() < 3 {
        return None;
    }
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let sxx: f64 = x.iter().map(|v| (v - mx).powi(2)).sum();
    let syy: f64 = y.iter().map(|v| (v - my).powi(2)).sum();
    let sxy: f64 = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum();
    if sxx <= 1e-15 {
        return None;
    }
    let b = sxy / sxx;
    Some((my - b * mx, b, (syy > 0.0).then(|| sxy * sxy / (sxx * syy))))
}

fn signal_of(z: f64, p: &PairParams) -> &'static str {
    if z > p.entry {
        "short spread"
    } else if z < -p.entry {
        "long spread"
    } else if z.abs() < p.exit {
        "exit zone"
    } else {
        "hold"
    }
}

struct Run {
    equity: Vec<f64>,
    pos: Vec<i8>,
    trades: Vec<PairTrade>,
    rets: Vec<f64>,
}

/// The z-band back-test over `lo..hi` (flat at the start, forced exit at the end).
#[allow(clippy::too_many_arguments)]
fn backtest(
    dates_: &[Date],
    ra: &[f64],
    rb: &[f64],
    z: &[f64],
    beta: f64,
    lo: usize,
    hi: usize,
    p: &PairParams,
    sample: &'static str,
) -> Run {
    let wa = 1.0 / (1.0 + beta.abs());
    let wb = beta / (1.0 + beta.abs());
    let mut eq = 1.0;
    let mut pos: i8 = 0;
    let mut entry_i = lo;
    let mut trade_eq = 1.0;
    let mut pending_fee = 0.0;
    let mut out = Run {
        equity: Vec::new(),
        pos: Vec::new(),
        trades: Vec::new(),
        rets: Vec::new(),
    };
    for t in lo..hi {
        let mut r = 0.0;
        if t > lo {
            r = f64::from(pos) * (wa * ra[t] - wb * rb[t]);
        }
        r -= pending_fee;
        pending_fee = 0.0;
        if t > lo {
            out.rets.push(r);
        }
        eq *= 1.0 + r;
        if pos != 0 {
            trade_eq *= 1.0 + r;
        }
        let last = t + 1 == hi;
        let mut next = pos;
        if pos == 0 && !last {
            if z[t] > p.entry {
                next = -1;
            } else if z[t] < -p.entry {
                next = 1;
            }
        } else if (pos == -1 && z[t] < p.exit) || (pos == 1 && z[t] > -p.exit) || (pos != 0 && last)
        {
            next = 0;
        }
        if next != pos {
            if pos != 0 {
                // Exit fee comes out of today's return.
                eq *= 1.0 - p.cost;
                trade_eq *= 1.0 - p.cost;
                let exit_fee_r = -p.cost;
                if let Some(l) = out.rets.last_mut() {
                    *l = (1.0 + *l) * (1.0 + exit_fee_r) - 1.0;
                }
                out.trades.push(PairTrade {
                    entry: dates_[entry_i],
                    exit: dates_[t],
                    side: pos,
                    days: t - entry_i,
                    ret: trade_eq - 1.0,
                    forced: last && !((pos == -1 && z[t] < p.exit) || (pos == 1 && z[t] > -p.exit)),
                    sample,
                });
            }
            if next != 0 {
                entry_i = t;
                trade_eq = 1.0;
                pending_fee = p.cost;
            }
            pos = next;
        }
        out.equity.push(eq);
        out.pos.push(pos);
    }
    out
}

fn metrics(run: &Run) -> PairMetrics {
    let n = run.rets.len();
    if n == 0 {
        return PairMetrics::default();
    }
    let eq = *run.equity.last().unwrap_or(&1.0);
    let vol = sd(&run.rets).map(|s| s * 252f64.sqrt());
    let mean = run.rets.iter().sum::<f64>() / n as f64;
    let mut peak = f64::MIN;
    let mut dd: f64 = 0.0;
    for &e in &run.equity {
        peak = peak.max(e);
        dd = dd.min(e / peak - 1.0);
    }
    let wins = run.trades.iter().filter(|t| t.ret > 0.0).count();
    let nt = run.trades.len();
    PairMetrics {
        total: Some(eq - 1.0),
        cagr: (eq > 0.0).then(|| eq.powf(252.0 / n as f64) - 1.0),
        vol,
        sharpe: vol.filter(|v| *v > 0.0).map(|v| mean * 252.0 / v),
        max_dd: Some(dd),
        trades: nt,
        win_rate: (nt > 0).then(|| wins as f64 / nt as f64),
        avg_days: (nt > 0)
            .then(|| run.trades.iter().map(|t| t.days as f64).sum::<f64>() / nt as f64),
        exposure: Some(
            run.pos.iter().filter(|p| **p != 0).count() as f64 / run.pos.len().max(1) as f64,
        ),
    }
}

/// Minimum common sessions.
pub const MIN_COMMON: usize = 120;

/// `PAIR` of closes `a` and `b` (positive values on common dates).
#[must_use]
pub fn pair(a: &[(Date, f64)], b: &[(Date, f64)], p: &PairParams) -> Option<Pair> {
    let joined: Vec<(Date, Vec<f64>)> = align(&[a, b])
        .into_iter()
        .filter(|r| r.1.iter().all(|v| *v > 0.0))
        .collect();
    let n = joined.len();
    if n < MIN_COMMON {
        return None;
    }
    let d: Vec<Date> = joined.iter().map(|r| r.0).collect();
    let la: Vec<f64> = joined.iter().map(|r| r.1[0].ln()).collect();
    let lb: Vec<f64> = joined.iter().map(|r| r.1[1].ln()).collect();
    let k = ((n as f64 * p.split).round() as usize).min(n - 30).max(60);
    let (alpha, beta, r2) = line(&lb[..k], &la[..k])?;
    let spread: Vec<f64> = (0..n).map(|i| la[i] - alpha - beta * lb[i]).collect();
    let s_sd = (spread[..k].iter().map(|s| s * s).sum::<f64>() / (k - 1) as f64).sqrt();
    if s_sd <= 0.0 {
        return None;
    }
    let z: Vec<f64> = spread.iter().map(|s| s / s_sd).collect();
    let eg = adf_aic(&spread[..k], false);
    let eg_p = eg.map(|e| mackinnon_p(e.tau, 2));
    let eg_crit = eg.map(|e| mackinnon_crit(2, (e.nobs.saturating_sub(1)) as f64));
    let ds: Vec<f64> = spread[..k].windows(2).map(|w| w[1] - w[0]).collect();
    let half_life = line(&spread[..k - 1], &ds).and_then(|(_, b, _)| {
        (b > -1.0 && b < 0.0).then(|| std::f64::consts::LN_2 / -(1.0 + b).ln())
    });
    let (oos_adf, oos_p) = if n - k >= 30 {
        let a = adf_aic(&spread[k..], true);
        (a, a.map(|x| mackinnon_p(x.tau, 1)))
    } else {
        (None, None)
    };
    let ra: Vec<f64> = (0..n)
        .map(|i| {
            if i == 0 {
                0.0
            } else {
                joined[i].1[0] / joined[i - 1].1[0] - 1.0
            }
        })
        .collect();
    let rb: Vec<f64> = (0..n)
        .map(|i| {
            if i == 0 {
                0.0
            } else {
                joined[i].1[1] / joined[i - 1].1[1] - 1.0
            }
        })
        .collect();
    let rho = pearson(&ra[1..], &rb[1..]);
    // Rolling β by running sums.
    let w = p.window;
    let roll_beta: Vec<Option<f64>> = (0..n)
        .map(|i| {
            if i + 1 < w {
                return None;
            }
            line(&lb[i + 1 - w..=i], &la[i + 1 - w..=i]).map(|x| x.1)
        })
        .collect();
    let ins = backtest(&d, &ra, &rb, &z, beta, 0, k, p, "in");
    let oos = backtest(&d, &ra, &rb, &z, beta, k - 1, n, p, "out");
    let mut equity = vec![None; n];
    let mut position = vec![0i8; n];
    for (i, e) in ins.equity.iter().enumerate() {
        equity[i] = Some(*e);
        position[i] = ins.pos[i];
    }
    let base = ins.equity.last().copied().unwrap_or(1.0);
    for (j, e) in oos.equity.iter().enumerate().skip(1) {
        equity[k - 1 + j] = Some(base * e);
        position[k - 1 + j] = oos.pos[j];
    }
    let rows = (0..n)
        .map(|i| PairRow {
            date: d[i],
            a: 100.0 * joined[i].1[0] / joined[0].1[0],
            b: 100.0 * joined[i].1[1] / joined[0].1[1],
            spread: spread[i],
            z: z[i],
            roll_beta: roll_beta[i],
            equity: equity[i],
            position: position[i],
        })
        .collect();
    let z_now = *z.last()?;
    let ins_m = metrics(&ins);
    let oos_m = metrics(&oos);
    let mut trades = ins.trades;
    trades.extend(oos.trades);
    Some(Pair {
        n,
        k,
        split_date: d[k],
        alpha,
        beta,
        r2,
        eg,
        eg_p,
        eg_crit,
        half_life,
        z_now,
        signal: signal_of(z_now, p),
        rho,
        oos_adf,
        oos_p,
        ins: ins_m,
        oos: oos_m,
        rows,
        trades,
    })
}

/// One `pair.scan` row: the better direction of a pair.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanRow {
    pub a: String,
    pub b: String,
    /// Bonferroni-adjusted (×2) and raw p.
    pub p: f64,
    pub p_raw: f64,
    pub tau: f64,
    pub half_life: Option<f64>,
    pub beta: f64,
    pub z_now: f64,
    pub rho: Option<f64>,
    pub n: usize,
}

/// `(p, τ, half-life, β, z now, ρ, n)` of a full-sample Engle–Granger test.
type EgRow = (f64, f64, Option<f64>, f64, f64, Option<f64>, usize);

/// Full-sample Engle–Granger of `a` on `b`.
fn eg_full(a: &[(Date, f64)], b: &[(Date, f64)]) -> Option<EgRow> {
    let joined: Vec<(Date, Vec<f64>)> = align(&[a, b])
        .into_iter()
        .filter(|r| r.1.iter().all(|v| *v > 0.0))
        .collect();
    let n = joined.len();
    if n < MIN_COMMON {
        return None;
    }
    let la: Vec<f64> = joined.iter().map(|r| r.1[0].ln()).collect();
    let lb: Vec<f64> = joined.iter().map(|r| r.1[1].ln()).collect();
    let (al, be, _) = line(&lb, &la)?;
    let s: Vec<f64> = (0..n).map(|i| la[i] - al - be * lb[i]).collect();
    let adf = adf_aic(&s, false)?;
    let p = mackinnon_p(adf.tau, 2);
    let sd_ = (s.iter().map(|x| x * x).sum::<f64>() / (n - 1) as f64).sqrt();
    let ds: Vec<f64> = s.windows(2).map(|w| w[1] - w[0]).collect();
    let hl = line(&s[..n - 1], &ds).and_then(|(_, b, _)| {
        (b > -1.0 && b < 0.0).then(|| std::f64::consts::LN_2 / -(1.0 + b).ln())
    });
    let ra: Vec<f64> = joined
        .windows(2)
        .map(|w| w[1].1[0] / w[0].1[0] - 1.0)
        .collect();
    let rb: Vec<f64> = joined
        .windows(2)
        .map(|w| w[1].1[1] / w[0].1[1] - 1.0)
        .collect();
    Some((p, adf.tau, hl, be, s[n - 1] / sd_, pearson(&ra, &rb), n))
}

/// `PAIR SCAN`: every pair in both directions, the lower p kept, ranked by p then
/// half-life.
#[must_use]
pub fn scan(keys: &[String], closes: &[Vec<(Date, f64)>]) -> Vec<ScanRow> {
    let mut out = Vec::new();
    for i in 0..closes.len() {
        for j in i + 1..closes.len() {
            let ab = eg_full(&closes[i], &closes[j]).map(|r| (r, i, j));
            let ba = eg_full(&closes[j], &closes[i]).map(|r| (r, j, i));
            let best = match (ab, ba) {
                (Some(x), Some(y)) => Some(if y.0 .0 < x.0 .0 { y } else { x }),
                (x, y) => x.or(y),
            };
            if let Some(((p, tau, hl, be, z, rho, n), a, b)) = best {
                out.push(ScanRow {
                    a: keys[a].clone(),
                    b: keys[b].clone(),
                    p: (2.0 * p).min(1.0),
                    p_raw: p,
                    tau,
                    half_life: hl,
                    beta: be,
                    z_now: z,
                    rho,
                    n,
                });
            }
        }
    }
    out.sort_by(|x, y| {
        x.p.total_cmp(&y.p).then(
            x.half_life
                .unwrap_or(f64::INFINITY)
                .total_cmp(&y.half_life.unwrap_or(f64::INFINITY)),
        )
    });
    out
}

/// `pair.series`: `date`, `a`, `b` (rebased to 100), `spread`, `z`, `roll_beta`, `equity`,
/// `position`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn pair_series_batch(p: &Pair) -> Result<RecordBatch, ArrowError> {
    let r = &p.rows;
    table(vec![
        ("date", dates(r, |x| x.date)),
        ("a", nums(r, |x| Some(x.a))),
        ("b", nums(r, |x| Some(x.b))),
        ("spread", nums(r, |x| Some(x.spread))),
        ("z", nums(r, |x| Some(x.z))),
        ("roll_beta", nums(r, |x| x.roll_beta)),
        ("equity", nums(r, |x| x.equity)),
        ("position", ints(r, |x| Some(i64::from(x.position)))),
    ])
}

/// `pair.trades`: `entry`, `exit`, `side`, `days`, `ret`, `forced` (0/1), `sample`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn pair_trades_batch(p: &Pair) -> Result<RecordBatch, ArrowError> {
    let t = &p.trades;
    table(vec![
        ("entry", dates(t, |x| x.entry)),
        ("exit", dates(t, |x| x.exit)),
        ("side", ints(t, |x| Some(i64::from(x.side)))),
        ("days", ints(t, |x| Some(x.days as i64))),
        ("ret", nums(t, |x| Some(x.ret))),
        ("forced", ints(t, |x| Some(i64::from(x.forced)))),
        ("sample", strs(t, |x| Some(x.sample.to_owned()))),
    ])
}

/// `pair.scan`: `a`, `b`, `p`, `p_raw`, `tau`, `half_life`, `beta`, `z_now`, `rho`, `n`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn pair_scan_batch(rows: &[ScanRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("a", strs(rows, |x| Some(x.a.clone()))),
        ("b", strs(rows, |x| Some(x.b.clone()))),
        ("p", nums(rows, |x| Some(x.p))),
        ("p_raw", nums(rows, |x| Some(x.p_raw))),
        ("tau", nums(rows, |x| Some(x.tau))),
        ("half_life", nums(rows, |x| x.half_life)),
        ("beta", nums(rows, |x| Some(x.beta))),
        ("z_now", nums(rows, |x| Some(x.z_now))),
        ("rho", nums(rows, |x| x.rho)),
        ("n", ints(rows, |x| Some(x.n as i64))),
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::quant::test_noise::noise;
    use jiff::ToSpan;

    type Px = Vec<(Date, f64)>;

    fn series(n: usize) -> (Px, Px, Px) {
        let e = noise(n, 11);
        let u = noise(n, 12);
        let w = noise(n, 13);
        let mut d = Date::constant(2020, 1, 1);
        let (mut lb, mut s, mut lc) = (3.0, 0.0, 3.0);
        let (mut a, mut b, mut c) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..n {
            lb += 0.01 * e[i];
            lc += 0.01 * w[i];
            s = 0.9 * s + 0.01 * u[i]; // AR(1) spread, half-life ln2 / −ln 0.9 ≈ 6.6
            d = d.checked_add(1.day()).unwrap();
            b.push((d, lb.exp()));
            a.push((d, (0.5 + 1.5 * lb + s).exp()));
            c.push((d, lc.exp()));
        }
        (a, b, c)
    }

    #[test]
    fn cointegrated_pair_is_found_and_random_walks_are_not() {
        let (a, b, c) = series(750);
        let p = PairParams {
            entry: 2.0,
            exit: 0.5,
            split: 0.7,
            window: 120,
            cost: 0.001,
        };
        let r = pair(&a, &b, &p).unwrap();
        assert!((r.beta - 1.5).abs() < 0.1, "{}", r.beta);
        assert!(r.eg_p.unwrap() < 0.01, "{:?}", r.eg_p);
        let hl = r.half_life.unwrap();
        assert!((4.0..10.0).contains(&hl), "{hl}");
        assert!(r.ins.trades > 3);
        let crit = r.eg_crit.unwrap();
        assert!(crit[0] < crit[1] && crit[1] < crit[2]);
        let walk = pair(&a, &c, &p).unwrap();
        assert!(walk.eg_p.unwrap() > 0.05, "{:?}", walk.eg_p);
        let s = scan(
            &["A".into(), "B".into(), "C".into()],
            &[a.clone(), b.clone(), c.clone()],
        );
        assert_eq!(s.len(), 3);
        assert!(
            (s[0].a == "A" && s[0].b == "B") || (s[0].a == "B" && s[0].b == "A"),
            "{s:?}"
        );
        assert!(pair_series_batch(&r).unwrap().num_rows() == 750);
        assert!(pair(&a[..100], &b[..100], &p).is_none());
    }

    #[test]
    fn mackinnon_matches_reference_points() {
        // statsmodels: mackinnonp(-3.0, N=2) ≈ 0.110; mackinnonp(-2.86, N=1) ≈ 0.0502.
        assert!((mackinnon_p(-3.0, 2) - 0.110).abs() < 0.002);
        assert!((mackinnon_p(-2.86, 1) - 0.0502).abs() < 0.002);
        assert!(mackinnon_p(5.0, 1) == 1.0);
    }
}
