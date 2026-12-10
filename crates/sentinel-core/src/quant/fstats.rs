//! Statistics of published factor-return series (`NEFIN`, `FAMA`; PersonalBB `nefin.py`):
//! per-factor annualised mean, volatility, Sharpe, t and p, cumulative return, CAGR,
//! maximum drawdown and hit rate; growth paths; pairwise correlations; calendar years;
//! trailing periods and rolling windows. Returns are decimal fractions per period.

use jiff::civil::Date;
use jiff::ToSpan;

use crate::quant::math::{mean, pearson, sd, t_two_sided_p};

/// A table of factor returns: dates ascending, one value per factor (missing = `None`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FactorTable {
    pub names: Vec<String>,
    pub rows: Vec<(Date, Vec<Option<f64>>)>,
}

impl FactorTable {
    /// Column `j` without missing values.
    #[must_use]
    pub fn column(&self, j: usize) -> Vec<f64> {
        self.rows
            .iter()
            .filter_map(|r| r.1.get(j).copied().flatten())
            .collect()
    }

    /// Rows on or after the first date strictly after `last − years` (`None` = all).
    #[must_use]
    pub fn window(&self, years: Option<i16>) -> Self {
        let Some(y) = years else {
            return self.clone();
        };
        let Some(last) = self.rows.last().map(|r| r.0) else {
            return self.clone();
        };
        let cut = last.checked_sub(i32::from(y).years()).unwrap_or(last);
        Self {
            names: self.names.clone(),
            rows: self.rows.iter().filter(|r| r.0 > cut).cloned().collect(),
        }
    }
}

/// Statistics of one series.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SeriesStats {
    pub n: usize,
    pub ann_mean: Option<f64>,
    pub vol: Option<f64>,
    pub sharpe: Option<f64>,
    pub t: Option<f64>,
    pub p: Option<f64>,
    pub cum: Option<f64>,
    pub cagr: Option<f64>,
    pub max_dd: Option<f64>,
    pub hit: Option<f64>,
    pub best: Option<f64>,
    pub worst: Option<f64>,
}

/// Statistics of `xs` with `ppy` periods per year.
#[must_use]
pub fn series_stats(xs: &[f64], ppy: f64) -> SeriesStats {
    let n = xs.len();
    if n < 2 {
        return SeriesStats {
            n,
            ..SeriesStats::default()
        };
    }
    let m = mean(xs);
    let s = sd(xs);
    let t = m
        .zip(s)
        .and_then(|(m, s)| (s > 0.0).then(|| m / (s / (n as f64).sqrt())));
    let growth: f64 = xs.iter().map(|x| 1.0 + x).product();
    let mut peak = 1.0;
    let mut lvl = 1.0;
    let mut dd: f64 = 0.0;
    for x in xs {
        lvl *= 1.0 + x;
        peak = f64::max(peak, lvl);
        dd = dd.min(lvl / peak - 1.0);
    }
    SeriesStats {
        n,
        ann_mean: m.map(|m| m * ppy),
        vol: s.map(|s| s * ppy.sqrt()),
        sharpe: m
            .zip(s)
            .and_then(|(m, s)| (s > 0.0).then(|| m / s * ppy.sqrt())),
        t,
        p: t.and_then(|t| t_two_sided_p(t, n as f64 - 1.0)),
        cum: Some(growth - 1.0),
        cagr: (growth > 0.0).then(|| growth.powf(ppy / n as f64) - 1.0),
        max_dd: Some(dd),
        hit: Some(xs.iter().filter(|x| **x > 0.0).count() as f64 / n as f64),
        best: xs.iter().copied().reduce(f64::max),
        worst: xs.iter().copied().reduce(f64::min),
    }
}

/// Growth of 1 per factor (a missing period carries the level), at most `max` points
/// (always keeping the last).
#[must_use]
pub fn growth_paths(t: &FactorTable, max: usize) -> Vec<(Date, Vec<f64>)> {
    let k = t.names.len();
    let mut lvl = vec![1.0; k];
    let all: Vec<(Date, Vec<f64>)> = t
        .rows
        .iter()
        .map(|(d, v)| {
            for (j, l) in lvl.iter_mut().enumerate() {
                if let Some(x) = v.get(j).copied().flatten() {
                    *l *= 1.0 + x;
                }
            }
            (*d, lvl.clone())
        })
        .collect();
    thin(all, max)
}

fn thin<T: Clone>(all: Vec<T>, max: usize) -> Vec<T> {
    if all.len() <= max || max < 2 {
        return all;
    }
    let step = all.len().div_ceil(max);
    let last = all.len() - 1;
    all.iter()
        .enumerate()
        .filter(|(i, _)| i % step == 0 || *i == last)
        .map(|(_, v)| v.clone())
        .collect()
}

/// Pairwise-complete Pearson correlations (at least 3 common periods).
#[must_use]
#[allow(clippy::needless_range_loop)]
pub fn correlations(t: &FactorTable) -> Vec<Vec<Option<f64>>> {
    let k = t.names.len();
    let mut out = vec![vec![None; k]; k];
    for i in 0..k {
        for j in 0..k {
            let (a, b): (Vec<f64>, Vec<f64>) = t
                .rows
                .iter()
                .filter_map(|r| {
                    Some((
                        r.1.get(i).copied().flatten()?,
                        r.1.get(j).copied().flatten()?,
                    ))
                })
                .unzip();
            out[i][j] = if i == j { Some(1.0) } else { pearson(&a, &b) };
        }
    }
    out
}

/// One calendar year: compounded return per factor and whether the year is partial.
#[derive(Debug, Clone, PartialEq)]
pub struct YearRow {
    pub year: i16,
    pub values: Vec<Option<f64>>,
    pub partial: bool,
}

/// Calendar years, newest first (partial: first date after Jan 10 or last before Dec 20).
#[must_use]
pub fn calendar_years(t: &FactorTable) -> Vec<YearRow> {
    let mut out: Vec<YearRow> = Vec::new();
    let k = t.names.len();
    let mut i = 0;
    while i < t.rows.len() {
        let y = t.rows[i].0.year();
        let mut j = i;
        while j < t.rows.len() && t.rows[j].0.year() == y {
            j += 1;
        }
        let part = &t.rows[i..j];
        let values = (0..k)
            .map(|c| {
                let xs: Vec<f64> = part
                    .iter()
                    .filter_map(|r| r.1.get(c).copied().flatten())
                    .collect();
                (!xs.is_empty()).then(|| xs.iter().map(|x| 1.0 + x).product::<f64>() - 1.0)
            })
            .collect();
        let first = part[0].0;
        let last = part[part.len() - 1].0;
        out.push(YearRow {
            year: y,
            values,
            partial: first > Date::new(y, 1, 10).unwrap_or(first)
                || last < Date::new(y, 12, 20).unwrap_or(last),
        });
        i = j;
    }
    out.reverse();
    out
}

/// Trailing periods to the last date: `1M`, `3M`, `6M`, `YTD`, `12M` cumulative; `3Y`,
/// `5Y`, `10Y`, `MAX` annualised with `ppy` periods per year. A period starting before
/// the table is skipped.
#[must_use]
pub fn trailing(t: &FactorTable, ppy: f64) -> Vec<(&'static str, Vec<Option<f64>>)> {
    let Some((first, last)) = t.rows.first().map(|r| r.0).zip(t.rows.last().map(|r| r.0)) else {
        return Vec::new();
    };
    let k = t.names.len();
    let periods: [(&str, Option<Date>, bool); 9] = [
        ("1M", last.checked_sub(1.month()).ok(), false),
        ("3M", last.checked_sub(3.months()).ok(), false),
        ("6M", last.checked_sub(6.months()).ok(), false),
        ("YTD", Date::new(last.year() - 1, 12, 31).ok(), false),
        ("12M", last.checked_sub(12.months()).ok(), false),
        ("3Y", last.checked_sub(3.years()).ok(), true),
        ("5Y", last.checked_sub(5.years()).ok(), true),
        ("10Y", last.checked_sub(10.years()).ok(), true),
        ("MAX", None, true),
    ];
    periods
        .iter()
        .filter(|(_, cut, _)| cut.is_none_or(|c| c >= first))
        .map(|(name, cut, ann)| {
            let rows: Vec<&(Date, Vec<Option<f64>>)> = t
                .rows
                .iter()
                .filter(|r| cut.is_none_or(|c| r.0 > c))
                .collect();
            let n = rows.len() as f64;
            let vals = (0..k)
                .map(|c| {
                    let xs: Vec<f64> = rows
                        .iter()
                        .filter_map(|r| r.1.get(c).copied().flatten())
                        .collect();
                    if xs.is_empty() {
                        return None;
                    }
                    let g: f64 = xs.iter().map(|x| 1.0 + x).product();
                    if *ann {
                        (g > 0.0).then(|| g.powf(ppy / n) - 1.0)
                    } else {
                        Some(g - 1.0)
                    }
                })
                .collect();
            (*name, vals)
        })
        .collect()
}

/// Rolling `w`-period compounded return and annualised volatility of column `j`
/// (at most `max` points).
#[must_use]
pub fn rolling(
    t: &FactorTable,
    j: usize,
    w: usize,
    ppy: f64,
    max: usize,
) -> Vec<(Date, Option<f64>, Option<f64>)> {
    let vals: Vec<Option<f64>> = t
        .rows
        .iter()
        .map(|r| r.1.get(j).copied().flatten())
        .collect();
    let all: Vec<(Date, Option<f64>, Option<f64>)> = (w.saturating_sub(1)..t.rows.len())
        .map(|i| {
            let win: Vec<f64> = vals[i + 1 - w..=i].iter().flatten().copied().collect();
            let lg: f64 = win.iter().filter(|x| **x > -1.0).map(|x| x.ln_1p()).sum();
            (
                t.rows[i].0,
                (!win.is_empty()).then(|| lg.exp_m1()),
                sd(&win).map(|s| s * ppy.sqrt()),
            )
        })
        .collect();
    thin(all, max)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn tab() -> FactorTable {
        let mut d = Date::constant(2020, 1, 1);
        let mut rows = Vec::new();
        for i in 0..800 {
            d = d.checked_add(1.day()).unwrap();
            let a = if i % 2 == 0 { 0.01 } else { -0.005 };
            rows.push((d, vec![Some(a), if i == 3 { None } else { Some(-a) }]));
        }
        FactorTable {
            names: vec!["A".into(), "B".into()],
            rows,
        }
    }

    #[test]
    fn stats_paths_and_periods() {
        let t = tab();
        let s = series_stats(&t.column(0), 252.0);
        assert_eq!(s.n, 800);
        assert!((s.ann_mean.unwrap() - 0.0025 * 252.0).abs() < 1e-12);
        assert_eq!(s.hit, Some(0.5));
        assert!(s.max_dd.unwrap() < 0.0);
        let c = correlations(&t);
        assert!((c[0][1].unwrap() + 1.0).abs() < 1e-12);
        let g = growth_paths(&t, 100);
        assert!(g.len() <= 101);
        assert_eq!(g.last().unwrap().0, t.rows.last().unwrap().0);
        let y = calendar_years(&t);
        assert_eq!(y[0].year, 2022);
        assert!(y[0].partial);
        assert!(!y[1].partial);
        let tr = trailing(&t, 252.0);
        assert!(tr.iter().any(|p| p.0 == "YTD"));
        assert!(!tr.iter().any(|p| p.0 == "3Y"));
        let r = rolling(&t, 0, 63, 252.0, 10_000);
        assert_eq!(r.len(), 800 - 62);
        assert_eq!(t.window(Some(1)).rows.len(), 365);
    }
}
