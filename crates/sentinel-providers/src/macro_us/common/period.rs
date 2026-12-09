//! Period frequencies and date-normalization helpers (SPEC-0034 §4.5.1).
//!
//! Adopts SPEC-0033's single observation-date convention: every period maps to the
//! **first calendar day** of the reference period (and weekly periods to the ISO-8601
//! Monday of the week containing the source's date). The native period string is kept
//! verbatim in [`super::capture::UsRow::period_label`].

use jiff::civil::Date;
use jiff::Span;

use crate::error::ProviderError;

/// Observation frequency codes shared by the US federal statistics connectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UsFrequency {
    /// Annual (`YYYY` -> Jan 1).
    A,
    /// Semiannual (`S01` -> Jan 1, `S02` -> Jul 1).
    S,
    /// Quarterly (`Q1..Q4` -> first day of quarter).
    Q,
    /// Monthly (first day of month).
    M,
    /// Weekly (Monday of the ISO-8601 week containing the source date).
    W,
    /// Daily (the date itself).
    D,
}

impl UsFrequency {
    /// Single-character canonical code (`A`, `S`, `Q`, `M`, `W`, `D`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::S => "S",
            Self::Q => "Q",
            Self::M => "M",
            Self::W => "W",
            Self::D => "D",
        }
    }
}

/// Returns the Monday of the ISO-8601 week containing `date` (§4.5.1).
pub fn iso_week_monday(date: Date) -> Result<Date, ProviderError> {
    let offset = i64::from(date.weekday().to_monday_zero_offset());
    if offset == 0 {
        return Ok(date);
    }
    date.checked_sub(Span::new().days(offset))
        .map_err(|_| ProviderError::Unsupported("date underflow computing ISO week Monday".into()))
}

/// First day of an annual period (`YYYY-01-01`).
pub fn annual_start(provider: &'static str, year: i16) -> Result<Date, ProviderError> {
    Date::new(year, 1, 1)
        .map_err(|_| ProviderError::parse(provider, format!("invalid year {year}")))
}

/// First day of a semiannual period (`1` -> Jan 1, `2` -> Jul 1).
pub fn semiannual_start(
    provider: &'static str,
    year: i16,
    half: u8,
) -> Result<Date, ProviderError> {
    let month = match half {
        1 => 1,
        2 => 7,
        _ => {
            return Err(ProviderError::parse(
                provider,
                format!("invalid half-year {half}"),
            ));
        }
    };
    Date::new(year, month, 1).map_err(|_| {
        ProviderError::parse(provider, format!("invalid semiannual date {year}S{half}"))
    })
}

/// First day of a quarterly period (`1..=4`).
pub fn quarter_start(
    provider: &'static str,
    year: i16,
    quarter: u8,
) -> Result<Date, ProviderError> {
    if !(1..=4).contains(&quarter) {
        return Err(ProviderError::parse(
            provider,
            format!("invalid quarter {quarter}"),
        ));
    }
    let month = (quarter - 1) * 3 + 1;
    Date::new(year, month as i8, 1)
        .map_err(|_| ProviderError::parse(provider, format!("invalid quarter {year}Q{quarter}")))
}

/// First day of a monthly period (`1..=12`).
pub fn month_start(provider: &'static str, year: i16, month: u8) -> Result<Date, ProviderError> {
    if !(1..=12).contains(&month) {
        return Err(ProviderError::parse(
            provider,
            format!("invalid month {month}"),
        ));
    }
    Date::new(year, month as i8, 1)
        .map_err(|_| ProviderError::parse(provider, format!("invalid month {year}-{month:02}")))
}

/// Fast ASCII `YYYY-MM-DD` parser without quoting raw input on failure.
pub fn parse_ymd_dashed(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(ProviderError::parse(provider, "expected YYYY-MM-DD date"));
    }
    let y = parse_digits_i16(provider, &b[0..4])?;
    let m = parse_digits_u8(provider, &b[5..7])?;
    let d = parse_digits_u8(provider, &b[8..10])?;
    Date::new(y, m as i8, d as i8)
        .map_err(|_| ProviderError::parse(provider, "invalid calendar date"))
}

/// Fast ASCII `YYYYMMDD` parser (EIA bulk daily/weekly).
pub fn parse_ymd_compact(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    if b.len() != 8 {
        return Err(ProviderError::parse(provider, "expected YYYYMMDD date"));
    }
    let y = parse_digits_i16(provider, &b[0..4])?;
    let m = parse_digits_u8(provider, &b[4..6])?;
    let d = parse_digits_u8(provider, &b[6..8])?;
    Date::new(y, m as i8, d as i8)
        .map_err(|_| ProviderError::parse(provider, "invalid calendar date"))
}

/// Fast ASCII `YYYY-MM` parser -> first day of month.
pub fn parse_ym_dashed(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    if b.len() != 7 || b[4] != b'-' {
        return Err(ProviderError::parse(provider, "expected YYYY-MM period"));
    }
    let y = parse_digits_i16(provider, &b[0..4])?;
    let m = parse_digits_u8(provider, &b[5..7])?;
    month_start(provider, y, m)
}

/// Fast ASCII `YYYYMM` parser -> first day of month (EIA bulk monthly).
pub fn parse_ym_compact(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    if b.len() != 6 {
        return Err(ProviderError::parse(provider, "expected YYYYMM period"));
    }
    let y = parse_digits_i16(provider, &b[0..4])?;
    let m = parse_digits_u8(provider, &b[4..6])?;
    month_start(provider, y, m)
}

/// Fast ASCII `YYYY` parser -> Jan 1.
pub fn parse_year_only(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    if b.len() != 4 {
        return Err(ProviderError::parse(provider, "expected YYYY period"));
    }
    let y = parse_digits_i16(provider, b)?;
    annual_start(provider, y)
}

/// Fast ASCII `YYYY-Q[1-4]` parser -> first day of quarter (EIA API quarterly).
pub fn parse_yq_dashed(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    if b.len() != 7 || b[4] != b'-' || b[5] != b'Q' {
        return Err(ProviderError::parse(
            provider,
            "expected YYYY-Q[1-4] period",
        ));
    }
    let y = parse_digits_i16(provider, &b[0..4])?;
    let q = parse_digits_u8(provider, &b[6..7])?;
    quarter_start(provider, y, q)
}

pub(crate) fn parse_digits_i16(provider: &'static str, bytes: &[u8]) -> Result<i16, ProviderError> {
    if bytes.is_empty() {
        return Err(ProviderError::parse(provider, "empty numeric field"));
    }
    let mut n: i16 = 0;
    for &c in bytes {
        if !c.is_ascii_digit() {
            return Err(ProviderError::parse(provider, "non-digit in period"));
        }
        n = n
            .checked_mul(10)
            .and_then(|v| v.checked_add(i16::from(c - b'0')))
            .ok_or_else(|| ProviderError::parse(provider, "year overflow"))?;
    }
    Ok(n)
}

pub(crate) fn parse_digits_u8(provider: &'static str, bytes: &[u8]) -> Result<u8, ProviderError> {
    if bytes.is_empty() {
        return Err(ProviderError::parse(provider, "empty numeric field"));
    }
    let mut n: u8 = 0;
    for &c in bytes {
        if !c.is_ascii_digit() {
            return Err(ProviderError::parse(provider, "non-digit in period"));
        }
        n = n
            .checked_mul(10)
            .and_then(|v| v.checked_add(c - b'0'))
            .ok_or_else(|| ProviderError::parse(provider, "period component overflow"))?;
    }
    Ok(n)
}
