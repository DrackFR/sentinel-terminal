//! `BENCH` (factor-test bench) and `FCTR` (long–short factor portfolios and loadings)
//! over the stored daily closes of a list of listings (PersonalBB `factorbench.py`,
//! `factors.py`, `brfactors.py`, `overfit.py`).
//!
//! Each listing is sampled at month ends (its last bar of the month, within 7 days of the
//! list's month end); a name is eligible in a month with at least 150 bars in the
//! trailing 365 days. The signals are price-only: `MOM` (12–1 month), `MOM6` (6–1),
//! `REV` (minus last month) and `LOWVOL` (minus trailing-year daily volatility).
//! PersonalBB's fundamental signals (size, book-to-price, earnings yield, quality) need a
//! point-in-time fundamentals panel Sentinel does not keep yet and are not computed.

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;
use jiff::ToSpan;

use crate::charts::{dates, nums, table};
use crate::quant::fstats::FactorTable;
use crate::quant::math::{mean, normal_quantile, pearson, sd};
use crate::quant::reg::{ols, CovType};
use crate::quant::{ints, strs};

/// Minimum bars in the trailing 365 days.
pub const MIN_OBS: usize = 150;

/// A price signal (higher = better).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Mom,
    Mom6,
    Rev,
    LowVol,
}

impl Signal {
    pub const ALL: [Self; 4] = [Self::Mom, Self::Mom6, Self::Rev, Self::LowVol];
    /// Display code.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Mom => "MOM",
            Self::Mom6 => "MOM6",
            Self::Rev => "REV",
            Self::LowVol => "LOWVOL",
        }
    }
}

/// A listing's month-end point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonthPoint {
    pub date: Date,
    pub close: f64,
    /// Bars in the trailing 365 days.
    pub n: usize,
    /// Annualised volatility of the trailing-year daily returns (more than 20 returns).
    pub vol: Option<f64>,
}

/// The month grid of a list: month-end dates and each listing's points.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub keys: Vec<String>,
    pub months: Vec<Date>,
    pub points: Vec<Vec<Option<MonthPoint>>>,
}

fn ym(d: Date) -> (i16, i8) {
    (d.year(), d.month())
}

/// Builds the month grid of `series` (closes ascending). The month of the newest bar is
/// dropped unless that bar is within 3 days of the calendar month end (an unfinished
/// month); months start at `since` when given.
#[must_use]
pub fn panel(keys: &[String], series: &[Vec<(Date, f64)>], since: Option<Date>) -> Panel {
    let mut ends: std::collections::BTreeMap<(i16, i8), Date> = std::collections::BTreeMap::new();
    for s in series {
        for (d, _) in s {
            let e = ends.entry(ym(*d)).or_insert(*d);
            if *d > *e {
                *e = *d;
            }
        }
    }
    if let Some((k, last)) = ends.iter().next_back().map(|(k, v)| (*k, *v)) {
        if last
            .last_of_month()
            .since(last)
            .map_or(true, |s| s.get_days() > 3)
        {
            ends.remove(&k);
        }
    }
    let months: Vec<Date> = ends
        .values()
        .copied()
        .filter(|d| since.is_none_or(|s| *d >= s))
        .collect();
    let points = series
        .iter()
        .map(|s| {
            months
                .iter()
                .map(|&me| {
                    let idx = s.iter().rposition(|(d, _)| ym(*d) == ym(me))?;
                    let (d, c) = s[idx];
                    if me.since(d).map_or(true, |x| x.get_days() > 7) || c <= 0.0 {
                        return None;
                    }
                    let from = d.checked_sub(365.days()).ok()?;
                    let lo = s.iter().position(|(x, _)| *x > from)?;
                    let win = &s[lo..=idx];
                    let rets: Vec<f64> = win
                        .windows(2)
                        .filter(|w| w[0].1 > 0.0)
                        .map(|w| w[1].1 / w[0].1 - 1.0)
                        .collect();
                    Some(MonthPoint {
                        date: d,
                        close: c,
                        n: win.len(),
                        vol: (rets.len() > 20)
                            .then(|| sd(&rets).map(|v| v * 252f64.sqrt()))
                            .flatten(),
                    })
                })
                .collect()
        })
        .collect();
    Panel {
        keys: keys.to_vec(),
        months,
        points,
    }
}

impl Panel {
    fn eligible(&self, s: usize, m: usize) -> Option<MonthPoint> {
        self.points[s][m].filter(|p| p.n >= MIN_OBS)
    }

    fn close(&self, s: usize, m: usize) -> Option<f64> {
        self.points[s].get(m).copied().flatten().map(|p| p.close)
    }

    /// The signal of listing `s` formed at month `m`.
    #[must_use]
    pub fn signal(&self, sig: Signal, s: usize, m: usize) -> Option<f64> {
        let p = self.eligible(s, m)?;
        match sig {
            Signal::Mom => {
                Some(self.close(s, m.checked_sub(1)?)? / self.close(s, m.checked_sub(12)?)? - 1.0)
            }
            Signal::Mom6 => {
                Some(self.close(s, m.checked_sub(1)?)? / self.close(s, m.checked_sub(6)?)? - 1.0)
            }
            Signal::Rev => Some(-(p.close / self.close(s, m.checked_sub(1)?)? - 1.0)),
            Signal::LowVol => p.vol.map(|v| -v),
        }
    }

    /// The `h`-month forward return of listing `s` from month `m`.
    #[must_use]
    pub fn forward(&self, s: usize, m: usize, h: usize) -> Option<f64> {
        self.eligible(s, m)?;
        Some(self.close(s, m + h)? / self.close(s, m)? - 1.0)
    }
}

/// Average ranks (1-based, ties averaged).
fn ranks(x: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..x.len()).collect();
    idx.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    let mut r = vec![0.0; x.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && x[idx[j + 1]] == x[idx[i]] {
            j += 1;
        }
        let avg = (i + j) as f64 / 2.0 + 1.0;
        for &k in &idx[i..=j] {
            r[k] = avg;
        }
        i = j + 1;
    }
    r
}

/// Spearman rank correlation.
#[must_use]
pub fn spearman(a: &[f64], b: &[f64]) -> Option<f64> {
    pearson(&ranks(a), &ranks(b))
}

/// IC horizons (months).
pub const HORIZONS: [usize; 4] = [1, 3, 6, 12];

/// One formation month of a signal.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchMonth {
    pub date: Date,
    pub ic: [Option<f64>; 4],
    pub qret: Vec<f64>,
    pub ls: f64,
    pub net: f64,
    pub turn_top: Option<f64>,
    pub turn_bot: Option<f64>,
    pub autocorr: Option<f64>,
    pub n_used: usize,
}

/// Performance of a monthly series.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Perf {
    pub ann: Option<f64>,
    pub vol: Option<f64>,
    pub sharpe: Option<f64>,
    pub max_dd: Option<f64>,
    pub total: Option<f64>,
}

fn perf(x: &[f64]) -> Perf {
    let (m, s) = (mean(x), sd(x));
    let mut lvl = 1.0;
    let mut peak = 1.0;
    let mut dd: f64 = 0.0;
    for v in x {
        lvl *= 1.0 + v;
        peak = f64::max(peak, lvl);
        dd = dd.min(lvl / peak - 1.0);
    }
    Perf {
        ann: m.map(|m| m * 12.0),
        vol: s.map(|s| s * 12f64.sqrt()),
        sharpe: m
            .zip(s)
            .and_then(|(m, s)| (s > 0.0).then(|| m / s * 12f64.sqrt())),
        max_dd: (!x.is_empty()).then_some(dd),
        total: (!x.is_empty()).then_some(lvl - 1.0),
    }
}

/// A signal's bench summary.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchSignal {
    pub signal: Signal,
    pub months: Vec<BenchMonth>,
    pub ic_mean: Option<f64>,
    pub ic_t: Option<f64>,
    pub ic_ir: Option<f64>,
    pub ic_hit: Option<f64>,
    pub ic_12m: Option<f64>,
    /// Mean IC at 1, 3, 6, 12 months.
    pub decay: [Option<f64>; 4],
    pub monotonicity: Option<f64>,
    pub turnover: Option<f64>,
    pub autocorr: Option<f64>,
    pub quantile_ann: Vec<Option<f64>>,
    pub gross: Perf,
    pub net: Perf,
    pub names: Option<f64>,
    pub psr: Option<f64>,
    pub dsr: Option<f64>,
}

/// Runs one signal over the panel (`q` buckets, `cost` one-way as a fraction,
/// `min_names` per month).
#[must_use]
pub fn bench_signal(p: &Panel, sig: Signal, q: usize, cost: f64, min_names: usize) -> BenchSignal {
    let mut months = Vec::new();
    type Prev = (Vec<usize>, Vec<usize>, Vec<(usize, f64)>);
    let mut prev: Option<Prev> = None;
    for m in 0..p.months.len() {
        let use_: Vec<(usize, f64, f64)> = (0..p.keys.len())
            .filter_map(|s| Some((s, p.signal(sig, s, m)?, p.forward(s, m, 1)?)))
            .collect();
        if use_.len() < min_names {
            prev = None;
            continue;
        }
        let mut ic = [None; 4];
        for (hi, &h) in HORIZONS.iter().enumerate() {
            let (a, b): (Vec<f64>, Vec<f64>) = use_
                .iter()
                .filter_map(|(s, x, _)| Some((*x, p.forward(*s, m, h)?)))
                .unzip();
            if a.len() >= min_names {
                ic[hi] = spearman(&a, &b);
            }
        }
        let mut order: Vec<usize> = (0..use_.len()).collect();
        order.sort_by(|&a, &b| use_[a].1.total_cmp(&use_[b].1).then(a.cmp(&b)));
        let n = order.len();
        let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); q];
        for (rank, &i) in order.iter().enumerate() {
            buckets[(rank * q / n).min(q - 1)].push(i);
        }
        let qret: Vec<f64> = buckets
            .iter()
            .map(|b| mean(&b.iter().map(|&i| use_[i].2).collect::<Vec<_>>()).unwrap_or(0.0))
            .collect();
        let top: Vec<usize> = buckets[q - 1].iter().map(|&i| use_[i].0).collect();
        let bot: Vec<usize> = buckets[0].iter().map(|&i| use_[i].0).collect();
        let turn = |cur: &[usize], old: &[usize]| {
            (!cur.is_empty()).then(|| {
                1.0 - cur.iter().filter(|s| old.contains(s)).count() as f64 / cur.len() as f64
            })
        };
        let sigs: Vec<(usize, f64)> = use_.iter().map(|(s, x, _)| (*s, *x)).collect();
        let (turn_top, turn_bot, autocorr) = match &prev {
            Some((pt, pb, ps)) => {
                let (a, b): (Vec<f64>, Vec<f64>) = sigs
                    .iter()
                    .filter_map(|(s, x)| ps.iter().find(|(t, _)| t == s).map(|(_, y)| (*x, *y)))
                    .unzip();
                (
                    turn(&top, pt),
                    turn(&bot, pb),
                    (a.len() >= min_names).then(|| spearman(&a, &b)).flatten(),
                )
            }
            None => (None, None, None),
        };
        let ls = qret[q - 1] - qret[0];
        let traded = match (turn_top, turn_bot) {
            (Some(a), Some(b)) => a + b,
            _ => 2.0,
        };
        months.push(BenchMonth {
            date: p.months[m],
            ic,
            qret,
            ls,
            net: ls - cost * traded,
            turn_top,
            turn_bot,
            autocorr,
            n_used: n,
        });
        prev = Some((top, bot, sigs));
    }
    let ics: Vec<f64> = months.iter().filter_map(|x| x.ic[0]).collect();
    let (icm, ics_sd) = (mean(&ics), sd(&ics));
    let decay =
        std::array::from_fn(|h| mean(&months.iter().filter_map(|x| x.ic[h]).collect::<Vec<_>>()));
    let quantile_ann: Vec<Option<f64>> = (0..q)
        .map(|k| mean(&months.iter().map(|x| x.qret[k]).collect::<Vec<_>>()).map(|v| v * 12.0))
        .collect();
    let monotonicity = (q >= 3 && quantile_ann.iter().all(Option::is_some))
        .then(|| {
            let qa: Vec<f64> = quantile_ann.iter().flatten().copied().collect();
            spearman(&(0..q).map(|i| i as f64).collect::<Vec<_>>(), &qa)
        })
        .flatten();
    let tt: Vec<f64> = months
        .iter()
        .filter_map(|x| Some((x.turn_top? + x.turn_bot?) / 2.0))
        .collect();
    let gross_x: Vec<f64> = months.iter().map(|x| x.ls).collect();
    let net_x: Vec<f64> = months.iter().map(|x| x.net).collect();
    let gross = perf(&gross_x);
    BenchSignal {
        signal: sig,
        ic_mean: icm,
        ic_t: icm
            .zip(ics_sd)
            .and_then(|(m, s)| (s > 0.0).then(|| m / (s / (ics.len() as f64).sqrt()))),
        ic_ir: icm.zip(ics_sd).and_then(|(m, s)| (s > 0.0).then(|| m / s)),
        ic_hit: (!ics.is_empty())
            .then(|| ics.iter().filter(|v| **v > 0.0).count() as f64 / ics.len() as f64),
        ic_12m: mean(&ics[ics.len().saturating_sub(12)..]),
        decay,
        monotonicity,
        turnover: mean(&tt),
        autocorr: mean(&months.iter().filter_map(|x| x.autocorr).collect::<Vec<_>>()),
        quantile_ann,
        gross,
        net: perf(&net_x),
        names: mean(&months.iter().map(|x| x.n_used as f64).collect::<Vec<_>>()),
        psr: psr(&gross_x, 0.0),
        dsr: None,
        months,
    }
}

/// Probabilistic Sharpe ratio of monthly returns against a per-period benchmark `sr0`.
#[must_use]
pub fn psr(x: &[f64], sr0: f64) -> Option<f64> {
    let n = x.len();
    if n < 3 {
        return None;
    }
    let m = mean(x)?;
    let s = sd(x)?;
    if s <= 0.0 {
        return None;
    }
    let nn = n as f64;
    let m2 = x.iter().map(|v| (v - m).powi(2)).sum::<f64>() / nn;
    let m3 = x.iter().map(|v| (v - m).powi(3)).sum::<f64>() / nn;
    let m4 = x.iter().map(|v| (v - m).powi(4)).sum::<f64>() / nn;
    let (g3, g4) = (m3 / m2.powf(1.5), m4 / (m2 * m2));
    let sr = m / s;
    let den = 1.0 - g3 * sr + (g4 - 1.0) / 4.0 * sr * sr;
    (den > 0.0).then(|| crate::charts::normal_cdf((sr - sr0) * (nn - 1.0).sqrt() / den.sqrt()))
}

/// The "Sharpe to beat" of `k` trials with per-period Sharpe variance `v`.
#[must_use]
pub fn sr0(v: f64, k: usize) -> Option<f64> {
    if k < 2 || v < 0.0 {
        return None;
    }
    let g = std::f64::consts::EULER_GAMMA;
    let k = k as f64;
    Some(
        v.sqrt()
            * ((1.0 - g) * normal_quantile(1.0 - 1.0 / k)
                + g * normal_quantile(1.0 - 1.0 / (k * std::f64::consts::E))),
    )
}

/// The overfitting block of a bench run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overfit {
    pub live: usize,
    /// Annualised Sharpe to beat.
    pub sr0_ann: Option<f64>,
    pub pbo: Option<f64>,
    pub prob_oos_loss: Option<f64>,
    pub splits: usize,
    pub blocks: usize,
    pub note: Option<String>,
}

fn split_mix(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn combos(s: usize, k: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut cur = Vec::new();
    fn rec(start: usize, s: usize, k: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        for i in start..s {
            cur.push(i);
            rec(i + 1, s, k, cur, out);
            cur.pop();
        }
    }
    rec(0, s, k, &mut cur, &mut out);
    out
}

fn binom(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
}

fn col_sharpe(rows: &[&Vec<f64>], j: usize) -> f64 {
    let x: Vec<f64> = rows.iter().map(|r| r[j]).collect();
    match (mean(&x), sd(&x)) {
        (Some(m), Some(s)) if s > 0.0 => m / s,
        (Some(m), _) if m != 0.0 => m.signum() * 1e9,
        _ => 0.0,
    }
}

/// DSR per signal and the CSCV probability of backtest overfitting.
pub fn overfitting(sigs: &mut [BenchSignal]) -> Overfit {
    let live: Vec<usize> = (0..sigs.len())
        .filter(|&i| sigs[i].gross.sharpe.is_some() && sigs[i].months.len() >= 24)
        .collect();
    let mut out = Overfit {
        live: live.len(),
        ..Overfit::default()
    };
    let srs: Vec<f64> = live
        .iter()
        .filter_map(|&i| sigs[i].gross.sharpe.map(|s| s / 12f64.sqrt()))
        .collect();
    if live.len() > 1 {
        if let Some(z) = sd(&srs).and_then(|s| sr0(s * s, live.len())) {
            out.sr0_ann = Some(z * 12f64.sqrt());
            for &i in &live {
                let x: Vec<f64> = sigs[i].months.iter().map(|m| m.ls).collect();
                sigs[i].dsr = psr(&x, z);
            }
        }
    }
    if live.len() < 2 {
        out.note = Some("PBO needs at least two signals with 24 months".into());
        return out;
    }
    // Months where every live signal has a long–short return.
    let mut dates_: Vec<Date> = sigs[live[0]].months.iter().map(|m| m.date).collect();
    for &i in &live[1..] {
        dates_.retain(|d| sigs[i].months.iter().any(|m| m.date == *d));
    }
    let mat: Vec<Vec<f64>> = dates_
        .iter()
        .map(|d| {
            live.iter()
                .map(|&i| {
                    sigs[i]
                        .months
                        .iter()
                        .find(|m| m.date == *d)
                        .map_or(0.0, |m| m.ls)
                })
                .collect()
        })
        .collect();
    let t = mat.len();
    let Some(s) = [16usize, 12, 10, 8, 6, 4].into_iter().find(|s| t >= s * 4) else {
        out.note = Some("too few common months for PBO".into());
        return out;
    };
    let per = t / s;
    let n = live.len();
    let limit = (2e6 / (n * s) as f64).clamp(200.0, 5000.0) as usize;
    let total = binom(s, s / 2);
    let splits: Vec<Vec<usize>> = if total <= limit as f64 {
        combos(s, s / 2)
    } else {
        let mut seed = 20_260_917u64;
        (0..limit)
            .map(|_| {
                let mut idx: Vec<usize> = (0..s).collect();
                for i in 0..s / 2 {
                    let j = i + (split_mix(&mut seed) % (s - i) as u64) as usize;
                    idx.swap(i, j);
                }
                let mut c = idx[..s / 2].to_vec();
                c.sort_unstable();
                c
            })
            .collect()
    };
    let mut logits = 0usize;
    let mut losses = 0usize;
    for c in &splits {
        let (ins, oos): (Vec<&Vec<f64>>, Vec<&Vec<f64>>) = mat[..per * s].iter().enumerate().fold(
            (Vec::new(), Vec::new()),
            |(mut a, mut b), (r, row)| {
                if c.contains(&(r / per)) {
                    a.push(row);
                } else {
                    b.push(row);
                }
                (a, b)
            },
        );
        let is_sr: Vec<f64> = (0..n).map(|j| col_sharpe(&ins, j)).collect();
        let oos_sr: Vec<f64> = (0..n).map(|j| col_sharpe(&oos, j)).collect();
        let best = (0..n)
            .max_by(|&a, &b| is_sr[a].total_cmp(&is_sr[b]).then(b.cmp(&a)))
            .unwrap_or(0);
        let rk = ranks(&oos_sr)[best];
        let w = rk / (n as f64 + 1.0);
        if (w / (1.0 - w)).ln() <= 0.0 {
            logits += 1;
        }
        if oos_sr[best] < 0.0 {
            losses += 1;
        }
    }
    out.splits = splits.len();
    out.blocks = s;
    out.pbo = Some(logits as f64 / splits.len() as f64);
    out.prob_oos_loss = Some(losses as f64 / splits.len() as f64);
    out
}

/// `bench.signals`: one row per signal.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn bench_signals_batch(s: &[BenchSignal]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("signal", strs(s, |x| Some(x.signal.code().to_owned()))),
        ("months", ints(s, |x| Some(x.months.len() as i64))),
        ("names", nums(s, |x| x.names)),
        ("ic", nums(s, |x| x.ic_mean)),
        ("t", nums(s, |x| x.ic_t)),
        ("ir", nums(s, |x| x.ic_ir)),
        ("hit", nums(s, |x| x.ic_hit)),
        ("ic_12m", nums(s, |x| x.ic_12m)),
        ("monotonicity", nums(s, |x| x.monotonicity)),
        ("turnover", nums(s, |x| x.turnover)),
        ("autocorr", nums(s, |x| x.autocorr)),
        ("ls_ann", nums(s, |x| x.gross.ann)),
        ("sharpe", nums(s, |x| x.gross.sharpe)),
        ("net_ann", nums(s, |x| x.net.ann)),
        ("net_sharpe", nums(s, |x| x.net.sharpe)),
        ("max_dd", nums(s, |x| x.gross.max_dd)),
        ("psr", nums(s, |x| x.psr)),
        ("dsr", nums(s, |x| x.dsr)),
        ("ic1", nums(s, |x| x.decay[0])),
        ("ic3", nums(s, |x| x.decay[1])),
        ("ic6", nums(s, |x| x.decay[2])),
        ("ic12", nums(s, |x| x.decay[3])),
    ])
}

/// `bench.months`: the formation months of one signal: `date`, `ic`, `ls`, `net`,
/// `gross_lvl`, `net_lvl`, `turn_top`, `turn_bot`, `n`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn bench_months_batch(s: &BenchSignal) -> Result<RecordBatch, ArrowError> {
    let mut g = 1.0;
    let mut n = 1.0;
    let lv: Vec<(f64, f64)> = s
        .months
        .iter()
        .map(|m| {
            g *= 1.0 + m.ls;
            n *= 1.0 + m.net;
            (g, n)
        })
        .collect();
    let idx: Vec<usize> = (0..s.months.len()).collect();
    let m = &s.months;
    table(vec![
        ("date", dates(&idx, |&i| m[i].date)),
        ("ic", nums(&idx, |&i| m[i].ic[0])),
        ("ls", nums(&idx, |&i| Some(m[i].ls))),
        ("net", nums(&idx, |&i| Some(m[i].net))),
        ("gross_lvl", nums(&idx, |&i| Some(lv[i].0))),
        ("net_lvl", nums(&idx, |&i| Some(lv[i].1))),
        ("turn_top", nums(&idx, |&i| m[i].turn_top)),
        ("turn_bot", nums(&idx, |&i| m[i].turn_bot)),
        ("n", ints(&idx, |&i| Some(m[i].n_used as i64))),
    ])
}

// ------------------------------------------------------------------ FCTR

/// FCTR long–short factors.
pub const FCTR_FACTORS: [&str; 3] = ["MKT", "WML", "LOWVOL"];

/// FCTR monthly factor returns (`MKT` = benchmark return less `rf` per month; `WML`
/// long high 12–1 momentum, short low; `LOWVOL` long low volatility, short high), the
/// return dated at the end of its holding month, and the names used per month.
#[must_use]
pub fn fctr_factors(
    p: &Panel,
    bench: Option<&[(Date, f64)]>,
    frac: f64,
    min_names: usize,
) -> (FactorTable, Vec<[usize; 2]>) {
    let mut rows = Vec::new();
    let mut used = Vec::new();
    let bench_close = |d: Date| -> Option<f64> {
        let b = bench?;
        let i = b.iter().rposition(|(x, _)| *x <= d)?;
        (d.since(b[i].0).ok()?.get_days() <= 7).then_some(b[i].1)
    };
    for m in 0..p.months.len().saturating_sub(1) {
        let mut vals = vec![None; 3];
        let mut ns = [0usize; 2];
        vals[0] = bench_close(p.months[m + 1])
            .zip(bench_close(p.months[m]))
            .map(|(b1, b0)| b1 / b0 - 1.0);
        for (j, sig) in [Signal::Mom, Signal::LowVol].iter().enumerate() {
            let mut xs: Vec<(f64, &str, f64)> = (0..p.keys.len())
                .filter_map(|s| {
                    Some((
                        p.signal(*sig, s, m)?,
                        p.keys[s].as_str(),
                        p.forward(s, m, 1)?,
                    ))
                })
                .collect();
            if xs.len() < min_names {
                continue;
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
            let k = ((xs.len() as f64 * frac) as usize).max(1);
            let short = mean(&xs[..k].iter().map(|x| x.2).collect::<Vec<_>>());
            let long = mean(&xs[xs.len() - k..].iter().map(|x| x.2).collect::<Vec<_>>());
            vals[j + 1] = long.zip(short).map(|(l, s)| l - s);
            ns[j] = xs.len();
        }
        if vals[1].is_none() && vals[2].is_none() {
            continue;
        }
        rows.push((p.months[m + 1], vals));
        used.push(ns);
    }
    (
        FactorTable {
            names: FCTR_FACTORS.iter().map(|s| (*s).to_owned()).collect(),
            rows,
        },
        used,
    )
}

/// FCTR loadings of one listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Loadings {
    pub names: Vec<String>,
    pub coef: Vec<f64>,
    pub t: Vec<Option<f64>>,
    pub p: Vec<Option<f64>>,
    pub alpha_ann: f64,
    pub alpha_t: Option<f64>,
    pub r2: f64,
    pub adj_r2: f64,
    pub resid_vol: f64,
    pub n: usize,
    /// Rolling 36-month betas: (date, coefficient per factor).
    pub rolling: Vec<(Date, Vec<f64>)>,
}

/// Regresses the listing's monthly returns `y` (dated like the factors) on the factors
/// (dropping the non-market factor with the fewest months while the joint sample is
/// under 24 months).
#[must_use]
pub fn loadings(t: &FactorTable, y: &[(Date, f64)]) -> Option<Loadings> {
    let mut cols: Vec<usize> = (0..t.names.len()).collect();
    let joint = |cols: &[usize]| -> Vec<(Date, f64, Vec<f64>)> {
        t.rows
            .iter()
            .filter_map(|(d, v)| {
                let yy = y.iter().find(|(x, _)| x == d)?.1;
                let xs: Option<Vec<f64>> = cols.iter().map(|&c| v[c]).collect();
                Some((*d, yy, xs?))
            })
            .collect()
    };
    let mut rows = joint(&cols);
    while rows.len() < 24 && cols.len() > 1 {
        let drop = cols[1..]
            .iter()
            .copied()
            .rev()
            .min_by_key(|&c| t.rows.iter().filter(|r| r.1[c].is_some()).count())?;
        cols.retain(|&c| c != drop);
        rows = joint(&cols);
    }
    if rows.len() < 24 {
        return None;
    }
    let names: Vec<String> = cols.iter().map(|&c| t.names[c].clone()).collect();
    let yy: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let xs: Vec<Vec<f64>> = (0..cols.len())
        .map(|j| rows.iter().map(|r| r.2[j]).collect())
        .collect();
    let fit = ols(&yy, &xs, &names, true, CovType::Classic)?;
    let a = &fit.coefs[0];
    let rolling = (36..=rows.len())
        .filter(|_| rows.len() >= 42)
        .filter_map(|end| {
            let w = &rows[end - 36..end];
            let y2: Vec<f64> = w.iter().map(|r| r.1).collect();
            let x2: Vec<Vec<f64>> = (0..cols.len())
                .map(|j| w.iter().map(|r| r.2[j]).collect())
                .collect();
            let f = ols(&y2, &x2, &names, true, CovType::Classic)?;
            Some((w[35].0, f.coefs[1..].iter().map(|c| c.coef).collect()))
        })
        .collect();
    Some(Loadings {
        coef: fit.coefs[1..].iter().map(|c| c.coef).collect(),
        t: fit.coefs[1..].iter().map(|c| c.t).collect(),
        p: fit.coefs[1..].iter().map(|c| c.p).collect(),
        alpha_ann: a.coef * 12.0,
        alpha_t: a.t,
        r2: fit.r2,
        adj_r2: fit.adj_r2,
        resid_vol: fit.sigma * 12f64.sqrt(),
        n: fit.n,
        names,
        rolling,
    })
}

/// The monthly returns of listing `s` of the panel, each dated at the end of its month
/// (the dating of [`fctr_factors`]).
#[must_use]
pub fn monthly_returns(p: &Panel, s: usize) -> Vec<(Date, f64)> {
    (0..p.months.len().saturating_sub(1))
        .filter_map(|m| Some((p.months[m + 1], p.forward(s, m, 1)?)))
        .collect()
}

/// `fctr.stats`: `factor`, `n`, `ann_mean`, `vol`, `sharpe`, `t`, `p`, `cum`, `cagr`,
/// `max_dd`, `hit`, `best`, `worst` of each column with `ppy` periods per year.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn factor_stats_batch(t: &FactorTable, ppy: f64) -> Result<RecordBatch, ArrowError> {
    use crate::quant::fstats::{series_stats, SeriesStats};
    let st: Vec<(String, SeriesStats)> = t
        .names
        .iter()
        .enumerate()
        .map(|(j, n)| (n.clone(), series_stats(&t.column(j), ppy)))
        .collect();
    table(vec![
        ("factor", strs(&st, |s| Some(s.0.clone()))),
        ("n", ints(&st, |s| Some(s.1.n as i64))),
        ("ann_mean", nums(&st, |s| s.1.ann_mean)),
        ("vol", nums(&st, |s| s.1.vol)),
        ("sharpe", nums(&st, |s| s.1.sharpe)),
        ("t", nums(&st, |s| s.1.t)),
        ("p", nums(&st, |s| s.1.p)),
        ("cum", nums(&st, |s| s.1.cum)),
        ("cagr", nums(&st, |s| s.1.cagr)),
        ("max_dd", nums(&st, |s| s.1.max_dd)),
        ("hit", nums(&st, |s| s.1.hit)),
        ("best", nums(&st, |s| s.1.best)),
        ("worst", nums(&st, |s| s.1.worst)),
    ])
}

/// `fctr.loadings`: `factor`, `coef`, `t`, `p`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn loadings_batch(l: &Loadings) -> Result<RecordBatch, ArrowError> {
    let idx: Vec<usize> = (0..l.names.len()).collect();
    table(vec![
        ("factor", strs(&idx, |&i| Some(l.names[i].clone()))),
        ("coef", nums(&idx, |&i| Some(l.coef[i]))),
        ("t", nums(&idx, |&i| l.t[i])),
        ("p", nums(&idx, |&i| l.p[i])),
    ])
}

/// `fctr.rolling`: `date` and the rolling 36-month beta of each factor.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn loadings_rolling_batch(l: &Loadings) -> Result<RecordBatch, ArrowError> {
    let mut cols = vec![("date", dates(&l.rolling, |r| r.0))];
    for (j, n) in l.names.iter().enumerate() {
        cols.push((n.as_str(), nums(&l.rolling, move |r| r.1.get(j).copied())));
    }
    table(cols)
}

/// `fctr.monthly` / growth table: `date` and one column per factor.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn factor_table_batch(t: &FactorTable) -> Result<RecordBatch, ArrowError> {
    let mut cols = vec![("date", dates(&t.rows, |r| r.0))];
    for (j, n) in t.names.iter().enumerate() {
        cols.push((n.as_str(), nums(&t.rows, move |r| r.1[j])));
    }
    table(cols)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::quant::test_noise::noise;

    /// 30 listings over 8 years whose next-month return rises with their 12–1 momentum.
    fn universe() -> (Vec<String>, Vec<Vec<(Date, f64)>>) {
        let mut keys = Vec::new();
        let mut series = Vec::new();
        for s in 0..30 {
            let z = noise(2_100, 100 + s as u64);
            let drift = (s as f64 - 15.0) * 0.00008; // persistent winners keep winning
            let vol = 0.01 + 0.0004 * s as f64;
            let mut d = Date::constant(2017, 1, 2);
            let mut c = 50.0;
            let mut out = Vec::new();
            for e in z {
                if !matches!(
                    d.weekday(),
                    jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
                ) {
                    c *= (drift + vol * e).exp();
                    out.push((d, c));
                }
                d = d.checked_add(1.day()).unwrap();
            }
            keys.push(format!("S{s:02}"));
            series.push(out);
        }
        (keys, series)
    }

    #[test]
    fn momentum_ranks_persistent_drift_and_factors_build() {
        let (keys, series) = universe();
        let p = panel(&keys, &series, None);
        assert!(p.months.len() > 60);
        let mut sigs: Vec<BenchSignal> = Signal::ALL
            .iter()
            .map(|s| bench_signal(&p, *s, 5, 0.002, 20))
            .collect();
        let mom = &sigs[0];
        assert!(mom.ic_mean.unwrap() > 0.1, "{:?}", mom.ic_mean);
        assert!(mom.gross.ann.unwrap() > 0.0);
        assert!(mom.net.ann.unwrap() < mom.gross.ann.unwrap());
        assert!(mom.turnover.is_some());
        // LOWVOL: low volatility names drift down here, so its IC is negative.
        assert!(sigs[3].ic_mean.unwrap() < 0.0);
        let of = overfitting(&mut sigs);
        assert_eq!(of.live, 4);
        assert!(of.pbo.is_some() && of.sr0_ann.is_some());
        assert!(sigs[0].dsr.is_some());
        assert_eq!(bench_signals_batch(&sigs).unwrap().num_rows(), 4);
        let bench: Vec<(Date, f64)> = series[15].clone();
        let (ft, used) = fctr_factors(&p, Some(&bench), 1.0 / 3.0, 20);
        assert_eq!(ft.rows.len(), used.len());
        let wml: Vec<f64> = ft.column(1);
        assert!(mean(&wml).unwrap() > 0.0);
        // A listing that is 1·MKT loads ≈ 1 on the market.
        let y: Vec<(Date, f64)> = ft
            .rows
            .iter()
            .filter_map(|r| Some((r.0, r.1[0]? + 0.001)))
            .collect();
        let l = loadings(&ft, &y).unwrap();
        assert!((l.coef[0] - 1.0).abs() < 1e-6);
        assert!(!l.rolling.is_empty());
    }

    #[test]
    fn spearman_handles_ties() {
        assert_eq!(ranks(&[3.0, 1.0, 3.0]), vec![2.5, 1.0, 2.5]);
        assert!((spearman(&[1.0, 2.0, 3.0], &[10.0, 20.0, 30.0]).unwrap() - 1.0).abs() < 1e-12);
    }
}
