//! Small JSON readers shared by the batch K connectors (brapi v2 derivatives, CFTC,
//! Cboe, DefiLlama, alternative.me, DBnomics): finite numbers from numbers or numeric
//! strings, trimmed texts, ISO dates and São Paulo session stamps.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sonic_rs::{JsonValueTrait, Value};

use crate::error::ProviderError;

/// Parses a JSON document.
pub(crate) fn doc(body: &[u8], provider: &'static str) -> Result<Value, ProviderError> {
    sonic_rs::from_slice(body).map_err(|_| ProviderError::parse(provider, "malformed JSON"))
}

/// A finite number from a JSON number or a numeric string (never a bool, never NaN).
pub(crate) fn num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    if v.is_boolean() {
        return None;
    }
    let n = match v.as_str() {
        Some(s) => s.trim().replace(',', "").parse::<f64>().ok(),
        None => v.as_f64(),
    }?;
    n.is_finite().then_some(n)
}

/// A positive price (`0` = no quote, brapi's empty book side).
pub(crate) fn px(v: Option<&Value>) -> Option<f64> {
    num(v).filter(|x| *x > 0.0)
}

/// A trimmed non-empty text.
pub(crate) fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(512).collect())
}

/// `YYYY-MM-DD…` → date.
pub(crate) fn iso_date(v: Option<&Value>) -> Option<Date> {
    let s = v.and_then(|v| v.as_str())?;
    s.get(..10)?.parse::<Date>().ok()
}

/// A session stamp: unix seconds (brapi stamps 00:00 São Paulo) or `YYYY-MM-DD`.
pub(crate) fn session_date(v: Option<&Value>) -> Option<Date> {
    let v = v?;
    if let Some(d) = iso_date(Some(v)) {
        return Some(d);
    }
    let secs = v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))?;
    let ts = Timestamp::from_second(secs).ok()?;
    let tz = TimeZone::get("America/Sao_Paulo").ok()?;
    Some(ts.to_zoned_datetime(tz).date())
}
