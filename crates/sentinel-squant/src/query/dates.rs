//! Civil-date arithmetic, relative bounds and evaluation calendars (SPEC-0015 §4.6.2, §4.7).
//!
//! No clock: the only anchor is `date(as_of)` (UTC calendar date of the `as_of` instant).
//!
//! Range rule (§4.6.12, A1-r2): every instant and every date the compiler produces must be
//! representable as `i64` nanoseconds since the epoch, together with its `eval_ts`. Dates are
//! therefore limited to [`min_date`]`..=`[`max_date`]; anything else fails `E127`. All
//! arithmetic is checked: an error path never saturates, defaults or clamps a knowledge
//! cut-off.

use jiff::civil::{Date, Weekday};
use jiff::{Span as JSpan, Timestamp};

use super::ast::{DBound, Freq};
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::lexer::DUnit;

/// Nanoseconds per day.
pub const NANOS_PER_DAY: i64 = 86_400_000_000_000;
/// Maximum window / duration in calendar days (`30Y`).
pub const MAX_WINDOW_DAYS: i64 = 30 * 366;
/// Largest window accepted per unit (`E121` above it): `30Y`, and in smaller units the
/// largest count that never exceeds 30 years — `10957D` (30 × 365 + 7 leap days, the
/// shortest 30-year span, so `30Y+1D` = `10958D` fails), `1565W`, `360M`, `120Q`, `7830B`.
#[must_use]
pub const fn max_window(unit: DUnit) -> i64 {
    match unit {
        DUnit::B => MAX_WINDOW_WEEKDAYS,
        DUnit::D => 30 * 365 + 7,
        DUnit::W => (30 * 365 + 7) / 7,
        DUnit::M => 30 * 12,
        DUnit::Q => 30 * 4,
        DUnit::Y => 30,
    }
}
/// Maximum window in weekdays (`7830B`).
pub const MAX_WINDOW_WEEKDAYS: i64 = 7_830;
/// Maximum evaluation calendar length (rows) — guards compile-time memory.
pub const MAX_CALENDAR_ROWS: usize = 40_000;

/// First date whose whole day is representable in `i64` nanoseconds (1677-09-22).
#[must_use]
pub fn min_date() -> Date {
    jiff::civil::date(1677, 9, 22)
}

/// Last date whose `eval_ts` (end of day) is representable in `i64` nanoseconds (2262-04-10).
#[must_use]
pub fn max_date() -> Date {
    jiff::civil::date(2262, 4, 10)
}

/// `E127 DateOutOfRange` with the given span.
#[must_use]
pub fn out_of_range(span: Span, what: &str) -> QueryError {
    QueryError::new(
        ErrorCode::DateOutOfRange,
        span,
        format!(
            "{what} is outside the representable range 1677-09-22..2262-04-10 (i64 nanoseconds)"
        ),
    )
    .with_hint(
        "SQQ instants are i64 nanoseconds since 1970; use dates between 1677-09-22 and 2262-04-10",
    )
}

/// Checks the representable date range (`E127`).
pub fn check_date(d: Date, span: Span, what: &str) -> QResult<Date> {
    if d < min_date() || d > max_date() {
        return Err(out_of_range(span, what));
    }
    Ok(d)
}

/// Days since 1970-01-01 (Hinnant), matching `sentinel_core`'s UTC convention.
#[must_use]
pub fn epoch_day(date: Date) -> i64 {
    let (y, m, d) = (
        i64::from(date.year()),
        i64::from(date.month()),
        i64::from(date.day()),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// UTC calendar date of an instant.
#[must_use]
pub fn utc_date(ts: Timestamp) -> Date {
    ts.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()
}

fn is_weekday(d: Date) -> bool {
    !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday)
}

/// `d + n days`, `None` on any overflow (never panics).
#[must_use]
pub fn add_days(d: Date, n: i64) -> Option<Date> {
    let span = JSpan::new().try_days(n).ok()?;
    d.checked_add(span).ok()
}

fn add_months(d: Date, n: i64) -> Option<Date> {
    let span = JSpan::new().try_months(n).ok()?;
    d.checked_add(span).ok()
}

/// Steps `n` weekdays (negative = backwards) from `0B`: `0B` is `d` when `d` is a weekday,
/// else the previous weekday; `±nB` then steps `n` weekdays from `0B` (§4.6.2: from Sunday
/// 2024-03-31, `-3B` = 2024-03-26).
#[must_use]
pub fn add_weekdays(d: Date, n: i64) -> Option<Date> {
    if n.checked_abs()? > MAX_WINDOW_WEEKDAYS {
        return None;
    }
    let mut cur = d;
    while !is_weekday(cur) {
        cur = add_days(cur, -1)?;
    }
    if n == 0 {
        return Some(cur);
    }
    let step = n.signum();
    let mut left = n.abs();
    while left > 0 {
        cur = add_days(cur, step)?;
        if is_weekday(cur) {
            left -= 1;
        }
    }
    Some(cur)
}

/// `d + n unit` with calendar rules (month-end clamping; `B` steps weekdays); `None` on any
/// overflow.
#[must_use]
pub fn shift(d: Date, n: i64, unit: DUnit) -> Option<Date> {
    match unit {
        DUnit::B => add_weekdays(d, n),
        DUnit::D => add_days(d, n),
        DUnit::W => add_days(d, n.checked_mul(7)?),
        DUnit::M => add_months(d, n),
        DUnit::Q => add_months(d, n.checked_mul(3)?),
        DUnit::Y => add_months(d, n.checked_mul(12)?),
    }
}

/// Upper bound of the calendar days spanned by `n` units (for scan extension); `None` on
/// overflow.
#[must_use]
pub fn approx_days(n: i64, unit: DUnit) -> Option<i64> {
    match unit {
        DUnit::B => n.checked_mul(7)?.checked_div(5)?.checked_add(4),
        DUnit::D => Some(n),
        DUnit::W => n.checked_mul(7),
        DUnit::M => n.checked_mul(31),
        DUnit::Q => n.checked_mul(92),
        DUnit::Y => n.checked_mul(366),
    }
}

/// Validates a window/duration size (`E121`).
pub fn check_duration(n: i64, unit: DUnit, span: Span) -> QResult<()> {
    if n == 0 {
        return Err(QueryError::new(
            ErrorCode::InvalidDuration,
            span,
            "a window must not be zero",
        ));
    }
    let too_big = n.checked_abs().is_none_or(|a| a > max_window(unit));
    if too_big {
        return Err(QueryError::new(
            ErrorCode::InvalidDuration,
            span,
            "duration longer than the 30Y / 7830B limit",
        )
        .with_hint("use a shorter window; windows are limited to 30Y or 7830B"));
    }
    Ok(())
}

/// Resolution context: the `as_of` instant, its UTC date and its exact `i64` nanoseconds.
///
/// Only [`Anchor::new`] builds it, and it rejects instants outside the representable range,
/// so [`Anchor::as_of_ns`] is exact by construction (it can never fall back to a bound).
#[derive(Debug, Clone, Copy)]
pub struct Anchor {
    /// `as_of` instant.
    pub as_of: Timestamp,
    /// `date(as_of)` (UTC).
    pub date: Date,
    as_of_ns: i64,
}

impl Anchor {
    /// Validates and builds the anchor (`E127` outside the representable range).
    pub fn new(as_of: Timestamp, span: Span) -> QResult<Self> {
        let ns = i64::try_from(as_of.as_nanosecond()).map_err(|_| out_of_range(span, "`as_of`"))?;
        let date = check_date(utc_date(as_of), span, "`as_of`")?;
        Ok(Self {
            as_of,
            date,
            as_of_ns: ns,
        })
    }

    /// `as_of` in ns (exact; validated by [`Anchor::new`]).
    #[must_use]
    pub fn as_of_ns(&self) -> i64 {
        self.as_of_ns
    }
}

/// Whether a bound was relative / absolute (for the `E320` vs `E323` choice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundKind {
    /// `-1M`, `0D`.
    Relative,
    /// `YYYY-MM-DD` / timestamp.
    Absolute,
}

/// Resolves a date bound against the anchor. Relative bounds after `date(as_of)` fail
/// `E320`; absolute bounds are returned as-is (callers apply `E323` where required). Every
/// result is within the representable range (`E127`).
pub fn resolve_bound(b: &DBound, anchor: &Anchor, span: Span) -> QResult<(Date, BoundKind)> {
    match b {
        DBound::Date(s) => {
            let d: Date = s.parse().map_err(|_| {
                QueryError::new(ErrorCode::InvalidDate, span, "impossible calendar date")
            })?;
            Ok((check_date(d, span, "date bound")?, BoundKind::Absolute))
        }
        DBound::Ts(s) => {
            let ts: Timestamp = s.parse().map_err(|_| {
                QueryError::new(ErrorCode::InvalidTimestamp, span, "malformed timestamp")
            })?;
            i64::try_from(ts.as_nanosecond()).map_err(|_| out_of_range(span, "timestamp bound"))?;
            Ok((
                check_date(utc_date(ts), span, "timestamp bound")?,
                BoundKind::Absolute,
            ))
        }
        DBound::Rel { n, unit } => {
            if *n > 0 {
                return Err(QueryError::new(
                    ErrorCode::RelativeDateAfterAsOf,
                    span,
                    "a relative bound resolves after the `as_of` date",
                )
                .with_hint("relative bounds count back from `as_of`: use `-n` or `0D`"));
            }
            if *n != 0 {
                let abs = n.checked_abs().ok_or_else(|| {
                    QueryError::new(ErrorCode::InvalidDuration, span, "duration out of range")
                })?;
                check_duration(abs, *unit, span)?;
            }
            let d = shift(anchor.date, *n, *unit)
                .ok_or_else(|| out_of_range(span, "relative bound"))?;
            let d = check_date(d, span, "relative bound")?;
            if d > anchor.date {
                return Err(QueryError::new(
                    ErrorCode::RelativeDateAfterAsOf,
                    span,
                    "a relative bound resolves after the `as_of` date",
                ));
            }
            Ok((d, BoundKind::Relative))
        }
    }
}

/// `eval_ts(d) = min(as_of, d + 1 day 00:00:00Z - 1 ns)` in ns; `None` when not
/// representable (callers fail `E127`; nothing is clamped).
#[must_use]
pub fn eval_ts_ns(d: Date, as_of_ns: i64) -> Option<i64> {
    let end = epoch_day(d)
        .checked_add(1)?
        .checked_mul(NANOS_PER_DAY)?
        .checked_sub(1)?;
    Some(end.min(as_of_ns))
}

fn period_key(d: Date, freq: Freq) -> (i16, i16) {
    match freq {
        Freq::D => (d.year(), d.day_of_year()),
        Freq::W => {
            let iso = d.iso_week_date();
            (iso.year(), i16::from(iso.week()))
        }
        Freq::M => (d.year(), i16::from(d.month())),
        Freq::Q => (d.year(), (i16::from(d.month()) - 1) / 3),
        Freq::Y => (d.year(), 0),
    }
}

/// Weekday calendar of `[lo, hi]` at `freq`: every weekday (`D`) or the last weekday of each
/// week/month/quarter/year, the last period clamped to `hi`.
pub fn calendar(lo: Date, hi: Date, freq: Freq, span: Span) -> QResult<Vec<Date>> {
    let mut out: Vec<Date> = Vec::new();
    if lo > hi {
        return Ok(out);
    }
    check_date(lo, span, "calendar date")?;
    check_date(hi, span, "calendar date")?;
    let mut cur = lo;
    let mut last_in_period: Option<Date> = None;
    let mut cur_key = period_key(cur, freq);
    loop {
        if is_weekday(cur) {
            let k = period_key(cur, freq);
            if freq == Freq::D {
                out.push(cur);
            } else {
                if k != cur_key {
                    if let Some(d) = last_in_period.take() {
                        out.push(d);
                    }
                    cur_key = k;
                }
                last_in_period = Some(cur);
            }
            if out.len() > MAX_CALENDAR_ROWS {
                return Err(QueryError::too_large(
                    "evaluation calendar longer than 40,000 dates",
                    span,
                ));
            }
        }
        if cur >= hi {
            break;
        }
        cur = add_days(cur, 1).ok_or_else(|| out_of_range(span, "calendar date"))?;
    }
    if let Some(d) = last_in_period {
        out.push(d);
    }
    Ok(out)
}

/// The weekday calendar's steps before `first` (for lags): `n` steps of `freq` ending before
/// `first`, oldest first.
pub fn calendar_prefix(first: Date, n: usize, freq: Freq, span: Span) -> QResult<Vec<Date>> {
    if n == 0 {
        return Ok(Vec::new());
    }
    let n_i64 = i64::try_from(n).map_err(|_| out_of_range(span, "calendar prefix"))?;
    let back = match freq {
        Freq::D => approx_days(n_i64, DUnit::B),
        Freq::W => approx_days(n_i64 + 1, DUnit::W),
        Freq::M => approx_days(n_i64 + 1, DUnit::M),
        Freq::Q => approx_days(n_i64 + 1, DUnit::Q),
        Freq::Y => approx_days(n_i64 + 1, DUnit::Y),
    }
    .and_then(i64::checked_neg)
    .ok_or_else(|| out_of_range(span, "calendar prefix"))?;
    let lo = add_days(first, back).ok_or_else(|| out_of_range(span, "calendar prefix"))?;
    let hi = add_days(first, -1).ok_or_else(|| out_of_range(span, "calendar prefix"))?;
    let all = calendar(lo, hi, freq, span)?;
    // Drop a trailing partial period that shares `first`'s period.
    let fk = period_key(first, freq);
    let all: Vec<Date> = all
        .into_iter()
        .filter(|d| freq == Freq::D || period_key(*d, freq) != fk)
        .collect();
    let skip = all.len().max(n) - n;
    Ok(all.into_iter().skip(skip).collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn relative_resolution_matches_spec_table() {
        let anchor = Anchor::new("2024-03-31T21:00:00Z".parse().unwrap(), Span::default()).unwrap();
        let r = |n, u| {
            resolve_bound(&DBound::Rel { n, unit: u }, &anchor, Span::default())
                .unwrap()
                .0
        };
        assert_eq!(r(-1, DUnit::M), d("2024-02-29"));
        assert_eq!(r(-1, DUnit::Y), d("2023-03-31"));
        assert_eq!(r(-3, DUnit::B), d("2024-03-26"));
        assert_eq!(r(0, DUnit::D), d("2024-03-31"));
        let e = resolve_bound(
            &DBound::Rel {
                n: 1,
                unit: DUnit::D,
            },
            &anchor,
            Span::default(),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::RelativeDateAfterAsOf);
    }

    #[test]
    fn monthly_calendar_uses_last_weekday() {
        let c = calendar(d("2024-01-01"), d("2024-03-15"), Freq::M, Span::default()).unwrap();
        assert_eq!(c, vec![d("2024-01-31"), d("2024-02-29"), d("2024-03-15")]);
    }

    #[test]
    fn epoch_day_known() {
        assert_eq!(epoch_day(d("1970-01-01")), 0);
        assert_eq!(epoch_day(d("2024-02-29")), 19_782);
    }
}
