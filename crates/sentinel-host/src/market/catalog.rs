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
    /// Yahoo Finance symbol (personal-use source), when the source carries the index.
    pub yahoo: Option<&'static str>,
    /// FRED series id of the daily close (keyed EOD fallback), when FRED carries one.
    pub fred: Option<&'static str>,
}

const fn ix(
    id: &'static str,
    name: &'static str,
    region: Region,
    tz: &'static str,
    yahoo: Option<&'static str>,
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
        Some("^DJI"),
        Some("DJIA"),
    ),
    ix(
        "idx:SPX",
        "S&P 500",
        Region::Americas,
        "America/New_York",
        Some("^GSPC"),
        Some("SP500"),
    ),
    ix(
        "idx:NDX",
        "Nasdaq 100",
        Region::Americas,
        "America/New_York",
        Some("^NDX"),
        Some("NASDAQ100"),
    ),
    ix(
        "idx:TSX",
        "S&P/TSX",
        Region::Americas,
        "America/Toronto",
        Some("^GSPTSE"),
        None,
    ),
    ix(
        "idx:MXX",
        "Mexico IPC",
        Region::Americas,
        "America/Mexico_City",
        Some("^MXX"),
        None,
    ),
    ix(
        "idx:IBOV",
        "Ibovespa",
        Region::Americas,
        "America/Sao_Paulo",
        Some("^BVSP"),
        None,
    ),
    ix(
        "idx:SX5E",
        "Euro Stoxx 50",
        Region::Emea,
        "Europe/Berlin",
        Some("^STOXX50E"),
        None,
    ),
    ix(
        "idx:FTSE",
        "FTSE 100",
        Region::Emea,
        "Europe/London",
        Some("^FTSE"),
        None,
    ),
    ix(
        "idx:CAC",
        "CAC 40",
        Region::Emea,
        "Europe/Paris",
        Some("^FCHI"),
        None,
    ),
    ix(
        "idx:DAX",
        "DAX",
        Region::Emea,
        "Europe/Berlin",
        Some("^GDAXI"),
        None,
    ),
    ix(
        "idx:IBEX",
        "IBEX 35",
        Region::Emea,
        "Europe/Madrid",
        Some("^IBEX"),
        None,
    ),
    ix(
        "idx:FTSEMIB",
        "FTSE MIB",
        Region::Emea,
        "Europe/Rome",
        Some("FTSEMIB.MI"),
        None,
    ),
    ix(
        "idx:OMXS30",
        "OMX Stockholm 30",
        Region::Emea,
        "Europe/Stockholm",
        Some("^OMX"),
        None,
    ),
    ix(
        "idx:SMI",
        "Swiss Market Index",
        Region::Emea,
        "Europe/Zurich",
        Some("^SSMI"),
        None,
    ),
    ix(
        "idx:N225",
        "Nikkei 225",
        Region::Apac,
        "Asia/Tokyo",
        Some("^N225"),
        None,
    ),
    ix(
        "idx:TOPIX",
        "TOPIX",
        Region::Apac,
        "Asia/Tokyo",
        None, // not carried by the personal-use source
        None,
    ),
    ix(
        "idx:HSI",
        "Hang Seng",
        Region::Apac,
        "Asia/Hong_Kong",
        Some("^HSI"),
        None,
    ),
    ix(
        "idx:CSI300",
        "CSI 300",
        Region::Apac,
        "Asia/Shanghai",
        Some("000300.SS"),
        None,
    ),
    ix(
        "idx:ASX200",
        "S&P/ASX 200",
        Region::Apac,
        "Australia/Sydney",
        Some("^AXJO"),
        None,
    ),
    ix(
        "idx:KOSPI",
        "KOSPI",
        Region::Apac,
        "Asia/Seoul",
        Some("^KS11"),
        None,
    ),
    ix(
        "idx:NIFTY",
        "Nifty 50",
        Region::Apac,
        "Asia/Kolkata",
        Some("^NSEI"),
        None,
    ),
    ix(
        "idx:TAIEX",
        "Taiex",
        Region::Apac,
        "Asia/Taipei",
        Some("^TWII"),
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
            if let Some(symbol) = spec.yahoo {
                validate_yahoo_symbol(symbol).unwrap();
            }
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
