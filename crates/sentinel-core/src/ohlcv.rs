//! Raw traded OHLCV bars (Rule D3). Vendor pre-adjusted prices are never the schema.

use jiff::tz::TimeZone;
use jiff::Timestamp;

use crate::CoreError;

/// Nanoseconds per UTC day.
pub(crate) const NANOS_PER_DAY: i64 = 86_400_000_000_000;

/// Nanoseconds per second.
const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// Nanoseconds from `00:00Z` of a day to `12:00Z` of the next day (D3 unknown-zone rule).
const NANOS_TO_NEXT_NOON_UTC: i64 = NANOS_PER_DAY + NANOS_PER_DAY / 2;

/// One raw traded bar: 6 columns x 8 bytes = 48 bytes per row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawOhlcvBar {
    /// UTC epoch nanoseconds (column 1).
    pub timestamp_ns: i64,
    /// Raw traded open (column 2).
    pub open: f64,
    /// Raw traded high (column 3).
    pub high: f64,
    /// Raw traded low (column 4).
    pub low: f64,
    /// Raw traded close (column 5).
    pub close: f64,
    /// Raw traded volume in base units (column 6).
    pub volume: f64,
}

impl RawOhlcvBar {
    /// Whole days since the Unix epoch (UTC) of this bar's timestamp.
    #[must_use]
    pub const fn epoch_day(&self) -> i64 {
        self.timestamp_ns.div_euclid(NANOS_PER_DAY)
    }
}

/// How a bar's label `timestamp_ns` maps to the instant the bar became knowable
/// (Rule D3; SPEC-0006 Amendment A3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarClock {
    /// Intraday bar labelled with its **start**; it is knowable at its end.
    Intraday {
        /// Bar length in seconds; must be positive.
        interval_secs: u32,
    },
    /// Daily bar labelled `00:00:00Z` of its exchange trade date `D`.
    Daily {
        /// Exchange time zone. `None` means unknown: the bar is knowable at `D + 1 12:00Z`.
        exchange_tz: Option<TimeZone>,
    },
}

/// The knowable instant of `bar` under `clock`, in UTC epoch nanoseconds (Rule D3).
///
/// * Intraday: `timestamp_ns + interval_secs × 10⁹`, the bar's end.
/// * Daily: the first instant of civil day `D + 1` in the exchange zone (DST-aware), where
///   `D` is the UTC date of a `00:00:00Z` label; `D + 1 12:00Z` when the zone is unknown.
///
/// The result is always later than `bar.timestamp_ns`.
///
/// # Errors
///
/// [`CoreError::InvalidPayload`] for `interval_secs = 0`, a daily label that is not exactly
/// `00:00:00Z`, or a result outside the `i64` nanosecond range.
pub fn bar_known_at_ns(bar: &RawOhlcvBar, clock: &BarClock) -> Result<i64, CoreError> {
    let invalid = |reason: &str| CoreError::InvalidPayload(format!("bar known_at: {reason}"));
    let known_at = match clock {
        BarClock::Intraday { interval_secs: 0 } => {
            return Err(invalid("intraday interval must be positive"));
        }
        BarClock::Intraday { interval_secs } => i64::from(*interval_secs)
            .checked_mul(NANOS_PER_SECOND)
            .and_then(|length| bar.timestamp_ns.checked_add(length))
            .ok_or_else(|| invalid("intraday bar end overflows"))?,
        BarClock::Daily { .. } if bar.timestamp_ns.rem_euclid(NANOS_PER_DAY) != 0 => {
            return Err(invalid(
                "daily bar label must be 00:00:00Z of the trade date",
            ));
        }
        BarClock::Daily { exchange_tz: None } => bar
            .timestamp_ns
            .checked_add(NANOS_TO_NEXT_NOON_UTC)
            .ok_or_else(|| invalid("daily bar known_at overflows"))?,
        BarClock::Daily {
            exchange_tz: Some(tz),
        } => {
            let next_day = Timestamp::from_nanosecond(i128::from(bar.timestamp_ns))
                .and_then(|label| label.to_zoned_datetime(TimeZone::UTC).date().tomorrow())
                .map_err(|_| invalid("daily trade date out of range"))?;
            // `to_zoned_datetime` resolves a midnight DST gap to the first instant after it.
            let start = next_day
                .to_zoned_datetime(tz.clone())
                .map_err(|_| invalid("next exchange day out of range"))?;
            i64::try_from(start.timestamp().as_nanosecond())
                .map_err(|_| invalid("daily bar known_at overflows"))?
        }
    };
    if known_at <= bar.timestamp_ns {
        return Err(invalid("bar must become knowable after its label"));
    }
    Ok(known_at)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn bar_is_48_bytes_and_epoch_day_floors() {
        assert_eq!(std::mem::size_of::<RawOhlcvBar>(), 48);
        let bar = |ts| RawOhlcvBar {
            timestamp_ns: ts,
            open: 0.0,
            high: 0.0,
            low: 0.0,
            close: 0.0,
            volume: 0.0,
        };
        assert_eq!(bar(0).epoch_day(), 0);
        assert_eq!(bar(NANOS_PER_DAY - 1).epoch_day(), 0);
        assert_eq!(bar(NANOS_PER_DAY).epoch_day(), 1);
        assert_eq!(bar(-1).epoch_day(), -1);
    }

    fn label(rfc3339: &str) -> RawOhlcvBar {
        let ns = rfc3339.parse::<Timestamp>().unwrap().as_nanosecond();
        RawOhlcvBar {
            timestamp_ns: i64::try_from(ns).unwrap(),
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    fn known_at(rfc3339: &str, clock: &BarClock) -> String {
        let ns = bar_known_at_ns(&label(rfc3339), clock).unwrap();
        Timestamp::from_nanosecond(i128::from(ns))
            .unwrap()
            .to_string()
    }

    fn daily(posix: &str) -> BarClock {
        BarClock::Daily {
            exchange_tz: Some(TimeZone::posix(posix).unwrap()),
        }
    }

    // The crate ships no tz database, so the IANA zones are spelled as POSIX TZ
    // strings that match tzdata over the dates under test.
    const NEW_YORK: &str = "EST5EDT,M3.2.0,M11.1.0";
    const SAO_PAULO_SINCE_2019: &str = "<-03>3";
    /// Brazil's summer-time rule for the 2018-19 season: it starts at 00:00 local on
    /// the first Sunday of November (M11.1.0) and ends on the third Sunday of
    /// February (M2.3.0). It also matches America/Sao_Paulo in February 2018, the
    /// tail of the 2017-18 season, which began earlier, on 2017-10-15.
    const SAO_PAULO_2018_2019: &str = "<-03>3<-02>,M11.1.0/0,M2.3.0/0";

    #[test]
    fn intraday_known_at_is_the_bar_end() {
        let one_minute = BarClock::Intraday { interval_secs: 60 };
        assert_eq!(
            known_at("2026-03-02T14:50:00Z", &one_minute),
            "2026-03-02T14:51:00Z"
        );
        let five_minutes = BarClock::Intraday { interval_secs: 300 };
        assert_eq!(
            known_at("2026-03-02T20:55:00Z", &five_minutes),
            "2026-03-02T21:00:00Z"
        );
        let zero = BarClock::Intraday { interval_secs: 0 };
        assert!(bar_known_at_ns(&label("2026-03-02T14:50:00Z"), &zero).is_err());
        let mut last = label("2026-03-02T14:50:00Z");
        last.timestamp_ns = i64::MAX - 1;
        assert!(bar_known_at_ns(&last, &one_minute).is_err());
    }

    /// SPEC-0006 A3 V2 unit vectors.
    #[test]
    fn daily_known_at_is_the_next_exchange_day() {
        let b3 = daily(SAO_PAULO_SINCE_2019);
        assert_eq!(
            known_at("2026-03-02T00:00:00Z", &b3),
            "2026-03-03T03:00:00Z"
        );
        assert_eq!(
            known_at("2024-03-28T00:00:00Z", &b3),
            "2024-03-29T03:00:00Z"
        );
        assert_eq!(
            known_at("2018-02-10T00:00:00Z", &daily(SAO_PAULO_2018_2019)),
            "2018-02-11T02:00:00Z"
        );
        let nyse = daily(NEW_YORK);
        assert_eq!(
            known_at("2026-03-06T00:00:00Z", &nyse),
            "2026-03-07T05:00:00Z"
        );
        assert_eq!(
            known_at("2026-03-09T00:00:00Z", &nyse),
            "2026-03-10T04:00:00Z"
        );
        let unknown = BarClock::Daily { exchange_tz: None };
        assert_eq!(
            known_at("2026-03-02T00:00:00Z", &unknown),
            "2026-03-03T12:00:00Z"
        );
        for clock in [b3, nyse, unknown] {
            assert!(bar_known_at_ns(&label("2026-03-02T13:00:00Z"), &clock).is_err());
        }
    }

    #[test]
    fn daily_known_at_skips_a_midnight_dst_gap() {
        // Brazil's 2018-19 summer time began at 00:00 local on 2018-11-04, so local
        // midnight did not exist that day; jiff's compatible strategy moves it to
        // 01:00 -02, which is 03:00Z.
        assert_eq!(
            known_at("2018-11-03T00:00:00Z", &daily(SAO_PAULO_2018_2019)),
            "2018-11-04T03:00:00Z"
        );
    }
}
