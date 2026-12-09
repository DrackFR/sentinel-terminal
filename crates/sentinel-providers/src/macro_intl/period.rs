//! Frequencies, period labels and the `observation_date` convention (SPEC-0033 §4.3.1).
//!
//! **One convention:** `observation_date` is the first calendar day of the reference
//! period for every frequency (A → Jan 1, S → Jan 1 / Jul 1, Q → first day of the
//! quarter, M → the 1st, W → the ISO-week Monday, D and B → the day itself). The
//! native label is kept verbatim in `IntlObservation::period_label`.

use jiff::civil::{Date, ISOWeekDate, Weekday};
use jiff::{Timestamp, ToSpan};

use super::error::MacroIntlError;

/// Reference-period frequency. `S` (half-year) and `B` (business day) are explicit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Frequency {
    /// Annual.
    A,
    /// Half-yearly.
    S,
    /// Quarterly.
    Q,
    /// Monthly.
    M,
    /// Weekly (ISO-8601 weeks).
    W,
    /// Daily.
    D,
    /// Business day (only when the source declares it, SDMX `FREQ = B`).
    B,
}

impl Frequency {
    /// The SDMX `CL_FREQ` code of this frequency.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::S => "S",
            Self::Q => "Q",
            Self::M => "M",
            Self::W => "W",
            Self::D => "D",
            Self::B => "B",
        }
    }

    /// Parses an SDMX `FREQ` / `freq` code (`A`, `S`, `Q`, `M`, `W`, `D`, `B`).
    pub fn from_sdmx_code(raw: &str) -> Result<Self, MacroIntlError> {
        match raw {
            "A" => Ok(Self::A),
            "S" => Ok(Self::S),
            "Q" => Ok(Self::Q),
            "M" => Ok(Self::M),
            "W" => Ok(Self::W),
            "D" => Ok(Self::D),
            "B" => Ok(Self::B),
            other => Err(MacroIntlError::UnsupportedFrequency {
                raw: other.to_owned(),
            }),
        }
    }

    /// Maximum release lag before a series is `lagging` (§4.3.3), in days.
    #[must_use]
    pub const fn max_lag_days(self) -> i64 {
        match self {
            Self::A => 730,
            Self::S => 365,
            Self::Q => 270,
            Self::M => 120,
            Self::W => 35,
            Self::D | Self::B => 14,
        }
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn num<T: std::str::FromStr>(s: &str, label: &str) -> Result<T, MacroIntlError> {
    if !digits(s) {
        return Err(MacroIntlError::period(label));
    }
    s.parse().map_err(|_| MacroIntlError::period(label))
}

fn date(y: i16, m: i8, d: i8, label: &str) -> Result<Date, MacroIntlError> {
    Date::new(y, m, d).map_err(|_| MacroIntlError::period(label))
}

/// Parses the shape of `label` alone.
fn parse_shape(label: &str) -> Result<(Frequency, Date), MacroIntlError> {
    let bad = || MacroIntlError::period(label);
    if label.len() < 4 || !label.is_char_boundary(4) {
        return Err(bad());
    }
    let (year_s, rest) = label.split_at(4);
    let year: i16 = num(year_s, label)?;
    if rest.is_empty() {
        return Ok((Frequency::A, date(year, 1, 1, label)?));
    }
    // World Bank: `YYYYQn`, `YYYYMmm`.
    if let Some(q) = rest.strip_prefix('Q') {
        let qn: i8 = num(q, label)?;
        if q.len() == 1 && (1..=4).contains(&qn) {
            return Ok((Frequency::Q, date(year, (qn - 1) * 3 + 1, 1, label)?));
        }
        return Err(bad());
    }
    if let Some(m) = rest.strip_prefix('M') {
        if m.len() != 2 {
            return Err(bad());
        }
        let m: i8 = num(m, label)?;
        if !(1..=12).contains(&m) {
            return Err(bad());
        }
        return Ok((Frequency::M, date(year, m, 1, label)?));
    }
    let rest = rest.strip_prefix('-').ok_or_else(bad)?;
    if let Some(s) = rest.strip_prefix('S') {
        let s: i8 = num(s, label)?;
        return match (rest.len(), s) {
            (2, 1) => Ok((Frequency::S, date(year, 1, 1, label)?)),
            (2, 2) => Ok((Frequency::S, date(year, 7, 1, label)?)),
            _ => Err(bad()),
        };
    }
    if let Some(q) = rest.strip_prefix('Q') {
        let qn: i8 = num(q, label)?;
        if q.len() != 1 || !(1..=4).contains(&qn) {
            return Err(bad());
        }
        return Ok((Frequency::Q, date(year, (qn - 1) * 3 + 1, 1, label)?));
    }
    if let Some(w) = rest.strip_prefix('W') {
        if w.len() != 2 {
            return Err(bad());
        }
        let w: i8 = num(w, label)?;
        let d = ISOWeekDate::new(year, w, Weekday::Monday).map_err(|_| bad())?;
        return Ok((Frequency::W, d.date()));
    }
    match rest.len() {
        // `YYYY-MM`
        2 => {
            let m: i8 = num(rest, label)?;
            if !(1..=12).contains(&m) {
                return Err(bad());
            }
            Ok((Frequency::M, date(year, m, 1, label)?))
        }
        // `YYYY-MM-DD`
        5 => {
            let (m, d) = rest.split_once('-').ok_or_else(bad)?;
            if m.len() != 2 || d.len() != 2 {
                return Err(bad());
            }
            let m: i8 = num(m, label)?;
            let d: i8 = num(d, label)?;
            Ok((Frequency::D, date(year, m, d, label)?))
        }
        _ => Err(bad()),
    }
}

/// Parses a period label (§4.3.1). When `hint` is given (from a `FREQ` dimension or a
/// declared frequency) it must agree with the label shape, otherwise `Period`. A
/// day-shaped label with hint `B` yields `B`; `D` is never re-labelled.
pub fn parse_period(
    label: &str,
    hint: Option<Frequency>,
) -> Result<(Frequency, Date), MacroIntlError> {
    let (shape, date) = parse_shape(label)?;
    match hint {
        None => Ok((shape, date)),
        Some(h) if h == shape => Ok((h, date)),
        Some(Frequency::B) if shape == Frequency::D => Ok((Frequency::B, date)),
        Some(_) => Err(MacroIntlError::period(label)),
    }
}

/// The first day of the period **after** the one starting at `start` (A, S, Q, M, W),
/// or the next day (D, B).
pub fn next_period_start(freq: Frequency, start: Date) -> Result<Date, MacroIntlError> {
    let span = match freq {
        Frequency::A => 1.year(),
        Frequency::S => 6.months(),
        Frequency::Q => 3.months(),
        Frequency::M => 1.month(),
        Frequency::W => 7.days(),
        Frequency::D | Frequency::B => 1.day(),
    };
    start
        .checked_add(span)
        .map_err(|_| MacroIntlError::period(&start.to_string()))
}

/// 00:00:00Z of a civil date.
pub fn utc_midnight(d: Date) -> Result<Timestamp, MacroIntlError> {
    jiff::tz::Offset::UTC
        .to_timestamp(d.at(0, 0, 0, 0))
        .map_err(|_| MacroIntlError::period(&d.to_string()))
}

/// `period_end_exclusive` of §4.3.2: 00:00:00Z of the first day of the next period.
pub fn period_end_exclusive(freq: Frequency, start: Date) -> Result<Timestamp, MacroIntlError> {
    utc_midnight(next_period_start(freq, start)?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use Frequency::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    /// The 13 normative vectors of §4.3.1.
    #[test]
    fn normative_period_vectors() {
        let ok: [(&str, Option<Frequency>, Frequency, &str); 10] = [
            ("2025", None, A, "2025-01-01"),
            ("2025Q3", None, Q, "2025-07-01"),
            ("2025M07", None, M, "2025-07-01"),
            ("2025-Q4", None, Q, "2025-10-01"),
            ("2025-S2", None, S, "2025-07-01"),
            ("2025-07", None, M, "2025-07-01"),
            ("2026-W01", None, W, "2025-12-29"),
            ("2020-W53", None, W, "2020-12-28"),
            ("2025-12-31", Some(D), D, "2025-12-31"),
            ("2025-12-31", Some(B), B, "2025-12-31"),
        ];
        for (label, hint, f, date) in ok {
            assert_eq!(parse_period(label, hint).unwrap(), (f, d(date)), "{label}");
        }
        for (label, hint) in [
            ("2021-W53", None),
            ("2025-13", None),
            ("2025-Q5", None),
            ("2025-07", Some(A)),
        ] {
            assert!(
                matches!(
                    parse_period(label, hint),
                    Err(MacroIntlError::Period { .. })
                ),
                "{label}"
            );
        }
    }

    #[test]
    fn malformed_labels_fail() {
        for l in [
            "",
            "25",
            "2025-",
            "2025-S3",
            "2025-Q",
            "2025M7",
            "2025Q12",
            "2025-1",
            "20x5",
            "2025-02-30",
            "2025-W1",
            "2025-Q04",
            "2025-S01",
        ] {
            assert!(parse_period(l, None).is_err(), "{l}");
        }
        assert!(parse_period("2025-12-31", Some(M)).is_err());
    }

    #[test]
    fn period_ends() {
        assert_eq!(
            period_end_exclusive(A, d("2026-01-01")).unwrap(),
            "2027-01-01T00:00:00Z".parse::<Timestamp>().unwrap()
        );
        assert_eq!(
            next_period_start(S, d("2026-07-01")).unwrap(),
            d("2027-01-01")
        );
        assert_eq!(
            next_period_start(Q, d("2026-10-01")).unwrap(),
            d("2027-01-01")
        );
        assert_eq!(
            next_period_start(W, d("2026-11-30")).unwrap(),
            d("2026-12-07")
        );
        assert_eq!(
            next_period_start(B, d("2026-12-31")).unwrap(),
            d("2027-01-01")
        );
    }
}
