//! `NOWC`: nowcast of a monthly activity index (IBC-Br, seasonally adjusted) from
//! indicators that are released earlier, with a one-factor approach (PersonalBB
//! `nowcast.py`):
//!
//! 1. unadjusted indicators are seasonally adjusted (classical multiplicative: centred
//!    2×12 moving average of the log, mean deviation per calendar month, normalised),
//!    then m/m growth = 100 × Δ ln;
//! 2. each is standardised over the estimation sample (months up to the last print where
//!    every indicator exists);
//! 3. the first principal component of their correlation matrix (power iteration) gives
//!    loadings `w` and the factor `f = Σ w·z`;
//! 4. bridge OLS: `target m/m = a + b·f + c·(target m/m a month earlier)`;
//! 5. ragged edge: after the last print only some indicators exist; the factor is the
//!    least-squares estimate from those (`Σ_avail w·z ÷ Σ_avail w²`) and the lag is the
//!    previous nowcast. Contribution of indicator i = `b·w_i·z_i ÷ Σ_avail w²`.
//!
//! Bands: ± 1.96 × the bridge's residual s.d. (ignores parameter and factor uncertainty:
//! understated). History: pseudo out-of-sample over the last [`OOS`] prints (re-estimated
//! each month with data up to the month before; today's data, not the vintages of the
//! time), against an AR(1) and the sample mean.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;

use super::add_months;

/// Fewest balanced months for an estimate.
pub const MIN_BALANCED: usize = 36;
/// Pseudo out-of-sample months.
pub const OOS: usize = 36;
/// Months nowcast past the last print.
pub const HORIZON: i32 = 3;
const Z95: f64 = 1.96;

/// One indicator.
#[derive(Debug, Clone, PartialEq)]
pub struct Indicator {
    pub id: String,
    pub label: String,
    /// Monthly levels dated the first day of the month.
    pub levels: Vec<(Date, f64)>,
    /// Already seasonally adjusted.
    pub sa: bool,
}

/// Classical multiplicative seasonal adjustment of a positive monthly series (returned as
/// is with fewer than 36 months).
#[must_use]
pub fn seasonal_adjust(levels: &[(Date, f64)]) -> Vec<(Date, f64)> {
    let pts: Vec<(Date, f64)> = levels.iter().copied().filter(|(_, v)| *v > 0.0).collect();
    if pts.len() < 36 {
        return pts;
    }
    let logs: Vec<f64> = pts.iter().map(|(_, v)| v.ln()).collect();
    let mut dev: BTreeMap<i8, Vec<f64>> = BTreeMap::new();
    for i in 6..pts.len() - 6 {
        let trend =
            (0.5 * logs[i - 6] + logs[i - 5..=i + 5].iter().sum::<f64>() + 0.5 * logs[i + 6])
                / 12.0;
        dev.entry(pts[i].0.month())
            .or_default()
            .push(logs[i] - trend);
    }
    let factor: BTreeMap<i8, f64> = dev
        .iter()
        .map(|(m, v)| (*m, v.iter().sum::<f64>() / v.len() as f64))
        .collect();
    let mean = factor.values().sum::<f64>() / factor.len().max(1) as f64;
    pts.iter()
        .zip(&logs)
        .map(|((d, _), lg)| {
            (
                *d,
                (lg - (factor.get(&d.month()).copied().unwrap_or(mean) - mean)).exp(),
            )
        })
        .collect()
}

/// m/m growth in % (100 × Δ ln) on consecutive months.
#[must_use]
pub fn growth(levels: &[(Date, f64)]) -> BTreeMap<Date, f64> {
    let m: BTreeMap<Date, f64> = levels.iter().copied().collect();
    m.iter()
        .filter_map(|(d, v)| {
            let p = m.get(&add_months(*d, -1))?;
            (*v > 0.0 && *p > 0.0).then(|| (*d, 100.0 * (v / p).ln()))
        })
        .collect()
}

/// Loadings (unit norm, positive sum) of the first principal component of the columns'
/// correlation matrix (columns already standardised), and the variance share it explains.
#[must_use]
pub fn first_pc(cols: &[Vec<f64>]) -> (Vec<f64>, f64) {
    let k = cols.len();
    let n = cols.first().map_or(0, Vec::len);
    if k == 0 || n < 2 {
        return (vec![1.0; k], 0.0);
    }
    let mut c = vec![vec![0.0; k]; k];
    for i in 0..k {
        for j in 0..k {
            c[i][j] = cols[i]
                .iter()
                .zip(&cols[j])
                .map(|(a, b)| a * b)
                .sum::<f64>()
                / (n as f64 - 1.0);
        }
    }
    let mut w = vec![1.0 / (k as f64).sqrt(); k];
    let mut lambda = 0.0;
    for _ in 0..500 {
        let next: Vec<f64> = (0..k)
            .map(|i| (0..k).map(|j| c[i][j] * w[j]).sum())
            .collect();
        let norm = next.iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm == 0.0 {
            break;
        }
        lambda = norm;
        let next: Vec<f64> = next.iter().map(|x| x / norm).collect();
        let delta: f64 = next.iter().zip(&w).map(|(a, b)| (a - b).abs()).sum();
        w = next;
        if delta < 1e-12 {
            break;
        }
    }
    if w.iter().sum::<f64>() < 0.0 {
        w.iter_mut().for_each(|x| *x = -*x);
    }
    let trace: f64 = (0..k).map(|i| c[i][i]).sum();
    (w, if trace > 0.0 { lambda / trace } else { 0.0 })
}

/// OLS coefficients of `y` on the rows of `x` (each row includes its constant), with the
/// residual standard deviation; `None` when singular or too short.
#[must_use]
pub fn ols(x: &[Vec<f64>], y: &[f64]) -> Option<(Vec<f64>, f64)> {
    let p = x.first()?.len();
    let n = y.len();
    if n <= p || x.len() != n {
        return None;
    }
    let mut a = vec![vec![0.0; p + 1]; p];
    for (row, yv) in x.iter().zip(y) {
        for i in 0..p {
            for j in 0..p {
                a[i][j] += row[i] * row[j];
            }
            a[i][p] += row[i] * yv;
        }
    }
    for col in 0..p {
        let piv = (col..p).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        let pivot = a[col].clone();
        for (r, row) in a.iter_mut().enumerate() {
            if r != col {
                let f = row[col] / pivot[col];
                for (x, pv) in row[col..=p].iter_mut().zip(&pivot[col..=p]) {
                    *x -= f * pv;
                }
            }
        }
    }
    let beta: Vec<f64> = (0..p).map(|i| a[i][p] / a[i][i]).collect();
    let sse: f64 = x
        .iter()
        .zip(y)
        .map(|(row, yv)| {
            let fit: f64 = row.iter().zip(&beta).map(|(a, b)| a * b).sum();
            (yv - fit).powi(2)
        })
        .sum();
    Some((beta, (sse / (n - p) as f64).sqrt()))
}

/// The factor, its weight and the per-indicator terms.
type FactorParts = (f64, f64, Vec<(usize, f64)>);

/// A fitted model.
#[derive(Debug, Clone, PartialEq)]
struct Model {
    ids: Vec<usize>,
    mean: Vec<f64>,
    sd: Vec<f64>,
    w: Vec<f64>,
    explained: f64,
    /// `a`, `b`, `c`.
    beta: Vec<f64>,
    sigma: f64,
    n: usize,
}

impl Model {
    /// The factor from the indicators available in `month`, its weight `Σ_avail w²` and
    /// the per-indicator `w·z`.
    fn factor(&self, g: &[BTreeMap<Date, f64>], month: Date) -> Option<FactorParts> {
        let mut wz = Vec::new();
        let mut w2 = 0.0;
        for (k, &i) in self.ids.iter().enumerate() {
            if let Some(v) = g[i].get(&month) {
                let z = (v - self.mean[k]) / self.sd[k];
                wz.push((i, self.w[k] * z));
                w2 += self.w[k] * self.w[k];
            }
        }
        (w2 > 0.0).then(|| (wz.iter().map(|(_, x)| x).sum::<f64>() / w2, w2, wz))
    }
}

fn fit(g: &[BTreeMap<Date, f64>], target: &BTreeMap<Date, f64>, upto: Date) -> Option<Model> {
    let ids: Vec<usize> = (0..g.len()).collect();
    let months: Vec<Date> = target
        .keys()
        .copied()
        .filter(|m| *m <= upto)
        .filter(|m| target.contains_key(&add_months(*m, -1)))
        .filter(|m| g.iter().all(|s| s.contains_key(m)))
        .collect();
    if months.len() < MIN_BALANCED {
        return None;
    }
    let mut mean = Vec::new();
    let mut sd = Vec::new();
    let mut cols = Vec::new();
    for s in g {
        let v: Vec<f64> = months.iter().filter_map(|m| s.get(m).copied()).collect();
        let mu = v.iter().sum::<f64>() / v.len() as f64;
        let var = v.iter().map(|x| (x - mu).powi(2)).sum::<f64>() / (v.len() as f64 - 1.0);
        let s = var.sqrt();
        if s <= 0.0 || !s.is_finite() {
            return None;
        }
        cols.push(v.iter().map(|x| (x - mu) / s).collect::<Vec<f64>>());
        mean.push(mu);
        sd.push(s);
    }
    let (w, explained) = first_pc(&cols);
    let f: Vec<f64> = (0..months.len())
        .map(|t| cols.iter().zip(&w).map(|(c, wi)| c[t] * wi).sum())
        .collect();
    let x: Vec<Vec<f64>> = months
        .iter()
        .zip(&f)
        .map(|(m, fv)| {
            vec![
                1.0,
                *fv,
                target.get(&add_months(*m, -1)).copied().unwrap_or(0.0),
            ]
        })
        .collect();
    let y: Vec<f64> = months
        .iter()
        .filter_map(|m| target.get(m).copied())
        .collect();
    let (beta, sigma) = ols(&x, &y)?;
    Some(Model {
        ids,
        mean,
        sd,
        w,
        explained,
        beta,
        sigma,
        n: months.len(),
    })
}

/// One month of the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct NowMonth {
    pub date: Date,
    /// The published m/m change.
    pub actual: Option<f64>,
    /// The model's value (in-sample fit for printed months, nowcast after the last print).
    pub model: Option<f64>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// Indicators available that month.
    pub available: usize,
}

/// One indicator's contribution to a nowcast month.
#[derive(Debug, Clone, PartialEq)]
pub struct Contribution {
    pub date: Date,
    pub id: String,
    pub label: String,
    pub growth: f64,
    pub contribution: f64,
}

/// One pseudo out-of-sample month.
#[derive(Debug, Clone, PartialEq)]
pub struct OosRow {
    pub date: Date,
    pub actual: f64,
    pub model: f64,
    pub ar1: Option<f64>,
    pub mean: f64,
}

/// The full nowcast.
#[derive(Debug, Clone, PartialEq)]
pub struct Nowcast {
    pub last_print: Date,
    pub loadings: Vec<(String, String, f64)>,
    pub explained: f64,
    pub beta: Vec<f64>,
    pub sigma: f64,
    pub n_obs: usize,
    pub months: Vec<NowMonth>,
    pub contributions: Vec<Contribution>,
    pub oos: Vec<OosRow>,
    pub rmse_model: Option<f64>,
    pub rmse_ar1: Option<f64>,
    pub rmse_mean: Option<f64>,
    /// `(quarter label, q/q % of the mean level, months nowcast in it)`.
    pub quarter: Option<(String, f64, usize)>,
}

fn rmse(e: impl Iterator<Item = f64>) -> Option<f64> {
    let v: Vec<f64> = e.collect();
    (!v.is_empty()).then(|| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt())
}

/// Runs the nowcast of `target` levels (seasonally adjusted) from `indicators`.
/// `None` when there are too few balanced months.
#[must_use]
pub fn nowcast(
    target: &[(Date, f64)],
    indicators: &[Indicator],
    history: usize,
) -> Option<Nowcast> {
    let tg = growth(target);
    let last_print = *tg.keys().last()?;
    let g: Vec<BTreeMap<Date, f64>> = indicators
        .iter()
        .map(|i| {
            growth(&if i.sa {
                i.levels.clone()
            } else {
                seasonal_adjust(&i.levels)
            })
        })
        .collect();
    let model = fit(&g, &tg, last_print)?;
    let (a, b, c) = (model.beta[0], model.beta[1], model.beta[2]);
    let mut months = Vec::new();
    let mut contributions = Vec::new();
    // In-sample fit over the shown history.
    let shown: BTreeSet<Date> = tg.keys().rev().take(history).copied().collect();
    for m in &shown {
        let lag = tg.get(&add_months(*m, -1)).copied();
        let fitted = model
            .factor(&g, *m)
            .zip(lag)
            .map(|((f, _, _), l)| a + b * f + c * l);
        months.push(NowMonth {
            date: *m,
            actual: tg.get(m).copied(),
            model: fitted,
            lo: None,
            hi: None,
            available: model.ids.iter().filter(|&&i| g[i].contains_key(m)).count(),
        });
    }
    // Ragged edge.
    let mut prev = tg.get(&last_print).copied();
    let mut levels: BTreeMap<Date, f64> = target.iter().copied().collect();
    for h in 1..=HORIZON {
        let m = add_months(last_print, h);
        let Some((f, w2, wz)) = model.factor(&g, m) else {
            break;
        };
        let lag = prev.unwrap_or(0.0);
        let v = a + b * f + c * lag;
        months.push(NowMonth {
            date: m,
            actual: None,
            model: Some(v),
            lo: Some(v - Z95 * model.sigma),
            hi: Some(v + Z95 * model.sigma),
            available: wz.len(),
        });
        for (i, x) in &wz {
            contributions.push(Contribution {
                date: m,
                id: indicators[*i].id.clone(),
                label: indicators[*i].label.clone(),
                growth: g[*i].get(&m).copied().unwrap_or(f64::NAN),
                contribution: b * x / w2,
            });
        }
        if let Some(l) = levels.get(&add_months(m, -1)).copied() {
            levels.insert(m, l * (v / 100.0).exp());
        }
        prev = Some(v);
    }
    // Pseudo out-of-sample.
    let mut oos = Vec::new();
    let oos_months: Vec<Date> = tg.keys().rev().take(OOS).rev().copied().collect();
    for m in oos_months {
        let before = add_months(m, -1);
        let Some(mm) = fit(&g, &tg, before) else {
            continue;
        };
        let (Some((f, _, _)), Some(lag), Some(actual)) = (
            mm.factor(&g, m),
            tg.get(&before).copied(),
            tg.get(&m).copied(),
        ) else {
            continue;
        };
        let past: Vec<(f64, f64)> = tg
            .range(..=before)
            .filter_map(|(d, v)| tg.get(&add_months(*d, -1)).map(|p| (*p, *v)))
            .collect();
        let ar1 = ols(
            &past.iter().map(|(p, _)| vec![1.0, *p]).collect::<Vec<_>>(),
            &past.iter().map(|(_, v)| *v).collect::<Vec<_>>(),
        )
        .map(|(be, _)| be[0] + be[1] * lag);
        let hist: Vec<f64> = tg.range(..=before).map(|(_, v)| *v).collect();
        oos.push(OosRow {
            date: m,
            actual,
            model: mm.beta[0] + mm.beta[1] * f + mm.beta[2] * lag,
            ar1,
            mean: hist.iter().sum::<f64>() / hist.len().max(1) as f64,
        });
    }
    // The quarter of the last nowcast (or print): mean level vs the previous quarter.
    let lastm = *levels.keys().last()?;
    let q0 = super::period_start(lastm, super::Freq::Quarterly);
    let qmean = |start: Date| -> Option<f64> {
        let mut carry = levels.range(..start).next_back().map(|(_, v)| *v);
        let mut sum = 0.0;
        for k in 0..3 {
            let v = levels.get(&add_months(start, k)).copied().or(carry)?;
            carry = Some(v);
            sum += v;
        }
        Some(sum / 3.0)
    };
    let quarter = qmean(q0).zip(qmean(add_months(q0, -3))).map(|(cur, prev)| {
        let in_q = months
            .iter()
            .filter(|m| m.actual.is_none() && m.date >= q0)
            .count();
        (
            format!("{}Q{}", q0.year(), (q0.month() - 1) / 3 + 1),
            100.0 * (cur / prev - 1.0),
            in_q,
        )
    });
    Some(Nowcast {
        last_print,
        loadings: model
            .ids
            .iter()
            .zip(&model.w)
            .map(|(i, w)| (indicators[*i].id.clone(), indicators[*i].label.clone(), *w))
            .collect(),
        explained: model.explained,
        rmse_model: rmse(oos.iter().map(|o| o.actual - o.model)),
        rmse_ar1: rmse(oos.iter().filter_map(|o| o.ar1.map(|p| o.actual - p))),
        rmse_mean: rmse(oos.iter().map(|o| o.actual - o.mean)),
        beta: model.beta,
        sigma: model.sigma,
        n_obs: model.n,
        months,
        contributions,
        oos,
        quarter,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn lcg(seed: u64) -> impl FnMut() -> f64 {
        let mut s = seed;
        move || {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((s >> 11) as f64) / ((1u64 << 53) as f64) - 0.5
        }
    }

    #[test]
    fn recovers_a_factor_driven_panel() {
        let start = Date::constant(2012, 1, 1);
        let n = 120;
        let mut r = lcg(7);
        let f: Vec<f64> = (0..n).map(|_| r()).collect();
        let level = |i: usize, scale: f64, noise: &mut dyn FnMut() -> f64| -> Vec<(Date, f64)> {
            let mut lv = 100.0;
            (0..i)
                .map(|t| {
                    lv *= (scale * f[t] + 0.1 * noise()).exp().powf(0.01);
                    (add_months(start, t as i32), lv)
                })
                .collect()
        };
        let target = level(n - 2, 1.0, &mut r);
        let inds: Vec<Indicator> = (0..3)
            .map(|k| Indicator {
                id: format!("I{k}"),
                label: format!("Indicator {k}"),
                levels: level(n, 1.0 + 0.2 * k as f64, &mut lcg(11 + k as u64)),
                sa: true,
            })
            .collect();
        let nc = nowcast(&target, &inds, 12).unwrap();
        assert_eq!(nc.last_print, add_months(start, n as i32 - 3));
        assert_eq!(nc.months.iter().filter(|m| m.actual.is_none()).count(), 2);
        assert!(nc.beta[1] > 0.0);
        assert!(nc.explained > 0.8, "{}", nc.explained);
        assert!(nc.rmse_model.unwrap() < nc.rmse_mean.unwrap());
        assert_eq!(nc.contributions.len(), 6);
        assert!(nc.quarter.is_some());
    }

    #[test]
    fn seasonal_adjustment_removes_a_monthly_pattern() {
        let start = Date::constant(2015, 1, 1);
        let lv: Vec<(Date, f64)> = (0..72)
            .map(|t| {
                let d = add_months(start, t);
                (d, 100.0 * (1.0 + if d.month() == 12 { 0.1 } else { 0.0 }))
            })
            .collect();
        let sa = seasonal_adjust(&lv);
        let spread = sa.iter().map(|(_, v)| *v).fold(f64::MIN, f64::max)
            - sa.iter().map(|(_, v)| *v).fold(f64::MAX, f64::min);
        assert!(spread < 1.0, "{spread}");
    }
}
