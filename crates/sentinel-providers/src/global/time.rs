//! Point-in-time (`known_at`) timezone helpers for `SPEC-0010` global connectors
//! (AGENTS.md Rule D3 & `SPEC-0010` Amendment A1).
//!
//! Kept strictly inside `src/global/` (`official/common.rs` belongs to `SPEC-0028`).
//!
//! - **Local wall-clock timestamps** are converted in the source's IANA timezone using
//!   `jiff` (DST-aware, `.later()` on ambiguity), never read as UTC.
//! - **Date-only publication fields** map to the **start of `D + 1` in the source's IANA
//!   timezone** (`00:00:00` local next day, `.later()` on ambiguity), or `D + 1 12:00:00Z`
//!   (end of `D` in UTC−12) when the source timezone is unknown. Midnight UTC of `D` is
//!   forbidden.

use std::sync::OnceLock;

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::Timestamp;

use crate::error::ProviderError;
use crate::official::common::days_from_civil;

/// IANA timezone for US regulatory / market sources (SEC EDGAR, US exchanges).
pub const TZ_NEW_YORK: &str = "America/New_York";
/// IANA timezone for Brazilian regulatory / market sources (CVM, B3).
pub const TZ_SAO_PAULO: &str = "America/Sao_Paulo";

static NY_TZ: OnceLock<Result<TimeZone, String>> = OnceLock::new();
static SP_TZ: OnceLock<Result<TimeZone, String>> = OnceLock::new();

/// Returns the cached `America/New_York` [`TimeZone`] (bundled via `jiff` `tzdb-bundle-always`).
pub fn new_york_tz() -> Result<&'static TimeZone, ProviderError> {
    NY_TZ
        .get_or_init(|| TimeZone::get(TZ_NEW_YORK).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| ProviderError::Unsupported(format!("{TZ_NEW_YORK} timezone unavailable: {e}")))
}

/// Returns the cached `America/Sao_Paulo` [`TimeZone`] (bundled via `jiff` `tzdb-bundle-always`).
pub fn sao_paulo_tz() -> Result<&'static TimeZone, ProviderError> {
    SP_TZ
        .get_or_init(|| TimeZone::get(TZ_SAO_PAULO).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| {
            ProviderError::Unsupported(format!("{TZ_SAO_PAULO} timezone unavailable: {e}"))
        })
}

/// Resolves an IANA timezone by name, using the fast cache for NY and São Paulo.
pub fn resolve_tz(name: &str) -> Result<TimeZone, ProviderError> {
    match name {
        TZ_NEW_YORK => Ok(new_york_tz()?.clone()),
        TZ_SAO_PAULO => Ok(sao_paulo_tz()?.clone()),
        other => TimeZone::get(other)
            .map_err(|e| ProviderError::Unsupported(format!("{other} timezone unavailable: {e}"))),
    }
}

/// Converts a local civil [`DateTime`] in `tz` to a UTC [`Timestamp`], choosing the
/// conservative `.later()` instant on DST ambiguity (Rule D3: never earlier than publication).
pub fn wall_clock_in_tz(dt: DateTime, tz: &TimeZone) -> Result<Timestamp, ProviderError> {
    tz.to_ambiguous_zoned_datetime(dt)
        .later()
        .map(|z| z.timestamp())
        .map_err(|e| ProviderError::Unsupported(format!("local datetime out of range: {e}")))
}

/// Maps a **date-only** publication field `D` to the start of `D + 1` (`00:00:00`) in `tz`,
/// using `.later()` on DST ambiguity (AGENTS.md Rule D3).
pub fn date_known_at_in_tz(date: Date, tz: &TimeZone) -> Result<Timestamp, ProviderError> {
    let next_day = date
        .tomorrow()
        .map_err(|e| ProviderError::Unsupported(format!("date {date} overflow: {e}")))?;
    wall_clock_in_tz(next_day.at(0, 0, 0, 0), tz)
}

/// Maps a **date-only** publication field `D` whose source timezone is unknown to the end
/// of `D` in UTC−12 (`D + 1 12:00:00Z`, AGENTS.md Rule D3).
pub fn date_known_at_unknown_tz(date: Date) -> Result<Timestamp, ProviderError> {
    let next_day = date
        .tomorrow()
        .map_err(|e| ProviderError::Unsupported(format!("date {date} overflow: {e}")))?;
    let days = days_from_civil(
        i32::from(next_day.year()),
        next_day.month() as u32,
        next_day.day() as u32,
    );
    let secs = days
        .checked_mul(86_400)
        .and_then(|s| s.checked_add(12 * 3_600))
        .ok_or_else(|| ProviderError::Unsupported(format!("date {date} out of range")))?;
    Timestamp::from_second(secs)
        .map_err(|e| ProviderError::Unsupported(format!("date {date} out of range: {e}")))
}

/// Maps a known EODHD exchange code (case-insensitive) to its local IANA timezone.
/// Returns `None` for unrecognized/global codes so callers fall back to `D + 1 12:00Z`.
#[must_use]
pub fn exchange_iana_timezone(exchange: &str) -> Option<&'static str> {
    match exchange.trim().to_ascii_uppercase().as_str() {
        "US" | "NYSE" | "NASDAQ" | "AMEX" | "BATS" | "OTC" | "PINK" => Some(TZ_NEW_YORK),
        "SA" | "B3" => Some(TZ_SAO_PAULO),
        "LSE" | "LON" | "IL" => Some("Europe/London"),
        "TO" | "V" | "NEO" | "CN" => Some("America/Toronto"),
        "XETRA" | "F" | "STU" | "HM" | "MU" | "BE" | "DU" | "HA" => Some("Europe/Berlin"),
        "PA" => Some("Europe/Paris"),
        "AS" => Some("Europe/Amsterdam"),
        "SW" | "VX" => Some("Europe/Zurich"),
        "MI" => Some("Europe/Rome"),
        "MC" => Some("Europe/Madrid"),
        "BR" => Some("Europe/Brussels"),
        "LS" => Some("Europe/Lisbon"),
        "ST" => Some("Europe/Stockholm"),
        "CO" => Some("Europe/Copenhagen"),
        "OL" => Some("Europe/Oslo"),
        "HE" => Some("Europe/Helsinki"),
        "VI" => Some("Europe/Vienna"),
        "WAR" => Some("Europe/Warsaw"),
        "AU" | "ASX" => Some("Australia/Sydney"),
        "NZ" => Some("Pacific/Auckland"),
        "HK" | "HKG" => Some("Asia/Hong_Kong"),
        "TSE" | "JPX" => Some("Asia/Tokyo"),
        "SHG" | "SHE" => Some("Asia/Shanghai"),
        "KO" | "KQ" => Some("Asia/Seoul"),
        "TW" | "TWO" => Some("Asia/Taipei"),
        "SG" => Some("Asia/Singapore"),
        "NSE" | "BSE" => Some("Asia/Kolkata"),
        "MX" => Some("America/Mexico_City"),
        "BA" => Some("America/Argentina/Buenos_Aires"),
        "SN" => Some("America/Santiago"),
        "JSE" => Some("Africa/Johannesburg"),
        "TA" => Some("Asia/Jerusalem"),
        _ => None,
    }
}

/// Computes `known_at` for a date-only publication field on an exchange: start of `D + 1`
/// in the exchange's IANA timezone when known, otherwise `D + 1 12:00:00Z`.
pub fn date_known_at_for_exchange(date: Date, exchange: &str) -> Result<Timestamp, ProviderError> {
    match exchange_iana_timezone(exchange) {
        Some(tz_name) => {
            let tz = resolve_tz(tz_name)?;
            date_known_at_in_tz(date, &tz)
        }
        None => date_known_at_unknown_tz(date),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use jiff::civil::date;

    use super::*;

    #[test]
    fn required_sao_paulo_and_new_york_vectors() {
        let sp = sao_paulo_tz().unwrap();
        let ny = new_york_tz().unwrap();

        // SPEC-0010 A1 required CVM vectors:
        assert_eq!(
            date_known_at_in_tz(date(2024, 3, 28), sp).unwrap(),
            "2024-03-29T03:00:00Z".parse::<Timestamp>().unwrap()
        );
        // Historical BRST (UTC-2):
        assert_eq!(
            date_known_at_in_tz(date(2018, 2, 10), sp).unwrap(),
            "2018-02-11T02:00:00Z".parse::<Timestamp>().unwrap()
        );
        assert_eq!(
            wall_clock_in_tz(date(2024, 3, 28).at(18, 30, 15, 0), sp).unwrap(),
            "2024-03-28T21:30:15Z".parse::<Timestamp>().unwrap()
        );

        // NY EDT (UTC-4) & EST (UTC-5):
        assert_eq!(
            date_known_at_in_tz(date(2024, 11, 1), ny).unwrap(),
            "2024-11-02T04:00:00Z".parse::<Timestamp>().unwrap()
        );
        assert_eq!(
            date_known_at_in_tz(date(2025, 1, 15), ny).unwrap(),
            "2025-01-16T05:00:00Z".parse::<Timestamp>().unwrap()
        );

        // Unknown exchange -> D+1 12:00Z:
        assert_eq!(
            date_known_at_for_exchange(date(2026, 7, 30), "UNKNOWN_EX").unwrap(),
            "2026-07-31T12:00:00Z".parse::<Timestamp>().unwrap()
        );
        assert_eq!(
            date_known_at_for_exchange(date(2026, 7, 30), "US").unwrap(),
            "2026-07-31T04:00:00Z".parse::<Timestamp>().unwrap()
        );
    }
}
