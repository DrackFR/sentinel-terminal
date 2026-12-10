//! Host-owned universes of the market monitors: `WEI.CASH`, the 22 cash world equity
//! indices of the `WEI` monitor (SPEC-0021 §4 WEI, Amendment A2), in display order
//! (Americas, EMEA, APAC); `GLCO.DEFAULT`, the front-month commodity futures of `GLCO`;
//! and the curated equity lists of `GRID` (Amendment A3).
//!
//! Index ids are `idx:<CODE>` (Amendment A2 key scheme). The host owns the vendor
//! symbols: the desktop never sees a Yahoo or FRED code.

/// Display region of an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Americas,
    Emea,
    Apac,
    /// Not tied to a region (commodity futures).
    Global,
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

/// `GLCO.DEFAULT`: front-month commodity futures, grouped Energy, Metals, Agriculture,
/// Livestock (the desktop manifest carries names, venues and units). Yahoo's `=F`
/// symbols roll to the next contract on their own. FRED carries the daily **spot** price
/// of WTI (`DCOILWTICO`), Brent (`DCOILBRENTEU`) and Henry Hub gas (`DHHNGSP`): the keyed
/// EOD fallback of those three rows when personal-use sources are off.
pub const GLCO_DEFAULT: [IndexSpec; 26] = [
    cm("cmd:CL", "WTI crude", NY, "CL=F", Some("DCOILWTICO")),
    cm("cmd:BZ", "Brent crude", NY, "BZ=F", Some("DCOILBRENTEU")),
    cm("cmd:HO", "Heating oil", NY, "HO=F", None),
    cm("cmd:RB", "Gasoline RBOB", NY, "RB=F", None),
    cm("cmd:NG", "Natural gas HH", NY, "NG=F", Some("DHHNGSP")),
    cm("cmd:TTF", "Natural gas TTF", NY, "TTF=F", None),
    cm("cmd:GC", "Gold", NY, "GC=F", None),
    cm("cmd:SI", "Silver", NY, "SI=F", None),
    cm("cmd:PL", "Platinum", NY, "PL=F", None),
    cm("cmd:PA", "Palladium", NY, "PA=F", None),
    cm("cmd:HG", "Copper", NY, "HG=F", None),
    cm("cmd:ALI", "Aluminium", NY, "ALI=F", None),
    cm("cmd:ZC", "Corn", CHI, "ZC=F", None),
    cm("cmd:ZS", "Soybeans", CHI, "ZS=F", None),
    cm("cmd:ZW", "Wheat SRW", CHI, "ZW=F", None),
    cm("cmd:KE", "Wheat HRW", CHI, "KE=F", None),
    cm("cmd:ZL", "Soybean oil", CHI, "ZL=F", None),
    cm("cmd:ZM", "Soybean meal", CHI, "ZM=F", None),
    cm("cmd:KC", "Coffee", NY, "KC=F", None),
    cm("cmd:SB", "Sugar #11", NY, "SB=F", None),
    cm("cmd:CC", "Cocoa", NY, "CC=F", None),
    cm("cmd:CT", "Cotton", NY, "CT=F", None),
    cm("cmd:OJ", "Orange juice", NY, "OJ=F", None),
    cm("cmd:LE", "Live cattle", CHI, "LE=F", None),
    cm("cmd:HE", "Lean hogs", CHI, "HE=F", None),
    cm("cmd:GF", "Feeder cattle", CHI, "GF=F", None),
];

const NY: &str = "America/New_York";
const CHI: &str = "America/Chicago";

const fn cm(
    id: &'static str,
    name: &'static str,
    tz: &'static str,
    yahoo: &'static str,
    fred: Option<&'static str>,
) -> IndexSpec {
    ix(id, name, Region::Global, tz, Some(yahoo), fred)
}

/// `GMM.DEFAULT` (PersonalBB parity batch J, `GMM`): the global macro movers board, eight
/// instruments per class at most (indices & macro, stocks & themes, commodities, FX &
/// dollar, sovereign rates, crypto), one Yahoo quote batch (≤ 50 symbols). The class is the
/// id's second segment (`gmm:<class>:<code>`). Keyed FRED EOD fallbacks where FRED carries
/// the series (indices, energy spot, dollar crosses, Treasury yields). Rate rows are
/// yields in percent (the desktop shows their moves in basis points).
pub const GMM_DEFAULT: [IndexSpec; 44] = [
    gm("gmm:ix:SPX", "S&P 500", NY, "^GSPC", Some("SP500")),
    gm("gmm:ix:NDX", "Nasdaq 100", NY, "^NDX", Some("NASDAQ100")),
    gm("gmm:ix:RUT", "Russell 2000", NY, "^RUT", None),
    gm("gmm:ix:VIX", "VIX", NY, "^VIX", Some("VIXCLS")),
    gm("gmm:ix:IBOV", "Ibovespa", SP, "^BVSP", None),
    gm(
        "gmm:ix:SX5E",
        "Euro Stoxx 50",
        "Europe/Berlin",
        "^STOXX50E",
        None,
    ),
    gm("gmm:ix:N225", "Nikkei 225", "Asia/Tokyo", "^N225", None),
    gm("gmm:ix:HSI", "Hang Seng", "Asia/Hong_Kong", "^HSI", None),
    gm("gmm:eq:SMH", "Semiconductors (SMH)", NY, "SMH", None),
    gm("gmm:eq:XLK", "US tech (XLK)", NY, "XLK", None),
    gm("gmm:eq:XLE", "US energy (XLE)", NY, "XLE", None),
    gm("gmm:eq:XLF", "US financials (XLF)", NY, "XLF", None),
    gm("gmm:eq:KRE", "Regional banks (KRE)", NY, "KRE", None),
    gm("gmm:eq:XBI", "Biotech (XBI)", NY, "XBI", None),
    gm("gmm:eq:ITB", "Homebuilders (ITB)", NY, "ITB", None),
    gm("gmm:eq:EWZ", "Brazil (EWZ)", NY, "EWZ", None),
    gm("gmm:cm:CL", "WTI crude", NY, "CL=F", Some("DCOILWTICO")),
    gm("gmm:cm:BZ", "Brent crude", NY, "BZ=F", Some("DCOILBRENTEU")),
    gm("gmm:cm:NG", "Natural gas HH", NY, "NG=F", Some("DHHNGSP")),
    gm("gmm:cm:GC", "Gold", NY, "GC=F", None),
    gm("gmm:cm:SI", "Silver", NY, "SI=F", None),
    gm("gmm:cm:HG", "Copper", NY, "HG=F", None),
    gm("gmm:cm:ZS", "Soybeans", CHI, "ZS=F", None),
    gm("gmm:cm:KC", "Coffee", NY, "KC=F", None),
    gm("gmm:fx:DXY", "Dollar index (DXY)", NY, "DX-Y.NYB", None),
    gm("gmm:fx:EURUSD", "EUR/USD", UTC, "EURUSD=X", Some("DEXUSEU")),
    gm("gmm:fx:USDJPY", "USD/JPY", UTC, "JPY=X", Some("DEXJPUS")),
    gm("gmm:fx:GBPUSD", "GBP/USD", UTC, "GBPUSD=X", Some("DEXUSUK")),
    gm("gmm:fx:USDBRL", "USD/BRL", UTC, "BRL=X", Some("DEXBZUS")),
    gm("gmm:fx:USDCNY", "USD/CNY", UTC, "CNY=X", Some("DEXCHUS")),
    gm("gmm:fx:USDMXN", "USD/MXN", UTC, "MXN=X", Some("DEXMXUS")),
    gm("gmm:fx:AUDUSD", "AUD/USD", UTC, "AUDUSD=X", Some("DEXUSAL")),
    gm("gmm:rt:US3M", "US 13-week bill", NY, "^IRX", Some("DTB3")),
    gm("gmm:rt:US5Y", "US 5-year", NY, "^FVX", Some("DGS5")),
    gm("gmm:rt:US10Y", "US 10-year", NY, "^TNX", Some("DGS10")),
    gm("gmm:rt:US30Y", "US 30-year", NY, "^TYX", Some("DGS30")),
    gm("gmm:cr:BTC", "Bitcoin", UTC, "BTC-USD", None),
    gm("gmm:cr:ETH", "Ether", UTC, "ETH-USD", None),
    gm("gmm:cr:SOL", "Solana", UTC, "SOL-USD", None),
    gm("gmm:cr:XRP", "XRP", UTC, "XRP-USD", None),
    gm("gmm:cr:BNB", "BNB", UTC, "BNB-USD", None),
    gm("gmm:cr:DOGE", "Dogecoin", UTC, "DOGE-USD", None),
    gm("gmm:cr:ADA", "Cardano", UTC, "ADA-USD", None),
    gm("gmm:cr:AVAX", "Avalanche", UTC, "AVAX-USD", None),
];

const SP: &str = "America/Sao_Paulo";
const UTC: &str = "UTC";

const fn gm(
    id: &'static str,
    name: &'static str,
    tz: &'static str,
    yahoo: &'static str,
    fred: Option<&'static str>,
) -> IndexSpec {
    ix(id, name, Region::Global, tz, Some(yahoo), fred)
}

/// `GRID` "US mega caps": `(instrument id, Yahoo symbol)`.
pub const GRID_US_MEGA: [(&str, &str); 30] = [
    ("us:AAPL", "AAPL"),
    ("us:MSFT", "MSFT"),
    ("us:NVDA", "NVDA"),
    ("us:GOOGL", "GOOGL"),
    ("us:AMZN", "AMZN"),
    ("us:META", "META"),
    ("us:AVGO", "AVGO"),
    ("us:TSLA", "TSLA"),
    ("us:BRK-B", "BRK-B"),
    ("us:LLY", "LLY"),
    ("us:JPM", "JPM"),
    ("us:V", "V"),
    ("us:WMT", "WMT"),
    ("us:ORCL", "ORCL"),
    ("us:XOM", "XOM"),
    ("us:MA", "MA"),
    ("us:UNH", "UNH"),
    ("us:COST", "COST"),
    ("us:NFLX", "NFLX"),
    ("us:PG", "PG"),
    ("us:JNJ", "JNJ"),
    ("us:HD", "HD"),
    ("us:ABBV", "ABBV"),
    ("us:BAC", "BAC"),
    ("us:KO", "KO"),
    ("us:AMD", "AMD"),
    ("us:CRM", "CRM"),
    ("us:CVX", "CVX"),
    ("us:PLTR", "PLTR"),
    ("us:CSCO", "CSCO"),
];

/// `GRID` "Ibovespa top 20": `(instrument id, Yahoo symbol)`.
pub const GRID_IBOV_TOP: [(&str, &str); 20] = [
    ("br:PETR4", "PETR4.SA"),
    ("br:VALE3", "VALE3.SA"),
    ("br:ITUB4", "ITUB4.SA"),
    ("br:BBDC4", "BBDC4.SA"),
    ("br:BBAS3", "BBAS3.SA"),
    ("br:B3SA3", "B3SA3.SA"),
    ("br:ABEV3", "ABEV3.SA"),
    ("br:WEGE3", "WEGE3.SA"),
    ("br:ITSA4", "ITSA4.SA"),
    ("br:BPAC11", "BPAC11.SA"),
    ("br:PETR3", "PETR3.SA"),
    ("br:SBSP3", "SBSP3.SA"),
    ("br:ELET3", "ELET3.SA"),
    ("br:SUZB3", "SUZB3.SA"),
    ("br:RENT3", "RENT3.SA"),
    ("br:EQTL3", "EQTL3.SA"),
    ("br:RDOR3", "RDOR3.SA"),
    ("br:PRIO3", "PRIO3.SA"),
    ("br:GGBR4", "GGBR4.SA"),
    ("br:RADL3", "RADL3.SA"),
];

/// The Yahoo symbol of a `GRID` instrument id (a `WEI`, `GLCO` or curated equity id).
/// Unknown ids resolve to `None` and are never fetched (the host owns the vendor symbols).
#[must_use]
pub fn grid_symbol(id: &str) -> Option<&'static str> {
    WEI_CASH
        .iter()
        .chain(GLCO_DEFAULT.iter())
        .find(|s| s.id == id)
        .and_then(|s| s.yahoo)
        .or_else(|| {
            GRID_US_MEGA
                .iter()
                .chain(GRID_IBOV_TOP.iter())
                .find(|(i, _)| *i == id)
                .map(|(_, y)| *y)
        })
}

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

    #[test]
    fn glco_and_grid_catalogs_are_unique_and_valid() {
        let mut ids: Vec<&str> = GLCO_DEFAULT.iter().map(|s| s.id).collect();
        ids.extend(GRID_US_MEGA.iter().map(|(i, _)| *i));
        ids.extend(GRID_IBOV_TOP.iter().map(|(i, _)| *i));
        ids.extend(WEI_CASH.iter().map(|s| s.id));
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert!(GLCO_DEFAULT.len() <= MAX_QUOTE_BATCH);
        for spec in &GLCO_DEFAULT {
            assert!(spec.id.starts_with("cmd:"));
            assert_eq!(spec.region, Region::Global);
            validate_yahoo_symbol(spec.yahoo.unwrap()).unwrap();
            jiff::tz::TimeZone::get(spec.tz).unwrap();
        }
        for (id, y) in GRID_US_MEGA.iter().chain(GRID_IBOV_TOP.iter()) {
            validate_yahoo_symbol(y).unwrap();
            assert_eq!(grid_symbol(id), Some(*y));
        }
        assert_eq!(grid_symbol("idx:SPX"), Some("^GSPC"));
        assert_eq!(grid_symbol("cmd:GC"), Some("GC=F"));
        assert_eq!(grid_symbol("us:NOPE"), None);
    }
}
