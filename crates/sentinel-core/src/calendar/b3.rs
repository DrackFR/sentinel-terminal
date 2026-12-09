//! B3 equity trading sessions — SPEC-0028 §4.4.3.

use std::sync::OnceLock;

use jiff::civil::Date;

use super::anbima::{rule_is_holiday, Anbima};
use super::bits::YearTable;
use super::{add_days, is_weekend, ymd, CalendarError};

const fn d(y: i16, m: i8, day: i8) -> Date {
    Date::constant(y, m, day)
}

/// São Paulo-only closures of B3 (municipal and state holidays, the 2014 World Cup
/// opening, Holy Thursday in 1998–1999), 48 dates, normative (SPEC-0028 §4.4.3).
///
/// There is no entry after 2021: from 2022 on B3 trades on São Paulo-only holidays.
pub const SP_CLOSURES: [Date; 48] = [
    d(1998, 4, 9),
    d(1998, 7, 9),
    d(1999, 1, 25),
    d(1999, 4, 1),
    d(1999, 7, 9),
    d(2000, 1, 25),
    d(2001, 1, 25),
    d(2001, 7, 9),
    d(2002, 1, 25),
    d(2002, 7, 9),
    d(2003, 7, 9),
    d(2004, 7, 9),
    d(2005, 1, 25),
    d(2006, 1, 25),
    d(2006, 11, 20),
    d(2007, 1, 25),
    d(2007, 7, 9),
    d(2007, 11, 20),
    d(2008, 1, 25),
    d(2008, 7, 9),
    d(2008, 11, 20),
    d(2009, 7, 9),
    d(2009, 11, 20),
    d(2010, 1, 25),
    d(2010, 7, 9),
    d(2011, 1, 25),
    d(2012, 1, 25),
    d(2012, 7, 9),
    d(2012, 11, 20),
    d(2013, 1, 25),
    d(2013, 7, 9),
    d(2013, 11, 20),
    d(2014, 6, 12),
    d(2014, 7, 9),
    d(2014, 11, 20),
    d(2015, 7, 9),
    d(2015, 11, 20),
    d(2016, 1, 25),
    d(2017, 1, 25),
    d(2017, 11, 20),
    d(2018, 1, 25),
    d(2018, 7, 9),
    d(2018, 11, 20),
    d(2019, 1, 25),
    d(2019, 7, 9),
    d(2019, 11, 20),
    d(2021, 1, 25),
    d(2021, 7, 9),
];

/// B3 equity trading sessions, valid from 1998-01-01 to [`Anbima::LAST`].
///
/// A date is a session exactly when it is an ANBIMA business day, is not 12-24, is not
/// the last ANBIMA business day of its year (computed, never hard-coded 12-31) and is not
/// in [`SP_CLOSURES`]. Late opens (Ash Wednesday) are sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct B3Sessions;

static TABLE: OnceLock<Result<YearTable, CalendarError>> = OnceLock::new();

impl B3Sessions {
    /// Calendar name used in [`CalendarError::OutsideCoverage`].
    pub const NAME: &'static str = "B3";
    /// First date of the session model (COTAHIST evidence: before 1998 the rules differ).
    pub const VALID_FROM: Date = Date::constant(1998, 1, 1);
    /// Last covered date (the ANBIMA coverage).
    pub const LAST: Date = Anbima::LAST;

    fn check(date: Date) -> Result<(), CalendarError> {
        if (Self::VALID_FROM..=Self::LAST).contains(&date) {
            Ok(())
        } else {
            Err(CalendarError::OutsideCoverage {
                calendar: Self::NAME,
                date,
            })
        }
    }

    pub(crate) fn table() -> Result<&'static YearTable, CalendarError> {
        TABLE
            .get_or_init(|| {
                let mut year_end: Option<(i16, Date)> = None;
                YearTable::build(Self::VALID_FROM.year(), Self::LAST.year(), |day| {
                    if is_weekend(day) || rule_is_holiday(day)? {
                        return Ok(false);
                    }
                    let last = match year_end {
                        Some((y, last)) if y == day.year() => last,
                        _ => {
                            let last = last_business_day(day.year())?;
                            year_end = Some((day.year(), last));
                            last
                        }
                    };
                    Ok(!is_dec_24(day) && day != last && SP_CLOSURES.binary_search(&day).is_err())
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Whether B3 holds an equity trading session on `date`.
    pub fn is_session(date: Date) -> Result<bool, CalendarError> {
        Self::check(date)?;
        Self::table()?
            .get(date)
            .ok_or(CalendarError::OutsideCoverage {
                calendar: Self::NAME,
                date,
            })
    }

    /// Whether `date` is a B3 closure day, whatever its weekday: a national holiday,
    /// 12-24, the year-end closure or a São Paulo closure.
    pub fn is_closure(date: Date) -> Result<bool, CalendarError> {
        Self::check(date)?;
        Ok(rule_is_holiday(date)?
            || is_dec_24(date)
            || date == last_business_day(date.year())?
            || SP_CLOSURES.binary_search(&date).is_ok())
    }

    /// The year-end closure: the last ANBIMA business day of `year`.
    pub fn year_end_closure(year: i16) -> Result<Date, CalendarError> {
        Self::check(ymd(year, 1, 1)?)?;
        last_business_day(year)
    }

    /// Number of sessions in `year`.
    pub fn sessions_in_year(year: i16) -> Result<u32, CalendarError> {
        let first = ymd(year, 1, 1)?;
        Self::check(first)?;
        let next = ymd(year.saturating_add(1), 1, 1)?;
        u32::try_from(Self::table()?.count(first, next)).map_err(CalendarError::jiff)
    }

    /// Weekdays of `year` without a session, sorted.
    pub fn closures(year: i16) -> Result<Vec<Date>, CalendarError> {
        let mut day = ymd(year, 1, 1)?;
        Self::check(day)?;
        let mut out = Vec::new();
        while day.year() == year {
            if !is_weekend(day) && !Self::is_session(day)? {
                out.push(day);
            }
            day = add_days(day, 1)?;
        }
        Ok(out)
    }

    /// First session strictly after `date`.
    pub fn next_session_after(date: Date) -> Result<Date, CalendarError> {
        Self::scan(date, 1)
    }

    /// Last session strictly before `date`.
    pub fn previous_session_before(date: Date) -> Result<Date, CalendarError> {
        Self::scan(date, -1)
    }

    fn scan(date: Date, step: i64) -> Result<Date, CalendarError> {
        let mut cur = date;
        // The longest run without a session is far shorter than a month.
        for _ in 0..31 {
            cur = add_days(cur, step)?;
            if Self::is_session(cur)? {
                return Ok(cur);
            }
        }
        Err(CalendarError::Jiff(format!(
            "no B3 session within 31 days of {date}"
        )))
    }
}

fn is_dec_24(day: Date) -> bool {
    day.month() == 12 && day.day() == 24
}

/// Last ANBIMA business day of `year` (12-31 stepped back over weekends and holidays).
fn last_business_day(year: i16) -> Result<Date, CalendarError> {
    let mut day = ymd(year, 12, 31)?;
    while is_weekend(day) || rule_is_holiday(day)? {
        day = add_days(day, -1)?;
    }
    Ok(day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sp_closures_are_sorted_and_unique() {
        assert!(SP_CLOSURES.windows(2).all(|w| w[0] < w[1]));
    }
}
