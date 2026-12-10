//! Pure computations of the PersonalBB parity batch R (portfolio and research), ported from
//! PersonalBB's `ledger.py`, the `VTGT` engine and `plan.py`: ledger replay with the
//! weighted average cost (Brazilian tax view), money-weighted return (XIRR), EWMA and
//! GARCH(1,1) volatility, correlation and covariance, inverse-volatility and equal risk
//! contribution weights, vol-target sizing with lots, and the Monte Carlo savings /
//! retirement plan. No I/O: the host feeds the numbers (Rule S1).

use std::collections::BTreeMap;

use crate::portfolio_wire::{active_entries, LedgerEntry, LedgerKind};

/// Trading days a year (annualizing daily statistics).
pub const DAYS_A_YEAR: f64 = 252.0;
/// RiskMetrics EWMA decay.
pub const EWMA_LAMBDA: f64 = 0.94;

// ------------------------------------------------------------------ ledger replay

/// One position rebuilt from the ledger.
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub account: String,
    pub ticker: String,
    pub currency: String,
    pub qty: f64,
    /// Weighted average cost (only buys move it; splits rescale it).
    pub avg: f64,
    pub realized: f64,
    pub income: f64,
    /// First trade date of the position.
    pub since: String,
}

impl Position {
    /// Cost of the open quantity.
    #[must_use]
    pub fn cost(&self) -> f64 {
        self.qty * self.avg
    }

    /// `true` while shares are held.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.qty.abs() > 1e-9
    }
}

/// The ledger replayed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Replay {
    /// By (account, ticker).
    pub positions: Vec<Position>,
    /// Cash by (account, currency).
    pub cash: BTreeMap<(String, String), f64>,
    /// Investment cash flows (buys, sells, income, fees): (date, signed amount, currency).
    pub flows: Vec<(String, f64, String)>,
    /// Income lines (dividends, JCP): (date, amount, currency).
    pub incomes: Vec<(String, f64, String)>,
}

/// Replays the lines in force (reversals applied) in trade-date order.
#[must_use]
pub fn replay(entries: &[LedgerEntry]) -> Replay {
    let mut out = Replay::default();
    let mut pos: BTreeMap<(String, String), Position> = BTreeMap::new();
    for e in active_entries(entries) {
        *out.cash
            .entry((e.account.clone(), e.currency.clone()))
            .or_insert(0.0) += e.amount;
        if matches!(
            e.kind,
            LedgerKind::Buy
                | LedgerKind::Sell
                | LedgerKind::Dividend
                | LedgerKind::Jcp
                | LedgerKind::Fee
        ) {
            out.flows
                .push((e.trade_date.clone(), e.amount, e.currency.clone()));
        }
        if matches!(e.kind, LedgerKind::Dividend | LedgerKind::Jcp) {
            out.incomes
                .push((e.trade_date.clone(), e.amount, e.currency.clone()));
        }
        let Some(ticker) = &e.ticker else { continue };
        let p = pos
            .entry((e.account.clone(), ticker.clone()))
            .or_insert_with(|| Position {
                account: e.account.clone(),
                ticker: ticker.clone(),
                currency: e.currency.clone(),
                qty: 0.0,
                avg: 0.0,
                realized: 0.0,
                income: 0.0,
                since: e.trade_date.clone(),
            });
        match e.kind {
            LedgerKind::Buy => {
                let total = p.qty + e.qty;
                p.avg = if total.abs() > 1e-12 {
                    (p.avg * p.qty + e.qty * e.price) / total
                } else {
                    0.0
                };
                p.qty = total;
            }
            LedgerKind::Sell => {
                p.realized += e.qty * (e.price - p.avg);
                p.qty -= e.qty;
            }
            LedgerKind::Split if e.price > 0.0 => {
                p.qty *= e.price;
                p.avg /= e.price;
            }
            LedgerKind::Dividend | LedgerKind::Jcp => p.income += e.amount,
            _ => {}
        }
    }
    out.positions = pos.into_values().collect();
    out
}

/// Days between two ISO dates (`b − a`), or `None` for a bad date.
#[must_use]
pub fn days_between(a: &str, b: &str) -> Option<f64> {
    let a: jiff::civil::Date = a.get(..10)?.parse().ok()?;
    let b: jiff::civil::Date = b.get(..10)?.parse().ok()?;
    let span = a.until(b).ok()?;
    Some(f64::from(span.get_days()))
}

/// Money-weighted annual return (XIRR) of dated flows, by bisection on −99 %..+1000 % a
/// year. `None` without flows of both signs or without a root in the range.
#[must_use]
pub fn xirr(flows: &[(String, f64)]) -> Option<f64> {
    if !flows.iter().any(|(_, v)| *v < 0.0) || !flows.iter().any(|(_, v)| *v > 0.0) {
        return None;
    }
    let t0 = flows.iter().map(|(d, _)| d.as_str()).min()?;
    let times: Vec<(f64, f64)> = flows
        .iter()
        .map(|(d, v)| days_between(t0, d).map(|t| (t / 365.0, *v)))
        .collect::<Option<_>>()?;
    let npv = |r: f64| -> f64 { times.iter().map(|(t, v)| v / (1.0 + r).powf(*t)).sum() };
    let (mut lo, mut hi) = (-0.99_f64, 10.0_f64);
    if npv(lo) * npv(hi) > 0.0 {
        return None;
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        if npv(lo) * npv(mid) <= 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some((lo + hi) / 2.0)
}

// ------------------------------------------------------------------ returns and risk

/// Simple daily returns of aligned closes; a move beyond ±40 % (a split the series did not
/// adjust) is dropped as a zero return.
#[must_use]
pub fn returns(closes: &[f64]) -> Vec<f64> {
    closes
        .windows(2)
        .map(|w| {
            if w[0] > 0.0 && w[1] > 0.0 {
                let r = w[1] / w[0] - 1.0;
                if r.abs() > 0.4 {
                    0.0
                } else {
                    r
                }
            } else {
                0.0
            }
        })
        .collect()
}

fn mean(x: &[f64]) -> f64 {
    if x.is_empty() {
        0.0
    } else {
        x.iter().sum::<f64>() / x.len() as f64
    }
}

/// Sample variance.
#[must_use]
pub fn variance(x: &[f64]) -> f64 {
    if x.len() < 2 {
        return 0.0;
    }
    let m = mean(x);
    x.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (x.len() - 1) as f64
}

/// Annualized EWMA volatility (RiskMetrics λ = 0.94, seeded with the variance of the
/// first 20 returns), the forecast for the next session.
#[must_use]
pub fn ewma_vol(r: &[f64]) -> Option<f64> {
    if r.len() < 20 {
        return None;
    }
    let mut var = variance(&r[..20]).max(1e-12);
    for x in r {
        var = EWMA_LAMBDA * var + (1.0 - EWMA_LAMBDA) * x * x;
    }
    Some((var * DAYS_A_YEAR).sqrt())
}

/// GARCH(1,1) with variance targeting (ω = σ²(1 − α − β)), α and β by a grid search of
/// the Gaussian likelihood; the annualized next-session volatility forecast. Falls back
/// to EWMA with fewer than 60 returns.
#[must_use]
pub fn garch_vol(r: &[f64]) -> Option<f64> {
    if r.len() < 60 {
        return ewma_vol(r);
    }
    let m = mean(r);
    let e: Vec<f64> = r.iter().map(|x| x - m).collect();
    let uncond = variance(r).max(1e-12);
    let mut best: Option<(f64, f64, f64)> = None;
    for ai in 1..=20 {
        let a = f64::from(ai) * 0.01;
        for bi in 0..=29 {
            let b = 0.70 + f64::from(bi) * 0.01;
            if a + b >= 0.999 {
                continue;
            }
            let w = uncond * (1.0 - a - b);
            let mut h = uncond;
            let mut ll = 0.0;
            for x in &e {
                ll += -0.5 * (h.ln() + x * x / h);
                h = w + a * x * x + b * h;
            }
            if best.is_none_or(|(l, _, _)| ll > l) {
                best = Some((ll, a, b));
            }
        }
    }
    let (_, a, b) = best?;
    let w = uncond * (1.0 - a - b);
    let mut h = uncond;
    for x in &e {
        h = w + a * x * x + b * h;
    }
    Some((h * DAYS_A_YEAR).sqrt())
}

/// Sample correlation of two equal-length return series (0 when either is flat).
#[must_use]
pub fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 2 {
        return 0.0;
    }
    let (ma, mb) = (mean(&a[..n]), mean(&b[..n]));
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (x, y) = (a[i] - ma, b[i] - mb);
        sab += x * y;
        saa += x * x;
        sbb += y * y;
    }
    if saa <= 0.0 || sbb <= 0.0 {
        0.0
    } else {
        (sab / (saa * sbb).sqrt()).clamp(-1.0, 1.0)
    }
}

/// Covariance matrix from volatilities and a correlation matrix.
#[must_use]
pub fn covariance(vols: &[f64], corr: &[Vec<f64>]) -> Vec<Vec<f64>> {
    (0..vols.len())
        .map(|i| {
            (0..vols.len())
                .map(|j| vols[i] * vols[j] * corr[i][j])
                .collect()
        })
        .collect()
}

fn mul(cov: &[Vec<f64>], w: &[f64]) -> Vec<f64> {
    cov.iter()
        .map(|row| row.iter().zip(w).map(|(c, x)| c * x).sum())
        .collect()
}

/// Portfolio volatility √(w'Σw).
#[must_use]
pub fn port_vol(cov: &[Vec<f64>], w: &[f64]) -> f64 {
    let m = mul(cov, w);
    w.iter()
        .zip(&m)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        .max(0.0)
        .sqrt()
}

/// Euler risk contributions as shares of the portfolio variance (sum 1).
#[must_use]
pub fn risk_shares(cov: &[Vec<f64>], w: &[f64]) -> Vec<f64> {
    let m = mul(cov, w);
    let var: f64 = w.iter().zip(&m).map(|(a, b)| a * b).sum();
    if var <= 0.0 {
        return vec![0.0; w.len()];
    }
    w.iter().zip(&m).map(|(a, b)| a * b / var).collect()
}

/// Inverse-volatility weights (sum 1).
#[must_use]
pub fn inverse_vol(vols: &[f64]) -> Vec<f64> {
    let inv: Vec<f64> = vols
        .iter()
        .map(|v| if *v > 0.0 { 1.0 / v } else { 0.0 })
        .collect();
    normalize(&inv)
}

/// Weights scaled to sum 1 (all zero stays zero).
#[must_use]
pub fn normalize(w: &[f64]) -> Vec<f64> {
    let s: f64 = w.iter().sum();
    if s <= 0.0 {
        w.to_vec()
    } else {
        w.iter().map(|x| x / s).collect()
    }
}

/// Equal risk contribution weights (sum 1) by a damped fixed-point iteration from the
/// inverse-volatility start.
#[must_use]
pub fn risk_parity(cov: &[Vec<f64>]) -> Vec<f64> {
    let vols: Vec<f64> = (0..cov.len()).map(|i| cov[i][i].max(0.0).sqrt()).collect();
    let mut w = inverse_vol(&vols);
    for _ in 0..1_000 {
        let m = mul(cov, &w);
        let rc: Vec<f64> = w.iter().zip(&m).map(|(a, b)| a * b).collect();
        let target = mean(&rc);
        if target <= 0.0 {
            break;
        }
        let next: Vec<f64> = w
            .iter()
            .zip(&rc)
            .map(|(x, r)| {
                if *r > 0.0 {
                    x * (target / r).sqrt()
                } else {
                    *x
                }
            })
            .collect();
        let next = normalize(&next);
        let moved: f64 = next.iter().zip(&w).map(|(a, b)| (a - b).abs()).sum();
        w = next;
        if moved < 1e-10 {
            break;
        }
    }
    w
}

/// Lot of a ticker under `LOTAUTO`: B3 shares (code ending 3–8) trade in 100s; units,
/// ETFs, FIIs and BDRs (ending 11, 3x) and everything else in 1s.
#[must_use]
pub fn auto_lot(ticker: &str) -> f64 {
    let b = ticker.as_bytes();
    let b3 = (5..=6).contains(&b.len())
        && b[..4].iter().all(u8::is_ascii_alphabetic)
        && b[4..].iter().all(u8::is_ascii_digit);
    if b3 && b.len() == 5 && (b'3'..=b'8').contains(&b[4]) {
        100.0
    } else {
        1.0
    }
}

/// Result of a vol-target sizing.
#[derive(Debug, Clone, PartialEq)]
pub struct Sizing {
    /// Target weights before rounding (exposure included).
    pub target: Vec<f64>,
    /// Which assets sit at the per-asset cap.
    pub capped: Vec<bool>,
    /// Quantities after the lot rounding.
    pub qty: Vec<f64>,
    /// Final weights (value / capital).
    pub weights: Vec<f64>,
    /// Volatility of the unscaled target weights (sum 1).
    pub vol_base: f64,
    /// Volatility after rounding.
    pub vol_after: f64,
    pub exposure_target: f64,
    pub exposure_after: f64,
    pub cash_residual: f64,
}

/// Scales `base` (sum 1) to `target` volatility, caps each weight at `max_w` and the
/// gross exposure at `lev`, then rounds quantities down to `lots` at `prices` for
/// `capital` (a zero lot = fractional).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn size_to_target(
    cov: &[Vec<f64>],
    base: &[f64],
    target: f64,
    max_w: Option<f64>,
    lev: f64,
    prices: &[f64],
    lots: &[f64],
    capital: f64,
) -> Sizing {
    let n = base.len();
    let vol_base = port_vol(cov, base);
    let k = if vol_base > 0.0 {
        target / vol_base
    } else {
        0.0
    };
    let mut w: Vec<f64> = base.iter().map(|x| x * k).collect();
    let mut capped = vec![false; n];
    if let Some(cap) = max_w.filter(|c| *c > 0.0) {
        for (i, x) in w.iter_mut().enumerate() {
            if *x > cap {
                *x = cap;
                capped[i] = true;
            }
        }
    }
    let gross: f64 = w.iter().sum();
    if gross > lev && gross > 0.0 {
        w.iter_mut().for_each(|x| *x *= lev / gross);
    }
    let qty: Vec<f64> = (0..n)
        .map(|i| {
            if prices[i] <= 0.0 {
                return 0.0;
            }
            let raw = capital * w[i] / prices[i];
            if lots[i] > 0.0 {
                (raw / lots[i]).floor() * lots[i]
            } else {
                raw
            }
        })
        .collect();
    let weights: Vec<f64> = (0..n)
        .map(|i| {
            if capital > 0.0 {
                qty[i] * prices[i] / capital
            } else {
                0.0
            }
        })
        .collect();
    let invested: f64 = (0..n).map(|i| qty[i] * prices[i]).sum();
    Sizing {
        exposure_target: w.iter().sum(),
        exposure_after: weights.iter().sum(),
        vol_after: port_vol(cov, &weights),
        target: w,
        capped,
        qty,
        weights,
        vol_base,
        cash_residual: capital - invested,
    }
}

// ------------------------------------------------------------------ planning

/// Inputs of a savings and retirement plan (money in today's currency, real terms).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanInput {
    pub initial: f64,
    /// Monthly contribution until retirement.
    pub contribution: f64,
    /// Real growth of the contribution, a year (fraction).
    pub contribution_growth: f64,
    /// Months until retirement.
    pub months_to_retire: u32,
    /// Months of the whole horizon.
    pub horizon_months: u32,
    /// Monthly real withdrawal from retirement on.
    pub withdrawal: f64,
    /// Real wealth target at retirement (0 = none).
    pub target: f64,
    /// Expected real return a year (fraction; E[annual growth] = 1 + return).
    pub real_return: f64,
    /// Volatility a year (fraction).
    pub volatility: f64,
    /// Inflation a year for the nominal view (fraction).
    pub inflation: f64,
    pub paths: u32,
    pub seed: u64,
}

/// Percentiles drawn in the fan.
pub const PLAN_PCTS: [f64; 5] = [0.05, 0.25, 0.50, 0.75, 0.95];

/// The plan's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanOutput {
    /// Per year (0..=horizon): the [`PLAN_PCTS`] of real wealth.
    pub fan: Vec<[f64; 5]>,
    /// Share of paths meeting every target.
    pub success: f64,
    /// Share of paths never running out while withdrawing.
    pub survival: f64,
    /// Share of paths reaching the wealth target at retirement.
    pub target_hit: f64,
    /// Safe withdrawal rates (a year, of the wealth at retirement) lasting in 50/90/95 % of
    /// paths; `None` without a retirement phase.
    pub swr: Option<[f64; 3]>,
    /// Monthly contribution meeting the target at retirement in 80/90 % of paths.
    pub contribution_for: Option<[f64; 2]>,
    /// Median years until real wealth first reaches the target (`None` if under half the
    /// paths do).
    pub years_to_target: Option<f64>,
    /// Median wealth at retirement.
    pub median_at_retirement: f64,
}

/// SplitMix64: a small deterministic generator (same seed, same answer).
#[derive(Debug, Clone)]
pub struct SplitMix(u64);

impl SplitMix {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in (0, 1).
    pub fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    /// Standard normal (Box–Muller).
    pub fn normal(&mut self) -> f64 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
    }
}

/// Linear-interpolated quantile of an ascending slice.
#[must_use]
pub fn quantile(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let k = (sorted.len() - 1) as f64 * q.clamp(0.0, 1.0);
    let (lo, hi) = (k.floor() as usize, k.ceil() as usize);
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * (k - lo as f64))
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

/// Runs the Monte Carlo plan: lognormal iid monthly real returns, contributions (stepped
/// up once a year) until retirement, a constant real withdrawal after.
#[must_use]
pub fn run_plan(p: &PlanInput) -> PlanOutput {
    let paths = p.paths.clamp(1, 10_000) as usize;
    let h = p.horizon_months.max(1) as usize;
    let r = (p.months_to_retire as usize).min(h);
    let s = p.volatility.max(0.0) / 12f64.sqrt();
    let m = (1.0 + p.real_return).max(1e-6).ln() / 12.0 - s * s / 2.0;
    let years = h.div_ceil(12);
    let mut rng = SplitMix::new(p.seed);
    let mut by_year: Vec<Vec<f64>> = vec![Vec::with_capacity(paths); years + 1];
    let (mut ok, mut alive_n, mut hit_n) = (0usize, 0usize, 0usize);
    let mut swr = Vec::new();
    let mut need_c = Vec::new();
    let mut reach = Vec::new();
    let mut at_ret = Vec::with_capacity(paths);
    for _ in 0..paths {
        let mut w = p.initial;
        // wealth at retirement = a + c·b on this path (linear in the contribution)
        let (mut a, mut b) = (p.initial, 0.0_f64);
        let mut alive = true;
        let mut first_hit: Option<usize> = (p.target > 0.0 && w >= p.target).then_some(0);
        let mut cum = 1.0_f64;
        let mut inv_sum = 0.0_f64;
        by_year[0].push(w);
        for month in 1..=h {
            let g = (m + s * rng.normal()).exp();
            if month <= r {
                let step = (1.0 + p.contribution_growth).powi(((month - 1) / 12) as i32);
                w = w * g + p.contribution * step;
                a *= g;
                b = b * g + step;
            } else {
                cum *= g;
                inv_sum += 1.0 / cum;
                w = w * g - p.withdrawal;
                if w < 0.0 {
                    alive = false;
                    w = 0.0;
                }
            }
            if first_hit.is_none() && p.target > 0.0 && w >= p.target {
                first_hit = Some(month);
            }
            if month % 12 == 0 || month == h {
                let y = month.div_ceil(12);
                if by_year[y].len() < by_year[0].len() {
                    by_year[y].push(w);
                }
            }
            if month == r {
                at_ret.push(w);
            }
        }
        if r == 0 {
            at_ret.push(p.initial);
        }
        let wr = a + p.contribution * b;
        let hit = p.target <= 0.0 || wr >= p.target;
        if hit {
            hit_n += 1;
        }
        if alive {
            alive_n += 1;
        }
        if hit && (alive || p.withdrawal <= 0.0) {
            ok += 1;
        }
        if r < h && inv_sum > 0.0 {
            swr.push(12.0 / inv_sum);
        }
        if p.target > 0.0 && b > 0.0 {
            need_c.push((p.target - a) / b);
        }
        reach.push(first_hit.map_or(f64::INFINITY, |mo| mo as f64 / 12.0));
    }
    let n = paths as f64;
    let fan = by_year
        .into_iter()
        .map(|ys| {
            let ys = sorted(ys);
            let mut row = [0.0; 5];
            for (i, q) in PLAN_PCTS.iter().enumerate() {
                row[i] = quantile(&ys, *q).unwrap_or(0.0);
            }
            row
        })
        .collect();
    let swr = (!swr.is_empty()).then(|| {
        let s = sorted(swr);
        [
            quantile(&s, 0.50).unwrap_or(0.0),
            quantile(&s, 0.10).unwrap_or(0.0),
            quantile(&s, 0.05).unwrap_or(0.0),
        ]
    });
    let contribution_for = (!need_c.is_empty()).then(|| {
        let s = sorted(need_c);
        [
            quantile(&s, 0.80).unwrap_or(0.0).max(0.0),
            quantile(&s, 0.90).unwrap_or(0.0).max(0.0),
        ]
    });
    let reach = sorted(reach);
    let years_to_target = (p.target > 0.0)
        .then(|| quantile(&reach, 0.5))
        .flatten()
        .filter(|x| x.is_finite());
    PlanOutput {
        fan,
        success: ok as f64 / n,
        survival: alive_n as f64 / n,
        target_hit: hit_n as f64 / n,
        swr,
        contribution_for,
        years_to_target,
        median_at_retirement: quantile(&sorted(at_ret), 0.5).unwrap_or(0.0),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::portfolio_wire::LedgerEntryInput;

    fn line(id: u64, kind: &str, date: &str, qty: f64, price: f64, amount: f64) -> LedgerEntry {
        let mut e = LedgerEntryInput {
            kind: kind.into(),
            trade_date: date.into(),
            ticker: Some("PETR4".into()),
            qty: Some(qty),
            price: Some(price),
            amount: Some(amount),
            ..LedgerEntryInput::default()
        }
        .normalize()
        .unwrap();
        e.id = id;
        e
    }

    #[test]
    fn replay_keeps_the_weighted_average_cost() {
        let lines = vec![
            line(1, "BUY", "2026-01-02", 100.0, 10.0, 0.0),
            line(2, "BUY", "2026-01-03", 100.0, 20.0, 0.0),
            line(3, "SELL", "2026-01-04", 50.0, 30.0, 0.0),
            line(4, "SPLIT", "2026-01-05", 0.0, 2.0, 0.0),
            line(5, "DIVIDEND", "2026-01-06", 0.0, 0.0, 15.0),
        ];
        let r = replay(&lines);
        let p = &r.positions[0];
        assert!((p.qty - 300.0).abs() < 1e-9);
        assert!((p.avg - 7.5).abs() < 1e-9);
        assert!((p.realized - 750.0).abs() < 1e-9);
        assert!((p.income - 15.0).abs() < 1e-9);
        let cash = r.cash[&("PRINCIPAL".to_owned(), "BRL".to_owned())];
        assert!((cash - (-1000.0 - 2000.0 + 1500.0 + 15.0)).abs() < 1e-9);
        assert_eq!(r.flows.len(), 4);
    }

    #[test]
    fn xirr_finds_the_annual_rate() {
        let flows = vec![
            ("2025-01-01".to_owned(), -1000.0),
            ("2026-01-01".to_owned(), 1100.0),
        ];
        assert!((xirr(&flows).unwrap() - 0.10).abs() < 1e-6);
        assert!(xirr(&[("2025-01-01".to_owned(), -1.0)]).is_none());
    }

    #[test]
    fn risk_parity_equalizes_contributions() {
        let vols = [0.10, 0.20, 0.40];
        let corr = vec![
            vec![1.0, 0.3, 0.1],
            vec![0.3, 1.0, 0.2],
            vec![0.1, 0.2, 1.0],
        ];
        let cov = covariance(&vols, &corr);
        let w = risk_parity(&cov);
        let rc = risk_shares(&cov, &w);
        for x in &rc {
            assert!((x - 1.0 / 3.0).abs() < 1e-6, "{rc:?}");
        }
        let iv = inverse_vol(&vols);
        assert!((iv.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        assert!(iv[0] > iv[1] && iv[1] > iv[2]);
    }

    #[test]
    fn sizing_hits_the_target_and_rounds_to_lots() {
        let cov = covariance(&[0.30, 0.30], &[vec![1.0, 0.0], vec![0.0, 1.0]]);
        let s = size_to_target(
            &cov,
            &[0.5, 0.5],
            0.15,
            None,
            1.0,
            &[10.0, 10.0],
            &[100.0, 0.0],
            100_000.0,
        );
        // σ of the equal mix is 0.30/√2 ≈ 0.212: scaled to 0.15 → exposure ≈ 0.707
        assert!((s.exposure_target - 0.15 / (0.30 / 2f64.sqrt())).abs() < 1e-9);
        assert_eq!(s.qty[0] % 100.0, 0.0);
        assert!(s.vol_after <= 0.15 + 1e-9);
        assert!(s.cash_residual > 0.0);
        assert_eq!(auto_lot("PETR4"), 100.0);
        assert_eq!(auto_lot("BOVA11"), 1.0);
        assert_eq!(auto_lot("AAPL"), 1.0);
    }

    #[test]
    fn vol_models_track_the_sample() {
        let mut rng = SplitMix::new(7);
        let r: Vec<f64> = (0..500).map(|_| rng.normal() * 0.01).collect();
        let e = ewma_vol(&r).unwrap();
        let g = garch_vol(&r).unwrap();
        let sample = (variance(&r) * DAYS_A_YEAR).sqrt();
        assert!((e / sample - 1.0).abs() < 0.5, "{e} {sample}");
        assert!((g / sample - 1.0).abs() < 0.5, "{g} {sample}");
        assert!((correlation(&r, &r) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn plan_is_deterministic_and_sane() {
        let p = PlanInput {
            initial: 100_000.0,
            contribution: 2_000.0,
            contribution_growth: 0.0,
            months_to_retire: 240,
            horizon_months: 480,
            withdrawal: 5_000.0,
            target: 1_000_000.0,
            real_return: 0.04,
            volatility: 0.12,
            inflation: 0.04,
            paths: 1_000,
            seed: 42,
        };
        let a = run_plan(&p);
        let b = run_plan(&p);
        assert_eq!(a, b);
        assert_eq!(a.fan.len(), 41);
        assert!(a.fan[20][0] <= a.fan[20][2] && a.fan[20][2] <= a.fan[20][4]);
        let [s50, s90, s95] = a.swr.unwrap();
        assert!(s50 >= s90 && s90 >= s95 && s95 > 0.0);
        let [c80, c90] = a.contribution_for.unwrap();
        assert!(c90 >= c80);
        // no volatility: the deterministic future value of 100k at 4 % for 20 years
        let flat = run_plan(&PlanInput {
            volatility: 0.0,
            contribution: 0.0,
            withdrawal: 0.0,
            paths: 10,
            ..p
        });
        assert!((flat.median_at_retirement / (100_000.0 * 1.04f64.powi(20)) - 1.0).abs() < 1e-9);
    }
}
