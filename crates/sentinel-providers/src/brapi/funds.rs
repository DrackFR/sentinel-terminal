//! brapi Pro v2 funds and FIIs (PersonalBB `brapi_fii`, `brapi_funds`, `brapi_funds2`):
//! the endpoints behind `FII`, `FIIS`, `FUND`, `FUNDS`, `FSCR`, `FCOMP`, `ICOMP` and
//! `CROWD` (parity batch L).
//!
//! * `/fii/list`, `/fii/indicators`, `/fii/dividends`, `/fii/indicators/history`,
//!   `/fii/properties` — FII ratios are fractions (0.0896 = 8.96 %);
//! * `/funds/list`, `/funds/indicators`, `/funds/dividends`, `/funds/nav/history` —
//!   percentages in percent points (`dividendYieldMonthly` 1.04 = 1.04 %);
//! * `/funds/holdings`, `/funds/crowding`, `/funds/crowding/history`,
//!   `/indexes/composition`, `/funds/screener` — keys ending in `Percent` are percent
//!   points; the screener's metrics are fractions.
//!
//! The client only knows this closed endpoint list; the extraction helpers turn a list of
//! JSON objects into a column table by a declarative column spec, converting percent
//! points to fractions where the spec says so. Missing values stay gaps (never zero).
//! Keyed (Bearer token, never logged).

use std::sync::Arc;

use sentinel_core::funds_wire::{FundsColumnDto, FundsTableDto};
/// The JSON value type of the parsed bodies.
pub use sonic_rs::Value;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};

/// Provider id.
pub const BRAPI: &str = "brapi";
/// brapi v2 base URL.
pub const BRAPI_V2: &str = "https://brapi.dev/api/v2";
/// Most pages of one paginated list (1,000 rows each).
pub const MAX_PAGES: u32 = 8;

/// The endpoints this client calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FundsEndpoint {
    FiiList,
    FiiIndicators,
    FiiDividends,
    FiiIndicatorsHistory,
    FiiProperties,
    FundsList,
    FundsIndicators,
    FundsDividends,
    FundsNavHistory,
    FundsHoldings,
    FundsCrowding,
    FundsCrowdingHistory,
    IndexComposition,
    FundsScreener,
    /// Tesouro Direto titles (batch S `TD`).
    TreasuryList,
    /// Tesouro Direto daily rates and PUs.
    TreasuryHistory,
}

impl FundsEndpoint {
    /// Path under the v2 base.
    #[must_use]
    pub fn path(self) -> &'static str {
        match self {
            Self::FiiList => "fii/list",
            Self::FiiIndicators => "fii/indicators",
            Self::FiiDividends => "fii/dividends",
            Self::FiiIndicatorsHistory => "fii/indicators/history",
            Self::FiiProperties => "fii/properties",
            Self::FundsList => "funds/list",
            Self::FundsIndicators => "funds/indicators",
            Self::FundsDividends => "funds/dividends",
            Self::FundsNavHistory => "funds/nav/history",
            Self::FundsHoldings => "funds/holdings",
            Self::FundsCrowding => "funds/crowding",
            Self::FundsCrowdingHistory => "funds/crowding/history",
            Self::IndexComposition => "indexes/composition",
            Self::FundsScreener => "funds/screener",
            Self::TreasuryList => "treasury/list",
            Self::TreasuryHistory => "treasury/indicators/history",
        }
    }
}

/// The brapi v2 funds client.
#[derive(Clone)]
pub struct BrapiFunds {
    gateway: Arc<HttpGateway>,
    token: SecretString,
    base: String,
}

impl std::fmt::Debug for BrapiFunds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrapiFunds")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl BrapiFunds {
    /// A client over `gateway` (the registry's brapi limiter) with a token.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, token: SecretString, base: &str) -> Self {
        Self {
            gateway,
            token,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// `GET` one endpoint; the raw body.
    ///
    /// # Errors
    /// Transport / status errors of the gateway.
    pub async fn get(
        &self,
        endpoint: FundsEndpoint,
        query: &[(&str, String)],
    ) -> Result<Vec<u8>, ProviderError> {
        let mut req = GatewayRequest::new(BRAPI, &format!("{}/{}", self.base, endpoint.path()))?
            .with_auth(Auth::Bearer(self.token.clone()))
            .with_idempotent(true);
        for (k, v) in query {
            req = req.with_query(k, v.clone());
        }
        Ok(self.gateway.get(&req).await?.body)
    }

    /// Every page of a paginated list (`limit` = 1,000, at most [`MAX_PAGES`]); one body
    /// per page.
    ///
    /// # Errors
    /// The first failing page's error, or [`ProviderError::Parse`].
    pub async fn pages(
        &self,
        endpoint: FundsEndpoint,
        query: &[(&str, String)],
    ) -> Result<Vec<Vec<u8>>, ProviderError> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let mut q = query.to_vec();
            q.push(("limit", "1000".to_owned()));
            q.push(("page", page.to_string()));
            let body = self.get(endpoint, &q).await?;
            let more = parse(&body)?
                .get("pagination")
                .and_then(|p| p.get("hasNextPage"))
                .and_then(JsonValueTrait::as_bool)
                .unwrap_or(false);
            out.push(body);
            if !more {
                break;
            }
        }
        Ok(out)
    }
}

/// Parses a JSON body.
///
/// # Errors
/// [`ProviderError::Parse`] for malformed JSON.
pub fn parse(body: &[u8]) -> Result<Value, ProviderError> {
    sonic_rs::from_slice(body).map_err(|_| ProviderError::parse(BRAPI, "malformed JSON"))
}

/// The value at a dotted path (`summary.vacancyRate`).
#[must_use]
pub fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = cur.get(part)?;
    }
    (!cur.is_null()).then_some(cur)
}

/// The array at a dotted path (empty when absent).
#[must_use]
pub fn list<'a>(v: &'a Value, path: &str) -> Vec<&'a Value> {
    at(v, path)
        .and_then(|a| a.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

/// A finite number from a JSON number or a numeric string (never a bool).
#[must_use]
pub fn num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    if v.is_boolean() {
        return None;
    }
    let n = match v.as_str() {
        Some(s) => s.trim().parse::<f64>().ok(),
        None => v.as_f64(),
    }?;
    n.is_finite().then_some(n)
}

/// A trimmed, control-free, non-empty text of at most 512 characters.
#[must_use]
pub fn text(v: Option<&Value>) -> Option<String> {
    let v = v?;
    let s = match v.as_str() {
        Some(s) => s.to_owned(),
        None if v.is_number() => num(Some(v))?.to_string(),
        None => return None,
    };
    let s: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect::<String>()
        .trim()
        .to_owned();
    (!s.is_empty()).then_some(s)
}

/// A JSON boolean.
#[must_use]
pub fn boolean(v: Option<&Value>) -> Option<bool> {
    v?.as_bool()
}

/// `YYYY-MM-DD…` → `YYYY-MM-DD`.
#[must_use]
pub fn day(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    let d = s.get(..10)?;
    d.parse::<jiff::civil::Date>().ok().map(|_| d.to_owned())
}

/// How a spec column reads its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A number as given.
    Num,
    /// Percent points → fraction (÷ 100).
    Points,
    /// A text.
    Text,
    /// An ISO day (`YYYY-MM-DD`).
    Day,
}

/// One column of a table spec: output name, dotted source path, kind.
#[derive(Debug, Clone, Copy)]
pub struct Col(pub &'static str, pub &'static str, pub Kind);

/// A table of `items` by a column spec.
#[must_use]
pub fn table(name: &str, items: &[&Value], spec: &[Col]) -> FundsTableDto {
    FundsTableDto {
        name: name.to_owned(),
        columns: spec.iter().map(|c| column(items, *c)).collect(),
    }
}

/// One spec column over `items`.
#[must_use]
pub fn column(items: &[&Value], Col(name, path, kind): Col) -> FundsColumnDto {
    match kind {
        Kind::Num => FundsColumnDto::num(name, items.iter().map(|v| num(at(v, path))).collect()),
        Kind::Points => FundsColumnDto::num(
            name,
            items
                .iter()
                .map(|v| num(at(v, path)).map(|x| x / 100.0))
                .collect(),
        ),
        Kind::Text => FundsColumnDto::text(name, items.iter().map(|v| text(at(v, path))).collect()),
        Kind::Day => FundsColumnDto::text(name, items.iter().map(|v| day(at(v, path))).collect()),
    }
}

/// A B3 fund or share code (`HGLG11`, `XPCA11`, `PETR4`, `BOVA11`).
#[must_use]
pub fn is_b3_code(code: &str) -> bool {
    let b = code.as_bytes();
    (5..=7).contains(&b.len())
        && b[..4].iter().all(u8::is_ascii_alphanumeric)
        && b[4..].iter().all(u8::is_ascii_digit)
}

/// The 14 digits of a CNPJ written with or without punctuation.
#[must_use]
pub fn cnpj_digits(text: &str) -> Option<String> {
    if !text
        .bytes()
        .all(|b| b.is_ascii_digit() || b"./-".contains(&b))
    {
        return None;
    }
    let d: String = text.chars().filter(char::is_ascii_digit).collect();
    (d.len() == 14).then_some(d)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn specs_read_paths_points_days_and_gaps() {
        let doc = parse(
            br#"{"funds":[{"symbol":"AAAA11","price":10.5,"dy":"1.25","when":"2026-11-30T03:00:00Z","s":{"v":0.02},"name":"  A\u0001B "},
                          {"symbol":null,"price":true,"dy":null,"when":"bad"}]}"#,
        )
        .unwrap();
        let items = list(&doc, "funds");
        let t = table(
            "x",
            &items,
            &[
                Col("symbol", "symbol", Kind::Text),
                Col("price", "price", Kind::Num),
                Col("dy", "dy", Kind::Points),
                Col("when", "when", Kind::Day),
                Col("vac", "s.v", Kind::Num),
                Col("name", "name", Kind::Text),
            ],
        );
        assert_eq!(t.rows(), 2);
        assert_eq!(t.column("symbol").unwrap().text_at(0), Some("AAAA11"));
        assert_eq!(t.column("symbol").unwrap().text_at(1), None);
        assert_eq!(
            t.column("price").unwrap().num_at(1),
            None,
            "a bool is no number"
        );
        assert!((t.column("dy").unwrap().num_at(0).unwrap() - 0.0125).abs() < 1e-12);
        assert_eq!(t.column("when").unwrap().text_at(0), Some("2026-11-30"));
        assert_eq!(t.column("when").unwrap().text_at(1), None);
        assert_eq!(t.column("vac").unwrap().num_at(0), Some(0.02));
        assert_eq!(t.column("name").unwrap().text_at(0), Some("AB"));
    }

    #[test]
    fn codes_and_cnpjs() {
        assert!(is_b3_code("HGLG11") && is_b3_code("PETR4") && !is_b3_code("HGLG"));
        assert!(!is_b3_code("HG;G11"));
        assert_eq!(
            cnpj_digits("10.406.511/0001-61").as_deref(),
            Some("10406511000161")
        );
        assert_eq!(cnpj_digits("1040651100016"), None);
        assert_eq!(cnpj_digits("ABC"), None);
    }
}
