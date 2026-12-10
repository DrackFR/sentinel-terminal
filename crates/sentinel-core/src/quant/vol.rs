//! GARCH(1,1) by Gaussian quasi-maximum likelihood (variance targeting), the `VOLS` volatility state (calm /
//! transition / stress) and the `DRAW` composite stress signal with its forward-drawdown
//! evaluation. Inputs are split-neutral daily closes known at the cutoff.

use jiff::civil::Date;

use super::math::{mean, nelder_mead, sd};
use crate::charts::quantile;
use crate::returns::SESSIONS_PER_YEAR;

/// A fitted GARCH(1,1) on demeaned daily log returns.
#[derive(Debug, Clone, PartialEq)]
pub struct Garch {
    pub mu: f64,
    pub omega: f64,
    pub alpha: f64,
    pub beta: f64,
    pub loglik: f64,
    /// σ of the *next* session as known at each return's close (daily, fraction): entry i
    /// follows return i.
    pub next_sigma: Vec<f64>,
}

impl Garch {
    #[must_use]
    pub fn persistence(&self) -> f64 {
        self.alpha + self.beta
    }

    /// Long-run daily σ.
    #[must_use]
    pub fn sigma_inf(&self) -> Option<f64> {
        let p = self.persistence();
        (p < 1.0).then(|| (self.omega / (1.0 - p)).sqrt())
    }

    /// Half-life of a volatility shock in sessions.
    #[must_use]
    pub fn half_life(&self) -> Option<f64> {
        let p = self.persistence();
        (p > 0.0 && p < 1.0).then(|| 0.5f64.ln() / p.ln())
    }

    /// Daily σ forecasts for 1..=h sessions ahead from the last state.
    #[must_use]
    pub fn forecast(&self, h: usize) -> Vec<f64> {
        let Some(&s1) = self.next_sigma.last() else {
            return Vec::new();
        };
        let p = self.persistence();
        let inf2 = self.sigma_inf().map_or(s1 * s1, |s| s * s);
        (0..h)
            .map(|k| (inf2 + p.powi(k as i32) * (s1 * s1 - inf2)).max(0.0).sqrt())
            .collect()
    }
}

fn params(x: &[f64], var: f64) -> (f64, f64, f64) {
    let (ea, eb) = (x[0].exp(), x[1].exp());
    let den = 1.0 + ea + eb;
    let (alpha, beta) = (ea / den, eb / den);
    // Variance targeting: the long-run variance is the sample variance.
    (var * (1.0 - alpha - beta), alpha, beta)
}

fn filter(e: &[f64], omega: f64, alpha: f64, beta: f64, var: f64) -> (f64, Vec<f64>) {
    let mut s2 = var;
    let mut nll = 0.0;
    let mut next = Vec::with_capacity(e.len());
    for x in e {
        nll += 0.5 * (s2.ln() + x * x / s2 + (2.0 * std::f64::consts::PI).ln());
        s2 = (omega + alpha * x * x + beta * s2).max(1e-20);
        next.push(s2.sqrt());
    }
    (nll, next)
}

/// Fits GARCH(1,1) to daily log returns (≥ 250 needed).
#[must_use]
pub fn garch11(returns: &[f64]) -> Option<Garch> {
    if returns.len() < 250 {
        return None;
    }
    let mu = mean(returns)?;
    let e: Vec<f64> = returns.iter().map(|r| r - mu).collect();
    let var = e.iter().map(|x| x * x).sum::<f64>() / e.len() as f64;
    if var.is_nan() || var <= 0.0 {
        return None;
    }
    // Variance targeting fixes ω; several starts guard against the flat β → 1 corner.
    let nll = |p: &[f64]| {
        let (o, a, b) = params(p, var);
        filter(&e, o, a, b, var).0
    };
    let start = |a: f64, b: f64| {
        let rest = 1.0 - a - b;
        [(a / rest).ln(), (b / rest).ln()]
    };
    let (x, _) = [
        (0.08, 0.90),
        (0.10, 0.80),
        (0.15, 0.70),
        (0.05, 0.60),
        (0.03, 0.95),
    ]
    .into_iter()
    .map(|(a, b)| nelder_mead(nll, &start(a, b), 0.5, 1_500))
    .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let (omega, alpha, beta) = params(&x, var);
    let (nll, next_sigma) = filter(&e, omega, alpha, beta, var);
    Some(Garch {
        mu,
        omega,
        alpha,
        beta,
        loglik: -nll,
        next_sigma,
    })
}

// ------------------------------------------------------------------ VOLS

/// Volatility state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolState {
    Calm,
    Transition,
    Stress,
}

impl VolState {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Calm => 0,
            Self::Transition => 1,
            Self::Stress => 2,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Calm => "Calm",
            Self::Transition => "Transition",
            Self::Stress => "Stress",
        }
    }
}

/// One `vols.timeline` row.
#[derive(Debug, Clone, PartialEq)]
pub struct VolsRow {
    pub date: Date,
    pub close: f64,
    /// Annualised GARCH σ of the next session.
    pub sigma: f64,
    pub state: VolState,
    /// Annualised 21-session realised volatility.
    pub realized21: Option<f64>,
}

/// The `VOLS` summary.
#[derive(Debug, Clone, PartialEq)]
pub struct VolsSummary {
    pub garch: Garch,
    /// Annualised thresholds (p50, p85).
    pub p50: f64,
    pub p85: f64,
    /// Empirical `P(state_{t+1} = j | state_t = i)`.
    pub transition: [[Option<f64>; 3]; 3],
    /// Expected stay `1 / (1 − p_ii)` in sessions.
    pub duration: [Option<f64>; 3],
    pub counts: [usize; 3],
    pub current: VolState,
    pub sigma_now: f64,
    pub sigma_prev: Option<f64>,
    pub sigma_inf: Option<f64>,
    /// Percentile of the current σ in its own history (0..=100).
    pub percentile: f64,
}

/// The `VOLS` timeline and summary over split-neutral closes.
#[must_use]
pub fn vol_states(closes: &[(Date, f64)]) -> Option<(Vec<VolsRow>, VolsSummary)> {
    let rets: Vec<f64> = closes.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let g = garch11(&rets)?;
    let ann = SESSIONS_PER_YEAR.sqrt();
    let sig: Vec<f64> = g.next_sigma.iter().map(|s| s * ann).collect();
    let mut sorted = sig.clone();
    sorted.sort_by(f64::total_cmp);
    let p50 = quantile(&sorted, 0.50)?;
    let p85 = quantile(&sorted, 0.85)?;
    let state = |s: f64| {
        if s < p50 {
            VolState::Calm
        } else if s < p85 {
            VolState::Transition
        } else {
            VolState::Stress
        }
    };
    let rows: Vec<VolsRow> = sig
        .iter()
        .enumerate()
        .map(|(i, &s)| VolsRow {
            date: closes[i + 1].0,
            close: closes[i + 1].1,
            sigma: s,
            state: state(s),
            realized21: (i + 1 >= 21)
                .then(|| sd(&rets[i + 1 - 21..=i]).map(|v| v * ann))
                .flatten(),
        })
        .collect();
    let mut tc = [[0usize; 3]; 3];
    let mut counts = [0usize; 3];
    for w in rows.windows(2) {
        tc[w[0].state.index()][w[1].state.index()] += 1;
    }
    for r in &rows {
        counts[r.state.index()] += 1;
    }
    let mut transition = [[None; 3]; 3];
    let mut duration = [None; 3];
    for i in 0..3 {
        let tot: usize = tc[i].iter().sum();
        if tot > 0 {
            for j in 0..3 {
                transition[i][j] = Some(tc[i][j] as f64 / tot as f64);
            }
            let stay = tc[i][i] as f64 / tot as f64;
            duration[i] = (stay < 1.0).then(|| 1.0 / (1.0 - stay));
        }
    }
    let last = rows.last()?;
    let percentile =
        sorted.iter().filter(|s| **s <= last.sigma).count() as f64 / sorted.len() as f64 * 100.0;
    let summary = VolsSummary {
        sigma_inf: g.sigma_inf().map(|s| s * ann),
        current: last.state,
        sigma_now: last.sigma,
        sigma_prev: rows.len().checked_sub(2).map(|i| rows[i].sigma),
        garch: g,
        p50,
        p85,
        transition,
        duration,
        counts,
        percentile,
    };
    Some((rows, summary))
}

// ------------------------------------------------------------------ DRAW

/// One `draw.history` row.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawRow {
    pub date: Date,
    pub close: f64,
    /// Composite 0..=100 (mean of the available components).
    pub signal: Option<f64>,
    /// Expanding percentile of the GARCH σ (0..=100).
    pub garch_pct: Option<f64>,
    /// 100 − expanding percentile of the 63-session return.
    pub momentum_pct: Option<f64>,
    /// `min(close[t+1..=t+h]) / close[t] − 1` when the horizon is complete.
    pub fwd_drawdown: Option<f64>,
}

/// Hit statistics of `signal ≥ threshold` against forward drawdowns of `dd` or more.
#[derive(Debug, Clone, PartialEq)]
pub struct ThresholdRow {
    pub threshold: f64,
    pub signals: usize,
    pub hit_rate: Option<f64>,
    pub base_rate: Option<f64>,
    pub lift: Option<f64>,
    pub coverage: Option<f64>,
}

/// A signal band with its event rate and mean forward drawdown.
#[derive(Debug, Clone, PartialEq)]
pub struct BucketRow {
    pub label: &'static str,
    pub n: usize,
    pub event_rate: Option<f64>,
    pub mean_fwd_dd: Option<f64>,
}

/// Level label of a `DRAW` signal.
#[must_use]
pub fn draw_level(signal: f64) -> &'static str {
    if signal < 40.0 {
        "Low"
    } else if signal < 60.0 {
        "Moderate"
    } else if signal < 75.0 {
        "Elevated"
    } else {
        "High"
    }
}

/// Expanding percentile (0..=100) of each value among the values up to it; `None` before
/// `min_history` values.
fn expanding_pct(values: &[Option<f64>], min_history: usize) -> Vec<Option<f64>> {
    let mut seen: Vec<f64> = Vec::new();
    values
        .iter()
        .map(|v| {
            let v = (*v)?;
            let pos = seen.partition_point(|x| *x <= v);
            seen.insert(pos, v);
            (seen.len() >= min_history).then(|| (pos + 1) as f64 * 100.0 / seen.len() as f64)
        })
        .collect()
}

/// The `DRAW` history over split-neutral closes, the forward horizon `h` (sessions) and
/// the event size `dd` (fraction, e.g. 0.10).
#[must_use]
pub fn stress_signal(
    closes: &[(Date, f64)],
    h: usize,
    dd: f64,
) -> (Vec<DrawRow>, Vec<ThresholdRow>, Vec<BucketRow>) {
    let n = closes.len();
    if n < 2 {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let rets: Vec<f64> = closes.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let g = garch11(&rets);
    // σ known at close t (index t in closes) = next_sigma[t − 1].
    let sigma: Vec<Option<f64>> = (0..n)
        .map(|t| {
            t.checked_sub(1)
                .and_then(|i| g.as_ref().map(|g| g.next_sigma[i]))
        })
        .collect();
    let mom: Vec<Option<f64>> = (0..n)
        .map(|t| (t >= 63).then(|| closes[t].1 / closes[t - 63].1 - 1.0))
        .collect();
    let gp = expanding_pct(&sigma, 252);
    let mp: Vec<Option<f64>> = expanding_pct(&mom, 252)
        .into_iter()
        .map(|p| p.map(|v| 100.0 - v))
        .collect();
    let rows: Vec<DrawRow> = (0..n)
        .map(|t| {
            let comps: Vec<f64> = [gp[t], mp[t]].into_iter().flatten().collect();
            DrawRow {
                date: closes[t].0,
                close: closes[t].1,
                signal: mean(&comps),
                garch_pct: gp[t],
                momentum_pct: mp[t],
                fwd_drawdown: (h > 0 && t + h < n).then(|| {
                    closes[t + 1..=t + h]
                        .iter()
                        .map(|p| p.1)
                        .fold(f64::INFINITY, f64::min)
                        / closes[t].1
                        - 1.0
                }),
            }
        })
        .collect();
    let scored: Vec<(f64, f64)> = rows
        .iter()
        .filter_map(|r| r.signal.zip(r.fwd_drawdown))
        .collect();
    let is_event = |f: f64| f <= -dd;
    let events = scored.iter().filter(|(_, f)| is_event(*f)).count();
    let base = (!scored.is_empty()).then(|| events as f64 / scored.len() as f64);
    let thresholds = [40.0, 50.0, 60.0, 75.0]
        .into_iter()
        .map(|th| {
            let sig: Vec<&(f64, f64)> = scored.iter().filter(|(s, _)| *s >= th).collect();
            let hits = sig.iter().filter(|(_, f)| is_event(*f)).count();
            let hit_rate = (!sig.is_empty()).then(|| hits as f64 / sig.len() as f64);
            ThresholdRow {
                threshold: th,
                signals: sig.len(),
                hit_rate,
                base_rate: base,
                lift: hit_rate
                    .zip(base)
                    .filter(|(_, b)| *b > 0.0)
                    .map(|(h, b)| h / b),
                coverage: (events > 0).then(|| hits as f64 / events as f64),
            }
        })
        .collect();
    let bands: [(&'static str, f64, f64); 4] = [
        ("< 40", 0.0, 40.0),
        ("40–60", 40.0, 60.0),
        ("60–75", 60.0, 75.0),
        ("≥ 75", 75.0, f64::INFINITY),
    ];
    let buckets = bands
        .into_iter()
        .map(|(label, lo, hi)| {
            let inb: Vec<f64> = scored
                .iter()
                .filter(|(s, _)| *s >= lo && *s < hi)
                .map(|p| p.1)
                .collect();
            BucketRow {
                label,
                n: inb.len(),
                event_rate: (!inb.is_empty()).then(|| {
                    inb.iter().filter(|f| is_event(**f)).count() as f64 / inb.len() as f64
                }),
                mean_fwd_dd: mean(&inb),
            }
        })
        .collect();
    (rows, thresholds, buckets)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use jiff::ToSpan;

    /// Simulated GARCH(1,1) returns with known parameters.
    fn simulate(n: usize, omega: f64, alpha: f64, beta: f64) -> Vec<f64> {
        let z = crate::quant::test_noise::noise(n, 11);
        let mut s2 = omega / (1.0 - alpha - beta);
        z.iter()
            .map(|e| {
                let r = s2.sqrt() * e;
                s2 = omega + alpha * r * r + beta * s2;
                r
            })
            .collect()
    }

    fn closes_of(rets: &[f64]) -> Vec<(Date, f64)> {
        let mut d = Date::constant(2010, 1, 1);
        let mut c = 100.0;
        let mut out = vec![(d, c)];
        for r in rets {
            d = d.checked_add(1.day()).unwrap();
            c *= r.exp();
            out.push((d, c));
        }
        out
    }

    #[test]
    fn garch_recovers_simulated_parameters() {
        let r = simulate(4_000, 2e-6, 0.08, 0.90);
        let g = garch11(&r).unwrap();
        assert!((g.alpha - 0.08).abs() < 0.04, "{}", g.alpha);
        assert!((g.beta - 0.90).abs() < 0.06, "{}", g.beta);
        assert!(g.persistence() < 1.0);
        let f = g.forecast(30);
        assert_eq!(f.len(), 30);
        let inf = g.sigma_inf().unwrap();
        assert!((f[29] - inf).abs() < (f[0] - inf).abs() + 1e-12);
    }

    #[test]
    fn vol_states_partition_the_history() {
        let c = closes_of(&simulate(1_500, 2e-6, 0.1, 0.85));
        let (rows, s) = vol_states(&c).unwrap();
        assert_eq!(rows.len(), c.len() - 1);
        assert_eq!(s.counts.iter().sum::<usize>(), rows.len());
        let calm = s.counts[0] as f64 / rows.len() as f64;
        assert!((calm - 0.5).abs() < 0.01);
        for row in s.transition.iter().flatten() {
            assert!(row.unwrap() >= 0.0);
        }
        assert!(s.transition[0].iter().flatten().sum::<f64>() > 0.999);
    }

    #[test]
    fn draw_signal_and_forward_drawdowns() {
        let c = closes_of(&simulate(1_200, 2e-6, 0.1, 0.85));
        let (rows, th, buckets) = stress_signal(&c, 63, 0.05);
        assert_eq!(rows.len(), c.len());
        assert!(rows[100].signal.is_none());
        let last = rows.last().unwrap();
        assert!(last.signal.is_some() && last.fwd_drawdown.is_none());
        assert!(rows
            .iter()
            .flat_map(|r| r.signal)
            .all(|s| (0.0..=100.0).contains(&s)));
        assert!(rows
            .iter()
            .flat_map(|r| r.fwd_drawdown)
            .all(|f| f <= 0.0 + 1e-12 || f > -1.0));
        assert_eq!(th.len(), 4);
        assert!(th[0].signals >= th[3].signals);
        let n: usize = buckets.iter().map(|b| b.n).sum();
        assert_eq!(
            n,
            rows.iter()
                .filter(|r| r.signal.is_some() && r.fwd_drawdown.is_some())
                .count()
        );
    }
}
