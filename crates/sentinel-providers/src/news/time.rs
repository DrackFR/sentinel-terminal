//! Published-time resolution with an explicit basis (SPEC-0032 §4.6.1, Rule D3).
//!
//! - An instant with an explicit offset (`GMT`/`UT`/`Z` or numeric) is `Source`.
//! - A zone-less wall-clock value is interpreted in the descriptor's `source_tz` with
//!   `jiff` (DST-aware, `.later()` on ambiguity) when it is `Some`; otherwise it is
//!   `Capture`. Every descriptor of SPEC-0032 has `source_tz = None`.
//! - A date-only value maps to the start of the next day in `source_tz`, or to
//!   `D+1 12:00Z` when the zone is unknown; never midnight UTC of `D`.
//! - Anything unparseable, absent, or more than 15 minutes after `received_ns` is
//!   `Capture` with `published_ns = received_ns` (first capture is an upper bound).

use jiff::civil::{Date, DateTime};
use jiff::fmt::rfc2822::DateTimeParser;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::news::PublishedBasis;

/// Largest accepted lead of a `Source` publication over `received_ns`.
pub const FUTURE_SKEW_NS: i64 = 15 * 60 * 1_000_000_000;

/// The wire format of a time field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeFormat {
    /// RSS `pubDate`: RFC 2822.
    Rfc2822,
    /// RSS `dc:date`: RFC 3339, RFC 2822, or `YYYY-MM-DD`.
    DcDate,
    /// Atom `published` / `updated`: RFC 3339, or `YYYY-MM-DD`.
    Rfc3339,
    /// IBGE `data_publicacao`: `dd/mm/yyyy HH:MM:SS`, no offset.
    DayMonthYear,
}

/// Normalized publication time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedTime {
    /// UTC ns.
    pub published_ns: i64,
    /// Basis.
    pub basis: PublishedBasis,
}

impl ResolvedTime {
    /// The first-capture fallback.
    #[must_use]
    pub const fn capture(received_ns: i64) -> Self {
        Self {
            published_ns: received_ns,
            basis: PublishedBasis::Capture,
        }
    }
}

enum Parsed {
    Instant(Timestamp),
    WallClock(DateTime),
    DateOnly(Date),
    Invalid,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn month_number(token: &str) -> Option<i8> {
    let lower = token.to_ascii_lowercase();
    MONTHS
        .iter()
        .position(|m| *m == lower)
        .and_then(|i| i8::try_from(i + 1).ok())
}

/// RFC 2822 numeric zone `±HHMM` with HH <= 23 and MM <= 59 (jiff alone accepts up to
/// ±25:59, which would move an instant by more than a day).
fn is_numeric_offset(token: &str) -> bool {
    let b = token.as_bytes();
    if b.len() != 5 || !matches!(b[0], b'+' | b'-') || !b[1..].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let hours = (b[1] - b'0') * 10 + (b[2] - b'0');
    let minutes = (b[3] - b'0') * 10 + (b[4] - b'0');
    hours <= 23 && minutes <= 59
}

/// Parses `HH:MM[:SS]`.
fn parse_clock(token: &str) -> Option<(i8, i8, i8)> {
    let mut parts = token.split(':');
    let h = parts.next()?.parse::<i8>().ok()?;
    let m = parts.next()?.parse::<i8>().ok()?;
    let s = match parts.next() {
        Some(s) => s.parse::<i8>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((h, m, s))
}

/// RFC 2822 with an explicit zone, a zone-less wall clock, or a date-only value.
fn parse_rfc2822(value: &str) -> Parsed {
    let body = match value.split_once(',') {
        Some((weekday, rest)) if weekday.trim().len() == 3 => rest,
        Some(_) => return Parsed::Invalid,
        None => value,
    };
    let tokens: Vec<&str> = body.split_whitespace().collect();
    let date = |t: &[&str]| -> Option<Date> {
        let day = t.first()?.parse::<i8>().ok()?;
        let month = month_number(t.get(1)?)?;
        let year_token = t.get(2)?;
        if year_token.len() != 4 {
            return None;
        }
        let year = year_token.parse::<i16>().ok()?;
        Date::new(year, month, day).ok()
    };
    match tokens.len() {
        3 => match date(&tokens) {
            // The weekday, when present, must match; jiff checks it for full stamps.
            Some(d) if weekday_matches(value, d) => Parsed::DateOnly(d),
            _ => Parsed::Invalid,
        },
        4 => match (date(&tokens), parse_clock(tokens[3])) {
            (Some(d), Some((h, m, s))) if weekday_matches(value, d) => {
                match DateTime::new(d.year(), d.month(), d.day(), h, m, s, 0) {
                    Ok(dt) => Parsed::WallClock(dt),
                    Err(_) => Parsed::Invalid,
                }
            }
            _ => Parsed::Invalid,
        },
        5 => {
            let zone = tokens[4];
            let normalized = if ["gmt", "ut", "z"].contains(&zone.to_ascii_lowercase().as_str()) {
                "+0000"
            } else if is_numeric_offset(zone) {
                zone
            } else {
                // Obsolete alphabetic zones (EST, PDT, military) are not accepted.
                return Parsed::Invalid;
            };
            let head = value.trim_end();
            let head = &head[..head.len() - zone.len()];
            let rebuilt = format!("{head}{normalized}");
            match DateTimeParser::new().parse_timestamp(rebuilt.as_bytes()) {
                Ok(t) => Parsed::Instant(t),
                Err(_) => Parsed::Invalid,
            }
        }
        _ => Parsed::Invalid,
    }
}

fn weekday_matches(value: &str, d: Date) -> bool {
    let Some((weekday, _)) = value.split_once(',') else {
        return true;
    };
    let expected = match d.weekday() {
        jiff::civil::Weekday::Monday => "mon",
        jiff::civil::Weekday::Tuesday => "tue",
        jiff::civil::Weekday::Wednesday => "wed",
        jiff::civil::Weekday::Thursday => "thu",
        jiff::civil::Weekday::Friday => "fri",
        jiff::civil::Weekday::Saturday => "sat",
        jiff::civil::Weekday::Sunday => "sun",
    };
    weekday.trim().eq_ignore_ascii_case(expected)
}

/// Shape of an ISO / RFC 3339 value, decided by a strict grammar before any parser
/// sees it (jiff is more lenient: offsets up to ±25:59, `±HH`, `±HHMM`, `±HH:MM:SS`
/// and `[Zone]` annotations, any of which could move an instant by a day).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IsoShape {
    /// `YYYY-MM-DD`.
    DateOnly,
    /// `YYYY-MM-DD(T|t| )HH:MM:SS[.f{1,9}]` with nothing after it.
    WallClock,
    /// The same, then `Z`, `z` or `±HH:MM` (HH <= 23, MM <= 59) ending the string.
    Instant,
    /// Anything else.
    Invalid,
}

fn two_digits(b: &[u8], at: usize) -> Option<u8> {
    let (h, l) = (*b.get(at)?, *b.get(at + 1)?);
    (h.is_ascii_digit() && l.is_ascii_digit()).then(|| (h - b'0') * 10 + (l - b'0'))
}

fn iso_shape(value: &str) -> IsoShape {
    let b = value.as_bytes();
    let date_ok = b.len() >= 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && two_digits(b, 5).is_some()
        && b[7] == b'-'
        && two_digits(b, 8).is_some();
    if !date_ok {
        return IsoShape::Invalid;
    }
    if b.len() == 10 {
        return IsoShape::DateOnly;
    }
    let clock_ok = matches!(b[10], b'T' | b't' | b' ')
        && two_digits(b, 11).is_some()
        && b.get(13) == Some(&b':')
        && two_digits(b, 14).is_some()
        && b.get(16) == Some(&b':')
        && two_digits(b, 17).is_some();
    if !clock_ok {
        return IsoShape::Invalid;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        let digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 9 {
            return IsoShape::Invalid;
        }
        i += 1 + digits;
    }
    match &b[i..] {
        [] => IsoShape::WallClock,
        [b'Z' | b'z'] => IsoShape::Instant,
        [b'+' | b'-', _, _, b':', _, _] => match (two_digits(b, i + 1), two_digits(b, i + 4)) {
            (Some(h), Some(m)) if h <= 23 && m <= 59 => IsoShape::Instant,
            _ => IsoShape::Invalid,
        },
        _ => IsoShape::Invalid,
    }
}

/// RFC 3339 instant, zone-less ISO wall clock, or `YYYY-MM-DD`, under the strict
/// grammar of [`iso_shape`]; jiff parses only values that already passed it.
fn parse_iso(value: &str) -> Parsed {
    match iso_shape(value) {
        IsoShape::Instant => value
            .parse::<Timestamp>()
            .map_or(Parsed::Invalid, Parsed::Instant),
        IsoShape::DateOnly => value
            .parse::<Date>()
            .map_or(Parsed::Invalid, Parsed::DateOnly),
        IsoShape::WallClock => value
            .parse::<DateTime>()
            .map_or(Parsed::Invalid, Parsed::WallClock),
        IsoShape::Invalid => Parsed::Invalid,
    }
}

/// `dd/mm/yyyy HH:MM:SS` (no offset).
fn parse_day_month_year(value: &str) -> Parsed {
    let Some((date_part, clock)) = value.split_once(' ') else {
        return Parsed::Invalid;
    };
    let mut parts = date_part.split('/');
    let (Some(d), Some(m), Some(y), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Parsed::Invalid;
    };
    let (Ok(d), Ok(m), Ok(y)) = (d.parse::<i8>(), m.parse::<i8>(), y.parse::<i16>()) else {
        return Parsed::Invalid;
    };
    let Some((h, mi, s)) = parse_clock(clock.trim()) else {
        return Parsed::Invalid;
    };
    match DateTime::new(y, m, d, h, mi, s, 0) {
        Ok(dt) => Parsed::WallClock(dt),
        Err(_) => Parsed::Invalid,
    }
}

fn timestamp_ns(t: Timestamp) -> Option<i64> {
    i64::try_from(t.as_nanosecond()).ok()
}

/// Applies the 15-minute future guard to a `Source` candidate instant.
fn guarded(ns: Option<i64>, received_ns: i64) -> ResolvedTime {
    match ns {
        Some(ns) if i128::from(ns) <= i128::from(received_ns) + i128::from(FUTURE_SKEW_NS) => {
            ResolvedTime {
                published_ns: ns,
                basis: PublishedBasis::Source,
            }
        }
        _ => ResolvedTime::capture(received_ns),
    }
}

/// The D3 instant of a date-only value `d`: `D+1 00:00` in `source_tz`, else `D+1 12:00Z`.
#[must_use]
pub fn date_only_instant(d: Date, source_tz: Option<&str>) -> Option<i64> {
    let next = d.tomorrow().ok()?;
    let t = match source_tz {
        Some(name) => {
            // D3: `.later()` on ambiguity. When local midnight falls in a fall-back fold,
            // the later instant is the upper bound; in a gap it is the first valid one.
            let tz = TimeZone::get(name).ok()?;
            tz.to_ambiguous_zoned_datetime(next.at(0, 0, 0, 0))
                .later()
                .ok()?
                .timestamp()
        }
        None => TimeZone::UTC
            .to_ambiguous_zoned_datetime(next.at(12, 0, 0, 0))
            .later()
            .ok()?
            .timestamp(),
    };
    timestamp_ns(t)
}

/// Resolves a raw time field (§4.6.1). Surrounding whitespace is trimmed first.
#[must_use]
pub fn resolve_published(
    raw: Option<&str>,
    format: TimeFormat,
    source_tz: Option<&str>,
    received_ns: i64,
) -> ResolvedTime {
    let Some(value) = raw
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 128)
    else {
        return ResolvedTime::capture(received_ns);
    };
    let parsed = match format {
        TimeFormat::Rfc2822 => parse_rfc2822(value),
        TimeFormat::Rfc3339 => parse_iso(value),
        TimeFormat::DcDate => match parse_iso(value) {
            Parsed::Invalid => parse_rfc2822(value),
            other => other,
        },
        TimeFormat::DayMonthYear => parse_day_month_year(value),
    };
    match parsed {
        Parsed::Instant(t) => guarded(timestamp_ns(t), received_ns),
        Parsed::WallClock(dt) => {
            let Some(name) = source_tz else {
                return ResolvedTime::capture(received_ns);
            };
            let ns = TimeZone::get(name)
                .ok()
                .and_then(|tz| tz.to_ambiguous_zoned_datetime(dt).later().ok())
                .and_then(|z| timestamp_ns(z.timestamp()));
            guarded(ns, received_ns)
        }
        Parsed::DateOnly(d) => guarded(date_only_instant(d, source_tz), received_ns),
        Parsed::Invalid => ResolvedTime::capture(received_ns),
    }
}
