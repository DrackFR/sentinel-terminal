//! Pure kernels of the PersonalBB parity batch U (macro economy): the shared series type
//! and point-in-time fold, `FORM` (the formula workbench, PersonalBB `CALC`), `CYCL`
//! (business-cycle quadrant), `NOWC` (one-factor activity nowcast), `WMA` (contributions
//! of components) and `ECFC` (forecast composite).
//!
//! Rule D3 is applied by [`pit`]: every input point carries its own `known_at` (ALFRED
//! vintage start, or the capture instant when the source publishes no time) and an
//! optional exclusive `realtime_end`; a kernel only ever sees the values visible at the
//! caller's cutoff. No kernel does I/O.

pub mod cycl;
pub mod ecfc;
pub mod form;
pub mod nowc;
pub mod wma;

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::Timestamp;

/// One observation with its knowledge interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VintPoint {
    pub date: Date,
    pub value: f64,
    /// When this value became public (or an upper bound of it).
    pub known_at: Timestamp,
    /// When a later vintage replaced it (exclusive); `None` while current.
    pub realtime_end: Option<Timestamp>,
}

/// The value of each observation date visible at `as_of`: among the points with
/// `known_at ≤ as_of` (and not yet replaced at `as_of`), the latest known. Ascending.
#[must_use]
pub fn pit(points: &[VintPoint], as_of: Timestamp) -> Vec<(Date, f64)> {
    let mut best: BTreeMap<Date, (Timestamp, f64)> = BTreeMap::new();
    for p in points {
        if p.known_at > as_of || p.realtime_end.is_some_and(|end| end <= as_of) {
            continue;
        }
        if !p.value.is_finite() {
            continue;
        }
        match best.get(&p.date) {
            Some((k, _)) if *k >= p.known_at => {}
            _ => {
                best.insert(p.date, (p.known_at, p.value));
            }
        }
    }
    best.into_iter().map(|(d, (_, v))| (d, v)).collect()
}

/// The latest `known_at` among the points visible at `as_of`.
#[must_use]
pub fn last_known(points: &[VintPoint], as_of: Timestamp) -> Option<Timestamp> {
    points
        .iter()
        .filter(|p| p.known_at <= as_of)
        .map(|p| p.known_at)
        .max()
}

/// Observation frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Quarterly,
    Annual,
}

impl Freq {
    /// Periods per year (`D` = 252 sessions).
    #[must_use]
    pub const fn per_year(self) -> f64 {
        match self {
            Self::Daily => 252.0,
            Self::Weekly => 52.0,
            Self::Monthly => 12.0,
            Self::Quarterly => 4.0,
            Self::Annual => 1.0,
        }
    }

    /// One-letter code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Daily => "D",
            Self::Weekly => "W",
            Self::Monthly => "M",
            Self::Quarterly => "Q",
            Self::Annual => "A",
        }
    }

    /// The frequency of ascending dates from their median gap.
    #[must_use]
    pub fn infer(dates: &[Date]) -> Self {
        let mut gaps: Vec<i32> = dates
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some((*b - *a).get_days()),
                _ => None,
            })
            .collect();
        if gaps.is_empty() {
            return Self::Monthly;
        }
        gaps.sort_unstable();
        let mid = gaps.get(gaps.len() / 2).copied().unwrap_or(30);
        match mid {
            ..=4 => Self::Daily,
            5..=10 => Self::Weekly,
            11..=45 => Self::Monthly,
            46..=135 => Self::Quarterly,
            _ => Self::Annual,
        }
    }
}

/// A dated series (ascending, unique dates) with its frequency.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub freq: Freq,
    pub obs: Vec<(Date, f64)>,
}

impl Series {
    /// A series from ascending points; the frequency is inferred.
    #[must_use]
    pub fn new(obs: Vec<(Date, f64)>) -> Self {
        let dates: Vec<Date> = obs.iter().map(|(d, _)| *d).collect();
        Self {
            freq: Freq::infer(&dates),
            obs,
        }
    }

    /// The last observation.
    #[must_use]
    pub fn last(&self) -> Option<(Date, f64)> {
        self.obs.last().copied()
    }

    /// The value on `date`.
    #[must_use]
    pub fn at(&self, date: Date) -> Option<f64> {
        self.obs
            .binary_search_by_key(&date, |(d, _)| *d)
            .ok()
            .and_then(|i| self.obs.get(i))
            .map(|(_, v)| *v)
    }
}

/// The first day of the period of `date` at `freq` (daily and weekly: the date).
#[must_use]
pub fn period_start(date: Date, freq: Freq) -> Date {
    let (y, m) = (date.year(), date.month());
    let start = match freq {
        Freq::Daily | Freq::Weekly => return date,
        Freq::Monthly => Date::new(y, m, 1),
        Freq::Quarterly => Date::new(y, ((m - 1) / 3) * 3 + 1, 1),
        Freq::Annual => Date::new(y, 1, 1),
    };
    start.unwrap_or(date)
}

/// `date` shifted by `k` months (day clamped to the month's length).
#[must_use]
pub fn add_months(date: Date, k: i32) -> Date {
    let total = i32::from(date.year()) * 12 + i32::from(date.month()) - 1 + k;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    let y = i16::try_from(y).unwrap_or(date.year());
    let m = i8::try_from(m).unwrap_or(1);
    let last = Date::new(y, m, 1).map(|d| d.days_in_month()).unwrap_or(28);
    Date::new(y, m, date.day().min(last)).unwrap_or(date)
}

/// Median of finite values.
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let hi = v.get(n / 2).copied()?;
    if n % 2 == 1 {
        Some(hi)
    } else {
        v.get(n / 2 - 1).map(|lo| (lo + hi) / 2.0)
    }
}

/// Year-over-year change in percent of a level series (same period a year earlier).
#[must_use]
pub fn yoy(s: &Series) -> Vec<(Date, f64)> {
    if matches!(s.freq, Freq::Daily | Freq::Weekly) {
        // Daily/weekly: the last value on or before the date a year earlier.
        return s
            .obs
            .iter()
            .filter_map(|(d, v)| {
                let back = d.checked_sub(jiff::Span::new().years(1)).ok()?;
                let i = s.obs.partition_point(|(x, _)| *x <= back);
                let (_, b) = s.obs.get(i.checked_sub(1)?)?;
                (*b != 0.0).then(|| (*d, 100.0 * (v / b - 1.0)))
            })
            .collect();
    }
    s.obs
        .iter()
        .filter_map(|(d, v)| {
            let b = s.at(add_months(*d, -12))?;
            (b != 0.0).then(|| (*d, 100.0 * (v / b - 1.0)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn pit_keeps_the_latest_vintage_known_at_the_cutoff() {
        let d = Date::constant(2026, 1, 1);
        let pts = [
            VintPoint {
                date: d,
                value: 1.0,
                known_at: ts("2026-02-10T06:00:00Z"),
                realtime_end: Some(ts("2026-03-10T06:00:00Z")),
            },
            VintPoint {
                date: d,
                value: 2.0,
                known_at: ts("2026-03-10T06:00:00Z"),
                realtime_end: None,
            },
        ];
        assert!(pit(&pts, ts("2026-02-01T00:00:00Z")).is_empty());
        assert_eq!(pit(&pts, ts("2026-02-20T00:00:00Z")), vec![(d, 1.0)]);
        assert_eq!(pit(&pts, ts("2026-04-01T00:00:00Z")), vec![(d, 2.0)]);
    }

    #[test]
    fn frequency_and_months() {
        let m: Vec<Date> = (1..=6).map(|i| Date::new(2026, i, 1).unwrap()).collect();
        assert_eq!(Freq::infer(&m), Freq::Monthly);
        assert_eq!(
            add_months(Date::constant(2026, 1, 31), 1),
            Date::constant(2026, 2, 28)
        );
        assert_eq!(
            period_start(Date::constant(2026, 8, 17), Freq::Quarterly),
            Date::constant(2026, 7, 1)
        );
        assert_eq!(median(&[3.0, 1.0, 2.0, 10.0]), Some(2.5));
    }
}
