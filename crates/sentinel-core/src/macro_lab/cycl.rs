//! `CYCL`: business-cycle quadrant per country (PersonalBB `cycles.py`).
//!
//! x = the level's distance to its trend (OECD CLI: level − 100, the CLI being amplitude
//! adjusted around a long-term trend of 100; an activity index: its % gap to a one-sided
//! Hodrick–Prescott trend, λ = 129 600, each month's trend estimated with data up to that
//! month only), y = the 6-month change of x (momentum). Phases: Expansion x ≥ 0, y ≥ 0;
//! Slowdown x ≥ 0, y < 0; Recession x < 0, y < 0; Recovery x < 0, y ≥ 0.

use jiff::civil::Date;

/// Momentum window (months).
pub const MOM: usize = 6;
/// Ravn–Uhlig monthly smoothing.
pub const HP_LAMBDA: f64 = 129_600.0;
/// Months of data before the first one-sided HP trend.
pub const HP_MIN: usize = 36;

/// A cycle phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Recovery,
    Expansion,
    Slowdown,
    Recession,
}

impl Phase {
    /// The phase of a quadrant point.
    #[must_use]
    pub fn of(x: f64, y: f64) -> Self {
        match (x >= 0.0, y >= 0.0) {
            (true, true) => Self::Expansion,
            (true, false) => Self::Slowdown,
            (false, false) => Self::Recession,
            (false, true) => Self::Recovery,
        }
    }

    /// Wire name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Recovery => "recovery",
            Self::Expansion => "expansion",
            Self::Slowdown => "slowdown",
            Self::Recession => "recession",
        }
    }
}

/// How x is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// An amplitude-adjusted leading indicator around 100.
    Cli,
    /// An activity index against its one-sided HP trend (gap in %).
    HpGap,
}

/// One point of a country's path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CyclePoint {
    pub date: Date,
    /// The published level.
    pub level: f64,
    pub x: f64,
    pub y: f64,
    pub phase: Phase,
}

/// The latest point with its run in the phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CycleSummary {
    pub last: CyclePoint,
    /// Consecutive months in the phase, counting the last one.
    pub months: usize,
    pub prev: Option<Phase>,
    /// First month of the current run.
    pub since: Date,
}

/// Solves `(I + λ D'D) τ = y` (the HP trend), pentadiagonal, O(n).
#[must_use]
pub fn hp_trend(y: &[f64], lambda: f64) -> Vec<f64> {
    let n = y.len();
    if n < 3 {
        return y.to_vec();
    }
    // Band storage: a[i][k] is the coefficient of column i + k − 2.
    let mut a = vec![[0.0_f64; 5]; n];
    for (i, row) in a.iter_mut().enumerate() {
        for (k, slot) in row.iter_mut().enumerate() {
            let Some(j) = (i + k).checked_sub(2).filter(|j| *j < n) else {
                continue;
            };
            // (D'D)[i][j] = Σ_r D[r][i]·D[r][j], D[r] = (1, −2, 1) at columns r, r+1, r+2.
            let mut v = 0.0;
            for r in i.saturating_sub(2)..=i.min(n - 3) {
                let c = |col: usize| match col.checked_sub(r) {
                    Some(0) | Some(2) => 1.0,
                    Some(1) => -2.0,
                    _ => 0.0,
                };
                v += c(i) * c(j);
            }
            *slot = lambda * v + if i == j { 1.0 } else { 0.0 };
        }
    }
    let mut b = y.to_vec();
    // Forward elimination (SPD: no pivoting).
    for k in 0..n {
        let pivot = a[k][2];
        if pivot == 0.0 {
            return y.to_vec();
        }
        for i in k + 1..(k + 3).min(n) {
            let f = a[i][k + 2 - i] / pivot;
            if f == 0.0 {
                continue;
            }
            for j in k..(k + 3).min(n) {
                let (ri, rk) = (j + 2 - i, j + 2 - k);
                a[i][ri] -= f * a[k][rk];
            }
            b[i] -= f * b[k];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for j in i + 1..(i + 3).min(n) {
            s -= a[i][j + 2 - i] * x[j];
        }
        x[i] = s / a[i][2];
    }
    x
}

/// The one-sided HP trend: entry `t` is the last point of the HP trend of `y[..=t]`
/// (`None` before [`HP_MIN`] points).
#[must_use]
pub fn hp_one_sided(y: &[f64], lambda: f64, min: usize) -> Vec<Option<f64>> {
    (0..y.len())
        .map(|t| {
            (t + 1 >= min.max(3))
                .then(|| hp_trend(&y[..=t], lambda).last().copied())
                .flatten()
        })
        .collect()
}

/// The quadrant path of a monthly level series (ascending).
#[must_use]
pub fn quadrant(levels: &[(Date, f64)], measure: Measure) -> Vec<CyclePoint> {
    let xs: Vec<Option<f64>> = match measure {
        Measure::Cli => levels.iter().map(|(_, v)| Some(v - 100.0)).collect(),
        Measure::HpGap => {
            let vals: Vec<f64> = levels.iter().map(|(_, v)| *v).collect();
            hp_one_sided(&vals, HP_LAMBDA, HP_MIN)
                .into_iter()
                .zip(&vals)
                .map(|(t, v)| t.filter(|t| *t != 0.0).map(|t| 100.0 * (v / t - 1.0)))
                .collect()
        }
    };
    let mut out = Vec::new();
    for (i, (date, level)) in levels.iter().enumerate() {
        let (Some(x), Some(Some(x0))) = (xs[i], i.checked_sub(MOM).map(|j| xs[j])) else {
            continue;
        };
        let y = x - x0;
        out.push(CyclePoint {
            date: *date,
            level: *level,
            x,
            y,
            phase: Phase::of(x, y),
        });
    }
    out
}

/// The latest point and its run.
#[must_use]
pub fn summary(path: &[CyclePoint]) -> Option<CycleSummary> {
    let last = *path.last()?;
    let run = path
        .iter()
        .rev()
        .take_while(|p| p.phase == last.phase)
        .count();
    let since = path.get(path.len() - run).map_or(last.date, |p| p.date);
    let prev = path
        .len()
        .checked_sub(run + 1)
        .and_then(|i| path.get(i))
        .map(|p| p.phase);
    Some(CycleSummary {
        last,
        months: run,
        prev,
        since,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::macro_lab::add_months;

    #[test]
    fn hp_of_a_line_is_the_line() {
        let y: Vec<f64> = (0..50).map(|i| 2.0 + 0.5 * f64::from(i)).collect();
        let t = hp_trend(&y, HP_LAMBDA);
        for (a, b) in y.iter().zip(&t) {
            assert!((a - b).abs() < 1e-6, "{a} {b}");
        }
    }

    #[test]
    fn cli_phases_and_runs() {
        let start = Date::constant(2020, 1, 1);
        // Rises above 100 then falls back.
        let vals = [
            98.0, 98.5, 99.0, 99.5, 100.0, 100.5, 101.0, 101.2, 101.3, 101.0, 100.6, 100.2, 99.8,
            99.4,
        ];
        let levels: Vec<(Date, f64)> = vals
            .iter()
            .enumerate()
            .map(|(i, v)| (add_months(start, i as i32), *v))
            .collect();
        let path = quadrant(&levels, Measure::Cli);
        assert_eq!(path.len(), vals.len() - MOM);
        assert_eq!(path[0].phase, Phase::Expansion);
        let s = summary(&path).unwrap();
        assert_eq!(s.last.phase, Phase::Recession);
        assert_eq!(s.prev, Some(Phase::Slowdown));
        assert_eq!(s.months, 2);
    }

    #[test]
    fn hp_gap_needs_history() {
        let start = Date::constant(2015, 1, 1);
        let levels: Vec<(Date, f64)> = (0..60)
            .map(|i| {
                (
                    add_months(start, i),
                    100.0 + f64::from(i) + if i > 54 { 5.0 } else { 0.0 },
                )
            })
            .collect();
        let path = quadrant(&levels, Measure::HpGap);
        assert_eq!(path.first().unwrap().date, add_months(start, 35 + 6));
        let s = summary(&path).unwrap();
        assert!(s.last.x > 0.0);
    }
}
