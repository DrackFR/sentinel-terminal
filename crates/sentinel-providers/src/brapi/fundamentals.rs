//! brapi Pro quote modules (`SETOR`; PersonalBB `brapi_pro.fundamentals` + `comps.metrics`):
//! `GET /api/quote/{t1,t2,…}?modules=summaryProfile,defaultKeyStatistics,financialData,balanceSheetHistory,incomeStatementHistory`
//! (≤ 20 tickers per call, Bearer token never logged), reduced to the valuation multiples
//! of one company. A provided value wins; otherwise the multiple is computed from the
//! inputs (P/E = market cap / net income, P/VP = market cap / equity, EV = market cap +
//! net debt, EV/EBITDA only for a positive EBITDA, ROE = net income / equity).
//! Non-positive valuation multiples are dropped (`None`).

use std::sync::Arc;

use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::brapi::derivs::BRAPI;
use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::official::jsonx::{doc, num, text};

/// brapi v1 base URL.
pub const BRAPI_V1: &str = "https://brapi.dev/api";
/// Most tickers per request.
pub const MAX_PER_REQUEST: usize = 20;
const MODULES: &str =
    "summaryProfile,defaultKeyStatistics,financialData,balanceSheetHistory,incomeStatementHistory";

/// One company's multiples.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Multiples {
    pub ticker: String,
    pub name: Option<String>,
    pub price: Option<f64>,
    pub market_cap: Option<f64>,
    pub ev: Option<f64>,
    pub pe: Option<f64>,
    pub pvp: Option<f64>,
    pub ev_ebitda: Option<f64>,
    /// Dividend yield, percent.
    pub dy: Option<f64>,
    /// Return on equity, percent.
    pub roe: Option<f64>,
    /// Net margin, percent.
    pub net_margin: Option<f64>,
    pub net_debt_ebitda: Option<f64>,
}

fn div(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) if b != 0.0 => Some(a / b),
        _ => None,
    }
}

/// The latest statement of a history module (consolidated preferred on ties).
fn latest(v: Option<&Value>) -> Option<&Value> {
    let arr = v.and_then(|v| {
        v.as_array().or_else(|| {
            v.as_object()
                .and_then(|o| o.iter().find_map(|(_, x)| x.as_array()))
        })
    })?;
    arr.iter()
        .filter(|r| text(r.get("endDate")).is_some())
        .max_by_key(|r| {
            (
                text(r.get("endDate")).map(|d| d.chars().take(10).collect::<String>()),
                r.get("consolidationType").and_then(|c| c.as_str()) == Some("consolidated"),
            )
        })
}

/// The multiples of one `results[]` entry.
#[must_use]
pub fn multiples(r: &Value) -> Option<Multiples> {
    let ticker = text(r.get("symbol"))?.to_ascii_uppercase();
    let ks = r.get("defaultKeyStatistics");
    let fd = r.get("financialData");
    let inc = latest(r.get("incomeStatementHistory"));
    let bal = latest(r.get("balanceSheetHistory"));
    let g = |o: Option<&Value>, k: &str| num(o.and_then(|o| o.get(k)));
    let first = |xs: &[Option<f64>]| xs.iter().copied().flatten().next();
    let revenue = first(&[g(fd, "totalRevenue"), g(inc, "totalRevenue")]);
    let ebitda = first(&[g(fd, "ebitda"), g(inc, "cleanEbitda")]);
    let net_income = first(&[g(ks, "netIncomeToCommon"), g(inc, "netIncome")]);
    let equity = first(&[
        g(bal, "shareholdersEquity"),
        g(bal, "totalStockholderEquity"),
    ]);
    let net_debt = g(fd, "netDebt").or_else(|| match (g(fd, "totalDebt"), g(fd, "totalCash")) {
        (Some(d), Some(c)) => Some(d - c),
        _ => None,
    });
    let price = first(&[num(r.get("regularMarketPrice")), g(fd, "currentPrice")]);
    let market_cap = first(&[num(r.get("marketCap")), g(ks, "marketCap")])
        .or_else(|| price.zip(g(ks, "sharesOutstanding")).map(|(p, s)| p * s));
    let ev = g(ks, "enterpriseValue").or_else(|| market_cap.zip(net_debt).map(|(m, n)| m + n));
    let positive = |x: Option<f64>| x.filter(|v| *v > 0.0);
    let pe = positive(
        first(&[num(r.get("priceEarnings")), g(ks, "trailingPE")])
            .or_else(|| div(market_cap, net_income)),
    );
    let pvp = positive(g(ks, "priceToBook").or_else(|| div(market_cap, equity)));
    let ev_ebitda = positive(
        first(&[g(ks, "enterpriseToEbitda"), g(fd, "enterpriseToEbitda")])
            .or_else(|| div(ev, ebitda.filter(|e| *e > 0.0))),
    );
    let roe = g(fd, "returnOnEquity")
        .or_else(|| div(net_income, equity.filter(|e| *e > 0.0)))
        .map(|x| 100.0 * x);
    let net_margin = first(&[g(fd, "profitMargins"), g(ks, "profitMargins")])
        .or_else(|| div(net_income, revenue))
        .map(|x| 100.0 * x);
    Some(Multiples {
        ticker,
        name: text(r.get("longName")).or_else(|| text(r.get("shortName"))),
        price,
        market_cap,
        ev,
        pe,
        pvp,
        ev_ebitda,
        dy: positive(first(&[g(ks, "dividendYield"), g(ks, "yield")])),
        roe,
        net_margin,
        net_debt_ebitda: div(net_debt, ebitda.filter(|e| *e > 0.0)),
    })
}

/// Parses a quote answer.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_quotes(body: &[u8]) -> Result<Vec<Multiples>, ProviderError> {
    let d = doc(body, BRAPI)?;
    let results = d
        .get("results")
        .and_then(|r| r.as_array())
        .ok_or_else(|| ProviderError::parse(BRAPI, "no results"))?;
    Ok(results.iter().filter_map(multiples).collect())
}

/// The client.
pub struct BrapiFundamentals {
    gateway: Arc<HttpGateway>,
    token: SecretString,
    base: String,
}

impl std::fmt::Debug for BrapiFundamentals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrapiFundamentals")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl BrapiFundamentals {
    /// Client over `gateway`; `base` is [`BRAPI_V1`].
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, token: SecretString, base: &str) -> Self {
        Self {
            gateway,
            token,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The multiples of `tickers` (B3 codes), in batches of [`MAX_PER_REQUEST`]. A batch
    /// brapi answers 404 (no quote for any of them) is skipped.
    ///
    /// # Errors
    /// Gateway or parse errors of any other batch.
    pub async fn multiples(&self, tickers: &[String]) -> Result<Vec<Multiples>, ProviderError> {
        let mut out = Vec::new();
        for batch in tickers.chunks(MAX_PER_REQUEST) {
            let codes: Vec<String> = batch
                .iter()
                .map(|t| t.trim().to_ascii_uppercase())
                .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric()))
                .collect();
            if codes.is_empty() {
                continue;
            }
            let req =
                GatewayRequest::new(BRAPI, &format!("{}/quote/{}", self.base, codes.join(",")))?
                    .with_auth(Auth::Bearer(self.token.clone()))
                    .with_query("modules", MODULES)
                    .with_idempotent(true);
            match self.gateway.get(&req).await {
                Ok(resp) => out.extend(parse_quotes(&resp.body)?),
                Err(ProviderError::Status { status: 404, .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn provided_values_win_and_the_rest_is_computed() {
        let q = parse_quotes(
            br#"{"results":[{"symbol":"AAAA3","longName":"Alfa","regularMarketPrice":10,"marketCap":1000,
            "defaultKeyStatistics":{"priceToBook":2.0,"dividendYield":5.5},
            "financialData":{"ebitda":100,"totalDebt":300,"totalCash":100,"returnOnEquity":0.2},
            "incomeStatementHistory":[{"endDate":"2024-12-31","netIncome":50},{"endDate":"2025-12-31","netIncome":100}],
            "balanceSheetHistory":[{"endDate":"2025-12-31","shareholdersEquity":500}]}]}"#,
        )
        .unwrap();
        let m = &q[0];
        assert_eq!(m.pe, Some(10.0)); // 1000 / 100 (latest year)
        assert_eq!(m.pvp, Some(2.0)); // provided
        assert_eq!(m.ev, Some(1200.0));
        assert_eq!(m.ev_ebitda, Some(12.0));
        assert_eq!(m.roe, Some(20.0));
        assert_eq!(m.dy, Some(5.5));
        assert_eq!(m.net_debt_ebitda, Some(2.0));
    }
}
