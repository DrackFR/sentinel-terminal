//! Statistical summary of daily returns (`STAT`, equities batch H): a pure kernel over a
//! listing's stored daily closes.
//!
//! Inputs are **raw, as-traded** closes (the store never adjusts). A split shows up as a
//! one-day move close to an exact ratio (`1/2`, `1/4`, `3/2`, `10`…): such a move is not a
//! return, so it is left out of every statistic and reported as a [`SplitLikeMove`]
//! instead of being guessed into an adjustment. Rule D3 is the caller's: the closes passed
//! in must already be those known at `as_of`.
//!
//! Every window ends at the last close. A window is "covered" only when the history
//! reaches back to its start; an uncovered window has no statistics (never a shorter
//! window under a longer name). Returns are simple daily returns between consecutive
//! stored sessions; annualisation uses 252 sessions.

use std::sync::Arc;

use arrow_array::builder::{BooleanBuilder, Float64Builder, StringBuilder, UInt32Builder};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{ArrowError, DataType, Field, Schema};
use jiff::civil::Date;
use jiff::ToSpan;

/// Sessions per year used to annualise.
pub const SESSIONS_PER_YEAR: f64 = 252.0;
/// Fewest returns for the shape statistics (skew, kurtosis, VaR).
pub const MIN_SHAPE_OBS: usize = 20;
/// Smallest absolute one-day move that can be read as a split (30 %).
const SPLIT_MIN_MOVE: f64 = 0.3;
/// Relative tolerance around an exact split ratio.
const SPLIT_TOLERANCE: f64 = 0.02;
/// Exact split ratios recognised (and their inverses).
const SPLIT_RATIOS: [f64; 16] = [
    1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 15.0, 20.0, 25.0, 30.0, 50.0, 100.0,
];

/// A one-day move that looks like a split or reverse split (`ratio = close / previous`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitLikeMove {
    pub date: Date,
    pub ratio: f64,
}

/// `true` when `ratio` (today / yesterday) is within 2 % of an exact split ratio or its
/// inverse and moves the price by at least 30 %.
#[must_use]
pub fn is_split_like(ratio: f64) -> bool {
    if !ratio.is_finite() || ratio <= 0.0 || (ratio - 1.0).abs() < SPLIT_MIN_MOVE {
        return false;
    }
    SPLIT_RATIOS.iter().any(|&k| {
        let near = |target: f64| ((ratio - target) / target).abs() <= SPLIT_TOLERANCE;
        near(k) || near(1.0 / k)
    })
}

/// The exact split ratio (`k` or `1/k`) a split-like `ratio` is closest to; `None` when
/// `ratio` is not split-like ([`is_split_like`]).
#[must_use]
pub fn nearest_split_ratio(ratio: f64) -> Option<f64> {
    if !is_split_like(ratio) {
        return None;
    }
    SPLIT_RATIOS
        .iter()
        .flat_map(|&k| [k, 1.0 / k])
        .min_by(|a, b| ((ratio - a) / a).abs().total_cmp(&((ratio - b) / b).abs()))
}

/// Sorted, de-duplicated (first close per date kept), positive finite closes.
fn clean(closes: &[(Date, f64)]) -> Vec<(Date, f64)> {
    let mut v: Vec<(Date, f64)> = closes
        .iter()
        .copied()
        .filter(|(_, c)| c.is_finite() && *c > 0.0)
        .collect();
    v.sort_by_key(|(d, _)| *d);
    v.dedup_by_key(|(d, _)| *d);
    v
}

/// The split-like moves of a close series, oldest first.
#[must_use]
pub fn split_like_moves(closes: &[(Date, f64)]) -> Vec<SplitLikeMove> {
    let v = clean(closes);
    v.windows(2)
        .filter_map(|w| {
            let ratio = w[1].1 / w[0].1;
            is_split_like(ratio).then_some(SplitLikeMove {
                date: w[1].0,
                ratio,
            })
        })
        .collect()
}

/// The windows, in display order: `(id, label)`.
pub const WINDOWS: [(&str, &str); 8] = [
    ("1M", "1 month"),
    ("3M", "3 months"),
    ("6M", "6 months"),
    ("YTD", "Year to date"),
    ("1Y", "1 year"),
    ("3Y", "3 years"),
    ("5Y", "5 years"),
    ("MAX", "All history"),
];

/// The statistics of one window. Percent values are in percent (`12.5` = 12.5 %).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WindowStats {
    pub id: &'static str,
    pub label: &'static str,
    /// The history reaches back to the window's start.
    pub covered: bool,
    /// Base close date (the last close at or before the window start).
    pub start_date: Option<Date>,
    pub end_date: Option<Date>,
    pub observations: u32,
    /// Compounded return of the included daily returns, %.
    pub total_return: Option<f64>,
    /// Compound annual growth rate, % (windows of a year or more).
    pub cagr: Option<f64>,
    /// Mean daily return × 252, %.
    pub ann_return: Option<f64>,
    /// Standard deviation of daily returns × √252, %.
    pub ann_vol: Option<f64>,
    /// `ann_return / ann_vol` (no risk-free rate).
    pub sharpe: Option<f64>,
    /// `ann_return / downside deviation × √252`.
    pub sortino: Option<f64>,
    pub skew: Option<f64>,
    /// Excess kurtosis.
    pub kurtosis: Option<f64>,
    /// Largest peak-to-trough fall of the compounded index, % (≤ 0).
    pub max_drawdown: Option<f64>,
    pub mdd_peak: Option<Date>,
    pub mdd_trough: Option<Date>,
    /// One-day historical value at risk, % loss (positive), 95 % and 99 %.
    pub var95: Option<f64>,
    pub var99: Option<f64>,
    /// Mean of the returns at or below the 5 % quantile, % loss (positive).
    pub cvar95: Option<f64>,
    pub best_day: Option<f64>,
    pub best_date: Option<Date>,
    pub worst_day: Option<f64>,
    pub worst_date: Option<Date>,
    /// Share of positive days, %.
    pub up_days: Option<f64>,
    /// Split-like moves left out inside the window.
    pub excluded: u32,
}

/// Linear-interpolated quantile of sorted values (`p` in `[0, 1]`).
fn quantile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let pos = p * (sorted.len() - 1) as f64;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    #[allow(clippy::cast_precision_loss)]
    let frac = pos - lo as f64;
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

fn window_start(id: &str, end: Date) -> Option<Date> {
    match id {
        "1M" => end.checked_sub(1.month()).ok(),
        "3M" => end.checked_sub(3.months()).ok(),
        "6M" => end.checked_sub(6.months()).ok(),
        "YTD" => end.first_of_year().checked_sub(1.day()).ok(),
        "1Y" => end.checked_sub(1.year()).ok(),
        "3Y" => end.checked_sub(3.years()).ok(),
        "5Y" => end.checked_sub(5.years()).ok(),
        _ => None,
    }
}

/// Statistics of the daily returns `(date, r)` of one window (`r` a fraction).
#[allow(clippy::cast_precision_loss)]
fn stats_of(
    id: &'static str,
    label: &'static str,
    base: (Date, f64),
    returns: &[(Date, f64)],
    excluded: u32,
    years: Option<f64>,
) -> WindowStats {
    let n = returns.len();
    let mut out = WindowStats {
        id,
        label,
        covered: true,
        start_date: Some(base.0),
        end_date: returns.last().map(|(d, _)| *d).or(Some(base.0)),
        observations: u32::try_from(n).unwrap_or(u32::MAX),
        excluded,
        ..WindowStats::default()
    };
    if n == 0 {
        return out;
    }
    let pct = |x: f64| x * 100.0;
    let growth: f64 = returns.iter().map(|(_, r)| 1.0 + r).product();
    out.total_return = Some(pct(growth - 1.0));
    if let Some(y) = years.filter(|y| *y >= 1.0) {
        out.cagr = Some(pct(growth.powf(1.0 / y) - 1.0));
    }
    let nf = n as f64;
    let mean = returns.iter().map(|(_, r)| r).sum::<f64>() / nf;
    out.ann_return = Some(pct(mean * SESSIONS_PER_YEAR));
    let up = returns.iter().filter(|(_, r)| *r > 0.0).count() as f64;
    out.up_days = Some(pct(up / nf));
    let (best, worst) = returns.iter().fold((returns[0], returns[0]), |(b, w), x| {
        (
            if x.1 > b.1 { *x } else { b },
            if x.1 < w.1 { *x } else { w },
        )
    });
    out.best_day = Some(pct(best.1));
    out.best_date = Some(best.0);
    out.worst_day = Some(pct(worst.1));
    out.worst_date = Some(worst.0);
    // Drawdown of the compounded index, base = 1 at the base close.
    let (mut level, mut peak, mut peak_date) = (1.0_f64, 1.0_f64, base.0);
    let mut mdd = (0.0_f64, None::<(Date, Date)>);
    for (d, r) in returns {
        level *= 1.0 + r;
        if level > peak {
            peak = level;
            peak_date = *d;
        }
        let dd = level / peak - 1.0;
        if dd < mdd.0 {
            mdd = (dd, Some((peak_date, *d)));
        }
    }
    out.max_drawdown = Some(pct(mdd.0));
    if let Some((p, t)) = mdd.1 {
        out.mdd_peak = Some(p);
        out.mdd_trough = Some(t);
    }
    if n >= 2 {
        let m2 = returns.iter().map(|(_, r)| (r - mean).powi(2)).sum::<f64>();
        let sd = (m2 / (nf - 1.0)).sqrt();
        let vol = sd * SESSIONS_PER_YEAR.sqrt();
        out.ann_vol = Some(pct(vol));
        if vol > 0.0 {
            out.sharpe = Some(mean * SESSIONS_PER_YEAR / vol);
        }
        let down = returns.iter().map(|(_, r)| r.min(0.0).powi(2)).sum::<f64>() / nf;
        let down = down.sqrt() * SESSIONS_PER_YEAR.sqrt();
        if down > 0.0 {
            out.sortino = Some(mean * SESSIONS_PER_YEAR / down);
        }
        if n >= MIN_SHAPE_OBS {
            let pop2 = m2 / nf;
            if pop2 > 0.0 {
                let m3 = returns.iter().map(|(_, r)| (r - mean).powi(3)).sum::<f64>() / nf;
                let m4 = returns.iter().map(|(_, r)| (r - mean).powi(4)).sum::<f64>() / nf;
                out.skew = Some(m3 / pop2.powf(1.5));
                out.kurtosis = Some(m4 / (pop2 * pop2) - 3.0);
            }
            let mut sorted: Vec<f64> = returns.iter().map(|(_, r)| *r).collect();
            sorted.sort_by(f64::total_cmp);
            out.var95 = quantile(&sorted, 0.05).map(|q| pct(-q));
            out.var99 = quantile(&sorted, 0.01).map(|q| pct(-q));
            if let Some(q) = quantile(&sorted, 0.05) {
                let tail: Vec<f64> = sorted.iter().copied().filter(|r| *r <= q).collect();
                if !tail.is_empty() {
                    out.cvar95 = Some(pct(-(tail.iter().sum::<f64>() / tail.len() as f64)));
                }
            }
        }
    }
    out
}

/// The statistics of every window in [`WINDOWS`] (in that order) and the split-like moves
/// left out, both computed from `closes` (any order; the first close of a date is kept).
#[must_use]
pub fn return_stats(closes: &[(Date, f64)]) -> (Vec<WindowStats>, Vec<SplitLikeMove>) {
    let v = clean(closes);
    let mut daily: Vec<(Date, f64)> = Vec::with_capacity(v.len());
    let mut splits = Vec::new();
    for w in v.windows(2) {
        let ratio = w[1].1 / w[0].1;
        if is_split_like(ratio) {
            splits.push(SplitLikeMove {
                date: w[1].0,
                ratio,
            });
        } else {
            daily.push((w[1].0, ratio - 1.0));
        }
    }
    let (Some(first), Some(last)) = (v.first().copied(), v.last().copied()) else {
        let empty = WINDOWS
            .iter()
            .map(|(id, label)| WindowStats {
                id,
                label,
                ..WindowStats::default()
            })
            .collect();
        return (empty, splits);
    };
    let stats = WINDOWS
        .iter()
        .map(|(id, label)| {
            let start = window_start(id, last.0);
            let covered = start.is_none_or(|s| first.0 <= s);
            if !covered {
                return WindowStats {
                    id,
                    label,
                    end_date: Some(last.0),
                    ..WindowStats::default()
                };
            }
            // Base: the last close at or before the start (the first close for MAX).
            let base = match start {
                Some(s) => v
                    .iter()
                    .rev()
                    .find(|(d, _)| *d <= s)
                    .copied()
                    .unwrap_or(first),
                None => first,
            };
            let returns: Vec<(Date, f64)> =
                daily.iter().copied().filter(|(d, _)| *d > base.0).collect();
            let excluded = splits.iter().filter(|s| s.date > base.0).count();
            let days = (last.0 - base.0).get_days();
            let years = (*id != "1M" && *id != "3M" && *id != "6M" && *id != "YTD")
                .then(|| f64::from(days) / 365.25);
            stats_of(
                id,
                label,
                base,
                &returns,
                u32::try_from(excluded).unwrap_or(u32::MAX),
                years,
            )
        })
        .collect();
    (stats, splits)
}

/// Schema of the served `stat.returns` dataset: one `window` row per [`WINDOWS`] entry,
/// then one `split_like` row per left-out move (`date`, `ratio`).
#[must_use]
pub fn stat_schema() -> Schema {
    let f = |n: &str| Field::new(n, DataType::Float64, true);
    let s = |n: &str| Field::new(n, DataType::Utf8, true);
    Schema::new(vec![
        Field::new("kind", DataType::Utf8, false),
        s("window"),
        s("label"),
        Field::new("covered", DataType::Boolean, false),
        s("start_date"),
        s("end_date"),
        Field::new("observations", DataType::UInt32, false),
        f("total_return"),
        f("cagr"),
        f("ann_return"),
        f("ann_vol"),
        f("sharpe"),
        f("sortino"),
        f("skew"),
        f("kurtosis"),
        f("max_drawdown"),
        s("mdd_peak"),
        s("mdd_trough"),
        f("var95"),
        f("var99"),
        f("cvar95"),
        f("best_day"),
        s("best_date"),
        f("worst_day"),
        s("worst_date"),
        f("up_days"),
        Field::new("excluded", DataType::UInt32, false),
        s("date"),
        f("ratio"),
    ])
}

/// The `stat.returns` batch of [`return_stats`].
///
/// # Errors
/// [`ArrowError`] if the columns do not match the schema (a bug).
pub fn stat_batch(
    stats: &[WindowStats],
    splits: &[SplitLikeMove],
) -> Result<RecordBatch, ArrowError> {
    let n = stats.len() + splits.len();
    let day = |x: Option<Date>| x.map(|d| d.to_string());
    let text = |f: &dyn Fn(&WindowStats) -> Option<String>,
                split: &dyn Fn(&SplitLikeMove) -> Option<String>|
     -> ArrayRef {
        let mut b = StringBuilder::new();
        for w in stats {
            b.append_option(f(w));
        }
        for s in splits {
            b.append_option(split(s));
        }
        Arc::new(b.finish())
    };
    let num = |f: &dyn Fn(&WindowStats) -> Option<f64>,
               split: &dyn Fn(&SplitLikeMove) -> Option<f64>|
     -> ArrayRef {
        let mut b = Float64Builder::with_capacity(n);
        for w in stats {
            b.append_option(f(w).filter(|x| x.is_finite()));
        }
        for s in splits {
            b.append_option(split(s).filter(|x| x.is_finite()));
        }
        Arc::new(b.finish())
    };
    let none_t = |_: &SplitLikeMove| None::<String>;
    let none_f = |_: &SplitLikeMove| None::<f64>;
    let mut kind = StringBuilder::new();
    let mut covered = BooleanBuilder::with_capacity(n);
    let mut obs = UInt32Builder::with_capacity(n);
    let mut excluded = UInt32Builder::with_capacity(n);
    for w in stats {
        kind.append_value("window");
        covered.append_value(w.covered);
        obs.append_value(w.observations);
        excluded.append_value(w.excluded);
    }
    for _ in splits {
        kind.append_value("split_like");
        covered.append_value(false);
        obs.append_value(0);
        excluded.append_value(0);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(kind.finish()),
        text(&|w| Some(w.id.to_owned()), &none_t),
        text(&|w| Some(w.label.to_owned()), &none_t),
        Arc::new(covered.finish()),
        text(&|w| day(w.start_date), &none_t),
        text(&|w| day(w.end_date), &none_t),
        Arc::new(obs.finish()),
        num(&|w| w.total_return, &none_f),
        num(&|w| w.cagr, &none_f),
        num(&|w| w.ann_return, &none_f),
        num(&|w| w.ann_vol, &none_f),
        num(&|w| w.sharpe, &none_f),
        num(&|w| w.sortino, &none_f),
        num(&|w| w.skew, &none_f),
        num(&|w| w.kurtosis, &none_f),
        num(&|w| w.max_drawdown, &none_f),
        text(&|w| day(w.mdd_peak), &none_t),
        text(&|w| day(w.mdd_trough), &none_t),
        num(&|w| w.var95, &none_f),
        num(&|w| w.var99, &none_f),
        num(&|w| w.cvar95, &none_f),
        num(&|w| w.best_day, &none_f),
        text(&|w| day(w.best_date), &none_t),
        num(&|w| w.worst_day, &none_f),
        text(&|w| day(w.worst_date), &none_t),
        num(&|w| w.up_days, &none_f),
        Arc::new(excluded.finish()),
        text(&|_| None, &|s| Some(s.date.to_string())),
        num(&|_| None, &|s| Some(s.ratio)),
    ];
    RecordBatch::try_new(Arc::new(stat_schema()), columns)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use arrow_array::{Array, Float64Array, StringArray};
    use jiff::civil::date;

    fn series(start: Date, closes: &[f64]) -> Vec<(Date, f64)> {
        closes
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    start.checked_add(i64::try_from(i).unwrap().days()).unwrap(),
                    *c,
                )
            })
            .collect()
    }

    #[test]
    fn split_like_ratios_are_recognised_and_ordinary_moves_are_not() {
        assert!(is_split_like(0.25));
        assert!(is_split_like(0.5 * 1.01));
        assert!(is_split_like(2.0 / 3.0));
        assert!(is_split_like(10.0));
        assert!(!is_split_like(0.8));
        assert!(!is_split_like(0.62));
        assert!(!is_split_like(1.1));
    }

    #[test]
    fn a_split_is_left_out_and_statistics_match_hand_values() {
        // 10 → 11 (+10 %) → 5.5 (2:1 split) → 4.95 (−10 %) → 5.445 (+10 %).
        let closes = series(date(2026, 1, 1), &[10.0, 11.0, 5.5, 4.95, 5.445]);
        let (stats, splits) = return_stats(&closes);
        assert_eq!(splits.len(), 1);
        assert_eq!(splits[0].date, date(2026, 1, 3));
        let max = stats.iter().find(|w| w.id == "MAX").unwrap();
        assert_eq!(max.observations, 3);
        assert_eq!(max.excluded, 1);
        // 1.1 × 0.9 × 1.1 − 1 = 8.9 %
        assert!((max.total_return.unwrap() - 8.9).abs() < 1e-9);
        assert!((max.best_day.unwrap() - 10.0).abs() < 1e-9);
        assert!((max.worst_day.unwrap() + 10.0).abs() < 1e-9);
        // Peak 1.1 after day 1, trough 0.99 after day 3: −10 %.
        assert!((max.max_drawdown.unwrap() + 10.0).abs() < 1e-9);
        assert_eq!(max.mdd_trough, Some(date(2026, 1, 4)));
        // Too short for 1M: not covered, no numbers.
        let m1 = stats.iter().find(|w| w.id == "1M").unwrap();
        assert!(!m1.covered && m1.total_return.is_none());
        let batch = stat_batch(&stats, &splits).unwrap();
        assert_eq!(batch.num_rows(), WINDOWS.len() + 1);
        let kinds = batch
            .column_by_name("kind")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        assert_eq!(kinds.value(WINDOWS.len()), "split_like");
        let ratio = batch
            .column_by_name("ratio")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert!((ratio.value(WINDOWS.len()) - 0.5).abs() < 1e-12);
        assert!(ratio.is_null(0));
        let total = batch
            .column_by_name("total_return")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert!((total.value(WINDOWS.len() - 1) - 8.9).abs() < 1e-9);
    }

    #[test]
    fn var_and_moments_on_a_symmetric_sample() {
        // Alternating ±1 % for 40 sessions: zero skew, VaR95 ≈ 1 %.
        let mut closes = vec![100.0];
        for i in 0..40 {
            let last = *closes.last().unwrap();
            closes.push(if i % 2 == 0 { last * 1.01 } else { last * 0.99 });
        }
        let (stats, _) = return_stats(&series(date(2025, 1, 1), &closes));
        let max = stats.iter().find(|w| w.id == "MAX").unwrap();
        assert_eq!(max.observations, 40);
        assert!(max.skew.unwrap().abs() < 1e-9);
        assert!((max.var95.unwrap() - 1.0).abs() < 1e-9);
        assert!((max.up_days.unwrap() - 50.0).abs() < 1e-9);
        assert!(max.kurtosis.unwrap() < 0.0);
    }
}
