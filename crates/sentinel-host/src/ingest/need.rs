//! The need of a `provider.trigger_sync` request (SPEC-0026 §0.5.5 "Freshness
//! short-cut", "History floor", "Window"): the sessions it would add.

use std::collections::BTreeSet;

use jiff::civil::Date;
use jiff::ToSpan;

use super::route::SessionCalendar;

/// Inputs of the need computation.
#[derive(Debug, Clone)]
pub(crate) struct NeedInput {
    pub(crate) start: Option<Date>,
    pub(crate) end: Option<Date>,
    pub(crate) l_star: Date,
    /// Stored coverage `[min, max]`.
    pub(crate) coverage: Option<(Date, Date)>,
    /// History floor (already `None` when forced or expired).
    pub(crate) floor: Option<Date>,
    /// A job for this FIGI ended less than `ohlcv_sync_cooldown_ms` ago and the request
    /// is not forced: the catch-up side is empty.
    pub(crate) cooldown_active: bool,
    pub(crate) history_years: u8,
}

/// The labels a request would add.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Need {
    pub(crate) catch_up: BTreeSet<Date>,
    pub(crate) backfill: BTreeSet<Date>,
    /// The window reaches below the stored coverage (a backfill, or a first window):
    /// only then may a completed job record a floor.
    pub(crate) below_coverage: bool,
    /// `end_label`.
    pub(crate) end_label: Date,
}

impl Need {
    /// Every label to add.
    pub(crate) fn all(&self) -> BTreeSet<Date> {
        self.catch_up.union(&self.backfill).copied().collect()
    }

    /// Whether nothing would be added (`Fresh`).
    pub(crate) fn is_empty(&self) -> bool {
        self.catch_up.is_empty() && self.backfill.is_empty()
    }
}

/// Computes the need.
pub(crate) fn compute(input: &NeedInput, calendar: &mut SessionCalendar) -> Need {
    let end_label = input.end.map_or(input.l_star, |end| end.min(input.l_star));
    let mut need = Need {
        end_label,
        ..Need::default()
    };
    match input.coverage {
        None => {
            // A first window counts as a catch-up for the cooldown.
            if input.cooldown_active {
                return need;
            }
            let default_start = end_label
                .checked_sub(i64::from(input.history_years).years())
                .unwrap_or(end_label);
            let start = input.start.unwrap_or(default_start);
            let low = input.floor.map_or(start, |floor| start.max(floor));
            if low <= end_label {
                need.catch_up = calendar.need_days(low, end_label).into_iter().collect();
                need.below_coverage = true;
            }
        }
        Some((min, max)) => {
            if !input.cooldown_active {
                // S* unknown (calendar error) -> use end_label; never assume freshness.
                let s_star = calendar.latest_session(input.l_star).unwrap_or(end_label);
                let hi = end_label.min(s_star);
                if let Ok(from) = max.tomorrow() {
                    if from <= hi {
                        need.catch_up = calendar.need_days(from, hi).into_iter().collect();
                    }
                }
            }
            if let Some(start) = input.start {
                let low = input.floor.map_or(start, |floor| start.max(floor));
                if low < min {
                    if let Ok(to) = min.yesterday() {
                        let days: BTreeSet<Date> = calendar
                            .need_days(low, to.min(end_label))
                            .into_iter()
                            .collect();
                        if !days.is_empty() {
                            need.backfill = days;
                            need.below_coverage = true;
                        }
                    }
                }
            }
        }
    }
    need
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::ingest::route::Market;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    fn input(l_star: Date, coverage: Option<(Date, Date)>) -> NeedInput {
        NeedInput {
            start: None,
            end: None,
            l_star,
            coverage,
            floor: None,
            cooldown_active: false,
            history_years: 5,
        }
    }

    #[test]
    fn fresh_over_a_weekend_and_over_carnival() {
        let mut cal = SessionCalendar::new(Market::B3);
        let n = compute(
            &input(d(2026, 3, 8), Some((d(2021, 3, 8), d(2026, 3, 6)))),
            &mut cal,
        );
        assert!(n.is_empty());
        let n = compute(
            &input(d(2026, 2, 17), Some((d(2021, 3, 8), d(2026, 2, 13)))),
            &mut cal,
        );
        assert!(n.is_empty());
    }

    #[test]
    fn backfill_is_never_short_circuited_by_the_cooldown() {
        let mut cal = SessionCalendar::new(Market::B3);
        let mut i = input(d(2026, 3, 8), Some((d(2021, 3, 8), d(2026, 3, 6))));
        i.start = Some(d(2015, 1, 1));
        i.cooldown_active = true;
        let n = compute(&i, &mut cal);
        assert!(n.catch_up.is_empty());
        assert_eq!(n.backfill.first(), Some(&d(2015, 1, 2)));
        assert_eq!(n.backfill.last(), Some(&d(2021, 3, 5)));
        assert!(n.below_coverage);
    }

    #[test]
    fn sessions_not_days() {
        let mut cal = SessionCalendar::new(Market::Us);
        let mut i = input(d(2026, 3, 8), Some((d(2015, 1, 2), d(2026, 3, 6))));
        i.start = Some(d(2015, 1, 1));
        assert!(compute(&i, &mut cal).is_empty());
        i.start = None;
        i.end = Some(d(2026, 3, 8));
        assert!(compute(&i, &mut cal).is_empty());
    }

    #[test]
    fn first_window_and_floor() {
        let mut cal = SessionCalendar::new(Market::B3);
        let mut i = input(d(2026, 3, 8), None);
        let n = compute(&i, &mut cal);
        assert_eq!(n.catch_up.first(), Some(&d(2021, 3, 8)));
        assert_eq!(n.catch_up.last(), Some(&d(2026, 3, 6)));
        i.floor = Some(d(2026, 3, 9));
        assert!(compute(&i, &mut cal).is_empty());
        i.floor = None;
        i.cooldown_active = true;
        assert!(compute(&i, &mut cal).is_empty());
    }
}
