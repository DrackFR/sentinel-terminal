//! B3 index portfolio of the day (`SETOR`; PersonalBB `members.py`): members, weights and
//! B3's own "Setor / Subsetor" classification, keyless, from the endpoint behind B3's index
//! pages: `https://sistemaswebb3-listados.b3.com.br/indexProxy/indexCall/GetPortfolioDay/{base64 json}`
//! with `{"language":"pt-br","pageNumber":p,"pageSize":120,"index":"IBRA","segment":"2"}`.

use std::sync::Arc;

use base64::Engine as _;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id.
pub const B3_INDEX: &str = "b3_index";
/// Endpoint root.
pub const B3_PORTFOLIO_URL: &str =
    "https://sistemaswebb3-listados.b3.com.br/indexProxy/indexCall/GetPortfolioDay/";
const PAGE_SIZE: u32 = 120;
const MAX_PAGES: u32 = 10;

/// One member.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub ticker: String,
    pub name: String,
    /// Weight in percent of the portfolio.
    pub weight: Option<f64>,
    pub sector: Option<String>,
    pub subsector: Option<String>,
}

/// A pt-BR number (`"4.043.349.180"`, `"2,559"`).
#[must_use]
pub fn br_number(s: &str) -> Option<f64> {
    let t = s.trim().replace('.', "").replace(',', ".");
    t.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// Parses one page: `(members, total pages)`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_page(body: &[u8]) -> Result<(Vec<Member>, u32), ProviderError> {
    let d = doc(body, B3_INDEX)?;
    let pages = num(d.get("page").and_then(|p| p.get("totalPages"))).map_or(1, |p| p as u32);
    let results = d
        .get("results")
        .and_then(|r| r.as_array())
        .ok_or_else(|| ProviderError::parse(B3_INDEX, "no results"))?;
    let rows = results
        .iter()
        .filter_map(|r| {
            let ticker = text(r.get("cod"))?.to_ascii_uppercase();
            let seg = text(r.get("segment")).unwrap_or_default();
            let (sector, sub) = seg.split_once('/').unwrap_or((seg.as_str(), ""));
            let weight = match r.get("part") {
                Some(v) if v.is_str() => v.as_str().and_then(br_number),
                v => num(v),
            };
            Some(Member {
                ticker,
                name: text(r.get("asset")).unwrap_or_default(),
                weight,
                sector: Some(sector.trim().to_owned()).filter(|s| !s.is_empty()),
                subsector: Some(sub.trim().to_owned()).filter(|s| !s.is_empty()),
            })
        })
        .collect();
    Ok((rows, pages))
}

/// The client.
#[derive(Debug, Clone)]
pub struct B3Index {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl B3Index {
    /// Client over `gateway`; `url` is [`B3_PORTFOLIO_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    fn page_url(&self, index: &str, page: u32) -> String {
        let q = format!(
            r#"{{"language":"pt-br","pageNumber":{page},"pageSize":{PAGE_SIZE},"index":"{index}","segment":"2"}}"#
        );
        format!(
            "{}{}",
            self.url,
            base64::engine::general_purpose::STANDARD.encode(q.as_bytes())
        )
    }

    /// Every member of `index` (`IBRA`, `IBOV`, …).
    ///
    /// # Errors
    /// Gateway or parse errors; `Parse` for an empty portfolio.
    pub async fn portfolio(&self, index: &str) -> Result<Vec<Member>, ProviderError> {
        let mut out = Vec::new();
        let mut pages = 1;
        let mut page = 1;
        while page <= pages.min(MAX_PAGES) {
            let req =
                GatewayRequest::new(B3_INDEX, &self.page_url(index, page))?.with_idempotent(true);
            let (rows, total) = parse_page(&self.gateway.get(&req).await?.body)?;
            out.extend(rows);
            pages = total.max(1);
            page += 1;
        }
        if out.is_empty() {
            return Err(ProviderError::parse(B3_INDEX, "empty portfolio"));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn pages_parse_pt_br_numbers_and_segments() {
        let (rows, pages) = parse_page(
            r#"{"page":{"totalPages":2},"results":[{"cod":"aaaa3","asset":"ALFA","part":"2,559","segment":"Financ e Outros/Bancos"}]}"#
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(pages, 2);
        assert_eq!(rows[0].ticker, "AAAA3");
        assert_eq!(rows[0].weight, Some(2.559));
        assert_eq!(rows[0].subsector.as_deref(), Some("Bancos"));
        assert_eq!(br_number("4.043.349.180"), Some(4_043_349_180.0));
    }
}
