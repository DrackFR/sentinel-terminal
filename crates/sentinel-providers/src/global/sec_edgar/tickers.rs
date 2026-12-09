//! SEC ticker → CIK association file (`/files/company_tickers_exchange.json`), pure and
//! offline.
//!
//! The file is one columnar table, `{"fields": ["cik", "name", "ticker", "exchange"],
//! "data": [[320193, "Apple Inc.", "AAPL", "Nasdaq"], ...]}`. Rule D1: it is a vendor
//! symbol table, so a caller links a listing to a CIK only when the ticker maps to
//! **exactly one** CIK on the allowed exchanges ([`SecCompanyTickers::ciks_for`]), and then
//! confirms the link against that CIK's own Submissions `tickers`.

use std::borrow::Cow;

use sentinel_core::SecCik;
use serde::Deserialize;

use super::submissions::{sha256, CikField};
use super::PROVIDER;
use crate::error::ProviderError;

/// SEC exchange labels of the US listings this slice links (`Nasdaq`, `NYSE`, `CBOE`).
pub const US_LISTING_EXCHANGES: [&str; 3] = ["Nasdaq", "NYSE", "CBOE"];

/// One row of the association file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecTickerRow {
    /// Filer (10-digit zero-padded).
    pub cik: SecCik,
    /// Conformed name.
    pub name: String,
    /// Ticker as SEC prints it (upper case, `-` for a class suffix).
    pub ticker: String,
    /// SEC exchange label (`Nasdaq`, `NYSE`, `CBOE`, `OTC`), if any.
    pub exchange: Option<String>,
}

/// Parsed `company_tickers_exchange.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecCompanyTickers {
    /// Every row, in file order.
    pub rows: Vec<SecTickerRow>,
    /// SHA-256 of the raw payload (Rule D5 provenance).
    pub payload_sha256: [u8; 32],
}

impl SecCompanyTickers {
    /// The distinct CIKs listing `ticker` (ASCII case-insensitive) on one of `exchanges`
    /// (exact SEC labels), in ascending order. A caller links only when this has exactly
    /// one element (Rule D1).
    #[must_use]
    pub fn ciks_for(&self, ticker: &str, exchanges: &[&str]) -> Vec<SecCik> {
        let mut out: Vec<SecCik> = self
            .rows
            .iter()
            .filter(|row| row.ticker.eq_ignore_ascii_case(ticker))
            .filter(|row| {
                row.exchange
                    .as_deref()
                    .is_some_and(|label| exchanges.contains(&label))
            })
            .map(|row| row.cik.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The exchange label of `(cik, ticker)` when exactly one row has it.
    #[must_use]
    pub fn exchange_of(&self, cik: &SecCik, ticker: &str) -> Option<&str> {
        let mut labels = self
            .rows
            .iter()
            .filter(|row| &row.cik == cik && row.ticker.eq_ignore_ascii_case(ticker))
            .filter_map(|row| row.exchange.as_deref());
        let first = labels.next()?;
        labels.all(|label| label == first).then_some(first)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Cell<'a> {
    Num(u64),
    #[serde(borrow)]
    Text(Cow<'a, str>),
    Null(()),
}

#[derive(Deserialize)]
struct RawTickers<'a> {
    #[serde(borrow)]
    fields: Vec<Cow<'a, str>>,
    #[serde(borrow)]
    data: Vec<Vec<Cell<'a>>>,
}

fn bad(what: &str) -> ProviderError {
    ProviderError::parse(PROVIDER, format!("company tickers file: {what}"))
}

fn text<'a>(cell: Option<&'a Cell<'a>>) -> Option<&'a str> {
    match cell {
        Some(Cell::Text(s)) => Some(s.trim()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// Parses `company_tickers_exchange.json` (pure, offline).
///
/// The `fields` header must name `cik`, `name`, `ticker` and `exchange` (in any order);
/// every row must have a valid CIK and a non-empty ticker. `exchange` may be `null`.
pub fn parse_company_tickers_exchange(body: &[u8]) -> Result<SecCompanyTickers, ProviderError> {
    let doc: RawTickers<'_> = sonic_rs::from_slice(body).map_err(|e| {
        bad(&format!(
            "{:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ))
    })?;
    let index = |name: &str| {
        doc.fields
            .iter()
            .position(|field| field == name)
            .ok_or_else(|| bad("header lacks a required field"))
    };
    let (cik_at, name_at, ticker_at, exchange_at) = (
        index("cik")?,
        index("name")?,
        index("ticker")?,
        index("exchange")?,
    );
    let mut rows = Vec::with_capacity(doc.data.len());
    for row in &doc.data {
        if row.len() != doc.fields.len() {
            return Err(bad("row width differs from the header"));
        }
        let cik = match row.get(cik_at) {
            Some(Cell::Num(n)) => CikField::Num(*n).normalize()?,
            Some(Cell::Text(s)) => CikField::Str(s.clone()).normalize()?,
            _ => return Err(bad("row without a CIK")),
        };
        let ticker = text(row.get(ticker_at)).ok_or_else(|| bad("row without a ticker"))?;
        rows.push(SecTickerRow {
            cik,
            name: text(row.get(name_at)).unwrap_or_default().to_owned(),
            ticker: ticker.to_owned(),
            exchange: text(row.get(exchange_at)).map(str::to_owned),
        });
    }
    Ok(SecCompanyTickers {
        rows,
        payload_sha256: sha256(body),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    const BODY: &[u8] = br#"{"fields":["cik","name","ticker","exchange"],"data":[
        [1234567,"Synthetic Filer Corp","SYNF","Nasdaq"],
        [7654321,"Other Synthetic Inc","DUPE","NYSE"],
        [7654322,"Another Synthetic Inc","DUPE","Nasdaq"],
        [1234567,"Synthetic Filer Corp","SYNF-W","OTC"],
        [5550001,"Unlisted Synthetic","NOEX",null]
    ]}"#;

    #[test]
    fn exactly_one_cik_per_listing_or_nothing() {
        let t = parse_company_tickers_exchange(BODY).unwrap();
        assert_eq!(t.rows.len(), 5);
        let one = t.ciks_for("synf", &US_LISTING_EXCHANGES);
        assert_eq!(one, [SecCik::parse("1234567").unwrap()]);
        assert_eq!(t.ciks_for("DUPE", &US_LISTING_EXCHANGES).len(), 2);
        assert_eq!(t.ciks_for("DUPE", &["NYSE"]).len(), 1);
        assert!(t.ciks_for("SYNF-W", &US_LISTING_EXCHANGES).is_empty());
        assert!(t.ciks_for("NOEX", &US_LISTING_EXCHANGES).is_empty());
        assert_eq!(t.exchange_of(&one[0], "SYNF"), Some("Nasdaq"));
    }

    #[test]
    fn malformed_files_are_parse_errors() {
        for bad in [
            &br#"{"fields":["cik","name","ticker"],"data":[]}"#[..],
            br#"{"fields":["cik","name","ticker","exchange"],"data":[[1,"a","B"]]}"#,
            br#"{"fields":["cik","name","ticker","exchange"],"data":[[null,"a","B","NYSE"]]}"#,
            br#"{"fields":["cik","name","ticker","exchange"],"data":[[1,"a","","NYSE"]]}"#,
            br#"{"fields":["cik","name","ticker","exchange"],"data":[[12345678901,"a","B","NYSE"]]}"#,
            b"not json",
        ] {
            assert!(parse_company_tickers_exchange(bad).is_err());
        }
    }
}
