//! brapi v2 macro, indicative FX and crypto (PersonalBB parity batch T: `BRMFX`, and the
//! brapi contributor of `ALLQ` FX pairs): `/v2/{currency,crypto,macro}/available` catalogues
//! and the `/v2/currency` and `/v2/crypto` quotes, through [`super::v2::BrapiV2`] (BYOK
//! bearer token). Parsing is tolerant: a missing field is `None`, never a guess.

use jiff::Timestamp;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use super::v2::BrapiV2;
use crate::error::ProviderError;
use crate::official::jsonx::{doc, num, text};

const PROVIDER: &str = "brapi";

/// One catalogue entry: `(id, label)`.
pub type CatalogItem = (String, Option<String>);

/// One FX or crypto quote.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MfxQuote {
    /// `USD-BRL` or `BTC-BRL`.
    pub id: String,
    pub name: Option<String>,
    pub price: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub change_pct: Option<f64>,
    pub market_cap: Option<f64>,
    pub volume: Option<f64>,
    pub at: Option<Timestamp>,
}

/// Parses a `*/available` answer (strings or objects with `slug`/`name`/`currency`).
///
/// # Errors
/// [`ProviderError::Parse`] when no list is present.
pub fn parse_available(body: &[u8]) -> Result<Vec<CatalogItem>, ProviderError> {
    let d = doc(body, PROVIDER)?;
    let list = ["currencies", "coins", "results", "indicators"]
        .iter()
        .find_map(|k| d.get(*k).and_then(|v| v.as_array()))
        .ok_or_else(|| ProviderError::parse(PROVIDER, "available: no list"))?;
    Ok(list
        .iter()
        .filter_map(|v| {
            if let Some(s) = v.as_str() {
                return Some((s.to_owned(), None));
            }
            let id = text(v.get("slug")).or_else(|| text(v.get("name")))?;
            let label = text(v.get("currency"))
                .or_else(|| text(v.get("description")))
                .or_else(|| text(v.get("name")).filter(|n| *n != id));
            Some((id, label))
        })
        .take(500)
        .collect())
}

fn ts(v: Option<&sonic_rs::Value>) -> Option<Timestamp> {
    let n = num(v)?;
    let secs = if n > 1e11 { n / 1000.0 } else { n };
    Timestamp::from_second(secs as i64).ok()
}

/// Parses `/v2/currency`.
///
/// # Errors
/// [`ProviderError::Parse`] when `currency` is missing.
pub fn parse_currency(body: &[u8]) -> Result<Vec<MfxQuote>, ProviderError> {
    let d = doc(body, PROVIDER)?;
    let list = d
        .get("currency")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "currency: no list"))?;
    Ok(list
        .iter()
        .filter_map(|q| {
            let from = text(q.get("fromCurrency"))?;
            let to = text(q.get("toCurrency"))?;
            let bid = num(q.get("bidPrice"));
            let ask = num(q.get("askPrice"));
            Some(MfxQuote {
                id: format!("{from}-{to}"),
                name: text(q.get("name")),
                price: match (bid, ask) {
                    (Some(b), Some(a)) => Some((a + b) / 2.0),
                    (b, a) => b.or(a),
                },
                bid,
                ask,
                high: num(q.get("high")),
                low: num(q.get("low")),
                change_pct: num(q.get("percentageChange")),
                market_cap: None,
                volume: None,
                at: ts(q.get("updatedAtTimestamp")),
            })
        })
        .collect())
}

/// Parses `/v2/crypto`.
///
/// # Errors
/// [`ProviderError::Parse`] when `coins` is missing.
pub fn parse_crypto(body: &[u8]) -> Result<Vec<MfxQuote>, ProviderError> {
    let d = doc(body, PROVIDER)?;
    let list = d
        .get("coins")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "crypto: no list"))?;
    Ok(list
        .iter()
        .filter_map(|q| {
            let coin = text(q.get("coin"))?;
            let ccy = text(q.get("currency")).unwrap_or_else(|| "USD".to_owned());
            Some(MfxQuote {
                id: format!("{coin}-{ccy}"),
                name: text(q.get("coinName")),
                price: num(q.get("regularMarketPrice")),
                bid: None,
                ask: None,
                high: num(q.get("regularMarketDayHigh")),
                low: num(q.get("regularMarketDayLow")),
                change_pct: num(q.get("regularMarketChangePercent")),
                market_cap: num(q.get("marketCap")),
                volume: num(q.get("regularMarketVolume")),
                at: ts(q.get("regularMarketTime")),
            })
        })
        .collect())
}

/// `GET /v2/{kind}/available?search=` (`kind` = `currency`, `crypto`, `macro`).
///
/// # Errors
/// Gateway or parse errors.
pub async fn available(
    api: &BrapiV2,
    kind: &str,
    search: &str,
) -> Result<Vec<CatalogItem>, ProviderError> {
    let key = if kind == "macro" { "q" } else { "search" };
    let mut q = Vec::new();
    if !search.is_empty() {
        q.push((key, search.to_owned()));
    }
    parse_available(&api.get(&format!("v2/{kind}/available"), &q).await?)
}

/// `GET /v2/currency?currency=USD-BRL,EUR-BRL`.
///
/// # Errors
/// Gateway or parse errors.
pub async fn currency(api: &BrapiV2, pairs: &[String]) -> Result<Vec<MfxQuote>, ProviderError> {
    parse_currency(
        &api.get("v2/currency", &[("currency", pairs.join(","))])
            .await?,
    )
}

/// `GET /v2/crypto?coin=BTC,ETH&currency=BRL`.
///
/// # Errors
/// Gateway or parse errors.
pub async fn crypto(
    api: &BrapiV2,
    coins: &[String],
    ccy: &str,
) -> Result<Vec<MfxQuote>, ProviderError> {
    parse_crypto(
        &api.get(
            "v2/crypto",
            &[("coin", coins.join(",")), ("currency", ccy.to_owned())],
        )
        .await?,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn catalogues_and_quotes_parse() {
        let a = parse_available(br#"{"currencies":[{"name":"USD-BRL","currency":"Dolar/Real"}]}"#)
            .unwrap();
        assert_eq!(
            a,
            vec![("USD-BRL".to_owned(), Some("Dolar/Real".to_owned()))]
        );
        let c = parse_available(br#"{"coins":["BTC","ETH"]}"#).unwrap();
        assert_eq!(c.len(), 2);
        let q = parse_currency(br#"{"currency":[{"fromCurrency":"USD","toCurrency":"BRL","bidPrice":"5.40","askPrice":"5.42","percentageChange":"0.5","updatedAtTimestamp":"1796900000"}]}"#).unwrap();
        assert_eq!(q[0].id, "USD-BRL");
        assert!((q[0].price.unwrap() - 5.41).abs() < 1e-12);
        assert!(q[0].at.is_some());
        let k = parse_crypto(
            br#"{"coins":[{"coin":"BTC","currency":"BRL","regularMarketPrice":500000}]}"#,
        )
        .unwrap();
        assert_eq!(k[0].id, "BTC-BRL");
        assert!(parse_currency(b"{}").is_err());
    }
}
