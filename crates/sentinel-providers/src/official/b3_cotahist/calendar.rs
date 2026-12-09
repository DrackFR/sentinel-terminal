//! B3 trading calendar for COTAHIST, delegating to [`sentinel_core::calendar`]
//! (SPEC-0028 §4.4.6).
//!
//! From 1998-01-01 ([`B3Sessions::VALID_FROM`]) every answer comes from
//! [`B3Sessions`] / [`sentinel_core::calendar::easter`]: national holidays (ANBIMA),
//! 12-24, the year's **last business day** (computed, never hard-coded 12-31: Dec 30 2022,
//! Dec 29 2023) and the 48 São Paulo closures of 1998–2021.
//!
//! Before 1998, outside the core coverage, the functions keep their own rule-based
//! computation (fixed national days, Nov 20 from 2024, Dec 24, the year-end closure and the
//! Easter-derived Carnival / Good Friday / Corpus Christi), because their return types have
//! no `OutsideCoverage` case.

use jiff::civil::{Date, Weekday};
use jiff::Span;
use sentinel_core::calendar::{self as core_cal, B3Sessions, CalendarError};

use crate::error::ProviderError;

/// Gregorian Easter Sunday ([`sentinel_core::calendar::easter`] for 1583..=9999).
#[must_use]
pub fn easter(year: i16) -> Date {
    core_cal::easter(year).unwrap_or_else(|_| fallback::easter(year))
}

fn plus_days(d: Date, n: i32) -> Date {
    d.checked_add(Span::new().days(n)).unwrap_or(d)
}

/// The year's last national business day, on which B3 holds no session
/// ([`B3Sessions::year_end_closure`] when covered).
#[must_use]
pub fn year_end_closure(year: i16) -> Date {
    B3Sessions::year_end_closure(year).unwrap_or_else(|_| fallback::year_end_closure(year))
}

/// Whether `date` is a B3 holiday / closure (weekends excluded; see [`is_trading_day`]).
#[must_use]
pub fn is_holiday(date: Date) -> bool {
    B3Sessions::is_closure(date).unwrap_or_else(|_| fallback::is_holiday(date))
}

/// Whether B3 holds a trading session on `date`.
#[must_use]
pub fn is_trading_day(date: Date) -> bool {
    B3Sessions::is_session(date).unwrap_or_else(|_| {
        !matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday)
            && !fallback::is_holiday(date)
    })
}

/// First B3 trading session strictly after `date`.
pub fn next_trading_session_after(date: Date) -> Result<Date, ProviderError> {
    match B3Sessions::next_session_after(date) {
        Ok(next) => Ok(next),
        Err(CalendarError::OutsideCoverage { .. }) => {
            let mut next = date;
            for _ in 0..30 {
                next = next
                    .checked_add(Span::new().days(1))
                    .map_err(|e| ProviderError::Unsupported(e.to_string()))?;
                if is_trading_day(next) {
                    return Ok(next);
                }
            }
            Err(ProviderError::Unsupported(format!(
                "no B3 session within 30 days after {date}"
            )))
        }
        Err(e) => Err(ProviderError::Unsupported(e.to_string())),
    }
}

/// Rule-based computation for dates outside the core coverage (before 1998).
mod fallback {
    use jiff::civil::{Date, Weekday};

    use super::plus_days;

    /// Gregorian Easter Sunday (Meeus/Jones/Butcher), for years the core rejects.
    pub(super) fn easter(year: i16) -> Date {
        let y = i32::from(year);
        let a = y % 19;
        let b = y / 100;
        let c = y % 100;
        let d = b / 4;
        let e = b % 4;
        let f = (b + 8) / 25;
        let g = (b - f + 1) / 3;
        let h = (19 * a + b - d - g + 15) % 30;
        let i = c / 4;
        let k = c % 4;
        let l = (32 + 2 * e + 2 * i - h - k) % 7;
        let m = (a + 11 * h + 22 * l) / 451;
        let month = (h + l - 7 * m + 114) / 31;
        let day = (h + l - 7 * m + 114) % 31 + 1;
        Date::new(year, month as i8, day as i8).unwrap_or(Date::MIN)
    }

    pub(super) fn year_end_closure(year: i16) -> Date {
        let Ok(mut d) = Date::new(year, 12, 31) else {
            return Date::MAX;
        };
        while matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            d = plus_days(d, -1);
        }
        d
    }

    pub(super) fn is_holiday(date: Date) -> bool {
        let (y, m, d) = (date.year(), date.month(), date.day());
        let fixed = matches!(
            (m, d),
            (1, 1) | (4, 21) | (5, 1) | (9, 7) | (10, 12) | (11, 2) | (11, 15) | (12, 24 | 25)
        ) || (m == 11 && d == 20 && y >= 2024)
            || (m == 12 && date == year_end_closure(y));
        if fixed {
            return true;
        }
        let easter = super::easter(y);
        [-48, -47, -2, 60]
            .into_iter()
            .any(|off| plus_days(easter, off) == date)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::constant(y, m, day)
    }

    #[test]
    fn easter_is_computed_not_tabled() {
        assert_eq!(easter(2024), d(2024, 3, 31));
        assert_eq!(easter(2025), d(2025, 4, 20));
        assert_eq!(easter(2026), d(2026, 4, 5));
        assert_eq!(easter(2027), d(2027, 3, 28));
        assert_eq!(easter(2038), d(2038, 4, 25));
        assert_eq!(easter(1961), d(1961, 4, 2));
    }

    #[test]
    fn carnival_good_friday_and_corpus_christi_2026() {
        assert!(is_holiday(d(2026, 2, 16)), "Carnival Monday");
        assert!(is_holiday(d(2026, 2, 17)), "Carnival Tuesday");
        assert!(!is_holiday(d(2026, 2, 18)), "Ash Wednesday trades");
        assert!(is_holiday(d(2026, 4, 3)), "Good Friday");
        assert!(is_holiday(d(2026, 6, 4)), "Corpus Christi");
        // 2024 (early Easter): Carnival Feb 12/13, Good Friday Mar 29, Corpus Christi May 30.
        assert!(is_holiday(d(2024, 2, 12)) && is_holiday(d(2024, 2, 13)));
        assert!(is_holiday(d(2024, 3, 29)) && is_holiday(d(2024, 5, 30)));
    }

    #[test]
    fn fixed_national_days_and_year_end_closures() {
        for (m, day) in [
            (1, 1),
            (4, 21),
            (5, 1),
            (9, 7),
            (10, 12),
            (11, 2),
            (11, 15),
            (12, 24),
            (12, 25),
            (12, 31),
        ] {
            assert!(is_holiday(d(2026, m, day)), "{m}-{day}");
        }
        assert!(
            is_holiday(d(2026, 11, 20)),
            "Nov 20 is a national holiday from 2024"
        );
        assert!(is_holiday(d(2024, 11, 20)));
        assert!(!is_holiday(d(2023, 11, 20)), "not a B3 closure before 2024");
        assert!(!is_holiday(d(2026, 12, 23)));
    }

    #[test]
    fn year_end_closure_is_the_last_business_day_not_always_dec_31() {
        // Dec 31 on a weekday: Dec 31 itself.
        assert_eq!(year_end_closure(2021), d(2021, 12, 31)); // Friday
        assert_eq!(year_end_closure(2024), d(2024, 12, 31)); // Tuesday
        assert_eq!(year_end_closure(2026), d(2026, 12, 31)); // Thursday
                                                             // Dec 31 on Saturday (2022, 2033) / Sunday (2023, 2028): the Friday before.
        assert_eq!(year_end_closure(2022), d(2022, 12, 30));
        assert_eq!(year_end_closure(2023), d(2023, 12, 29));
        assert_eq!(year_end_closure(2028), d(2028, 12, 29));
        assert_eq!(year_end_closure(2033), d(2033, 12, 30));

        assert!(
            !is_trading_day(d(2022, 12, 30)),
            "Fri Dec 30 2022: no session"
        );
        assert!(is_trading_day(d(2022, 12, 29)), "Thu Dec 29 2022 trades");
        assert!(
            !is_trading_day(d(2023, 12, 29)),
            "Fri Dec 29 2023: no session"
        );
        assert!(is_trading_day(d(2023, 12, 28)), "Thu Dec 28 2023 trades");
        // Weekday Dec 30 before a weekday Dec 31 still trades.
        assert!(is_trading_day(d(2026, 12, 30)));
        assert!(is_trading_day(d(2024, 12, 30)));
    }

    #[test]
    fn last_session_of_the_year_skips_the_year_end_closure() {
        // From Wed Dec 28 2022 the next session is Thu Dec 29; after it, Mon Jan 2 2023.
        assert_eq!(
            next_trading_session_after(d(2022, 12, 28)).unwrap(),
            d(2022, 12, 29)
        );
        assert_eq!(
            next_trading_session_after(d(2022, 12, 29)).unwrap(),
            d(2023, 1, 2)
        );
        // After Thu Dec 28 2023 comes Tue Jan 2 2024 (Fri 29 closed, Jan 1 holiday).
        assert_eq!(
            next_trading_session_after(d(2023, 12, 28)).unwrap(),
            d(2024, 1, 2)
        );
        // Data-com on the last session (DI1F29-style: last trade Thu Dec 28 2028).
        assert_eq!(
            next_trading_session_after(d(2028, 12, 28)).unwrap(),
            d(2029, 1, 2)
        );
    }

    #[test]
    fn next_session_skips_weekends_and_holidays() {
        // Fri Nov 20 2026 is a holiday: the session after Thu Nov 19 is Mon Nov 23.
        assert_eq!(
            next_trading_session_after(d(2026, 11, 19)).unwrap(),
            d(2026, 11, 23)
        );
        // Dec 24/25 closed: after Wed Dec 23 comes Mon Dec 28.
        assert_eq!(
            next_trading_session_after(d(2026, 12, 23)).unwrap(),
            d(2026, 12, 28)
        );
        // Dec 31 + Jan 1 closed: after Wed Dec 30 comes Mon Jan 4 2027.
        assert_eq!(
            next_trading_session_after(d(2026, 12, 30)).unwrap(),
            d(2027, 1, 4)
        );
        // Friday -> Monday; Carnival: after Fri Feb 13 2026 comes Wed Feb 18.
        assert_eq!(
            next_trading_session_after(d(2026, 10, 16)).unwrap(),
            d(2026, 10, 19)
        );
        assert_eq!(
            next_trading_session_after(d(2026, 2, 13)).unwrap(),
            d(2026, 2, 18)
        );
        // Thursday before Good Friday -> Monday.
        assert_eq!(
            next_trading_session_after(d(2026, 4, 2)).unwrap(),
            d(2026, 4, 6)
        );
    }

    // SPEC-0028 §4.4.6 regression vectors (delegation to sentinel_core::calendar).
    #[test]
    fn cotahist_calendar_last_business_day_2023() {
        assert!(!is_trading_day(d(2023, 12, 29)));
    }

    #[test]
    fn cotahist_calendar_last_business_day_2022() {
        assert!(!is_trading_day(d(2022, 12, 30)));
    }

    #[test]
    fn cotahist_calendar_delegates_sao_paulo_closures_and_keeps_pre_1998_rules() {
        // 2019-01-25 (São Paulo anniversary) is a closure only the core models.
        assert!(!is_trading_day(d(2019, 1, 25)));
        assert!(is_holiday(d(2019, 1, 25)));
        assert!(is_trading_day(d(2023, 1, 25)));
        // 1997: outside the core coverage, the rule-based fallback answers.
        assert!(!is_trading_day(d(1997, 12, 31)));
        assert!(is_trading_day(d(1997, 12, 30)));
        assert_eq!(
            next_trading_session_after(d(1997, 12, 30)).unwrap(),
            d(1998, 1, 2)
        );
        assert_eq!(easter(1500), fallback::easter(1500));
    }
}
