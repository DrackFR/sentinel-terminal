//! Deterministic US equity regular trading hours calendar (`America/New_York`).
//!
//! Used by Tiingo's IEX quote endpoint to classify freshness badges (Rule D5):
//! active quotes during regular NYSE/NASDAQ/IEX hours (`09:30`–`16:00` ET on
//! non-holiday weekdays) are eligible for [`sentinel_core::FreshnessBadge::Live`] (`A`),
//! while outside-hours or prior-session quotes are tagged
//! [`sentinel_core::FreshnessBadge::DelayedEod`] (`*`).

use std::time::Duration;

use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::FreshnessBadge;

use crate::error::ProviderError;

const MARKET_OPEN: Time = jiff::civil::time(9, 30, 0, 0);
const MARKET_CLOSE: Time = jiff::civil::time(16, 0, 0, 0);

/// Converts a UTC [`Timestamp`] to `America/New_York` civil `(Date, Time)`.
pub(crate) fn ny_date_time(ts: Timestamp) -> Result<(Date, Time), ProviderError> {
    let tz = TimeZone::get("America/New_York").map_err(|e| {
        ProviderError::Unsupported(format!("America/New_York timezone unavailable: {e}"))
    })?;
    let dt = tz.to_datetime(ts);
    Ok((dt.date(), dt.time()))
}

/// Returns `true` when `ts` falls inside US regular equity market hours
/// (`09:30:00 <= time < 16:00:00` `America/New_York` on a non-holiday weekday).
pub fn is_us_regular_market_hours(ts: Timestamp) -> Result<bool, ProviderError> {
    let (date, time) = ny_date_time(ts)?;
    Ok(is_us_trading_day(date) && time >= MARKET_OPEN && time < MARKET_CLOSE)
}

/// Computes the Rule D5 [`FreshnessBadge`] for a Tiingo IEX quote.
///
/// * Outside US regular trading hours (pre-market, after-hours, weekends, NYSE holidays)
///   -> [`FreshnessBadge::DelayedEod`] (`*`).
/// * Inside US regular trading hours, if the quote carries no active trade/quote fields
///   or originated on a prior trading day (e.g. yesterday's close) -> [`FreshnessBadge::DelayedEod`] (`*`).
/// * Inside US regular trading hours with an active same-session quote -> classified by
///   [`FreshnessBadge::from_age`] against `captured_at - quote_ts` (`A` when `< 60 s`).
pub(crate) fn classify_iex_freshness(
    captured_at: Timestamp,
    quote_ts: Timestamp,
    has_active_quote: bool,
) -> Result<FreshnessBadge, ProviderError> {
    let (cap_date, cap_time) = ny_date_time(captured_at)?;
    if !is_us_trading_day(cap_date) || cap_time < MARKET_OPEN || cap_time >= MARKET_CLOSE {
        return Ok(FreshnessBadge::DelayedEod);
    }
    if !has_active_quote {
        return Ok(FreshnessBadge::DelayedEod);
    }
    let (quote_date, quote_time) = ny_date_time(quote_ts)?;
    if quote_date != cap_date || quote_time < MARKET_OPEN {
        return Ok(FreshnessBadge::DelayedEod);
    }
    let delta = captured_at.duration_since(quote_ts);
    let age = if delta.is_negative() {
        Duration::ZERO
    } else {
        Duration::try_from(delta).unwrap_or(Duration::MAX)
    };
    Ok(FreshnessBadge::from_age(age, false))
}

/// Returns `true` for Mon–Fri excluding full-day US equity market holidays (NYSE/IEX).
pub(crate) fn is_us_trading_day(date: Date) -> bool {
    if matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday) {
        return false;
    }
    !is_us_market_holiday(date)
}

fn is_us_market_holiday(date: Date) -> bool {
    let y = date.year();
    let m = date.month();
    let d = date.day();
    let wd = date.weekday();

    // New Year's Day (Jan 1; if Sunday, observed Mon Jan 2; NYSE does not close Dec 31).
    if m == 1 && (d == 1 || (d == 2 && wd == Weekday::Monday)) {
        return true;
    }
    // Martin Luther King Jr. Day: 3rd Monday of January (since 1998 on NYSE).
    if y >= 1998 && m == 1 && wd == Weekday::Monday && (15..=21).contains(&d) {
        return true;
    }
    // Washington's Birthday / Presidents' Day: 3rd Monday of February.
    if m == 2 && wd == Weekday::Monday && (15..=21).contains(&d) {
        return true;
    }
    // Good Friday (2 days before Gregorian Easter Sunday).
    if let Some(gf) = good_friday(y) {
        if date == gf {
            return true;
        }
    }
    // Memorial Day: last Monday of May.
    if m == 5 && wd == Weekday::Monday && d >= 25 {
        return true;
    }
    // Juneteenth National Independence Day (observed by NYSE since 2022).
    if y >= 2022 && is_observed_fixed_holiday(date, 6, 19) {
        return true;
    }
    // Independence Day (July 4).
    if is_observed_fixed_holiday(date, 7, 4) {
        return true;
    }
    // Labor Day: 1st Monday of September.
    if m == 9 && wd == Weekday::Monday && (1..=7).contains(&d) {
        return true;
    }
    // Thanksgiving Day: 4th Thursday of November.
    if m == 11 && wd == Weekday::Thursday && (22..=28).contains(&d) {
        return true;
    }
    // Christmas Day (Dec 25).
    if is_observed_fixed_holiday(date, 12, 25) {
        return true;
    }
    false
}

/// Checks a fixed-date holiday with standard US market observation:
/// Saturday -> preceding Friday, Sunday -> following Monday.
fn is_observed_fixed_holiday(date: Date, month: i8, day: i8) -> bool {
    let Ok(nominal) = Date::new(date.year(), month, day) else {
        return false;
    };
    let observed = match nominal.weekday() {
        Weekday::Saturday => nominal.yesterday().ok(),
        Weekday::Sunday => nominal.tomorrow().ok(),
        _ => Some(nominal),
    };
    observed == Some(date)
}

/// Anonymous Gregorian algorithm for Easter Sunday minus 2 days (Good Friday).
fn good_friday(year: i16) -> Option<Date> {
    let y = i32::from(year);
    let a = y.rem_euclid(19);
    let b = y.div_euclid(100);
    let c = y.rem_euclid(100);
    let d = b.div_euclid(4);
    let e = b.rem_euclid(4);
    let f = (b + 8).div_euclid(25);
    let g = (b - f + 1).div_euclid(3);
    let h = (19 * a + b - d - g + 15).rem_euclid(30);
    let i = c.div_euclid(4);
    let k = c.rem_euclid(4);
    let l = (32 + 2 * e + 2 * i - h - k).rem_euclid(7);
    let m = (a + 11 * h + 22 * l).div_euclid(451);
    let month = (h + l - 7 * m + 114).div_euclid(31);
    let day = (h + l - 7 * m + 114).rem_euclid(31) + 1;
    let easter = Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()?;
    easter.yesterday().ok()?.yesterday().ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn regular_market_hours_handle_est_edt_weekends_and_holidays() {
        // EST (UTC-5): Mon 2026-12-07 09:30 ET == 14:30Z, 16:00 ET == 21:00Z.
        assert!(!is_us_regular_market_hours(ts("2026-12-07T14:29:59Z")).unwrap());
        assert!(is_us_regular_market_hours(ts("2026-12-07T14:30:00Z")).unwrap());
        assert!(is_us_regular_market_hours(ts("2026-12-07T20:59:59Z")).unwrap());
        assert!(!is_us_regular_market_hours(ts("2026-12-07T21:00:00Z")).unwrap());

        // EDT (UTC-4): Mon 2026-07-06 09:30 ET == 13:30Z, 16:00 ET == 20:00Z.
        assert!(!is_us_regular_market_hours(ts("2026-07-06T13:29:59Z")).unwrap());
        assert!(is_us_regular_market_hours(ts("2026-07-06T13:30:00Z")).unwrap());
        assert!(!is_us_regular_market_hours(ts("2026-07-06T20:00:00Z")).unwrap());

        // Weekend (Sat 2026-12-05).
        assert!(!is_us_regular_market_hours(ts("2026-12-05T16:00:00Z")).unwrap());

        // Holidays in 2026: Independence Day observed Fri Jul 3, Thanksgiving Nov 26,
        // Good Friday Apr 3, Christmas Dec 25.
        for holiday in [
            "2026-04-03T15:00:00Z",
            "2026-07-03T15:00:00Z",
            "2026-11-26T16:00:00Z",
            "2026-12-25T16:00:00Z",
        ] {
            assert!(
                !is_us_regular_market_hours(ts(holiday)).unwrap(),
                "{holiday} must be closed"
            );
        }
    }

    #[test]
    fn iex_freshness_classifies_live_delayed_and_off_hours() {
        // Active quote 10s old during US market hours -> Live (`A`).
        let badge = classify_iex_freshness(
            ts("2026-12-07T15:30:10Z"),
            ts("2026-12-07T15:30:00Z"),
            true,
        )
        .unwrap();
        assert_eq!(badge, FreshnessBadge::Live);

        // After-hours -> DelayedEod (`*`).
        let off = classify_iex_freshness(
            ts("2026-12-07T22:00:00Z"),
            ts("2026-12-07T21:00:00Z"),
            true,
        )
        .unwrap();
        assert_eq!(off, FreshnessBadge::DelayedEod);

        // During market hours, but quote has no active trade/book fields -> DelayedEod (`*`).
        let inactive = classify_iex_freshness(
            ts("2026-12-07T15:30:10Z"),
            ts("2026-12-07T15:30:00Z"),
            false,
        )
        .unwrap();
        assert_eq!(inactive, FreshnessBadge::DelayedEod);

        // During market hours, but quote is from previous trading day -> DelayedEod (`*`).
        let prior_day = classify_iex_freshness(
            ts("2026-12-07T15:30:10Z"),
            ts("2026-12-04T21:00:00Z"),
            true,
        )
        .unwrap();
        assert_eq!(prior_day, FreshnessBadge::DelayedEod);
    }
}
