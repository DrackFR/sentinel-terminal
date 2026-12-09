//! Curated central-bank meeting calendar (`cb.calendar`, SPEC-0021 Amendment A3).
//!
//! Configuration, not data: the official schedules each bank publishes once a year,
//! transcribed by hand with the source and the access date. A date the source marks
//! tentative stays tentative here; an event is `done` once its instant is at or before
//! the request's `as_of`. Only the decision day of each meeting is listed (the
//! announcement time is the bank's usual local time, converted with `jiff`, Rule D3).
//!
//! Sources (accessed 2026-12-09):
//! * FOMC: <https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm>, 2027
//!   schedule as revised on 2026-11-12 (October 2027 is a strategy-only meeting with no
//!   policy decision; the first 2028 meeting is 2028-01-25/26). Statement at 14:00 New
//!   York.
//! * Copom: BCB Comunicado nº 45.452 of 2026-06-23 (2027 calendar); 283rd meeting on
//!   2026-12-08/09. Statement from 18:30 São Paulo.
//! * ECB: Governing Council schedule
//!   <https://www.ecb.europa.eu/press/calendars/mgcgc/html/index.en.html> and the
//!   2026-06-30 reserve-maintenance press release. Decision at 14:15 Frankfurt.
//!
//! Earlier 2026 meetings are not listed: past decisions come from the policy-rate
//! series (`cb.decisions`).

use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::shp1::CbEventDto;

use crate::clock::rfc3339;

/// One curated event.
#[derive(Debug, Clone, Copy)]
pub struct CbEvent {
    /// `BCB`, `FED` or `ECB`.
    pub bank: &'static str,
    /// Local date of the announcement.
    pub date: (i16, i8, i8),
    /// `decision` or `statement`.
    pub kind: &'static str,
    /// Title.
    pub title: &'static str,
}

const fn fed(y: i16, m: i8, d: i8) -> CbEvent {
    CbEvent {
        bank: "FED",
        date: (y, m, d),
        kind: "decision",
        title: "FOMC rate decision",
    }
}

const fn copom(y: i16, m: i8, d: i8) -> CbEvent {
    CbEvent {
        bank: "BCB",
        date: (y, m, d),
        kind: "decision",
        title: "Copom rate decision",
    }
}

const fn ecb(y: i16, m: i8, d: i8) -> CbEvent {
    CbEvent {
        bank: "ECB",
        date: (y, m, d),
        kind: "decision",
        title: "ECB monetary policy decision",
    }
}

/// The calendar, by bank then date.
pub const CB_CALENDAR: [CbEvent; 28] = [
    fed(2026, 12, 9),
    fed(2027, 1, 27),
    fed(2027, 3, 17),
    fed(2027, 4, 28),
    fed(2027, 6, 9),
    fed(2027, 7, 28),
    fed(2027, 9, 15),
    CbEvent {
        bank: "FED",
        date: (2027, 10, 27),
        kind: "statement",
        title: "FOMC strategy meeting (no policy decision)",
    },
    fed(2027, 11, 17),
    fed(2028, 1, 26),
    copom(2026, 12, 9),
    copom(2027, 1, 27),
    copom(2027, 3, 17),
    copom(2027, 4, 28),
    copom(2027, 6, 16),
    copom(2027, 8, 4),
    copom(2027, 9, 22),
    copom(2027, 10, 27),
    copom(2027, 12, 8),
    ecb(2026, 12, 17),
    ecb(2027, 2, 4),
    ecb(2027, 3, 18),
    ecb(2027, 4, 29),
    ecb(2027, 6, 10),
    ecb(2027, 7, 22),
    ecb(2027, 9, 9),
    ecb(2027, 10, 28),
    ecb(2027, 12, 16),
];

/// Announcement time and zone of a bank.
fn local_time(bank: &str) -> Option<(Time, &'static str)> {
    match bank {
        "FED" => Some((Time::constant(14, 0, 0, 0), "America/New_York")),
        "BCB" => Some((Time::constant(18, 30, 0, 0), "America/Sao_Paulo")),
        "ECB" => Some((Time::constant(14, 15, 0, 0), "Europe/Berlin")),
        _ => None,
    }
}

/// UTC instant of an event (DST-aware, `.later()` on ambiguity).
#[must_use]
pub fn event_instant(event: &CbEvent) -> Option<Timestamp> {
    let (time, zone) = local_time(event.bank)?;
    let (y, m, d) = event.date;
    let date = Date::new(y, m, d).ok()?;
    let tz = TimeZone::get(zone).ok()?;
    tz.to_ambiguous_timestamp(date.to_datetime(time))
        .later()
        .ok()
}

/// The `cb.calendar` rows of `bank`, oldest first, with `done` at `as_of`.
#[must_use]
pub fn calendar_of(bank: &str, as_of: Timestamp) -> Vec<CbEventDto> {
    let mut rows: Vec<(Timestamp, &CbEvent)> = CB_CALENDAR
        .iter()
        .filter(|e| e.bank == bank)
        .filter_map(|e| event_instant(e).map(|t| (t, e)))
        .collect();
    rows.sort_by_key(|(t, _)| *t);
    rows.into_iter()
        .map(|(t, e)| CbEventDto {
            event_ts_utc: rfc3339(t),
            kind: e.kind.to_owned(),
            title: e.title.to_owned(),
            status: if t <= as_of { "done" } else { "scheduled" }.to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn local_announcement_times_convert_with_dst() {
        let fomc = calendar_of("FED", "2026-12-09T20:00:00Z".parse().unwrap());
        // 14:00 New York in December is 19:00Z; in June (EDT) 18:00Z.
        assert_eq!(fomc[0].event_ts_utc, "2026-12-09T19:00:00Z");
        assert_eq!(fomc[0].status, "done");
        assert_eq!(fomc[4].event_ts_utc, "2027-06-09T18:00:00Z");
        assert_eq!(fomc[4].status, "scheduled");
        let copom = calendar_of("BCB", "2026-12-09T20:00:00Z".parse().unwrap());
        assert_eq!(copom[0].event_ts_utc, "2026-12-09T21:30:00Z");
        assert_eq!(copom[0].status, "scheduled");
        let ecb = calendar_of("ECB", "2026-12-09T20:00:00Z".parse().unwrap());
        assert_eq!(ecb[0].event_ts_utc, "2026-12-17T13:15:00Z");
        assert_eq!(ecb.len(), 9);
        assert!(calendar_of("BOJ", "2026-12-09T20:00:00Z".parse().unwrap()).is_empty());
    }
}
