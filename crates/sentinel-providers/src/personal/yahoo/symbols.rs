//! Sentinel ticker / exchange -> Yahoo Finance symbol mapping and safe URL encoding.
//!
//! Ported from PersonalBB's `yahoo.py` mapping rules and extended for Sentinel's
//! `<TICKER> <EXCHANGE>` grammar:
//! - `PETR4` + `B3`/`BVMF`/`BZ` -> `PETR4.SA`
//! - `AAPL` + `US`/`XNYS`/`XNAS`/`ARCX` -> `AAPL` (dot class shares like `BRK.B` -> `BRK-B`)
//! - Global exchanges (`XLON`/`LSE` -> `.L`, `XETR`/`DE` -> `.DE`, `XTKS`/`TSE` -> `.T`, ...)
//! - Indices (`^BVSP`, `^GSPC`, `^N225`, `IDX_N225` -> `^N225`, `IBOV B3` -> `^BVSP`, `SPX US` -> `^GSPC`)
//! - FX (`EURUSD` + `FX`/`CUR` -> `EURUSD=X`, `EUR/USD` -> `EURUSD=X`, `EURUSD_X` -> `EURUSD=X`)
//! - Futures (`ES_F` / `ES=F` -> `ES=F`)
//! - Crypto (`BTC-USD`, `BTC/USD` -> `BTC-USD`, `BTC` + `CC`/`CRYPTO` -> `BTC-USD`)

use crate::error::ProviderError;

/// Maximum length of a Yahoo Finance symbol.
const MAX_SYMBOL_LEN: usize = 32;

/// Maps an exchange MIC or short Sentinel exchange token to its Yahoo suffix (without dot).
/// Returns `Some("")` for US exchanges (no suffix) and `None` for unknown exchanges.
#[must_use]
pub fn exchange_suffix(exchange: &str) -> Option<&'static str> {
    match exchange.trim().to_ascii_uppercase().as_str() {
        // US equities (no suffix)
        "US" | "XNYS" | "XNAS" | "ARCX" | "BATS" | "IEXG" | "NYSE" | "NASDAQ" | "AMEX" => Some(""),
        // Brazil B3
        "B3" | "BVMF" | "BZ" | "SA" => Some("SA"),
        // Americas
        "XTSE" | "TSX" | "TO" => Some("TO"),
        "XTSX" | "TSXV" | "V" => Some("V"),
        "XMEX" | "BMV" | "MX" => Some("MX"),
        "XBUE" | "BYMA" | "BA" => Some("BA"),
        "XSGO" | "SN" => Some("SN"),
        // Europe
        "XLON" | "LSE" | "L" => Some("L"),
        "XETR" | "XETRA" | "DE" => Some("DE"),
        "XFRA" | "F" => Some("F"),
        "XPAR" | "PA" => Some("PA"),
        "XAMS" | "AS" => Some("AS"),
        "XBRU" | "BR" => Some("BR"),
        "XLIS" | "LS" => Some("LS"),
        "XMIL" | "MI" => Some("MI"),
        "XMAD" | "MC" => Some("MC"),
        "XSWX" | "SW" => Some("SW"),
        "XWBO" | "VI" => Some("VI"),
        "XSTO" | "ST" => Some("ST"),
        "XOSL" | "OL" => Some("OL"),
        "XCSE" | "CO" => Some("CO"),
        "XHEL" | "HE" => Some("HE"),
        "XWAR" | "WA" => Some("WA"),
        "XIST" | "IS" => Some("IS"),
        // Asia-Pacific
        "XTKS" | "TSE" | "T" => Some("T"),
        "XHKG" | "HKEX" | "HK" => Some("HK"),
        "XSHG" | "SS" => Some("SS"),
        "XSHE" | "SZ" => Some("SZ"),
        "XKRX" | "KRX" | "KS" => Some("KS"),
        "XKOS" | "KQ" => Some("KQ"),
        "XTAI" | "TW" => Some("TW"),
        "XSES" | "SI" => Some("SI"),
        "XASX" | "ASX" | "AX" => Some("AX"),
        "XNZE" | "NZ" => Some("NZ"),
        "XNSE" | "NSE" | "NS" => Some("NS"),
        "XBOM" | "BSE" | "BO" => Some("BO"),
        // Middle East / Africa
        "XTAE" | "TA" => Some("TA"),
        "XJSE" | "JO" => Some("JO"),
        "XSAU" | "SR" => Some("SR"),
        _ => None,
    }
}

/// Converts a PersonalBB CALC-safe alias into a Yahoo symbol:
/// `IDX_N225` -> `^N225`, `EURUSD_X` -> `EURUSD=X`, `ES_F` -> `ES=F`.
#[must_use]
pub fn unescape_alias(code: &str) -> String {
    let s = code.trim().to_ascii_uppercase();
    let s = if let Some(rest) = s.strip_prefix("IDX_") {
        format!("^{rest}")
    } else {
        s
    };
    s.replace('_', "=")
}

/// Inverse of [`unescape_alias`]: `^N225` -> `IDX_N225`, `EURUSD=X` -> `EURUSD_X`.
#[must_use]
pub fn escape_alias(symbol: &str) -> String {
    let s = symbol.trim().to_ascii_uppercase();
    let s = if let Some(rest) = s.strip_prefix('^') {
        format!("IDX_{rest}")
    } else {
        s
    };
    s.replace('=', "_")
}

/// Maps a Sentinel `(ticker, exchange)` pair to a Yahoo Finance symbol.
///
/// Examples:
/// - `("PETR4", Some("B3"))` -> `"PETR4.SA"`
/// - `("AAPL", Some("US"))` -> `"AAPL"`
/// - `("BRK.B", Some("US"))` -> `"BRK-B"`
/// - `("IBOV", Some("B3"))` -> `"^BVSP"`
/// - `("SPX", Some("US"))` -> `"^GSPC"`
/// - `("EURUSD", Some("FX"))` -> `"EURUSD=X"`
/// - `("EUR/USD", None)` -> `"EURUSD=X"`
/// - `("BTC", Some("CC"))` -> `"BTC-USD"`
/// - `("BTC/USD", None)` -> `"BTC-USD"`
/// - `("IDX_N225", None)` -> `"^N225"`
pub fn to_yahoo_symbol(ticker: &str, exchange: Option<&str>) -> Result<String, ProviderError> {
    let raw = ticker.trim().to_ascii_uppercase();
    if raw.is_empty() {
        return Err(ProviderError::InvalidConfig("yahoo ticker is empty".into()));
    }
    let exch = exchange.map(|e| e.trim().to_ascii_uppercase());

    // Already an explicit Yahoo index / FX / futures form or PersonalBB alias.
    if raw.starts_with('^') || raw.ends_with("=X") || raw.ends_with("=F") {
        validate_yahoo_symbol(&raw)?;
        return Ok(raw);
    }
    if raw.starts_with("IDX_") || raw.ends_with("_X") || raw.ends_with("_F") {
        let mapped = unescape_alias(&raw);
        validate_yahoo_symbol(&mapped)?;
        return Ok(mapped);
    }

    // Well-known index shorthands.
    match (raw.as_str(), exch.as_deref()) {
        ("IBOV" | "IBOVESPA" | "BVSP", Some("B3" | "BVMF" | "BZ" | "IDX") | None) => {
            return Ok("^BVSP".to_owned());
        }
        ("SPX" | "GSPC", Some("US" | "XNYS" | "XNAS" | "IDX") | None) => {
            return Ok("^GSPC".to_owned());
        }
        ("NDX", Some("US" | "XNAS" | "IDX") | None) => return Ok("^NDX".to_owned()),
        ("DJI" | "INDU", Some("US" | "XNYS" | "IDX") | None) => return Ok("^DJI".to_owned()),
        ("VIX", Some("US" | "IDX") | None) => return Ok("^VIX".to_owned()),
        ("N225", Some("XTKS" | "TSE" | "T" | "IDX")) => return Ok("^N225".to_owned()),
        _ => {}
    }

    // FX pairs (`EUR/USD`, `USDBRL` with `FX`/`CUR`, or 6-letter FX pair).
    if matches!(exch.as_deref(), Some("FX" | "CUR" | "FOREX")) {
        let pair = raw.replace(['/', '-', ' '], "");
        let mapped = if pair.ends_with("=X") {
            pair
        } else {
            format!("{pair}=X")
        };
        validate_yahoo_symbol(&mapped)?;
        return Ok(mapped);
    }

    // Crypto pairs (`BTC` + `CC`/`CRYPTO`, `BTC/USD`, `BTC-USD`).
    if matches!(exch.as_deref(), Some("CC" | "CRYPTO")) {
        let mapped = if raw.contains('-') {
            raw
        } else if raw.contains('/') {
            raw.replace('/', "-")
        } else {
            format!("{raw}-USD")
        };
        validate_yahoo_symbol(&mapped)?;
        return Ok(mapped);
    }

    // Slash pairs without explicit exchange: 3+3 FX (`EUR/USD`) vs crypto (`BTC/USD`).
    if let Some((base, quote)) = raw.split_once('/') {
        let mapped = if is_crypto_base(base) {
            format!("{base}-{quote}")
        } else {
            format!("{base}{quote}=X")
        };
        validate_yahoo_symbol(&mapped)?;
        return Ok(mapped);
    }

    // Futures with `FUT` exchange token.
    if matches!(exch.as_deref(), Some("FUT")) {
        let mapped = format!("{raw}=F");
        validate_yahoo_symbol(&mapped)?;
        return Ok(mapped);
    }

    // Explicit index exchange token.
    if matches!(exch.as_deref(), Some("IDX")) {
        let mapped = format!("^{raw}");
        validate_yahoo_symbol(&mapped)?;
        return Ok(mapped);
    }

    // Equities / ETFs with exchange token.
    if let Some(ex) = exch.as_deref() {
        if let Some(suffix) = exchange_suffix(ex) {
            let mapped = if suffix.is_empty() {
                // US class shares use `-` on Yahoo (e.g. BRK.B -> BRK-B).
                raw.replace('.', "-")
            } else if raw.ends_with(&format!(".{suffix}")) {
                raw
            } else {
                format!("{raw}.{suffix}")
            };
            validate_yahoo_symbol(&mapped)?;
            return Ok(mapped);
        }
    }

    // Already carries a Yahoo suffix or bare US/crypto symbol.
    validate_yahoo_symbol(&raw)?;
    Ok(raw)
}

fn is_crypto_base(base: &str) -> bool {
    matches!(
        base,
        "BTC" | "ETH" | "SOL" | "XRP" | "ADA" | "DOGE" | "BNB" | "AVAX" | "LINK" | "DOT" | "LTC"
    )
}

/// Validates a Yahoo symbol before placing it into a URL path segment.
pub fn validate_yahoo_symbol(symbol: &str) -> Result<(), ProviderError> {
    let ok = !symbol.is_empty()
        && symbol.len() <= MAX_SYMBOL_LEN
        && symbol != "."
        && symbol != ".."
        && !symbol.contains("..")
        && !symbol.starts_with('.')
        && !symbol.ends_with('.')
        && symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'^' | b'=' | b'&'));
    if !ok {
        return Err(ProviderError::InvalidConfig("invalid yahoo symbol".into()));
    }
    Ok(())
}

/// Percent-encodes a validated Yahoo symbol for a URL path segment (`^` -> `%5E`, `=` -> `%3D`, `&` -> `%26`).
#[must_use]
pub fn encode_path_segment(symbol: &str) -> String {
    let mut out = String::with_capacity(symbol.len() + 6);
    for b in symbol.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn maps_sentinel_listings_to_yahoo_symbols() {
        assert_eq!(to_yahoo_symbol("PETR4", Some("B3")).unwrap(), "PETR4.SA");
        assert_eq!(to_yahoo_symbol("VALE3", Some("BVMF")).unwrap(), "VALE3.SA");
        assert_eq!(to_yahoo_symbol("ITUB4", Some("BZ")).unwrap(), "ITUB4.SA");
        assert_eq!(to_yahoo_symbol("PETR4.SA", Some("B3")).unwrap(), "PETR4.SA");
        assert_eq!(to_yahoo_symbol("AAPL", Some("US")).unwrap(), "AAPL");
        assert_eq!(to_yahoo_symbol("MSFT", Some("XNAS")).unwrap(), "MSFT");
        assert_eq!(to_yahoo_symbol("BRK.B", Some("US")).unwrap(), "BRK-B");
        assert_eq!(to_yahoo_symbol("SAP", Some("XETR")).unwrap(), "SAP.DE");
        assert_eq!(to_yahoo_symbol("HSBA", Some("XLON")).unwrap(), "HSBA.L");
        assert_eq!(to_yahoo_symbol("7203", Some("XTKS")).unwrap(), "7203.T");
    }

    #[test]
    fn maps_indices_fx_futures_and_crypto() {
        assert_eq!(to_yahoo_symbol("IBOV", Some("B3")).unwrap(), "^BVSP");
        assert_eq!(to_yahoo_symbol("SPX", Some("US")).unwrap(), "^GSPC");
        assert_eq!(to_yahoo_symbol("IDX_N225", None).unwrap(), "^N225");
        assert_eq!(to_yahoo_symbol("^GSPC", None).unwrap(), "^GSPC");
        assert_eq!(to_yahoo_symbol("EURUSD", Some("FX")).unwrap(), "EURUSD=X");
        assert_eq!(to_yahoo_symbol("USDBRL", Some("CUR")).unwrap(), "USDBRL=X");
        assert_eq!(to_yahoo_symbol("EUR/USD", None).unwrap(), "EURUSD=X");
        assert_eq!(to_yahoo_symbol("EURUSD_X", None).unwrap(), "EURUSD=X");
        assert_eq!(to_yahoo_symbol("ES", Some("FUT")).unwrap(), "ES=F");
        assert_eq!(to_yahoo_symbol("ES_F", None).unwrap(), "ES=F");
        assert_eq!(to_yahoo_symbol("BTC", Some("CC")).unwrap(), "BTC-USD");
        assert_eq!(to_yahoo_symbol("BTC/USD", None).unwrap(), "BTC-USD");
        assert_eq!(
            to_yahoo_symbol("ETH-USD", Some("CRYPTO")).unwrap(),
            "ETH-USD"
        );
    }

    #[test]
    fn alias_round_trips_and_path_encoding() {
        for sym in ["^N225", "EURUSD=X", "ES=F", "SAP.DE", "7203.T"] {
            assert_eq!(unescape_alias(&escape_alias(sym)), sym);
        }
        assert_eq!(encode_path_segment("^N225"), "%5EN225");
        assert_eq!(encode_path_segment("EURUSD=X"), "EURUSD%3DX");
        assert_eq!(encode_path_segment("PETR4.SA"), "PETR4.SA");
        assert!(validate_yahoo_symbol("../etc").is_err());
        assert!(validate_yahoo_symbol("AAPL?x=1").is_err());
        assert!(to_yahoo_symbol("  ", None).is_err());
    }
}
