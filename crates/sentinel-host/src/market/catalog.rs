//! The `WEI.CASH` universe: the 22 cash world equity indices of the `WEI` monitor
//! (SPEC-0021 §4 WEI, Amendment A2), in display order (Americas, EMEA, APAC).
//!
//! Index ids are `idx:<CODE>` (Amendment A2 key scheme). The host owns the vendor
//! symbols: the desktop never sees a Yahoo or FRED code.

/// Display region of an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Americas,
    Emea,
    Apac,
}

/// One index of the universe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexSpec {
    /// Sentinel index id (`idx:SPX`).
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Display region.
    pub region: Region,
    /// IANA zone of the listing exchange (session dates are exchange-local).
    pub tz: &'static str,
    /// Yahoo Finance symbol (personal-use source).
    pub yahoo: &'static str,
    /// FRED series id of the daily close (keyed EOD fallback), when FRED carries one.
    pub fred: Option<&'static str>,
}

const fn ix(
    id: &'static str,
    name: &'static str,
    region: Region,
    tz: &'static str,
    yahoo: &'static str,
    fred: Option<&'static str>,
) -> IndexSpec {
    IndexSpec {
        id,
        name,
        region,
        tz,
        yahoo,
        fred,
    }
}

/// The universe in display order. FRED carries the daily close of the S&P 500
/// (`SP500`), the Dow Jones Industrial Average (`DJIA`) and the Nasdaq-100
/// (`NASDAQ100`; `NASDAQCOM` is the Composite, which is not in this universe).
pub const WEI_CASH: [IndexSpec; 22] = [
    ix(
        "idx:DJI",
        "Dow Jones",
        Region::Americas,
        "America/New_York",
        "^DJI",
        Some("DJIA"),
    ),
    ix(
        "idx:SPX",
        "S&P 500",
        Region::Americas,
        "America/New_York",
        "^GSPC",
        Some("SP500"),
    ),
    ix(
        "idx:NDX",
        "Nasdaq 100",
        Region::Americas,
        "America/New_York",
        "^NDX",
        Some("NASDAQ100"),
    ),
    ix(
        "idx:TSX",
        "S&P/TSX",
        Region::Americas,
        "America/Toronto",
        "^GSPTSE",
        None,
    ),
    ix(
        "idx:MXX",
        "Mexico IPC",
        Region::Americas,
        "America/Mexico_City",
        "^MXX",
        None,
    ),
    ix(
        "idx:IBOV",
        "Ibovespa",
        Region::Americas,
        "America/Sao_Paulo",
        "^BVSP",
        None,
    ),
    ix(
        "idx:SX5E",
        "Euro Stoxx 50",
        Region::Emea,
        "Europe/Berlin",
        "^STOXX50E",
        None,
    ),
    ix(
        "idx:FTSE",
        "FTSE 100",
        Region::Emea,
        "Europe/London",
        "^FTSE",
        None,
    ),
    ix(
        "idx:CAC",
        "CAC 40",
        Region::Emea,
        "Europe/Paris",
        "^FCHI",
        None,
    ),
    ix(
        "idx:DAX",
        "DAX",
        Region::Emea,
        "Europe/Berlin",
        "^GDAXI",
        None,
    ),
    ix(
        "idx:IBEX",
        "IBEX 35",
        Region::Emea,
        "Europe/Madrid",
        "^IBEX",
        None,
    ),
    ix(
        "idx:FTSEMIB",
        "FTSE MIB",
        Region::Emea,
        "Europe/Rome",
        "FTSEMIB.MI",
        None,
    ),
    ix(
        "idx:OMXS30",
        "OMX Stockholm 30",
        Region::Emea,
        "Europe/Stockholm",
        "^OMX",
        None,
    ),
    ix(
        "idx:SMI",
        "Swiss Market Index",
        Region::Emea,
        "Europe/Zurich",
        "^SSMI",
        None,
    ),
    ix(
        "idx:N225",
        "Nikkei 225",
        Region::Apac,
        "Asia/Tokyo",
        "^N225",
        None,
    ),
    ix(
        "idx:TOPIX",
        "TOPIX",
        Region::Apac,
        "Asia/Tokyo",
        "^TOPX",
        None,
    ),
    ix(
        "idx:HSI",
        "Hang Seng",
        Region::Apac,
        "Asia/Hong_Kong",
        "^HSI",
        None,
    ),
    ix(
        "idx:CSI300",
        "CSI 300",
        Region::Apac,
        "Asia/Shanghai",
        "000300.SS",
        None,
    ),
    ix(
        "idx:ASX200",
        "S&P/ASX 200",
        Region::Apac,
        "Australia/Sydney",
        "^AXJO",
        None,
    ),
    ix(
        "idx:KOSPI",
        "KOSPI",
        Region::Apac,
        "Asia/Seoul",
        "^KS11",
        None,
    ),
    ix(
        "idx:NIFTY",
        "Nifty 50",
        Region::Apac,
        "Asia/Kolkata",
        "^NSEI",
        None,
    ),
    ix(
        "idx:TAIEX",
        "Taiex",
        Region::Apac,
        "Asia/Taipei",
        "^TWII",
        None,
    ),
];

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use sentinel_providers::personal::yahoo::{validate_yahoo_symbol, MAX_QUOTE_BATCH};

    #[test]
    fn catalog_ids_are_unique_symbols_valid_and_one_batch_fits() {
        let mut ids: Vec<_> = WEI_CASH.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), WEI_CASH.len());
        assert!(WEI_CASH.len() <= MAX_QUOTE_BATCH);
        for spec in &WEI_CASH {
            assert!(spec.id.starts_with("idx:"));
            validate_yahoo_symbol(spec.yahoo).unwrap();
            jiff::tz::TimeZone::get(spec.tz).unwrap();
        }
        // Regions are contiguous in display order.
        let regions: Vec<_> = WEI_CASH.iter().map(|s| s.region).collect();
        let first_emea = regions.iter().position(|r| *r == Region::Emea).unwrap();
        let first_apac = regions.iter().position(|r| *r == Region::Apac).unwrap();
        assert!(regions[..first_emea].iter().all(|r| *r == Region::Americas));
        assert!(regions[first_emea..first_apac]
            .iter()
            .all(|r| *r == Region::Emea));
        assert!(regions[first_apac..].iter().all(|r| *r == Region::Apac));
    }
}
