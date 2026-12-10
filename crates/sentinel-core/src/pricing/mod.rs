//! Pricers of the PersonalBB parity batch V (`pricing.py` → `qlcds` / `qlswaps` /
//! `qlbonds`), re-implemented without QuantLib. Pure: no I/O, no clock; every answer is
//! a theoretical value on the curve it is given, never a dealer quote.
//!
//! * [`curve`]: a zero curve (continuous zero rates, linear in time, flat outside),
//!   built from a flat rate, annual zero rates or a semiannual par curve (US Treasuries).
//! * [`cds`]: `CDSW`, a single-name CDS on the ISDA standard conventions with a flat
//!   hazard rate calibrated to the conventional spread.
//! * [`swap`]: `SWPM`, the B3 DI × pré swap (one exchange at maturity, DU/252) and a USD
//!   fixed × compounded-overnight (SOFR OIS) swap on one curve.
//! * [`bond`]: `YASQ`, a bond's theoretical value on a curve with yield, Z-spread and
//!   risk (US fixed coupon; Brazilian LTN / NTN-F on the B3 pré curve).

pub mod bond;
pub mod cds;
pub mod curve;
pub mod swap;

use jiff::civil::{Date, Weekday};
use jiff::ToSpan;

/// Why a trade could not be priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PricingError {
    /// An input out of range (the text names it).
    BadInput(&'static str),
    /// A date outside the business-day calendar.
    Calendar,
    /// The curve does not reach the trade's dates.
    OutsideCurve,
    /// A solver found no root in its bracket.
    NoSolution,
}

impl std::fmt::Display for PricingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadInput(what) => write!(f, "bad input: {what}"),
            Self::Calendar => f.write_str("date outside the calendar"),
            Self::OutsideCurve => f.write_str("the curve does not reach the trade's dates"),
            Self::NoSolution => f.write_str("no solution in range"),
        }
    }
}

impl std::error::Error for PricingError {}

/// `d` plus `months` months (day clamped to the month's end).
#[must_use]
pub fn add_months(d: Date, months: i32) -> Option<Date> {
    d.checked_add(months.months()).ok()
}

/// `d`, or the next weekday when it falls on a weekend (Following, weekends only).
#[must_use]
pub fn following(d: Date) -> Date {
    match d.weekday() {
        Weekday::Saturday => d.checked_add(2.days()).unwrap_or(d),
        Weekday::Sunday => d.checked_add(1.days()).unwrap_or(d),
        _ => d,
    }
}

/// `n` weekdays after `d`.
#[must_use]
pub fn add_weekdays(d: Date, n: i32) -> Date {
    let mut out = d;
    let mut left = n;
    while left > 0 {
        out = out.checked_add(1.days()).unwrap_or(out);
        if !matches!(out.weekday(), Weekday::Saturday | Weekday::Sunday) {
            left -= 1;
        }
    }
    out
}

/// Calendar days from `a` to `b`.
#[must_use]
pub fn days(a: Date, b: Date) -> i32 {
    a.until(b).map_or(0, |s| s.get_days())
}

/// Act/365 year fraction.
#[must_use]
pub fn act365(a: Date, b: Date) -> f64 {
    f64::from(days(a, b)) / 365.0
}

/// Act/360 year fraction.
#[must_use]
pub fn act360(a: Date, b: Date) -> f64 {
    f64::from(days(a, b)) / 360.0
}

/// The root of an increasing `f` on `[lo, hi]` (bisection, 200 steps).
///
/// # Errors
/// [`PricingError::NoSolution`] when `f(lo) > 0` or `f(hi) < 0`.
pub fn solve_increasing(
    mut lo: f64,
    mut hi: f64,
    f: impl Fn(f64) -> f64,
) -> Result<f64, PricingError> {
    let (flo, fhi) = (f(lo), f(hi));
    if !(flo.is_finite() && fhi.is_finite()) || flo > 0.0 || fhi < 0.0 {
        return Err(PricingError::NoSolution);
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        if f(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < 1e-13 {
            break;
        }
    }
    Ok((lo + hi) / 2.0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn date_helpers() {
        let sat: Date = "2026-12-12".parse().unwrap();
        assert_eq!(following(sat).to_string(), "2026-12-14");
        assert_eq!(add_weekdays(sat, 2).to_string(), "2026-12-15");
        assert_eq!(days(sat, "2027-12-12".parse().unwrap()), 365);
        let r = solve_increasing(0.0, 10.0, |x| x * x - 2.0).unwrap();
        assert!((r - 2f64.sqrt()).abs() < 1e-10);
        assert!(solve_increasing(0.0, 1.0, |x| x + 5.0).is_err());
    }
}
