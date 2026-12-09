//! Steps 1–3 of a job's persistence (SPEC-0026 §0.5.6), pure and unit-tested.
//!
//! 1. Daily-label convention and session check, on every bar inside the span of the
//!    labels to add (bars outside it are dropped first and never fail the job): the label
//!    is `00:00:00Z`, a weekday on every route at every date, and not a modelled holiday
//!    (the holiday lookup alone is skipped below the floor and counted). A failure is
//!    `PRODUCER_STAMP`. The host never re-stamps a vendor bar.
//! 2. Forming-bar filter (D3), on every bar of the output:
//!    `bar_known_at_ns(bar, route_clock) > min(requested_at, captured_at)` drops the bar
//!    and counts it as forming (SPEC-0026 §0.9.1).
//! 3. Window and no overlap: bars outside the labels to add, or inside the stored
//!    coverage, are dropped; a label repeated in one output is `PRODUCER_DUPLICATE`.

use std::collections::{BTreeSet, HashSet};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::shp1::{PRODUCER_DUPLICATE, PRODUCER_STAMP};
use sentinel_core::{bar_known_at_ns, BarClock, RawOhlcvBar};

use super::route::{DayKind, SessionCalendar};

/// Nanoseconds per day.
pub(crate) const NANOS_PER_DAY: i64 = 86_400_000_000_000;

/// The UTC date of a label (floor of the day).
pub(crate) fn label_date(timestamp_ns: i64) -> Option<Date> {
    let day_start = timestamp_ns
        .div_euclid(NANOS_PER_DAY)
        .checked_mul(NANOS_PER_DAY)?;
    Timestamp::from_nanosecond(i128::from(day_start))
        .ok()
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date())
}

/// `00:00:00Z` of `date`, in nanoseconds.
#[cfg(test)]
pub(crate) fn date_label_ns(date: Date) -> Option<i64> {
    let ts = date
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp();
    i64::try_from(ts.as_nanosecond()).ok()
}

/// What survived steps 1–3.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Filtered {
    pub(crate) keep: Vec<RawOhlcvBar>,
    /// Earliest label that passed step 1 (the floor's `e`).
    pub(crate) earliest_returned: Option<Date>,
    pub(crate) forming_dropped: u64,
    pub(crate) overlap_dropped: u64,
    pub(crate) calendar_unchecked: u64,
}

/// Runs steps 1–3. `need` must not be empty. `coverage` is `[min, max]` read just
/// before the write; `bound_ns = min(requested_at, captured_at)`.
pub(crate) fn filter_bars(
    bars: &[RawOhlcvBar],
    need: &BTreeSet<Date>,
    coverage: Option<(Date, Date)>,
    clock: &BarClock,
    bound_ns: i64,
    calendar: &mut SessionCalendar,
) -> Result<Filtered, &'static str> {
    let mut out = Filtered::default();
    let (Some(first), Some(last)) = (need.first().copied(), need.last().copied()) else {
        out.overlap_dropped = bars.len() as u64;
        return Ok(out);
    };
    // (label date, bar, inside the span of the labels to add)
    let mut labelled = Vec::with_capacity(bars.len());
    for bar in bars {
        let date = label_date(bar.timestamp_ns);
        let in_span = date.is_some_and(|date| date >= first && date <= last);
        labelled.push((date, *bar, in_span));
    }
    // Step 1, over every bar of the span, before anything is kept.
    let mut seen = HashSet::with_capacity(labelled.len());
    for (date, bar, in_span) in &labelled {
        let (Some(date), true) = (date, *in_span) else {
            continue;
        };
        if bar.timestamp_ns.rem_euclid(NANOS_PER_DAY) != 0 {
            return Err(PRODUCER_STAMP);
        }
        match calendar.day(*date) {
            DayKind::Weekend | DayKind::Holiday => return Err(PRODUCER_STAMP),
            DayKind::UncheckedWeekday => out.calendar_unchecked += 1,
            DayKind::Session => {}
        }
        if !seen.insert(bar.timestamp_ns) {
            return Err(PRODUCER_DUPLICATE);
        }
        out.earliest_returned = Some(out.earliest_returned.map_or(*date, |e| e.min(*date)));
    }
    for (date, bar, in_span) in labelled {
        // Step 2 (D3), on every bar: a forming bar is never kept, wherever it falls.
        // A bar outside the span with no valid knowable instant is a step 3 drop.
        if let Ok(known_at) = bar_known_at_ns(&bar, clock) {
            if known_at > bound_ns {
                out.forming_dropped += 1;
                continue;
            }
        } else if in_span {
            return Err(PRODUCER_STAMP);
        }
        // Step 3.
        let keep = match (date, in_span) {
            (Some(date), true) => {
                let covered = coverage.is_some_and(|(min, max)| date >= min && date <= max);
                !covered && need.contains(&date)
            }
            _ => false,
        };
        if keep {
            out.keep.push(bar);
        } else {
            out.overlap_dropped += 1;
        }
    }
    out.keep.sort_by_key(|b| b.timestamp_ns);
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::ingest::route::{Market, Route};

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    fn bar_at(ns: i64) -> RawOhlcvBar {
        RawOhlcvBar {
            timestamp_ns: ns,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    fn bar(date: Date) -> RawOhlcvBar {
        bar_at(date_label_ns(date).unwrap())
    }

    fn ns(s: &str) -> i64 {
        i64::try_from(s.parse::<Timestamp>().unwrap().as_nanosecond()).unwrap()
    }

    fn need(days: &[Date]) -> BTreeSet<Date> {
        days.iter().copied().collect()
    }

    #[test]
    fn forming_bar_is_dropped_at_the_d3_bound() {
        let route = Route::for_token("B3").unwrap();
        let mut cal = SessionCalendar::new(Market::B3);
        let need = need(&[d(2026, 2, 27), d(2026, 3, 2)]);
        let bars = [bar(d(2026, 2, 27)), bar(d(2026, 3, 2))];
        let out = filter_bars(
            &bars,
            &need,
            None,
            &route.clock(),
            ns("2026-03-03T02:59:59Z"),
            &mut cal,
        )
        .unwrap();
        assert_eq!(out.keep.len(), 1);
        assert_eq!(out.forming_dropped, 1);
        let out = filter_bars(
            &bars,
            &need,
            None,
            &route.clock(),
            ns("2026-03-03T03:00:00Z"),
            &mut cal,
        )
        .unwrap();
        assert_eq!(out.keep.len(), 2);
    }

    #[test]
    fn producer_stamps_fail_inside_the_span_only() {
        let route = Route::for_token("B3").unwrap();
        let mut cal = SessionCalendar::new(Market::B3);
        let need = need(&[d(2026, 2, 13), d(2026, 2, 18), d(2026, 3, 2)]);
        let bound = ns("2026-03-04T12:00:00Z");
        for bad in [
            bar_at(ns("2026-03-02T13:00:00Z")),
            bar(d(2026, 3, 1)),  // Sunday
            bar(d(2026, 2, 17)), // Carnival Tuesday
        ] {
            assert_eq!(
                filter_bars(
                    &[bar(d(2026, 3, 2)), bad],
                    &need,
                    None,
                    &route.clock(),
                    bound,
                    &mut cal
                ),
                Err(PRODUCER_STAMP)
            );
        }
        // A bad label outside the span is dropped, not fatal.
        let out = filter_bars(
            &[bar(d(2026, 2, 8)), bar(d(2026, 3, 2))],
            &need,
            None,
            &route.clock(),
            bound,
            &mut cal,
        )
        .unwrap();
        assert_eq!((out.keep.len(), out.overlap_dropped), (1, 1));
        assert_eq!(
            filter_bars(
                &[bar(d(2026, 3, 2)), bar(d(2026, 3, 2))],
                &need,
                None,
                &route.clock(),
                bound,
                &mut cal
            ),
            Err(PRODUCER_DUPLICATE)
        );
    }

    #[test]
    fn us_floor_counts_unchecked_weekdays_and_refuses_weekends() {
        let route = Route::for_token("US").unwrap();
        let mut cal = SessionCalendar::new(Market::Us);
        let bound = ns("2026-03-04T12:00:00Z");
        let need_1997 = need(&[d(1997, 1, 17), d(1997, 1, 20), d(1997, 1, 21)]);
        let out = filter_bars(
            &[bar(d(1997, 1, 20))],
            &need_1997,
            None,
            &route.clock(),
            bound,
            &mut cal,
        )
        .unwrap();
        assert_eq!((out.keep.len(), out.calendar_unchecked), (1, 1));
        assert_eq!(
            filter_bars(
                &[bar(d(1997, 1, 19))],
                &need_1997,
                None,
                &route.clock(),
                bound,
                &mut cal
            ),
            Err(PRODUCER_STAMP)
        );
        let need_2026 = need(&[d(2026, 1, 16), d(2026, 1, 20)]);
        assert_eq!(
            filter_bars(
                &[bar(d(2026, 1, 19))],
                &need_2026,
                None,
                &route.clock(),
                bound,
                &mut cal
            ),
            Err(PRODUCER_STAMP)
        );
        let b3 = Route::for_token("B3").unwrap();
        let mut b3cal = SessionCalendar::new(Market::B3);
        assert_eq!(
            filter_bars(
                &[bar(d(1997, 1, 19))],
                &need_1997,
                None,
                &b3.clock(),
                bound,
                &mut b3cal
            ),
            Err(PRODUCER_STAMP)
        );
    }

    #[test]
    fn coverage_and_outside_need_are_dropped() {
        let route = Route::for_token("B3").unwrap();
        let mut cal = SessionCalendar::new(Market::B3);
        let need = need(&[d(2026, 3, 4), d(2026, 3, 5)]);
        let bars = [bar(d(2026, 3, 3)), bar(d(2026, 3, 4)), bar(d(2026, 3, 5))];
        let out = filter_bars(
            &bars,
            &need,
            Some((d(2026, 1, 2), d(2026, 3, 4))),
            &route.clock(),
            ns("2026-03-09T12:00:00Z"),
            &mut cal,
        )
        .unwrap();
        assert_eq!(out.keep, vec![bar(d(2026, 3, 5))]);
        assert_eq!(out.overlap_dropped, 2);
    }
}
