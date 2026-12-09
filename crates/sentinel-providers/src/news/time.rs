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

fn is_numeric_offset(token: &str) -> bool {
    let b = token.as_bytes();
    b.len() == 5 && matches!(b[0], b'+' | b'-') && b[1..].iter().all(u8::is_ascii_digit)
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

/// RFC 3339 instant, zone-less ISO wall clock, or `YYYY-MM-DD`.
/// RFC 3339 numeric offsets allow hours 00-23 and minutes 00-59 only (jiff is more
/// lenient, up to +-25:59).
fn rfc3339_offset_ok(value: &str) -> bool {
    let b = value.as_bytes();
    if b.len() < 6 {
        return true;
    }
    let tail = &b[b.len() - 6..];
    let numeric = matches!(tail[0], b'+' | b'-')
        && tail[1].is_ascii_digit()
        && tail[2].is_ascii_digit()
        && tail[3] == b':'
        && tail[4].is_ascii_digit()
        && tail[5].is_ascii_digit();
    if !numeric {
        return true;
    }
    let hours = (tail[1] - b'0') * 10 + (tail[2] - b'0');
    let minutes = (tail[4] - b'0') * 10 + (tail[5] - b'0');
    hours <= 23 && minutes <= 59
}

fn parse_iso(value: &str) -> Parsed {
    if !rfc3339_offset_ok(value) {
        return Parsed::Invalid;
    }
    if let Ok(t) = value.parse::<Timestamp>() {
        return Parsed::Instant(t);
    }
    let b = value.as_bytes();
    if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
        return match value.parse::<Date>() {
            Ok(d) => Parsed::DateOnly(d),
            Err(_) => Parsed::Invalid,
        };
    }
    // Only a bare `YYYY-MM-DDTHH:MM[:SS[.f]]` is a wall clock; anything carrying an
    // offset or zone annotation that did not parse as an instant is invalid.
    let tail = value.get(10..).unwrap_or("");
    let zoned = tail.contains(['+', 'Z', 'z', '[']) || tail.rfind('-').is_some();
    if b.len() > 10 && matches!(b[10], b'T' | b't' | b' ') && !zoned {
        if let Ok(dt) = value.parse::<DateTime>() {
            return Parsed::WallClock(dt);
        }
    }
    Parsed::Invalid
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
            let tz = TimeZone::get(name).ok()?;
            next.to_zoned_datetime(tz).ok()?.timestamp()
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
