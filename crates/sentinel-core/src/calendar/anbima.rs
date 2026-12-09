//! ANBIMA national business days ("dia útil", DU) — SPEC-0028 §4.4.2.

use std::sync::OnceLock;

use jiff::civil::Date;

use super::bits::YearTable;
use super::{add_days, easter, is_weekend, ymd, CalendarError};

/// Fixed-date national holidays `(month, day)`; 11-20 is added from 2024 on.
const FIXED: [(i8, i8); 8] = [
    (1, 1),   // Confraternização Universal
    (4, 21),  // Tiradentes
    (5, 1),   // Dia do Trabalho
    (9, 7),   // Independência
    (10, 12), // Nossa Senhora Aparecida
    (11, 2),  // Finados
    (11, 15), // Proclamação da República
    (12, 25), // Natal
];
/// Lei 14.759/2023: Dia Nacional de Zumbi e da Consciência Negra, national from 2024.
const BLACK_CONSCIOUSNESS_FROM: i16 = 2024;
/// Offsets from Easter Sunday: Carnival Monday and Tuesday, Good Friday, Corpus Christi.
const EASTER_OFFSETS: [i64; 4] = [-48, -47, -2, 60];

/// The ANBIMA national business-day calendar, 1998-01-01 to 2099-12-31.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Anbima;

static TABLE: OnceLock<Result<YearTable, CalendarError>> = OnceLock::new();

impl Anbima {
    /// Calendar name used in [`CalendarError::OutsideCoverage`].
    pub const NAME: &'static str = "ANBIMA";
    /// First covered date.
    pub const FIRST: Date = Date::constant(1998, 1, 1);
    /// Last covered date.
    pub const LAST: Date = Date::constant(2099, 12, 31);

    fn check(d: Date) -> Result<(), CalendarError> {
        if (Self::FIRST..=Self::LAST).contains(&d) {
            Ok(())
        } else {
            Err(CalendarError::OutsideCoverage {
                calendar: Self::NAME,
                date: d,
            })
        }
    }

    pub(crate) fn table() -> Result<&'static YearTable, CalendarError> {
        TABLE
            .get_or_init(|| {
                YearTable::build(Self::FIRST.year(), Self::LAST.year(), |d| {
                    Ok(!is_weekend(d) && !rule_is_holiday(d)?)
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Whether `d` is a national holiday (whatever its weekday).
    pub fn is_holiday(d: Date) -> Result<bool, CalendarError> {
        Self::check(d)?;
        rule_is_holiday(d)
    }

    /// Whether `d` is a business day: a weekday that is not a national holiday.
    pub fn is_business_day(d: Date) -> Result<bool, CalendarError> {
        Self::check(d)?;
        Self::table()?.get(d).ok_or(CalendarError::OutsideCoverage {
            calendar: Self::NAME,
            date: d,
        })
    }

    /// Every national holiday of `year`, sorted, including those on a weekend.
    pub fn holidays(year: i16) -> Result<Vec<Date>, CalendarError> {
        Self::check(ymd(year, 1, 1)?)?;
        national_holidays(year)
    }

    /// Business days in the half-open interval `[start, end)`; 0 when `end <= start`.
    ///
    /// `start` must be covered; `end` may be at most the day after [`Self::LAST`].
    pub fn business_days(start: Date, end: Date) -> Result<i32, CalendarError> {
        if end <= start {
            return Ok(0);
        }
        Self::check(start)?;
        Self::check(add_days(end, -1)?)?;
        i32::try_from(Self::table()?.count(start, end)).map_err(CalendarError::jiff)
    }

    /// The date `n` business days after `d` (before it when `n < 0`). `n == 0` returns `d`.
    pub fn add_business_days(d: Date, n: i32) -> Result<Date, CalendarError> {
        Self::check(d)?;
        let step = if n < 0 { -1 } else { 1 };
        let mut remaining = n.unsigned_abs();
        let mut cur = d;
        while remaining > 0 {
            cur = add_days(cur, step)?;
            if Self::is_business_day(cur)? {
                remaining -= 1;
            }
        }
        Ok(cur)
    }
}

/// Rule evaluation (no coverage check).
pub(crate) fn rule_is_holiday(d: Date) -> Result<bool, CalendarError> {
    let (y, m, day) = (d.year(), d.month(), d.day());
    if FIXED.contains(&(m, day)) || (m == 11 && day == 20 && y >= BLACK_CONSCIOUSNESS_FROM) {
        return Ok(true);
    }
    // Every Easter-relative holiday falls between February and June.
    if !(2..=6).contains(&m) {
        return Ok(false);
    }
    let e = easter(y)?;
    for off in EASTER_OFFSETS {
        if add_days(e, off)? == d {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Sorted, de-duplicated national holidays of `year` (Good Friday can coincide with 04-21).
pub(crate) fn national_holidays(year: i16) -> Result<Vec<Date>, CalendarError> {
    let mut out = Vec::with_capacity(13);
    for (m, d) in FIXED {
        out.push(ymd(year, m, d)?);
    }
    if year >= BLACK_CONSCIOUSNESS_FROM {
        out.push(ymd(year, 11, 20)?);
    }
    let e = easter(year)?;
    for off in EASTER_OFFSETS {
        out.push(add_days(e, off)?);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}
