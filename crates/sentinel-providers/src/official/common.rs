//! Helpers shared by the connectors (crate-private).

use std::sync::OnceLock;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::{EntityResolver, Figi, ProviderId};

use crate::error::ProviderError;

pub(crate) const NANOS_PER_DAY: i64 = 86_400_000_000_000;

pub(crate) fn provider_id(id: &'static str) -> Result<ProviderId, ProviderError> {
    Ok(ProviderId::new(id)?)
}

/// Midnight UTC of a civil date: for observation dates and display only, **never** for
/// `known_at` (SPEC-0028 §4.4.7; use [`date_known_at`]).
#[allow(dead_code)] // kept by SPEC-0028 §4.4.7; no caller after the D3 migration
pub(crate) fn date_to_timestamp(date: Date) -> Result<Timestamp, ProviderError> {
    let days = days_from_civil(
        i32::from(date.year()),
        date.month() as u32,
        date.day() as u32,
    );
    Timestamp::from_second(days * 86_400)
        .map_err(|e| ProviderError::Unsupported(format!("date out of range: {e}")))
}

/// IANA zone of BCB, IBGE, CVM and B3 publications.
pub(crate) const SAO_PAULO: &str = "America/Sao_Paulo";

/// `America/Sao_Paulo` from the bundled tzdb, resolved once.
pub(crate) fn sao_paulo() -> Result<&'static TimeZone, ProviderError> {
    static TZ: OnceLock<Result<TimeZone, String>> = OnceLock::new();
    TZ.get_or_init(|| TimeZone::get(SAO_PAULO).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| ProviderError::InvalidConfig(format!("{SAO_PAULO} timezone unavailable: {e}")))
}

/// `known_at` of a **date-only** publication field (Rule D3, SPEC-0028 §4.4.7): the start
/// of `date + 1 day` in the source zone `tz` (DST-aware; `.later()` on a gap or an
/// ambiguity, so a midnight that does not exist maps to the first instant of that day).
pub(crate) fn date_known_at(date: Date, tz: &TimeZone) -> Result<Timestamp, ProviderError> {
    let next = date
        .tomorrow()
        .map_err(|e| ProviderError::Unsupported(format!("date out of range: {e}")))?;
    tz.to_ambiguous_timestamp(next.at(0, 0, 0, 0))
        .later()
        .map_err(|e| ProviderError::Unsupported(format!("date out of range: {e}")))
}

/// UTC calendar date of a timestamp.
pub(crate) fn timestamp_date(ts: Timestamp) -> Result<Date, ProviderError> {
    let days = ts.as_second().div_euclid(86_400);
    i32::try_from(days)
        .ok()
        .and_then(|d| {
            Date::constant(1970, 1, 1)
                .checked_add(jiff::Span::new().days(d))
                .ok()
        })
        .ok_or_else(|| ProviderError::Unsupported("timestamp out of range".into()))
}

/// Civil date -> days since 1970-01-01 (proleptic Gregorian; Hinnant's algorithm).
pub(crate) const fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 {
        year as i64 - 1
    } else {
        year as i64
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `Date` -> epoch nanoseconds at midnight UTC; a typed error instead of overflow
/// (dates beyond ~year 2262 do not fit `i64` nanoseconds).
pub(crate) fn date_to_ns(date: Date) -> Result<i64, ProviderError> {
    days_from_civil(
        i32::from(date.year()),
        date.month() as u32,
        date.day() as u32,
    )
    .checked_mul(NANOS_PER_DAY)
    .ok_or_else(|| ProviderError::Unsupported(format!("date {date} overflows i64 nanoseconds")))
}

/// Resolves a vendor symbol at the ingestion boundary (Rule D1). Only
/// deterministic-verified mappings are trusted; production code never invents FIGIs.
pub(crate) fn resolve_figi(
    resolver: &dyn EntityResolver,
    provider: &ProviderId,
    symbol: &str,
) -> Result<Option<Figi>, ProviderError> {
    Ok(resolver
        .resolve_vendor_ticker(provider, symbol)?
        .filter(sentinel_core::VendorTickerMapping::is_trusted)
        .map(|m| m.figi))
}

/// `YYYY-MM-DD`.
pub(crate) fn parse_iso_date(provider: &'static str, s: &str) -> Result<Date, ProviderError> {
    s.get(..10)
        .and_then(|d| d.parse::<Date>().ok())
        .ok_or_else(|| ProviderError::parse(provider, format!("bad ISO date `{s}`")))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn date_known_at_vectors() {
        let sp = sao_paulo().unwrap();
        // SPEC-0028 §4.4.7 vectors.
        assert_eq!(
            date_known_at(Date::constant(2024, 3, 28), sp).unwrap(),
            ts("2024-03-29T03:00:00Z")
        );
        assert_eq!(
            date_known_at(Date::constant(2018, 2, 10), sp).unwrap(),
            ts("2018-02-11T02:00:00Z"),
            "BRST (UTC-2)"
        );
        // brapi `approvedOn` "2026-03-10" (the brapi mapping parses the ISO date first).
        let approved = parse_iso_date("brapi", "2026-03-10").unwrap();
        assert_eq!(
            date_known_at(approved, sp).unwrap(),
            ts("2026-03-11T03:00:00Z")
        );
    }

    #[test]
    fn date_known_at_skips_a_missing_midnight() {
        // 2018-11-04 00:00 did not exist in São Paulo (DST began): the day starts at 01:00 BRST.
        assert_eq!(
            date_known_at(Date::constant(2018, 11, 3), sao_paulo().unwrap()).unwrap(),
            ts("2018-11-04T03:00:00Z")
        );
        assert_ne!(
            date_known_at(Date::constant(2024, 3, 28), sao_paulo().unwrap()).unwrap(),
            date_to_timestamp(Date::constant(2024, 3, 29)).unwrap(),
            "never midnight UTC"
        );
    }

    #[test]
    fn days_from_civil_matches_known_epochs() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(2026, 12, 7), 20_794);
    }
}
