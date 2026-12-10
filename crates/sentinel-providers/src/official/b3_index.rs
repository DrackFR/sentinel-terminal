//! B3 index "carteira do dia" (theoretical portfolio of the day, PersonalBB `members.py`):
//! the official, keyless endpoint behind B3's index pages,
//! `indexProxy/indexCall/GetPortfolioDay/<base64 JSON>`. With `segment = "2"` each row
//! carries B3's sector classification, so one call gives ticker, name, share type,
//! theoretical quantity, weight (% of the portfolio, B3's own figure) and sector.
//!
//! Numbers are pt-BR (`4.043.349.180`, `2,559`); the header date is `dd/mm/yy`. Weights
//! leave this module as fractions. Pages of 120 rows, at most [`MAX_PAGES`].

use std::sync::Arc;

use base64::Engine;
use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id (official B3 data).
pub const B3_INDEX: &str = "b3";
/// Endpoint base.
pub const B3_PORTFOLIO_DAY: &str =
    "https://sistemaswebb3-listados.b3.com.br/indexProxy/indexCall/GetPortfolioDay/";
/// Rows per page.
pub const PAGE: u32 = 120;
/// Most pages read.
pub const MAX_PAGES: u32 = 10;

/// Index codes the endpoint answers (verified by PersonalBB, 2026-10-28) → name.
pub const B3_INDEXES: [(&str, &str); 24] = [
    ("IBOV", "Ibovespa"),
    ("IBXX", "IBrX 100"),
    ("IBXL", "IBrX 50"),
    ("IBRA", "IBrA"),
    ("SMLL", "Small Cap"),
    ("MLCX", "MidLarge Cap"),
    ("IDIV", "Dividendos"),
    ("IVBX", "Valor IVBX-2"),
    ("IGCX", "Governança Corporativa"),
    ("IGCT", "Governança Corporativa Trade"),
    ("IGNM", "Governança Novo Mercado"),
    ("ITAG", "Tag Along"),
    ("ICO2", "Carbono Eficiente"),
    ("ISEE", "Sustentabilidade Empresarial"),
    ("IFNC", "Financeiro"),
    ("IMAT", "Materiais Básicos"),
    ("INDX", "Industrial"),
    ("ICON", "Consumo"),
    ("IEEX", "Energia Elétrica"),
    ("UTIL", "Utilidade Pública"),
    ("IMOB", "Imobiliário"),
    ("IFIX", "Fundos Imobiliários"),
    ("AGFS", "Agronegócio"),
    ("BDRX", "BDRs"),
];

/// Common spellings → code.
const ALIASES: [(&str, &str); 13] = [
    ("IBOVESPA", "IBOV"),
    ("IBRX", "IBXX"),
    ("IBRX100", "IBXX"),
    ("IBX100", "IBXX"),
    ("IBRX50", "IBXL"),
    ("IBX50", "IBXL"),
    ("SMALL", "SMLL"),
    ("SMALLCAP", "SMLL"),
    ("ISE", "ISEE"),
    ("IEE", "IEEX"),
    ("IGC", "IGCX"),
    ("IAGRO", "AGFS"),
    ("BOVA", "IBOV"),
];

/// The index code of a user spelling, or `None`.
#[must_use]
pub fn index_code(text: &str) -> Option<&'static str> {
    let c: String = text
        .trim()
        .trim_start_matches('^')
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '.'))
        .collect::<String>()
        .to_ascii_uppercase();
    let c = ALIASES
        .iter()
        .find(|(a, _)| *a == c)
        .map_or(c.as_str(), |(_, to)| to)
        .to_owned();
    B3_INDEXES.iter().find(|(k, _)| *k == c).map(|(k, _)| *k)
}

/// The name of an index code.
#[must_use]
pub fn index_name(code: &str) -> Option<&'static str> {
    B3_INDEXES.iter().find(|(k, _)| *k == code).map(|(_, n)| *n)
}

/// One member of the portfolio of the day.
#[derive(Debug, Clone, PartialEq)]
pub struct B3Member {
    pub ticker: String,
    pub name: Option<String>,
    /// Share type (`ON NM`, `PN N1`, …).
    pub share_type: Option<String>,
    /// B3 sector / subsector.
    pub sector: Option<String>,
    /// Weight as a fraction of the portfolio.
    pub weight: Option<f64>,
    /// Theoretical quantity.
    pub quantity: Option<f64>,
}

/// The portfolio of the day.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct B3Portfolio {
    pub date: Option<Date>,
    pub reductor: Option<f64>,
    pub total_quantity: Option<f64>,
    pub members: Vec<B3Member>,
}

/// A pt-BR number (`4.043.349.180` → 4043349180, `2,559` → 2.559).
#[must_use]
pub fn br_num(s: Option<&str>) -> Option<f64> {
    let s = s?.trim();
    if s.is_empty() {
        return None;
    }
    s.replace('.', "")
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}

fn br_date(s: Option<&str>) -> Option<Date> {
    let s = s?.trim();
    let mut it = s.split('/');
    let d: i8 = it.next()?.parse().ok()?;
    let m: i8 = it.next()?.parse().ok()?;
    let y: i16 = it.next()?.parse().ok()?;
    let y = if y < 100 { 2000 + y } else { y };
    Date::new(y, m, d).ok()
}

fn clean(s: Option<&str>) -> Option<String> {
    let s: String = s?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(256)
        .collect();
    (!s.is_empty()).then_some(s)
}

/// The URL of one page.
#[must_use]
pub fn page_url(base: &str, code: &str, page: u32) -> String {
    let q = format!(
        r#"{{"language":"pt-br","pageNumber":{page},"pageSize":{PAGE},"index":"{code}","segment":"2"}}"#
    );
    format!(
        "{base}{}",
        base64::engine::general_purpose::STANDARD.encode(q.as_bytes())
    )
}

/// Parses one page: the portfolio (header + this page's rows) and the page count.
///
/// # Errors
/// [`ProviderError::Parse`] when the body is not the expected JSON.
pub fn parse_page(body: &[u8]) -> Result<(B3Portfolio, u32), ProviderError> {
    let doc: Value =
        sonic_rs::from_slice(body).map_err(|_| ProviderError::parse(B3_INDEX, "malformed JSON"))?;
    let rows = doc
        .get("results")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(B3_INDEX, "no results"))?;
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let header = doc.get("header");
    let pages = doc
        .get("page")
        .and_then(|p| p.get("totalPages"))
        .and_then(JsonValueTrait::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let members = rows
        .iter()
        .filter_map(|r| {
            let ticker = s(r, "cod")?.trim().to_ascii_uppercase();
            if ticker.is_empty() || !ticker.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return None;
            }
            Some(B3Member {
                ticker,
                name: clean(s(r, "asset").as_deref()),
                share_type: clean(s(r, "type").as_deref()),
                sector: clean(s(r, "segment").as_deref()),
                weight: br_num(s(r, "part").as_deref()).map(|p| p / 100.0),
                quantity: br_num(s(r, "theoricalQty").as_deref()),
            })
        })
        .collect();
    Ok((
        B3Portfolio {
            date: br_date(header.and_then(|h| h.get("date")).and_then(|x| x.as_str())),
            reductor: br_num(
                header
                    .and_then(|h| h.get("reductor"))
                    .and_then(|x| x.as_str()),
            ),
            total_quantity: br_num(
                header
                    .and_then(|h| h.get("theoricalQty"))
                    .and_then(|x| x.as_str()),
            ),
            members,
        },
        pages,
    ))
}

/// The keyless B3 index client.
#[derive(Debug, Clone)]
pub struct B3IndexPortfolio {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl B3IndexPortfolio {
    /// A client over a polite gateway.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.to_owned(),
        }
    }

    /// Every page of an index's portfolio of the day.
    ///
    /// # Errors
    /// Transport / status / parse errors.
    pub async fn portfolio(&self, code: &str) -> Result<B3Portfolio, ProviderError> {
        let mut all = B3Portfolio::default();
        let mut pages = 1;
        let mut page = 1;
        while page <= pages.min(MAX_PAGES) {
            let req = GatewayRequest::new(B3_INDEX, &page_url(&self.base, code, page))?
                .with_idempotent(true);
            let body = self.gateway.get(&req).await?.body;
            let (p, n) = parse_page(&body)?;
            if page == 1 {
                all.date = p.date;
                all.reductor = p.reductor;
                all.total_quantity = p.total_quantity;
                pages = n.max(1);
            }
            all.members.extend(p.members);
            page += 1;
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn codes_numbers_and_pages() {
        assert_eq!(index_code("ibovespa"), Some("IBOV"));
        assert_eq!(index_code("IBrX-100"), Some("IBXX"));
        assert_eq!(index_code("SMLL"), Some("SMLL"));
        assert_eq!(index_code("NOPE"), None);
        assert_eq!(br_num(Some("4.043.349.180")), Some(4_043_349_180.0));
        assert_eq!(br_num(Some("2,559")), Some(2.559));
        assert_eq!(br_num(Some("")), None);
        let url = page_url(B3_PORTFOLIO_DAY, "IBOV", 2);
        let enc = url.strip_prefix(B3_PORTFOLIO_DAY).unwrap();
        let q = base64::engine::general_purpose::STANDARD
            .decode(enc)
            .unwrap();
        let q = String::from_utf8(q).unwrap();
        assert!(q.contains(r#""index":"IBOV""#) && q.contains(r#""pageNumber":2"#));
        let (p, n) = parse_page(
            br#"{"page":{"totalPages":2},"header":{"date":"10/12/26","reductor":"13.911.852,18","theoricalQty":"93.828"},
                "results":[{"segment":"Bens Indls / Maqs","cod":"WEGE3","asset":"WEG","type":"ON      NM","part":"3,036","theoricalQty":"1.460.506.056"},
                           {"cod":"","asset":"blank"}]}"#,
        )
        .unwrap();
        assert_eq!(n, 2);
        assert_eq!(p.date, Some(Date::new(2026, 12, 10).unwrap()));
        assert_eq!(p.members.len(), 1);
        let m = &p.members[0];
        assert_eq!(m.share_type.as_deref(), Some("ON NM"));
        assert!((m.weight.unwrap() - 0.03036).abs() < 1e-12);
        assert_eq!(m.quantity, Some(1_460_506_056.0));
    }
}
