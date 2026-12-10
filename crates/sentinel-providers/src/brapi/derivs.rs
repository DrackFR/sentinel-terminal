//! brapi Pro v2 derivatives (PersonalBB `brapi_options`, `brapi_futopts`,
//! `brapi_futures`): B3 listed options on stocks and on futures, and B3 futures.
//!
//! * `GET /api/v2/options/expirations?underlying=` and `/futures/options/expirations`;
//! * `GET /api/v2/options/chain?underlying=&expirationDate=` (series with the closing
//!   book, volume and open interest of their own last session) and the futures twin;
//! * `GET /api/v2/options/analytics?…` (brapi's spot, rate, IV and greeks; equity
//!   options answer `model = unsupported` with null greeks, so the host computes them);
//! * `GET /api/v2/futures/term-structure?asset=` and `/futures/quote?symbols=` (≤ 20).
//!
//! A `0` bid/ask/price means "no quote" (never a zero price). Session stamps are unix
//! seconds at 00:00 São Paulo. Keyed (Bearer token, never logged).

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::official::jsonx::{doc, iso_date, num, px, session_date, text};

/// Provider id.
pub const BRAPI: &str = "brapi";
/// brapi v2 base URL.
pub const BRAPI_V2: &str = "https://brapi.dev/api/v2";
/// Most symbols per futures quote request.
pub const MAX_FUTURE_QUOTES: usize = 20;

/// Options on a stock / ETF / index, or options on a B3 future.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionFamily {
    Equity,
    Future,
}

impl OptionFamily {
    fn path(self) -> &'static str {
        match self {
            Self::Equity => "options",
            Self::Future => "futures/options",
        }
    }
}

/// One listed option series of a chain.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionSeries {
    pub symbol: String,
    /// `true` = call.
    pub call: bool,
    /// `american` / `european` / unknown.
    pub style: Option<String>,
    pub strike: f64,
    pub expiration: Option<Date>,
    /// The series' own last session.
    pub quote_date: Option<Date>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub reference: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub trades: Option<f64>,
    pub volume: Option<f64>,
    pub financial_volume: Option<f64>,
    pub open_interest: Option<f64>,
    pub oi_change: Option<f64>,
    pub change_pct: Option<f64>,
    /// Contract multiplier (futures options).
    pub multiplier: Option<f64>,
}

/// One expiry's chain.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionChain {
    pub underlying: String,
    pub expiration: Option<Date>,
    /// Last session with data.
    pub date: Option<Date>,
    pub series: Vec<OptionSeries>,
}

/// brapi's analytics of one series.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionGreeks {
    pub symbol: String,
    pub call: Option<bool>,
    pub strike: Option<f64>,
    pub model: Option<String>,
    pub underlying_price: Option<f64>,
    pub option_price: Option<f64>,
    pub risk_free: Option<f64>,
    pub t_years: Option<f64>,
    pub iv: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub theta: Option<f64>,
    pub vega: Option<f64>,
    pub open_interest: Option<f64>,
}

/// One expiry's analytics.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OptionAnalytics {
    pub date: Option<Date>,
    pub rows: Vec<OptionGreeks>,
}

impl OptionAnalytics {
    /// The underlying price most rows agree on (the first one given).
    #[must_use]
    pub fn underlying_price(&self) -> Option<f64> {
        self.rows.iter().find_map(|r| r.underlying_price)
    }

    /// brapi's risk-free rate (annual, decimal).
    #[must_use]
    pub fn risk_free(&self) -> Option<f64> {
        self.rows.iter().find_map(|r| r.risk_free)
    }

    /// The row of a series.
    #[must_use]
    pub fn of(&self, symbol: &str) -> Option<&OptionGreeks> {
        self.rows.iter().find(|r| r.symbol == symbol)
    }
}

/// One B3 future contract with its last session.
#[derive(Debug, Clone, PartialEq)]
pub struct FutureContract {
    pub symbol: String,
    pub asset: Option<String>,
    pub description: Option<String>,
    pub segment: Option<String>,
    /// `price` or `rate` (DI1, DDI…).
    pub quotation: Option<String>,
    pub expiration: Option<Date>,
    pub last_trade: Option<Date>,
    pub multiplier: Option<f64>,
    pub currency: Option<String>,
    pub session: Option<Date>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub settlement: Option<f64>,
    pub settlement_rate: Option<f64>,
    pub reference: Option<f64>,
    pub change_pct: Option<f64>,
    pub trades: Option<f64>,
    pub volume: Option<f64>,
    pub financial_volume: Option<f64>,
    pub open_interest: Option<f64>,
}

fn side_of(v: &Value) -> Option<bool> {
    match text(v.get("side").or_else(|| v.get("optionType")))?
        .to_ascii_lowercase()
        .as_str()
    {
        "call" => Some(true),
        "put" => Some(false),
        _ => None,
    }
}

fn series(v: &Value) -> Option<OptionSeries> {
    let symbol = text(v.get("symbol"))?.to_ascii_uppercase();
    Some(OptionSeries {
        call: side_of(v)?,
        strike: num(v.get("strike")).filter(|k| *k > 0.0)?,
        style: text(v.get("optionStyle")),
        expiration: iso_date(v.get("expirationDate")),
        quote_date: session_date(v.get("date")),
        open: px(v.get("open")),
        high: px(v.get("high")),
        low: px(v.get("low")),
        close: px(v.get("close")),
        reference: px(v.get("referencePrice")),
        bid: px(v.get("bid")),
        ask: px(v.get("ask")),
        trades: num(v.get("trades")),
        volume: num(v.get("volume")),
        financial_volume: num(v.get("financialVolume")),
        open_interest: num(v.get("openInterest")),
        oi_change: num(v.get("openInterestChange")),
        change_pct: num(v.get("oscillationPct")),
        multiplier: num(v.get("contractMultiplier")),
        symbol,
    })
}

/// Parses `…/expirations`.
///
/// # Errors
/// [`ProviderError::Parse`] when the body is not the expected JSON.
pub fn parse_expirations(body: &[u8]) -> Result<Vec<Date>, ProviderError> {
    let d = doc(body, BRAPI)?;
    let list = d
        .get("expirations")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(BRAPI, "no expirations"))?;
    let mut out: Vec<Date> = list.iter().filter_map(|v| iso_date(Some(v))).collect();
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Parses `…/chain`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_chain(body: &[u8]) -> Result<OptionChain, ProviderError> {
    let d = doc(body, BRAPI)?;
    let list = d
        .get("series")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(BRAPI, "no series"))?;
    Ok(OptionChain {
        underlying: text(d.get("underlying")).unwrap_or_default(),
        expiration: iso_date(d.get("expirationDate")),
        date: iso_date(d.get("date")),
        series: list.iter().filter_map(series).collect(),
    })
}

/// Parses `…/analytics`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_analytics(body: &[u8]) -> Result<OptionAnalytics, ProviderError> {
    let d = doc(body, BRAPI)?;
    let list = d
        .get("analytics")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(BRAPI, "no analytics"))?;
    Ok(OptionAnalytics {
        date: iso_date(d.get("date")),
        rows: list
            .iter()
            .filter_map(|a| {
                Some(OptionGreeks {
                    symbol: text(a.get("symbol"))?.to_ascii_uppercase(),
                    call: side_of(a),
                    strike: num(a.get("strike")),
                    model: text(a.get("model")),
                    underlying_price: px(a.get("underlyingPrice")),
                    option_price: px(a.get("optionPrice")),
                    risk_free: num(a.get("riskFreeRate")),
                    t_years: num(a.get("timeToExpirationYears")),
                    iv: num(a.get("impliedVolatility")).filter(|x| *x > 0.0),
                    delta: num(a.get("delta")),
                    gamma: num(a.get("gamma")),
                    theta: num(a.get("theta")),
                    vega: num(a.get("vega")),
                    open_interest: num(a.get("openInterest")),
                })
            })
            .collect(),
    })
}

fn future(v: &Value) -> Option<FutureContract> {
    Some(FutureContract {
        symbol: text(v.get("symbol"))?.to_ascii_uppercase(),
        asset: text(v.get("underlyingAsset")),
        description: text(v.get("assetDescription")),
        segment: text(v.get("segment")),
        quotation: text(v.get("quotationType")),
        expiration: iso_date(v.get("expirationDate")),
        last_trade: iso_date(v.get("lastTradeDate")),
        multiplier: num(v.get("contractMultiplier")),
        currency: text(v.get("tradingCurrency")),
        session: session_date(v.get("date")),
        open: px(v.get("open")),
        high: px(v.get("high")),
        low: px(v.get("low")),
        close: px(v.get("close")),
        settlement: px(v.get("settlement")),
        settlement_rate: num(v.get("settlementRate")),
        reference: px(v.get("referencePrice")),
        change_pct: num(v.get("oscillationPct")),
        trades: num(v.get("trades")),
        volume: num(v.get("volume")),
        financial_volume: num(v.get("financialVolume")),
        open_interest: num(v.get("openInterest")),
    })
}

/// Parses `/futures/term-structure` (`contracts`) or `/futures/quote` (`quotes`).
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_futures(body: &[u8]) -> Result<Vec<FutureContract>, ProviderError> {
    let d = doc(body, BRAPI)?;
    let list = d
        .get("contracts")
        .or_else(|| d.get("quotes"))
        .or_else(|| d.get("futures"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(BRAPI, "no contracts"))?;
    let mut out: Vec<FutureContract> = list.iter().filter_map(future).collect();
    out.sort_by(|a, b| a.expiration.cmp(&b.expiration));
    Ok(out)
}

/// A root or underlying: 1–12 of `A-Z 0-9`.
#[must_use]
pub fn is_b3_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 12 && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The brapi v2 derivatives client.
#[derive(Clone)]
pub struct BrapiDerivs {
    gateway: Arc<HttpGateway>,
    token: SecretString,
    base: String,
}

impl std::fmt::Debug for BrapiDerivs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrapiDerivs")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl BrapiDerivs {
    /// Client over `gateway` (the registry's brapi limiter); `base` is [`BRAPI_V2`].
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, token: SecretString, base: &str) -> Self {
        Self {
            gateway,
            token,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<u8>, ProviderError> {
        let mut req = GatewayRequest::new(BRAPI, &format!("{}/{path}", self.base))?
            .with_auth(Auth::Bearer(self.token.clone()))
            .with_idempotent(true);
        for (k, v) in query {
            req = req.with_query(k, *v);
        }
        Ok(self.gateway.get(&req).await?.body)
    }

    fn checked(code: &str) -> Result<String, ProviderError> {
        let c = code.trim().to_ascii_uppercase();
        if is_b3_code(&c) {
            Ok(c)
        } else {
            Err(ProviderError::parse(BRAPI, "bad underlying"))
        }
    }

    /// Future expiries of an underlying, ascending.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn expirations(
        &self,
        family: OptionFamily,
        underlying: &str,
    ) -> Result<Vec<Date>, ProviderError> {
        let u = Self::checked(underlying)?;
        let body = self
            .get(
                &format!("{}/expirations", family.path()),
                &[("underlying", &u)],
            )
            .await?;
        parse_expirations(&body)
    }

    /// One expiry's chain.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn chain(
        &self,
        family: OptionFamily,
        underlying: &str,
        expiration: Date,
    ) -> Result<OptionChain, ProviderError> {
        let u = Self::checked(underlying)?;
        let e = expiration.to_string();
        let body = self
            .get(
                &format!("{}/chain", family.path()),
                &[("underlying", &u), ("expirationDate", &e)],
            )
            .await?;
        parse_chain(&body)
    }

    /// One expiry's analytics.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn analytics(
        &self,
        family: OptionFamily,
        underlying: &str,
        expiration: Date,
    ) -> Result<OptionAnalytics, ProviderError> {
        let u = Self::checked(underlying)?;
        let e = expiration.to_string();
        let body = self
            .get(
                &format!("{}/analytics", family.path()),
                &[("underlying", &u), ("expirationDate", &e)],
            )
            .await?;
        parse_analytics(&body)
    }

    /// Every listed contract of a futures root (term structure), by expiry.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn term_structure(&self, asset: &str) -> Result<Vec<FutureContract>, ProviderError> {
        let a = Self::checked(asset)?;
        let body = self
            .get("futures/term-structure", &[("asset", &a)])
            .await?;
        parse_futures(&body)
    }

    /// Quotes of up to [`MAX_FUTURE_QUOTES`] contracts.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn future_quotes(
        &self,
        symbols: &[String],
    ) -> Result<Vec<FutureContract>, ProviderError> {
        let list: Vec<String> = symbols
            .iter()
            .take(MAX_FUTURE_QUOTES)
            .map(|s| Self::checked(s))
            .collect::<Result<_, _>>()?;
        if list.is_empty() {
            return Ok(Vec::new());
        }
        let body = self
            .get("futures/quote", &[("symbols", &list.join(","))])
            .await?;
        parse_futures(&body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    // Synthetic payloads in brapi's v2 shape (never a vendor capture).
    const CHAIN: &str = r#"{"underlying":"ABCD4","expirationDate":"2027-01-15","date":"2026-12-08",
      "series":[
        {"symbol":"ABCDA400","side":"call","optionStyle":"american","strike":40,"expirationDate":"2027-01-15",
         "date":1796612400,"close":1.25,"bid":1.2,"ask":0,"volume":1000,"openInterest":5000,"trades":3},
        {"symbol":"ABCDM400","optionType":"put","strike":40,"contractMultiplier":450,"close":0,"bid":0.5,"ask":0.6},
        {"symbol":"BAD","side":"x","strike":40},
        {"symbol":"NOSTRIKE","side":"call","strike":0}]}"#;

    #[test]
    fn chains_map_zero_quotes_to_gaps_and_both_side_fields() {
        let c = parse_chain(CHAIN.as_bytes()).unwrap();
        assert_eq!(c.series.len(), 2);
        let call = &c.series[0];
        assert!(call.call);
        assert_eq!(call.ask, None);
        assert_eq!(call.bid, Some(1.2));
        // 1796612400 = 2026-12-07 00:00 in São Paulo.
        assert_eq!(call.quote_date.unwrap().to_string(), "2026-12-07");
        let put = &c.series[1];
        assert!(!put.call);
        assert_eq!(put.close, None);
        assert_eq!(put.multiplier, Some(450.0));
    }

    #[test]
    fn analytics_futures_and_expirations_parse() {
        let a = parse_analytics(
            br#"{"date":"2026-12-09","analytics":[{"symbol":"X1","optionType":"put","strike":64,
            "underlyingPrice":68.46,"riskFreeRate":0.1375,"impliedVolatility":0.13,"gamma":0.038,"model":"crr"},
            {"symbol":"X2","side":"call","underlyingPrice":68.46,"impliedVolatility":null,"model":"unsupported"}]}"#,
        )
        .unwrap();
        assert_eq!(a.underlying_price(), Some(68.46));
        assert_eq!(a.risk_free(), Some(0.1375));
        assert_eq!(a.of("X2").unwrap().iv, None);
        let f = parse_futures(
            br#"{"contracts":[{"symbol":"DOLG27","expirationDate":"2027-02-01","settlement":5720,"close":0},
            {"symbol":"DOLF27","expirationDate":"2027-01-04","settlement":5713.8,"volume":207940}]}"#,
        )
        .unwrap();
        assert_eq!(f[0].symbol, "DOLF27");
        assert_eq!(f[1].close, None);
        let e = parse_expirations(br#"{"expirations":["2027-01-15","2026-12-11","2026-12-11"]}"#)
            .unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].to_string(), "2026-12-11");
        assert!(parse_chain(b"{}").is_err());
    }
}
