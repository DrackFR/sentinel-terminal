//! Missing-value handling and numeric parsing (SPEC-0034 §4.5.2).
//!
//! Missing markers always map to `None` (never `0.0`) and are counted per marker in
//! [`super::meta::UsDiagnostics::missing`]. Non-finite values (`NaN`, `inf`) and
//! unrecognised non-numeric strings fail closed with [`ProviderError::Parse`].

use super::meta::UsDiagnostics;
use crate::error::ProviderError;

fn check_finite(provider: &'static str, v: f64) -> Result<f64, ProviderError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(ProviderError::parse(provider, "non-finite numeric value"))
    }
}

fn record_missing(d: &mut UsDiagnostics, marker: &str) {
    *d.missing.entry(marker.to_owned()).or_insert(0) += 1;
}

/// Parses a BLS string value (§4.5.2): `"-"` and `""` are missing; commas and any other
/// non-numeric string fail closed.
pub fn parse_bls_value(raw: &str, d: &mut UsDiagnostics) -> Result<Option<f64>, ProviderError> {
    if raw == "-" || raw.is_empty() {
        record_missing(d, raw);
        return Ok(None);
    }
    if raw.contains(',') {
        return Err(ProviderError::parse("bls", "invalid numeric value"));
    }
    let v: f64 = raw
        .parse()
        .map_err(|_| ProviderError::parse("bls", "invalid numeric value"))?;
    Ok(Some(check_finite("bls", v)?))
}

/// Parses a BEA `DataValue` string (§4.5.2): strips `,`, treats `^\([A-Z]{1,3}\)$`, `^-+$`
/// and `^\.+$` as missing (keeping the marker, e.g. `NA`, `D`), and fails closed on
/// anything else non-numeric.
pub fn parse_bea_value(raw: &str, d: &mut UsDiagnostics) -> Result<Option<f64>, ProviderError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::parse("bea", "empty DataValue"));
    }
    // Check parenthesized missing markers like "(NA)", "(D)", "(L)".
    if let Some(inner) = trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        if (1..=3).contains(&inner.len()) && inner.bytes().all(|b| b.is_ascii_uppercase()) {
            record_missing(d, inner);
            return Ok(None);
        }
    }
    let clean: std::borrow::Cow<'_, str> = if trimmed.contains(',') {
        std::borrow::Cow::Owned(trimmed.replace(',', ""))
    } else {
        std::borrow::Cow::Borrowed(trimmed)
    };
    if !clean.is_empty() && clean.bytes().all(|b| b == b'-') {
        record_missing(d, clean.as_ref());
        return Ok(None);
    }
    if !clean.is_empty() && clean.bytes().all(|b| b == b'.') {
        record_missing(d, clean.as_ref());
        return Ok(None);
    }
    let v: f64 = clean
        .parse()
        .map_err(|_| ProviderError::parse("bea", "invalid numeric DataValue"))?;
    Ok(Some(check_finite("bea", v)?))
}

/// Parses an EIA value from a JSON number, string, or null (§4.5.2).
pub fn parse_eia_str_value(raw: &str, d: &mut UsDiagnostics) -> Result<Option<f64>, ProviderError> {
    match raw {
        "" | "NA" | "W" | "--" | "-" => {
            record_missing(d, raw);
            Ok(None)
        }
        other => {
            let v: f64 = other
                .parse()
                .map_err(|_| ProviderError::parse("eia", "invalid numeric value"))?;
            Ok(Some(check_finite("eia", v)?))
        }
    }
}

/// Validates an EIA JSON numeric value (already parsed as `f64`).
pub fn parse_eia_num_value(v: f64) -> Result<Option<f64>, ProviderError> {
    Ok(Some(check_finite("eia", v)?))
}

/// Records an EIA JSON `null` missing value.
pub fn record_eia_null(d: &mut UsDiagnostics) {
    record_missing(d, "null");
}

/// Parses a FiscalData string value (§4.5.2): `"null"` is missing; `""` and non-numeric
/// fail closed. When `zero_is_placeholder` is true (Debt to the Penny component columns),
/// an exact `0.0` is treated as missing with marker `zero_placeholder`.
pub fn parse_fiscal_value(
    raw: &str,
    zero_is_placeholder: bool,
    d: &mut UsDiagnostics,
) -> Result<Option<f64>, ProviderError> {
    if raw == "null" {
        record_missing(d, "null");
        return Ok(None);
    }
    if raw.is_empty() {
        return Err(ProviderError::parse("fiscal_data", "empty numeric value"));
    }
    let v: f64 = raw
        .parse()
        .map_err(|_| ProviderError::parse("fiscal_data", "invalid numeric value"))?;
    let v = check_finite("fiscal_data", v)?;
    if zero_is_placeholder && v == 0.0 {
        record_missing(d, "zero_placeholder");
        return Ok(None);
    }
    Ok(Some(v))
}

/// Parses an optional CFTC string field (§4.5.2): absent field is missing (`None`),
/// present non-numeric fails closed.
pub fn parse_cftc_value(
    raw: Option<&str>,
    d: &mut UsDiagnostics,
) -> Result<Option<f64>, ProviderError> {
    let Some(s) = raw else {
        record_missing(d, "absent");
        return Ok(None);
    };
    if s.is_empty() {
        return Err(ProviderError::parse("cftc_cot", "empty numeric field"));
    }
    // Fast path for non-negative ASCII integers up to 15 digits (exact in f64; CFTC counts).
    let bytes = s.as_bytes();
    if bytes.len() <= 15 && bytes.iter().all(u8::is_ascii_digit) {
        let mut acc: u64 = 0;
        for &b in bytes {
            acc = acc * 10 + u64::from(b - b'0');
        }
        return Ok(Some(acc as f64));
    }
    let v: f64 = s
        .parse()
        .map_err(|_| ProviderError::parse("cftc_cot", "invalid numeric field"))?;
    Ok(Some(check_finite("cftc_cot", v)?))
}
