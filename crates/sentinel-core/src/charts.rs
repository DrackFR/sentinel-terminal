//! Chart and breadth kernels of PersonalBB parity batch J: `SEAS` (seasonality), `HRH`
//! (return histogram), `GV` (realized volatility), `GR` (ratio / spread), `HMS` (rebased
//! multi-security), `GG` (composite panes), `GN` (news markers on sessions), `CIX` (custom
//! basket index) and the `BRDTH` breadth summary of an index's members.
//!
//! Inputs are a listing's **raw, as-traded** stored daily bars (the store never adjusts).
//! A one-day move that looks like a split ([`crate::returns::is_split_like`]) is not a
//! return: every kernel neutralises it (the levels before it are rescaled by the nearest
//! exact split ratio, so the last level equals the last raw close and the day keeps only
//! its residual move) and reports it. Rule D3 is
//! the caller's: the bars passed in are those known at `as_of`.
//!
//! Every kernel is pure and returns plain rows; the `*_batch` functions build the Arrow
//! batches the desktop serves through `fetch_dataset_arrow`.

use std::collections::BTreeMap;
use std::sync::Arc;

use arrow_array::builder::{Float64Builder, Int32Builder, StringBuilder};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{ArrowError, DataType, Field, Schema};
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::Timestamp;

use crate::returns::{nearest_split_ratio, SplitLikeMove, SESSIONS_PER_YEAR};

/// One stored daily bar (raw, as traded).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayBar {
    pub date: Date,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl DayBar {
    /// A bar with only a close (open = high = low = close, no volume).
    #[must_use]
    pub fn close_only(date: Date, close: f64) -> Self {
        Self {
            date,
            open: close,
            high: close,
            low: close,
            close,
            volume: 0.0,
        }
    }
}

/// Sorted bars, the first bar of each date kept, positive finite closes only.
#[must_use]
pub fn clean_bars(bars: &[DayBar]) -> Vec<DayBar> {
    let mut v: Vec<DayBar> = bars
        .iter()
        .copied()
        .filter(|b| b.close.is_finite() && b.close > 0.0)
        .collect();
    v.sort_by_key(|b| b.date);
    v.dedup_by_key(|b| b.date);
    v
}

/// Bars with split-like moves neutralised: every bar before a split-like day is rescaled
/// by the exact split ratio nearest that day's move (the residual stays as the day's
/// return), so the series has no jump and its last bar equals the last raw bar. Returns the rescaled bars (sorted, cleaned) and the moves found.
#[must_use]
pub fn neutralise_splits(bars: &[DayBar]) -> (Vec<DayBar>, Vec<SplitLikeMove>) {
    let mut v = clean_bars(bars);
    let mut moves = Vec::new();
    // Walk from the newest bar back, carrying the factor of the splits seen so far.
    let mut factor = 1.0_f64;
    for i in (0..v.len()).rev() {
        let ratio = (i > 0).then(|| v[i].close / v[i - 1].close);
        let scale = |b: &mut DayBar, f: f64| {
            b.open *= f;
            b.high *= f;
            b.low *= f;
            b.close *= f;
            if f > 0.0 {
                b.volume /= f;
            }
        };
        scale(&mut v[i], factor);
        if let Some((r, exact)) = ratio.and_then(|r| nearest_split_ratio(r).map(|k| (r, k))) {
            moves.push(SplitLikeMove {
                date: v[i].date,
                ratio: r,
            });
            // The exact ratio is the split; the rest of the move is that day's return.
            factor *= exact;
        }
    }
    moves.reverse();
    (v, moves)
}

/// `(date, close)` of split-neutral bars.
#[must_use]
pub fn neutral_closes(bars: &[DayBar]) -> (Vec<(Date, f64)>, Vec<SplitLikeMove>) {
    let (v, moves) = neutralise_splits(bars);
    (v.iter().map(|b| (b.date, b.close)).collect(), moves)
}

pub(crate) fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

pub(crate) fn stdev(xs: &[f64]) -> Option<f64> {
    if xs.len() < 2 {
        return None;
    }
    let m = mean(xs)?;
    let var = xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (xs.len() - 1) as f64;
    Some(var.sqrt())
}

/// Linear-interpolated quantile of sorted values (`q` in `0..=1`).
pub(crate) fn quantile(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let w = pos - lo as f64;
    Some(sorted[lo] * (1.0 - w) + sorted[hi] * w)
}

pub(crate) fn median(xs: &[f64]) -> Option<f64> {
    let mut s = xs.to_vec();
    s.sort_by(f64::total_cmp);
    quantile(&s, 0.5)
}

fn hit_rate(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().filter(|x| **x > 0.0).count() as f64 / xs.len() as f64)
}

// ------------------------------------------------------------------ SEAS

/// One point of a year's seasonal path: % change from the previous year's last close.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeasPoint {
    pub year: i16,
    pub date: Date,
    /// Day of the year (1..=366) on a leap-year axis, so every year shares one x axis.
    pub day: i16,
    /// Fractional change from the base (0.05 = +5 %).
    pub change: f64,
}

/// Day of the year on a leap-year axis (29 Feb = 60, 1 Mar = 61 in every year).
fn axis_day(d: Date) -> i16 {
    let leap = Date::new(2024, d.month(), d.day()).unwrap_or(d);
    leap.day_of_year()
}

/// Each calendar year's path rebased to the previous year's last close, for the last
/// `years` years that have such a base (the current, partial year included).
#[must_use]
pub fn seasonal_paths(closes: &[(Date, f64)], years: usize) -> Vec<SeasPoint> {
    let mut by_year: BTreeMap<i16, Vec<(Date, f64)>> = BTreeMap::new();
    for &(d, c) in closes {
        by_year.entry(d.year()).or_default().push((d, c));
    }
    let mut out = Vec::new();
    let keys: Vec<i16> = by_year.keys().copied().collect();
    let eligible: Vec<i16> = keys
        .iter()
        .copied()
        .filter(|y| by_year.contains_key(&(y - 1)))
        .collect();
    let skip = eligible.len().saturating_sub(years.max(1));
    for y in eligible.into_iter().skip(skip) {
        let Some(base) = by_year.get(&(y - 1)).and_then(|v| v.last()).map(|p| p.1) else {
            continue;
        };
        for &(d, c) in by_year.get(&y).map(Vec::as_slice).unwrap_or_default() {
            out.push(SeasPoint {
                year: y,
                date: d,
                day: axis_day(d),
                change: c / base - 1.0,
            });
        }
    }
    out
}

/// One row of the monthly-return table: a year's 12 monthly returns and its total, or a
/// statistic over the years (`Mean`, `Median`, `% Up`, `Count`).
#[derive(Debug, Clone, PartialEq)]
pub struct SeasMonthRow {
    /// The year (`"2025"`) or the statistic's name.
    pub label: String,
    /// `true` for the statistic rows.
    pub stat: bool,
    /// January..December (fraction, or a share for `% Up`, a count for `Count`).
    pub months: [Option<f64>; 12],
    /// The year's total return (fraction); the statistic over the complete years.
    pub total: Option<f64>,
}

/// The year × month table of monthly returns (last close of a month over the last close
/// of the previous month) with Mean / Median / % Up / Count rows. The month of the last
/// bar is shown but left out of the statistics (it is not complete), and so is its year's
/// total when that year is not over.
#[must_use]
pub fn seasonal_months(closes: &[(Date, f64)]) -> Vec<SeasMonthRow> {
    // Last close of each (year, month).
    let mut month_end: BTreeMap<(i16, i8), f64> = BTreeMap::new();
    for &(d, c) in closes {
        month_end.insert((d.year(), d.month()), c);
    }
    let Some(&(last_y, last_m)) = month_end.keys().next_back() else {
        return Vec::new();
    };
    let prev_of = |y: i16, m: i8| if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let mut years: BTreeMap<i16, [Option<f64>; 12]> = BTreeMap::new();
    let mut per_month: [Vec<f64>; 12] = Default::default();
    for (&(y, m), &c) in &month_end {
        let Some(&p) = month_end.get(&prev_of(y, m)) else {
            continue;
        };
        let r = c / p - 1.0;
        let idx = (m - 1) as usize;
        years.entry(y).or_insert([None; 12])[idx] = Some(r);
        if (y, m) != (last_y, last_m) {
            per_month[idx].push(r);
        }
    }
    let mut totals = Vec::new();
    let mut rows: Vec<SeasMonthRow> = years
        .iter()
        .rev()
        .map(|(&y, months)| {
            let base = month_end.get(&(y - 1, 12));
            let end = month_end
                .range((y, 1)..=(y, 12))
                .next_back()
                .map(|(_, c)| *c);
            let total = base.zip(end).map(|(b, e)| e / b - 1.0);
            if y != last_y || last_m == 12 {
                if let Some(t) = total {
                    totals.push(t);
                }
            }
            SeasMonthRow {
                label: y.to_string(),
                stat: false,
                months: *months,
                total,
            }
        })
        .collect();
    let stat = |label: &str, f: &dyn Fn(&[f64]) -> Option<f64>| SeasMonthRow {
        label: label.to_owned(),
        stat: true,
        months: std::array::from_fn(|i| f(&per_month[i])),
        total: f(&totals),
    };
    let count = |xs: &[f64]| Some(xs.len() as f64);
    rows.push(stat("Mean", &mean));
    rows.push(stat("Median", &median));
    rows.push(stat("% Up", &hit_rate));
    rows.push(stat("Count", &count));
    rows
}

/// Daily-return statistics by weekday (Monday..Friday).
#[derive(Debug, Clone, PartialEq)]
pub struct WeekdayStat {
    pub weekday: &'static str,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    pub hit_rate: Option<f64>,
    pub count: u32,
}

/// The weekday profile of daily returns between consecutive stored sessions.
#[must_use]
pub fn weekday_profile(closes: &[(Date, f64)]) -> Vec<WeekdayStat> {
    const DAYS: [(Weekday, &str); 5] = [
        (Weekday::Monday, "Mon"),
        (Weekday::Tuesday, "Tue"),
        (Weekday::Wednesday, "Wed"),
        (Weekday::Thursday, "Thu"),
        (Weekday::Friday, "Fri"),
    ];
    let mut buckets: [Vec<f64>; 5] = Default::default();
    for w in closes.windows(2) {
        let r = w[1].1 / w[0].1 - 1.0;
        if let Some(i) = DAYS.iter().position(|(d, _)| *d == w[1].0.weekday()) {
            buckets[i].push(r);
        }
    }
    DAYS.iter()
        .zip(buckets.iter())
        .map(|((_, name), xs)| WeekdayStat {
            weekday: name,
            mean: mean(xs),
            median: median(xs),
            hit_rate: hit_rate(xs),
            count: u32::try_from(xs.len()).unwrap_or(u32::MAX),
        })
        .collect()
}

// ------------------------------------------------------------------ HRH

/// Return frequency of `HRH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
}

impl Freq {
    /// Periods per year (annualisation).
    #[must_use]
    pub const fn per_year(self) -> f64 {
        match self {
            Self::Daily => SESSIONS_PER_YEAR,
            Self::Weekly => 52.0,
            Self::Monthly => 12.0,
        }
    }
}

/// Closes sampled at `freq`: every close, the last close of each ISO week, or of each
/// month.
#[must_use]
pub fn sample(closes: &[(Date, f64)], freq: Freq) -> Vec<(Date, f64)> {
    match freq {
        Freq::Daily => closes.to_vec(),
        Freq::Weekly | Freq::Monthly => {
            let mut out: Vec<(Date, f64)> = Vec::new();
            let key = |d: Date| match freq {
                Freq::Weekly => {
                    let w = d.iso_week_date();
                    (w.year(), w.week())
                }
                _ => (d.year(), d.month()),
            };
            for &(d, c) in closes {
                match out.last_mut() {
                    Some(last) if key(last.0) == key(d) => *last = (d, c),
                    _ => out.push((d, c)),
                }
            }
            out
        }
    }
}

/// One histogram bin with the count a fitted normal would put in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bin {
    pub lo: f64,
    pub hi: f64,
    pub count: u32,
    pub normal: f64,
}

/// Distribution statistics of `HRH` (returns as fractions).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DistStats {
    pub n: u32,
    pub mean: Option<f64>,
    pub stdev: Option<f64>,
    pub ann_vol: Option<f64>,
    pub skew: Option<f64>,
    /// Excess kurtosis.
    pub kurtosis: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub p01: Option<f64>,
    pub p05: Option<f64>,
    pub p25: Option<f64>,
    pub p50: Option<f64>,
    pub p75: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    /// Historical VaR / CVaR at 95 %, as a positive loss.
    pub var95: Option<f64>,
    pub cvar95: Option<f64>,
    /// Jarque-Bera statistic (normality: ~6 is the 5 % critical value).
    pub jarque_bera: Option<f64>,
    /// The latest return, its z-score and its percentile rank (0..=1).
    pub last: Option<f64>,
    pub last_date: Option<Date>,
    pub last_z: Option<f64>,
    pub last_rank: Option<f64>,
    /// Share of returns beyond ±2 σ (normal: 4.6 %).
    pub tail_2s: Option<f64>,
}

/// Histogram and statistics of the returns of `closes` sampled at `freq` (simple or log
/// returns), with `bins` equal-width bins over the observed range.
#[must_use]
pub fn return_histogram(
    closes: &[(Date, f64)],
    freq: Freq,
    log: bool,
    bins: usize,
) -> (Vec<Bin>, DistStats) {
    let s = sample(closes, freq);
    let rets: Vec<(Date, f64)> = s
        .windows(2)
        .map(|w| {
            let r = w[1].1 / w[0].1;
            (w[1].0, if log { r.ln() } else { r - 1.0 })
        })
        .filter(|(_, r)| r.is_finite())
        .collect();
    let xs: Vec<f64> = rets.iter().map(|r| r.1).collect();
    let mut st = DistStats {
        n: u32::try_from(xs.len()).unwrap_or(u32::MAX),
        ..DistStats::default()
    };
    if xs.len() < 2 {
        return (Vec::new(), st);
    }
    let m = mean(&xs).unwrap_or(0.0);
    let sd = stdev(&xs).unwrap_or(0.0);
    let mut sorted = xs.clone();
    sorted.sort_by(f64::total_cmp);
    let n = xs.len() as f64;
    st.mean = Some(m);
    st.stdev = Some(sd);
    st.ann_vol = Some(sd * freq.per_year().sqrt());
    if sd > 0.0 {
        let m3 = xs.iter().map(|x| ((x - m) / sd).powi(3)).sum::<f64>() / n;
        let m4 = xs.iter().map(|x| ((x - m) / sd).powi(4)).sum::<f64>() / n;
        st.skew = Some(m3);
        st.kurtosis = Some(m4 - 3.0);
        st.jarque_bera = Some(n / 6.0 * (m3 * m3 + (m4 - 3.0).powi(2) / 4.0));
        st.tail_2s = Some(xs.iter().filter(|x| ((*x - m) / sd).abs() > 2.0).count() as f64 / n);
    }
    st.min = sorted.first().copied();
    st.max = sorted.last().copied();
    st.p01 = quantile(&sorted, 0.01);
    st.p05 = quantile(&sorted, 0.05);
    st.p25 = quantile(&sorted, 0.25);
    st.p50 = quantile(&sorted, 0.5);
    st.p75 = quantile(&sorted, 0.75);
    st.p95 = quantile(&sorted, 0.95);
    st.p99 = quantile(&sorted, 0.99);
    st.var95 = st.p05.map(|q| -q);
    st.cvar95 = st.p05.and_then(|q| {
        let tail: Vec<f64> = sorted.iter().copied().filter(|x| *x <= q).collect();
        mean(&tail).map(|v| -v)
    });
    if let Some(&(d, last)) = rets.last() {
        st.last = Some(last);
        st.last_date = Some(d);
        st.last_z = (sd > 0.0).then(|| (last - m) / sd);
        st.last_rank = Some(sorted.iter().filter(|x| **x <= last).count() as f64 / n);
    }
    let bins = bins.clamp(5, 200);
    let (lo, hi) = (sorted[0], sorted[sorted.len() - 1]);
    if hi <= lo {
        return (Vec::new(), st);
    }
    let width = (hi - lo) / bins as f64;
    let mut counts = vec![0u32; bins];
    for x in &xs {
        let i = (((x - lo) / width) as usize).min(bins - 1);
        counts[i] += 1;
    }
    let cdf = |x: f64| normal_cdf((x - m) / sd);
    let out = counts
        .iter()
        .enumerate()
        .map(|(i, &count)| {
            let a = lo + width * i as f64;
            let b = a + width;
            Bin {
                lo: a,
                hi: b,
                count,
                normal: if sd > 0.0 { n * (cdf(b) - cdf(a)) } else { 0.0 },
            }
        })
        .collect();
    (out, st)
}

/// Standard normal CDF (Abramowitz-Stegun 7.1.26 erf, |error| < 1.5e-7).
#[must_use]
pub fn normal_cdf(z: f64) -> f64 {
    let x = z / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-x * x).exp();
    let erf = if x >= 0.0 { y } else { -y };
    0.5 * (1.0 + erf)
}

// ------------------------------------------------------------------ GV / GG

/// Windows of the `GV` realized-volatility lines (sessions).
pub const VOL_WINDOWS: [usize; 4] = [10, 20, 60, 120];

/// One `GV` row: the close and the annualised realized volatilities (fractions).
#[derive(Debug, Clone, PartialEq)]
pub struct VolRow {
    pub date: Date,
    pub close: f64,
    /// Close-to-close, one per [`VOL_WINDOWS`].
    pub vol: [Option<f64>; 4],
    /// Parkinson high-low estimator over 20 sessions.
    pub parkinson_20: Option<f64>,
}

/// Rolling annualised volatility of log returns (√252) per window, and the 20-session
/// Parkinson estimator. Bars must be split-neutral ([`neutralise_splits`]).
#[must_use]
pub fn realized_vol(bars: &[DayBar]) -> Vec<VolRow> {
    let rets: Vec<f64> = bars
        .windows(2)
        .map(|w| (w[1].close / w[0].close).ln())
        .collect();
    let hl: Vec<Option<f64>> = bars
        .iter()
        .map(|b| {
            (b.high > 0.0 && b.low > 0.0 && b.high >= b.low).then(|| (b.high / b.low).ln().powi(2))
        })
        .collect();
    let ann = SESSIONS_PER_YEAR.sqrt();
    bars.iter()
        .enumerate()
        .map(|(i, b)| {
            let vol = std::array::from_fn(|k| {
                let n = VOL_WINDOWS[k];
                // Returns ending at bar i: rets[i-n..i].
                (i >= n)
                    .then(|| stdev(&rets[i - n..i]).map(|s| s * ann))
                    .flatten()
            });
            let parkinson_20 = (i + 1 >= 20)
                .then(|| {
                    let w: Vec<f64> = hl[i + 1 - 20..=i].iter().flatten().copied().collect();
                    (w.len() == 20 && w.iter().any(|x| *x > 0.0)).then(|| {
                        (w.iter().sum::<f64>() / (20.0 * 4.0 * std::f64::consts::LN_2)).sqrt() * ann
                    })
                })
                .flatten();
            VolRow {
                date: b.date,
                close: b.close,
                vol,
                parkinson_20,
            }
        })
        .collect()
}

fn sma(closes: &[f64], i: usize, n: usize) -> Option<f64> {
    (i + 1 >= n).then(|| closes[i + 1 - n..=i].iter().sum::<f64>() / n as f64)
}

/// One `GG` row: price with its 50/200-session averages, volume, 20-session realized
/// volatility and the drawdown from the running peak.
#[derive(Debug, Clone, PartialEq)]
pub struct CompositeRow {
    pub date: Date,
    pub close: f64,
    pub sma50: Option<f64>,
    pub sma200: Option<f64>,
    pub volume: f64,
    pub vol20: Option<f64>,
    /// Fraction ≤ 0.
    pub drawdown: f64,
}

/// The `GG` panes over split-neutral bars.
#[must_use]
pub fn composite(bars: &[DayBar]) -> Vec<CompositeRow> {
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let vols = realized_vol(bars);
    let mut peak = f64::MIN;
    bars.iter()
        .enumerate()
        .map(|(i, b)| {
            peak = peak.max(b.close);
            CompositeRow {
                date: b.date,
                close: b.close,
                sma50: sma(&closes, i, 50),
                sma200: sma(&closes, i, 200),
                volume: b.volume,
                vol20: vols.get(i).and_then(|v| v.vol[1]),
                drawdown: b.close / peak - 1.0,
            }
        })
        .collect()
}

// ------------------------------------------------------------------ GR / HMS

/// One `GR` row on a session both listings traded.
#[derive(Debug, Clone, PartialEq)]
pub struct RatioRow {
    pub date: Date,
    pub a: f64,
    pub b: f64,
    pub ratio: f64,
    pub spread: f64,
    /// Both legs rebased to 100 at the first common session.
    pub a_rebased: f64,
    pub b_rebased: f64,
    /// z-score of the ratio over the previous `z_window` sessions (inclusive).
    pub ratio_z: Option<f64>,
}

/// Ratio `a / b`, spread `a − b`, rebased legs and the rolling z-score of the ratio, on the
/// sessions both series have.
#[must_use]
pub fn ratio_series(a: &[(Date, f64)], b: &[(Date, f64)], z_window: usize) -> Vec<RatioRow> {
    let bm: BTreeMap<Date, f64> = b.iter().copied().collect();
    let joined: Vec<(Date, f64, f64)> = a
        .iter()
        .filter_map(|&(d, x)| bm.get(&d).map(|&y| (d, x, y)))
        .collect();
    let Some(&(_, a0, b0)) = joined.first() else {
        return Vec::new();
    };
    let ratios: Vec<f64> = joined.iter().map(|(_, x, y)| x / y).collect();
    let z_window = z_window.max(2);
    joined
        .iter()
        .enumerate()
        .map(|(i, &(d, x, y))| {
            let ratio_z = (i + 1 >= z_window)
                .then(|| {
                    let w = &ratios[i + 1 - z_window..=i];
                    let m = mean(w)?;
                    let s = stdev(w)?;
                    (s > 0.0).then(|| (ratios[i] - m) / s)
                })
                .flatten();
            RatioRow {
                date: d,
                a: x,
                b: y,
                ratio: ratios[i],
                spread: x - y,
                a_rebased: x / a0 * 100.0,
                b_rebased: y / b0 * 100.0,
                ratio_z,
            }
        })
        .collect()
}

/// One rebased point of a `HMS` series.
#[derive(Debug, Clone, PartialEq)]
pub struct RebasedPoint {
    /// Index of the series in the input.
    pub series: usize,
    pub date: Date,
    pub value: f64,
}

/// Every series rebased to 100 at the first date on or after `from` that all of them
/// have (the common start), points from that date on.
#[must_use]
pub fn rebase_common(series: &[Vec<(Date, f64)>], from: Option<Date>) -> Vec<RebasedPoint> {
    if series.is_empty() || series.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let maps: Vec<BTreeMap<Date, f64>> =
        series.iter().map(|s| s.iter().copied().collect()).collect();
    let start = series[0]
        .iter()
        .map(|p| p.0)
        .filter(|d| from.is_none_or(|f| *d >= f))
        .find(|d| maps.iter().all(|m| m.contains_key(d)));
    let Some(start) = start else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (i, m) in maps.iter().enumerate() {
        let Some(&base) = m.get(&start) else {
            continue;
        };
        for (&d, &c) in m.range(start..) {
            out.push(RebasedPoint {
                series: i,
                date: d,
                value: c / base * 100.0,
            });
        }
    }
    out
}

// ------------------------------------------------------------------ GN

/// The session each instant falls on: the first stored session on or after the instant's
/// local date in `tz`, or the last session when the instant is after every stored one.
/// `sessions` sorted ascending. `None` for an instant before the first session.
#[must_use]
pub fn session_of(sessions: &[Date], at: Timestamp, tz: &TimeZone) -> Option<Date> {
    let local = at.to_zoned_datetime(tz.clone()).date();
    let first = *sessions.first()?;
    if local < first {
        return None;
    }
    let i = sessions.partition_point(|d| *d < local);
    sessions.get(i).or_else(|| sessions.last()).copied()
}

// ------------------------------------------------------------------ CIX

/// Weighting of a `CIX` basket.
#[derive(Debug, Clone, PartialEq)]
pub enum Weighting {
    /// Every member the same weight at each rebalance.
    Equal,
    /// Equal units (weights proportional to price at each rebalance).
    Price,
    /// Fixed target weights (normalised to sum to 1).
    Fixed(Vec<f64>),
    /// Weights proportional to the inverse of the 60-session realized volatility at each
    /// rebalance (equal while a member has too little history).
    InverseVol,
}

/// Rebalancing calendar of a `CIX` basket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rebalance {
    /// Buy and hold from the start.
    None,
    Monthly,
    Quarterly,
    Annual,
}

/// One member of a computed basket.
#[derive(Debug, Clone, PartialEq)]
pub struct BasketMember {
    /// Target weight at the last rebalance.
    pub target: f64,
    /// Weight at the last session (after drift).
    pub current: f64,
    /// Member price return over the index's life.
    pub total_return: f64,
}

/// A computed basket: the index levels and the members.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Basket {
    pub levels: Vec<(Date, f64)>,
    pub members: Vec<BasketMember>,
    pub rebalances: u32,
    pub total_return: Option<f64>,
    pub cagr: Option<f64>,
    pub ann_vol: Option<f64>,
    pub max_drawdown: Option<f64>,
}

fn period_key(d: Date, r: Rebalance) -> i32 {
    let (y, m) = (i32::from(d.year()), i32::from(d.month()));
    match r {
        Rebalance::None => 0,
        Rebalance::Monthly => y * 12 + m,
        Rebalance::Quarterly => y * 4 + (m - 1) / 3,
        Rebalance::Annual => y,
    }
}

/// A basket index over the sessions every member traded (from the first such session on
/// or after `from`), starting at `base`. Members are split-neutral close series.
#[must_use]
pub fn basket_index(
    members: &[Vec<(Date, f64)>],
    weighting: &Weighting,
    rebalance: Rebalance,
    from: Option<Date>,
    base: f64,
) -> Basket {
    if members.is_empty() || members.iter().any(Vec::is_empty) {
        return Basket::default();
    }
    let maps: Vec<BTreeMap<Date, f64>> = members
        .iter()
        .map(|s| s.iter().copied().collect())
        .collect();
    let dates: Vec<Date> = members[0]
        .iter()
        .map(|p| p.0)
        .filter(|d| from.is_none_or(|f| *d >= f))
        .filter(|d| maps.iter().all(|m| m.contains_key(d)))
        .collect();
    if dates.is_empty() {
        return Basket::default();
    }
    let k = members.len();
    let px = |i: usize, d: &Date| maps[i].get(d).copied().unwrap_or(f64::NAN);
    let targets = |t: usize| -> Vec<f64> {
        let raw: Vec<f64> = match weighting {
            Weighting::Equal => vec![1.0; k],
            Weighting::Price => (0..k).map(|i| px(i, &dates[t])).collect(),
            Weighting::Fixed(w) => (0..k)
                .map(|i| w.get(i).copied().unwrap_or(0.0).max(0.0))
                .collect(),
            Weighting::InverseVol => (0..k)
                .map(|i| {
                    let hist: Vec<f64> = maps[i]
                        .range(..=dates[t])
                        .rev()
                        .take(61)
                        .map(|p| *p.1)
                        .collect();
                    let rets: Vec<f64> = hist.windows(2).map(|w| (w[0] / w[1]).ln()).collect();
                    match stdev(&rets) {
                        Some(s) if rets.len() >= 20 && s > 0.0 => 1.0 / s,
                        _ => f64::NAN,
                    }
                })
                .collect(),
        };
        let raw: Vec<f64> = if raw.iter().any(|x| !x.is_finite()) {
            vec![1.0; k]
        } else {
            raw
        };
        let sum: f64 = raw.iter().sum();
        if sum > 0.0 {
            raw.iter().map(|x| x / sum).collect()
        } else {
            vec![1.0 / k as f64; k]
        }
    };
    let mut level = base;
    let mut target = targets(0);
    let mut units: Vec<f64> = (0..k)
        .map(|i| level * target[i] / px(i, &dates[0]))
        .collect();
    let mut levels = Vec::with_capacity(dates.len());
    let mut rebalances = 0u32;
    for (t, d) in dates.iter().enumerate() {
        level = (0..k).map(|i| units[i] * px(i, d)).sum();
        if t > 0
            && rebalance != Rebalance::None
            && period_key(*d, rebalance) != period_key(dates[t - 1], rebalance)
        {
            target = targets(t);
            units = (0..k).map(|i| level * target[i] / px(i, d)).collect();
            rebalances += 1;
        }
        levels.push((*d, level));
    }
    let last = dates[dates.len() - 1];
    let first = dates[0];
    let current: Vec<f64> = (0..k).map(|i| units[i] * px(i, &last) / level).collect();
    let members_out = (0..k)
        .map(|i| BasketMember {
            target: target[i],
            current: current[i],
            total_return: px(i, &last) / px(i, &first) - 1.0,
        })
        .collect();
    let rets: Vec<f64> = levels.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
    let mut peak = f64::MIN;
    let mut mdd = 0.0_f64;
    for &(_, l) in &levels {
        peak = peak.max(l);
        mdd = mdd.min(l / peak - 1.0);
    }
    let total = level / base - 1.0;
    let days = (last - first).get_days();
    let years = f64::from(days) / 365.25;
    Basket {
        levels,
        members: members_out,
        rebalances,
        total_return: Some(total),
        cagr: (years >= 1.0).then(|| (1.0 + total).powf(1.0 / years) - 1.0),
        ann_vol: stdev(&rets).map(|s| s * SESSIONS_PER_YEAR.sqrt()),
        max_drawdown: Some(mdd),
    }
}

// ------------------------------------------------------------------ BRDTH

/// One index member as the screener reports it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BreadthMember {
    pub ticker: String,
    pub name: Option<String>,
    pub sector: Option<String>,
    pub close: Option<f64>,
    /// Day change, percent.
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
    pub traded_value: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub sma20: Option<f64>,
    pub sma50: Option<f64>,
    pub sma200: Option<f64>,
    pub high_52w: Option<f64>,
    pub low_52w: Option<f64>,
    pub high_1m: Option<f64>,
    pub low_1m: Option<f64>,
    /// Performance, percent.
    pub perf_1m: Option<f64>,
    pub perf_3m: Option<f64>,
}

/// Today's breadth readings of a universe (PersonalBB `breadth.snapshot`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BreadthSummary {
    pub members: u32,
    pub advancers: u32,
    pub decliners: u32,
    pub unchanged: u32,
    /// `(A − D) / (A + D)`.
    pub net_advance_ratio: Option<f64>,
    /// Shares of members with a reading, 0..=1.
    pub above_sma20: Option<f64>,
    pub above_sma50: Option<f64>,
    pub above_sma200: Option<f64>,
    pub new_highs_52w: u32,
    pub new_lows_52w: u32,
    pub new_highs_1m: u32,
    pub new_lows_1m: u32,
    pub up_1m: Option<f64>,
    pub up_3m: Option<f64>,
    /// Traded value of advancers over decliners.
    pub up_down_volume: Option<f64>,
    /// Arms index: `(A / D) / (up value / down value)`.
    pub trin: Option<f64>,
    /// Equal-weight mean day change, percent.
    pub mean_change_pct: Option<f64>,
}

fn share(flags: impl Iterator<Item = Option<bool>>) -> Option<f64> {
    let (mut yes, mut n) = (0u32, 0u32);
    for f in flags.flatten() {
        n += 1;
        yes += u32::from(f);
    }
    (n > 0).then(|| f64::from(yes) / f64::from(n))
}

/// The breadth summary of a member list. A new high (low) is a session high at or above
/// (low at or below) the trailing high (low) the screener reports, which includes today.
#[must_use]
pub fn breadth_summary(rows: &[BreadthMember]) -> BreadthSummary {
    let mut s = BreadthSummary {
        members: u32::try_from(rows.len()).unwrap_or(u32::MAX),
        ..BreadthSummary::default()
    };
    let (mut up_val, mut dn_val) = (0.0_f64, 0.0_f64);
    let mut changes = Vec::new();
    for r in rows {
        match r.change_pct {
            Some(c) if c > 0.0 => {
                s.advancers += 1;
                up_val += r.traded_value.unwrap_or(0.0);
            }
            Some(c) if c < 0.0 => {
                s.decliners += 1;
                dn_val += r.traded_value.unwrap_or(0.0);
            }
            Some(_) => s.unchanged += 1,
            None => {}
        }
        if let Some(c) = r.change_pct {
            changes.push(c);
        }
        let at_or_above = |x: Option<f64>, y: Option<f64>| x.zip(y).map(|(x, y)| x >= y);
        let at_or_below = |x: Option<f64>, y: Option<f64>| x.zip(y).map(|(x, y)| x <= y);
        s.new_highs_52w += u32::from(at_or_above(r.high, r.high_52w) == Some(true));
        s.new_lows_52w += u32::from(at_or_below(r.low, r.low_52w) == Some(true));
        s.new_highs_1m += u32::from(at_or_above(r.high, r.high_1m) == Some(true));
        s.new_lows_1m += u32::from(at_or_below(r.low, r.low_1m) == Some(true));
    }
    let above = |f: fn(&BreadthMember) -> Option<f64>| {
        share(rows.iter().map(|r| r.close.zip(f(r)).map(|(c, m)| c > m)))
    };
    s.above_sma20 = above(|r| r.sma20);
    s.above_sma50 = above(|r| r.sma50);
    s.above_sma200 = above(|r| r.sma200);
    s.up_1m = share(rows.iter().map(|r| r.perf_1m.map(|p| p > 0.0)));
    s.up_3m = share(rows.iter().map(|r| r.perf_3m.map(|p| p > 0.0)));
    let (a, d) = (f64::from(s.advancers), f64::from(s.decliners));
    s.net_advance_ratio = (a + d > 0.0).then(|| (a - d) / (a + d));
    s.up_down_volume = (dn_val > 0.0).then(|| up_val / dn_val);
    s.trin = s
        .up_down_volume
        .filter(|v| *v > 0.0 && d > 0.0)
        .map(|v| (a / d) / v);
    s.mean_change_pct = mean(&changes);
    s
}

// ------------------------------------------------------------------ Arrow

/// One column of a [`table`].
pub(crate) enum Col {
    F64(Vec<Option<f64>>),
    I32(Vec<Option<i32>>),
    Str(Vec<Option<String>>),
}

pub(crate) fn table(cols: Vec<(&str, Col)>) -> Result<RecordBatch, ArrowError> {
    let mut fields = Vec::with_capacity(cols.len());
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(cols.len());
    for (name, col) in cols {
        match col {
            Col::F64(v) => {
                fields.push(Field::new(name, DataType::Float64, true));
                let mut b = Float64Builder::with_capacity(v.len());
                for x in v {
                    b.append_option(x.filter(|x| x.is_finite()));
                }
                arrays.push(Arc::new(b.finish()));
            }
            Col::I32(v) => {
                fields.push(Field::new(name, DataType::Int32, true));
                let mut b = Int32Builder::with_capacity(v.len());
                for x in v {
                    b.append_option(x);
                }
                arrays.push(Arc::new(b.finish()));
            }
            Col::Str(v) => {
                fields.push(Field::new(name, DataType::Utf8, true));
                let mut b = StringBuilder::new();
                for x in v {
                    b.append_option(x);
                }
                arrays.push(Arc::new(b.finish()));
            }
        }
    }
    RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays)
}

pub(crate) fn dates<T>(rows: &[T], f: impl Fn(&T) -> Date) -> Col {
    Col::Str(rows.iter().map(|r| Some(f(r).to_string())).collect())
}

pub(crate) fn nums<T>(rows: &[T], f: impl Fn(&T) -> Option<f64>) -> Col {
    Col::F64(rows.iter().map(f).collect())
}

/// `seas.paths`: `year`, `date`, `day`, `change`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn seas_paths_batch(points: &[SeasPoint]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        (
            "year",
            Col::I32(points.iter().map(|p| Some(i32::from(p.year))).collect()),
        ),
        ("date", dates(points, |p| p.date)),
        (
            "day",
            Col::I32(points.iter().map(|p| Some(i32::from(p.day))).collect()),
        ),
        ("change", nums(points, |p| Some(p.change))),
    ])
}

/// `seas.months`: `label`, `stat` (`"1"`/`"0"`), `m01`..`m12`, `total`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn seas_months_batch(rows: &[SeasMonthRow]) -> Result<RecordBatch, ArrowError> {
    const NAMES: [&str; 12] = [
        "m01", "m02", "m03", "m04", "m05", "m06", "m07", "m08", "m09", "m10", "m11", "m12",
    ];
    let mut cols = vec![
        (
            "label",
            Col::Str(rows.iter().map(|r| Some(r.label.clone())).collect()),
        ),
        (
            "stat",
            Col::I32(rows.iter().map(|r| Some(i32::from(r.stat))).collect()),
        ),
    ];
    for (i, name) in NAMES.iter().enumerate() {
        cols.push((name, nums(rows, |r| r.months[i])));
    }
    cols.push(("total", nums(rows, |r| r.total)));
    table(cols)
}

/// `seas.weekdays`: `weekday`, `mean`, `median`, `hit_rate`, `count`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn seas_weekdays_batch(rows: &[WeekdayStat]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        (
            "weekday",
            Col::Str(rows.iter().map(|r| Some(r.weekday.to_owned())).collect()),
        ),
        ("mean", nums(rows, |r| r.mean)),
        ("median", nums(rows, |r| r.median)),
        ("hit_rate", nums(rows, |r| r.hit_rate)),
        (
            "count",
            Col::I32(rows.iter().map(|r| i32::try_from(r.count).ok()).collect()),
        ),
    ])
}

/// `hrh.histogram`: one row per bin (`lo`, `hi`, `count`, `normal`). The statistics ride
/// [`hrh_stats_rows`].
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn hrh_bins_batch(bins: &[Bin]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("lo", nums(bins, |b| Some(b.lo))),
        ("hi", nums(bins, |b| Some(b.hi))),
        (
            "count",
            Col::I32(bins.iter().map(|b| i32::try_from(b.count).ok()).collect()),
        ),
        ("normal", nums(bins, |b| Some(b.normal))),
    ])
}

/// The `HRH` statistics as `(name, value)` pairs, in display order.
#[must_use]
pub fn hrh_stats_rows(st: &DistStats) -> Vec<(&'static str, Option<f64>)> {
    vec![
        ("n", Some(f64::from(st.n))),
        ("mean", st.mean),
        ("stdev", st.stdev),
        ("ann_vol", st.ann_vol),
        ("skew", st.skew),
        ("kurtosis", st.kurtosis),
        ("jarque_bera", st.jarque_bera),
        ("tail_2s", st.tail_2s),
        ("min", st.min),
        ("p01", st.p01),
        ("p05", st.p05),
        ("p25", st.p25),
        ("p50", st.p50),
        ("p75", st.p75),
        ("p95", st.p95),
        ("p99", st.p99),
        ("max", st.max),
        ("var95", st.var95),
        ("cvar95", st.cvar95),
        ("last", st.last),
        ("last_z", st.last_z),
        ("last_rank", st.last_rank),
    ]
}

/// `gv.vol`: `date`, `close`, `vol10`, `vol20`, `vol60`, `vol120`, `parkinson20`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn gv_batch(rows: &[VolRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("close", nums(rows, |r| Some(r.close))),
        ("vol10", nums(rows, |r| r.vol[0])),
        ("vol20", nums(rows, |r| r.vol[1])),
        ("vol60", nums(rows, |r| r.vol[2])),
        ("vol120", nums(rows, |r| r.vol[3])),
        ("parkinson20", nums(rows, |r| r.parkinson_20)),
    ])
}

/// `gg.panels`: `date`, `close`, `sma50`, `sma200`, `volume`, `vol20`, `drawdown`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn gg_batch(rows: &[CompositeRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("close", nums(rows, |r| Some(r.close))),
        ("sma50", nums(rows, |r| r.sma50)),
        ("sma200", nums(rows, |r| r.sma200)),
        ("volume", nums(rows, |r| Some(r.volume))),
        ("vol20", nums(rows, |r| r.vol20)),
        ("drawdown", nums(rows, |r| Some(r.drawdown))),
    ])
}

/// `gr.ratio`: `date`, `a`, `b`, `ratio`, `spread`, `a_rebased`, `b_rebased`, `ratio_z`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn gr_batch(rows: &[RatioRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("a", nums(rows, |r| Some(r.a))),
        ("b", nums(rows, |r| Some(r.b))),
        ("ratio", nums(rows, |r| Some(r.ratio))),
        ("spread", nums(rows, |r| Some(r.spread))),
        ("a_rebased", nums(rows, |r| Some(r.a_rebased))),
        ("b_rebased", nums(rows, |r| Some(r.b_rebased))),
        ("ratio_z", nums(rows, |r| r.ratio_z)),
    ])
}

/// `hms.rebased`: `key` (the series' FIGI), `date`, `value`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn hms_batch(points: &[RebasedPoint], keys: &[String]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        (
            "key",
            Col::Str(points.iter().map(|p| keys.get(p.series).cloned()).collect()),
        ),
        ("date", dates(points, |p| p.date)),
        ("value", nums(points, |p| Some(p.value))),
    ])
}

/// `cix.index`: `date`, `level`, `drawdown`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn cix_levels_batch(b: &Basket) -> Result<RecordBatch, ArrowError> {
    let mut peak = f64::MIN;
    let dd: Vec<Option<f64>> = b
        .levels
        .iter()
        .map(|&(_, l)| {
            peak = peak.max(l);
            Some(l / peak - 1.0)
        })
        .collect();
    table(vec![
        ("date", dates(&b.levels, |p| p.0)),
        ("level", nums(&b.levels, |p| Some(p.1))),
        ("drawdown", Col::F64(dd)),
    ])
}

/// `cix.members`: `key`, `target`, `current`, `total_return`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn cix_members_batch(b: &Basket, keys: &[String]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        (
            "key",
            Col::Str((0..b.members.len()).map(|i| keys.get(i).cloned()).collect()),
        ),
        ("target", nums(&b.members, |m| Some(m.target))),
        ("current", nums(&b.members, |m| Some(m.current))),
        ("total_return", nums(&b.members, |m| Some(m.total_return))),
    ])
}

/// `gn.markers`: `date` (session), `index` (position of the story in the input).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn markers_batch(markers: &[(Date, usize)]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(markers, |m| m.0)),
        (
            "index",
            Col::I32(markers.iter().map(|m| i32::try_from(m.1).ok()).collect()),
        ),
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn splits_are_neutralised_and_the_last_close_kept() {
        let bars = [
            DayBar::close_only(d(2026, 1, 5), 100.0),
            DayBar::close_only(d(2026, 1, 6), 102.0),
            DayBar::close_only(d(2026, 1, 7), 51.0),
            DayBar::close_only(d(2026, 1, 8), 52.0),
        ];
        let (v, moves) = neutralise_splits(&bars);
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].date, d(2026, 1, 7));
        assert!(near(v[3].close, 52.0));
        assert!(near(v[2].close, 51.0));
        assert!(near(v[1].close, 51.0));
        assert!(near(v[0].close, 50.0));
    }

    #[test]
    fn seasonal_paths_rebase_to_the_prior_year_end() {
        let closes = [
            (d(2024, 12, 31), 100.0),
            (d(2025, 1, 2), 110.0),
            (d(2025, 12, 31), 120.0),
            (d(2026, 3, 2), 90.0),
        ];
        let p = seasonal_paths(&closes, 10);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].year, 2025);
        assert!(near(p[0].change, 0.10));
        assert!(near(p[2].change, -0.25));
        assert_eq!(p[2].day, 62); // 2 Mar on the leap axis
    }

    #[test]
    fn monthly_table_has_year_rows_and_statistics() {
        let closes = [
            (d(2024, 12, 31), 100.0),
            (d(2025, 1, 31), 110.0),
            (d(2025, 2, 28), 99.0),
            (d(2025, 12, 31), 120.0),
            (d(2026, 1, 30), 132.0),
            (d(2026, 2, 3), 66.0),
        ];
        let rows = seasonal_months(&closes);
        assert_eq!(rows[0].label, "2026");
        assert!(near(rows[0].months[0].unwrap(), 0.10));
        let mean_row = rows.iter().find(|r| r.label == "Mean").unwrap();
        // January: 2025 and 2026 (+10 % both); February 2026 is the open month.
        assert!(near(mean_row.months[0].unwrap(), 0.10));
        assert!(near(mean_row.months[1].unwrap(), -0.10));
        // Totals: 2025 only (2026 not over).
        assert!(near(mean_row.total.unwrap(), 0.20));
    }

    #[test]
    fn histogram_counts_every_return_and_fits_a_normal() {
        let mut closes = Vec::new();
        let mut c = 100.0;
        let mut day = d(2025, 1, 1);
        for i in 0..300 {
            c *= 1.0 + [0.01, -0.02, 0.015, -0.005, 0.0][i % 5];
            closes.push((day, c));
            day = day.tomorrow().unwrap();
        }
        let (bins, st) = return_histogram(&closes, Freq::Daily, false, 20);
        assert_eq!(st.n, 299);
        assert_eq!(bins.iter().map(|b| b.count).sum::<u32>(), 299);
        let normal: f64 = bins.iter().map(|b| b.normal).sum();
        assert!(normal > 250.0 && normal <= 299.0);
        assert!(st.var95.unwrap() > 0.0);
    }

    #[test]
    fn ratio_joins_common_sessions() {
        let a = [
            (d(2026, 1, 1), 10.0),
            (d(2026, 1, 2), 12.0),
            (d(2026, 1, 3), 11.0),
        ];
        let b = [(d(2026, 1, 1), 5.0), (d(2026, 1, 3), 5.5)];
        let r = ratio_series(&a, &b, 2);
        assert_eq!(r.len(), 2);
        assert!(near(r[1].ratio, 2.0));
        assert!(near(r[1].a_rebased, 110.0));
    }

    #[test]
    fn basket_rebalances_and_drifts() {
        let a = vec![
            (d(2026, 1, 30), 10.0),
            (d(2026, 2, 2), 20.0),
            (d(2026, 2, 3), 20.0),
        ];
        let b = vec![
            (d(2026, 1, 30), 10.0),
            (d(2026, 2, 2), 10.0),
            (d(2026, 2, 3), 10.0),
        ];
        let held = basket_index(
            &[a.clone(), b.clone()],
            &Weighting::Equal,
            Rebalance::None,
            None,
            100.0,
        );
        assert!(near(held.levels[1].1, 150.0));
        assert!((held.members[0].current - 2.0 / 3.0).abs() < 1e-9);
        let monthly = basket_index(&[a, b], &Weighting::Equal, Rebalance::Monthly, None, 100.0);
        assert_eq!(monthly.rebalances, 1);
        assert!(near(monthly.members[0].current, 0.5));
    }

    #[test]
    fn breadth_counts_and_shares() {
        let m = |chg: f64, close: f64, sma50: f64| BreadthMember {
            change_pct: Some(chg),
            close: Some(close),
            sma50: Some(sma50),
            traded_value: Some(100.0),
            ..BreadthMember::default()
        };
        let s = breadth_summary(&[m(1.0, 10.0, 9.0), m(-1.0, 10.0, 11.0), m(2.0, 10.0, 9.0)]);
        assert_eq!((s.advancers, s.decliners), (2, 1));
        assert!(near(s.above_sma50.unwrap(), 2.0 / 3.0));
        assert!(near(s.up_down_volume.unwrap(), 2.0));
        assert!(near(s.trin.unwrap(), 1.0));
    }

    #[test]
    fn news_lands_on_the_next_session() {
        let sessions = [d(2026, 3, 2), d(2026, 3, 3), d(2026, 3, 5)];
        let tz = TimeZone::UTC;
        let at = |s: &str| s.parse::<Timestamp>().unwrap();
        assert_eq!(
            session_of(&sessions, at("2026-03-04T10:00:00Z"), &tz),
            Some(d(2026, 3, 5))
        );
        assert_eq!(
            session_of(&sessions, at("2026-03-09T10:00:00Z"), &tz),
            Some(d(2026, 3, 5))
        );
        assert_eq!(session_of(&sessions, at("2026-03-01T10:00:00Z"), &tz), None);
    }
}
