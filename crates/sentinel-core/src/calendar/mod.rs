//! # Calendars (SPEC-0028 §4.4, P-03)
//!
//! Pure, I/O-free trading and business-day calendars:
//!
//! - [`Anbima`]: the ANBIMA national business-day calendar ("dia útil", DU), 1998–2099.
//! - [`B3Sessions`]: B3 equity trading sessions from 1998 on, with the 48 São Paulo
//!   closures ([`SP_CLOSURES`]) and the computed "last business day of the year" closure.
//! - [`market`], [`status`] and [`holidays`]: market hours for 21 exchanges keyed by ISO
//!   MIC, plus FX 24×5 and CME Globex ([`CalendarId`]).
//!
//! Wall-clock sessions are converted through the IANA zone of each market with `jiff`
//! and its **bundled** time-zone database (`tzdb-bundle-always`), so results never depend
//! on the operating system's tzdb. A DST-ambiguous local time resolves `.later()`.
//!
//! Holiday-rule fidelity is reported through [`Coverage`]: early closes, half days and
//! ad-hoc closures (days of mourning, weather) are not modelled.
//!
//! The vendor exchange-code → MIC mapping is SPEC-0025's `rosetta::exchange`; this module
//! accepts the core [`ExchangeMic`] only and holds no mapping of its own.

use std::fmt::Display;

use jiff::civil::{Date, Weekday};
use jiff::{Span, Timestamp};

use crate::entity::ExchangeMic;

mod anbima;
mod b3;
mod bits;
mod markets;
mod rules;

pub use anbima::Anbima;
pub use b3::{B3Sessions, SP_CLOSURES};
pub use markets::{
    holidays, market, static_memory_bytes, status, HolidaySet, HoursRule, LocalSession, Market,
    MARKETS,
};

/// Calendar failure (module-local; `crate::error` is not involved).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CalendarError {
    /// The date is outside the range the calendar models.
    #[error("{calendar}: {date} is outside the calendar's coverage")]
    OutsideCoverage {
        /// Calendar name (for example `"ANBIMA"` or `"B3"`).
        calendar: &'static str,
        /// Offending date.
        date: Date,
    },
    /// No calendar is known for this identifier.
    #[error("unknown calendar `{0}`")]
    UnknownCalendar(String),
    /// Date, time or time-zone arithmetic failed.
    #[error("calendar arithmetic failed: {0}")]
    Jiff(String),
}

impl CalendarError {
    pub(crate) fn jiff(e: impl Display) -> Self {
        Self::Jiff(e.to_string())
    }
}

/// Holiday-rule fidelity of a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Coverage {
    /// Every closure is modelled.
    Full,
    /// Rule-based: ad-hoc closures, early closes or session-hour changes are missing.
    Approximate,
    /// Holidays are not modelled at all (every weekday is a trading day).
    NotModelled,
}

/// Calendar identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CalendarId {
    /// An exchange by ISO 10383 MIC (`XNAS` is an alias of `XNYS`, `GLBX` of CME Globex).
    Mic(ExchangeMic),
    /// Spot FX, 24×5 (Sunday 17:00 to Friday 17:00 New York).
    Fx,
    /// CME Globex (Sunday 18:00 to Friday 17:00 New York, daily break 17:00–18:00).
    CmeGlobex,
}

/// Phase of a market at an instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarketPhase {
    /// A session is in progress.
    Open,
    /// A trading day whose first session has not started yet.
    BeforeOpen,
    /// Between two sessions of the same trading day (lunch break, CME daily break).
    Break,
    /// A trading day whose last session has ended.
    AfterClose,
    /// Saturday or Sunday (in the market's zone).
    Weekend,
    /// A weekday without a session.
    Holiday,
}

/// Market status at an instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketStatus {
    /// Phase at the queried instant.
    pub phase: MarketPhase,
    /// Next session open strictly after the queried instant (after the current session
    /// when the phase is `Open`).
    pub next_open: Timestamp,
    /// Close of the current session; `Some` exactly when `phase == Open`.
    pub next_close: Option<Timestamp>,
    /// Fidelity of the answer (the weaker of the date and hours coverage).
    pub coverage: Coverage,
}

/// First year [`easter`] accepts (the Gregorian calendar starts in 1582).
pub const EASTER_FIRST_YEAR: i16 = 1583;
/// Last year [`easter`] accepts.
pub const EASTER_LAST_YEAR: i16 = 9999;

/// Gregorian Easter Sunday (anonymous Gregorian algorithm), for 1583..=9999.
pub fn easter(year: i16) -> Result<Date, CalendarError> {
    if !(EASTER_FIRST_YEAR..=EASTER_LAST_YEAR).contains(&year) {
        let date = Date::new(year, 1, 1).map_err(CalendarError::jiff)?;
        return Err(CalendarError::OutsideCoverage {
            calendar: "easter",
            date,
        });
    }
    let y = i32::from(year);
    // Golden number, century and the solar/lunar corrections.
    let golden = y % 19;
    let century = y / 100;
    let year_in_century = y % 100;
    let leap_skips = century / 4;
    let century_rem = century % 4;
    let moon_corr = (century + 8) / 25;
    let lunar = (century - moon_corr + 1) / 3;
    let epact = (19 * golden + century - leap_skips - lunar + 15) % 30;
    let quarter = year_in_century / 4;
    let quarter_rem = year_in_century % 4;
    let weekday_off = (32 + 2 * century_rem + 2 * quarter - epact - quarter_rem) % 7;
    let correction = (golden + 11 * epact + 22 * weekday_off) / 451;
    let n = epact + weekday_off - 7 * correction + 114;
    let month = i8::try_from(n / 31).map_err(CalendarError::jiff)?;
    let day = i8::try_from(n % 31 + 1).map_err(CalendarError::jiff)?;
    Date::new(year, month, day).map_err(CalendarError::jiff)
}

/// `d + n` days.
pub(crate) fn add_days(d: Date, n: i64) -> Result<Date, CalendarError> {
    d.checked_add(Span::new().days(n))
        .map_err(CalendarError::jiff)
}

/// Saturday or Sunday.
pub(crate) fn is_weekend(d: Date) -> bool {
    matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday)
}

/// A civil date built at run time (typed error instead of a panic).
pub(crate) fn ymd(year: i16, month: i8, day: i8) -> Result<Date, CalendarError> {
    Date::new(year, month, day).map_err(CalendarError::jiff)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn easter_rejects_the_julian_era() {
        assert!(matches!(
            easter(1582),
            Err(CalendarError::OutsideCoverage {
                calendar: "easter",
                ..
            })
        ));
        assert_eq!(easter(1583).unwrap(), Date::constant(1583, 4, 10));
    }
}
