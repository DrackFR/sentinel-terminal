//! Yahoo `/v7/finance/options/{symbol}` (personal use, PersonalBB `etf_options.py`): the
//! listed expiries of an underlying, its quote and every contract of one expiry.
//!
//! Values are display references (never stored). Yahoo publishes no announcement time,
//! so `known_at` is the capture time (Rule D3). A zero bid / ask means "no quote" and is
//! returned as `None`; an implied volatility below [`MIN_IMPLIED_VOL`] (Yahoo's `1e-5`
//! placeholder for contracts it cannot solve) is returned as `None`.

use jiff::Timestamp;
use serde::Deserialize;

use crate::error::ProviderError;

const PROVIDER: &str = "yahoo";

/// One listed contract.
#[derive(Debug, Clone, PartialEq)]
pub struct YahooOptionContract {
    pub contract_symbol: String,
    pub strike: f64,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last_price: Option<f64>,
    pub change: Option<f64>,
    pub volume: Option<f64>,
    pub open_interest: Option<f64>,
    pub implied_volatility: Option<f64>,
    pub in_the_money: Option<bool>,
    pub last_trade: Option<Timestamp>,
}

/// The underlying quote carried by the options payload.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct YahooOptionQuote {
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    pub price_time: Option<Timestamp>,
    pub currency: Option<String>,
    pub name: Option<String>,
}

/// One `/v7/finance/options` answer.
#[derive(Debug, Clone, PartialEq)]
pub struct YahooOptionChain {
    pub underlying: String,
    /// Every listed expiry, unix seconds, ascending.
    pub expirations: Vec<i64>,
    pub quote: YahooOptionQuote,
    /// The expiry of `calls` / `puts`; `None` when the payload carries no chain.
    pub expiration: Option<i64>,
    /// Ascending strike.
    pub calls: Vec<YahooOptionContract>,
    /// Ascending strike.
    pub puts: Vec<YahooOptionContract>,
    pub known_at: Timestamp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    option_chain: Option<Body>,
}

#[derive(Deserialize)]
struct Body {
    #[serde(default)]
    result: Option<Vec<WireResult>>,
    error: Option<WireError>,
}

#[derive(Deserialize)]
struct WireError {
    code: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireResult {
    underlying_symbol: Option<String>,
    #[serde(default)]
    expiration_dates: Vec<i64>,
    quote: Option<WireQuote>,
    #[serde(default)]
    options: Vec<WireOptions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireQuote {
    regular_market_price: Option<f64>,
    regular_market_previous_close: Option<f64>,
    regular_market_time: Option<i64>,
    currency: Option<String>,
    short_name: Option<String>,
    long_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireOptions {
    expiration_date: Option<i64>,
    #[serde(default)]
    calls: Vec<WireContract>,
    #[serde(default)]
    puts: Vec<WireContract>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireContract {
    contract_symbol: Option<String>,
    strike: Option<f64>,
    last_price: Option<f64>,
    change: Option<f64>,
    volume: Option<f64>,
    open_interest: Option<f64>,
    bid: Option<f64>,
    ask: Option<f64>,
    last_trade_date: Option<i64>,
    implied_volatility: Option<f64>,
    in_the_money: Option<bool>,
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

fn positive(v: Option<f64>) -> Option<f64> {
    finite(v).filter(|x| *x > 0.0)
}

/// Smallest implied volatility taken as a real quote (0.1 %); Yahoo writes `1e-5` when it has none.
pub const MIN_IMPLIED_VOL: f64 = 1e-3;

fn implied_vol(v: Option<f64>) -> Option<f64> {
    finite(v).filter(|x| *x >= MIN_IMPLIED_VOL)
}

fn non_negative(v: Option<f64>) -> Option<f64> {
    finite(v).filter(|x| *x >= 0.0)
}

fn contracts(rows: Vec<WireContract>) -> Result<Vec<YahooOptionContract>, ProviderError> {
    let mut out = Vec::with_capacity(rows.len());
    for c in rows {
        let (Some(symbol), Some(strike)) = (c.contract_symbol, positive(c.strike)) else {
            continue;
        };
        let last_trade = match c.last_trade_date {
            Some(t) if t > 0 => Some(
                Timestamp::from_second(t)
                    .map_err(|_| ProviderError::parse(PROVIDER, "bad lastTradeDate"))?,
            ),
            _ => None,
        };
        out.push(YahooOptionContract {
            contract_symbol: symbol,
            strike,
            bid: positive(c.bid),
            ask: positive(c.ask),
            last_price: non_negative(c.last_price),
            change: finite(c.change),
            volume: non_negative(c.volume),
            open_interest: non_negative(c.open_interest),
            implied_volatility: implied_vol(c.implied_volatility),
            in_the_money: c.in_the_money,
            last_trade,
        });
    }
    out.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    Ok(out)
}

/// Parses a `/v7/finance/options` payload.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body, an error object or an empty result
/// (Yahoo's answer for an unknown symbol).
pub fn parse_option_chain(
    body: &[u8],
    captured_at: Timestamp,
) -> Result<YahooOptionChain, ProviderError> {
    let env: Envelope = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "malformed options payload"))?;
    let body = env
        .option_chain
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing `optionChain` object"))?;
    if let Some(err) = body.error {
        let detail = err
            .description
            .or(err.code)
            .unwrap_or_else(|| "unknown yahoo options error".to_owned());
        let clipped: String = detail.chars().take(200).collect();
        return Err(ProviderError::parse(PROVIDER, clipped));
    }
    let result = body
        .result
        .unwrap_or_default()
        .into_iter()
        .next()
        .ok_or_else(|| ProviderError::parse(PROVIDER, "empty options result"))?;
    let quote = result
        .quote
        .map_or_else(YahooOptionQuote::default, |q| YahooOptionQuote {
            price: positive(q.regular_market_price),
            prev_close: positive(q.regular_market_previous_close),
            price_time: q
                .regular_market_time
                .and_then(|t| Timestamp::from_second(t).ok()),
            currency: q.currency,
            name: q.long_name.or(q.short_name),
        });
    let mut expirations: Vec<i64> = result
        .expiration_dates
        .into_iter()
        .filter(|t| *t > 0)
        .collect();
    expirations.sort_unstable();
    expirations.dedup();
    let (expiration, calls, puts) = match result.options.into_iter().next() {
        Some(o) => (
            o.expiration_date.filter(|t| *t > 0),
            contracts(o.calls)?,
            contracts(o.puts)?,
        ),
        None => (None, Vec::new(), Vec::new()),
    };
    Ok(YahooOptionChain {
        underlying: result.underlying_symbol.unwrap_or_default(),
        expirations,
        quote,
        expiration,
        calls,
        puts,
        known_at: captured_at,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn chain_parses_quote_expiries_and_contracts() {
        let body = br#"{"optionChain":{"result":[{"underlyingSymbol":"XYZ","expirationDates":[2000,1000],
            "quote":{"regularMarketPrice":101.5,"regularMarketPreviousClose":100.0,"regularMarketTime":900,"currency":"USD","shortName":"Xyz"},
            "options":[{"expirationDate":1000,
              "calls":[{"contractSymbol":"XYZC110","strike":110,"bid":0,"ask":1.2,"lastPrice":1.0,"impliedVolatility":0.31,"openInterest":50,"inTheMoney":false},
                       {"contractSymbol":"XYZC90","strike":90,"bid":11.5,"ask":12.0,"lastPrice":11.8,"volume":7,"impliedVolatility":0.0000100000000000001,"lastTradeDate":800,"inTheMoney":true}],
              "puts":[{"contractSymbol":"XYZP100","strike":100,"bid":2.0,"ask":2.2,"impliedVolatility":0.28}]}]}],"error":null}}"#;
        let chain = parse_option_chain(body, Timestamp::from_second(950).unwrap()).unwrap();
        assert_eq!(chain.underlying, "XYZ");
        assert_eq!(chain.expirations, vec![1000, 2000]);
        assert_eq!(chain.quote.price, Some(101.5));
        assert_eq!(chain.expiration, Some(1000));
        assert_eq!(chain.calls.len(), 2);
        assert_eq!(chain.calls[0].strike, 90.0);
        assert_eq!(chain.calls[0].implied_volatility, None);
        assert_eq!(chain.calls[0].volume, Some(7.0));
        assert_eq!(chain.calls[1].bid, None);
        assert_eq!(chain.calls[1].implied_volatility, Some(0.31));
        assert_eq!(chain.puts[0].ask, Some(2.2));
    }

    #[test]
    fn chain_refuses_errors_and_empty_results() {
        let t = Timestamp::from_second(1).unwrap();
        assert!(parse_option_chain(br#"{"optionChain":{"result":[],"error":null}}"#, t).is_err());
        assert!(parse_option_chain(
            br#"{"optionChain":{"result":null,"error":{"code":"Not Found","description":"No data"}}}"#,
            t
        )
        .is_err());
        assert!(parse_option_chain(b"<html>", t).is_err());
    }
}
