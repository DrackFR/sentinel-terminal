//! PNCP, Portal Nacional de Contratações Públicas (`GOVC`; PersonalBB `sources/pncp.py`):
//! public contracts of every sphere under Lei 14.133/2021, keyless, through the portal's
//! search service `https://pncp.gov.br/api/search/?q={cnpj}&tipos_documento=contrato…`
//! (the documented consultation API has no supplier filter). Calls are spaced, at most
//! [`MAX_PAGES`] pages are read, and only rows whose supplier CNPJ starts with the asked
//! root are kept.

use std::sync::Arc;

use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, iso_date, num, text};

/// Provider id.
pub const PNCP: &str = "pncp";
/// Search URL.
pub const PNCP_SEARCH: &str = "https://pncp.gov.br/api/search/";
/// Site root of `item_url`.
pub const PNCP_SITE: &str = "https://pncp.gov.br/app";
/// Rows per page.
pub const PAGE_SIZE: usize = 100;
/// Most pages read.
pub const MAX_PAGES: u32 = 5;

/// One contract.
#[derive(Debug, Clone, PartialEq)]
pub struct Contract {
    pub id: Option<String>,
    pub number: Option<String>,
    pub object: Option<String>,
    pub agency: Option<String>,
    pub unit: Option<String>,
    pub sphere: Option<String>,
    pub uf: Option<String>,
    pub city: Option<String>,
    pub signed: Option<jiff::civil::Date>,
    pub start: Option<jiff::civil::Date>,
    pub end: Option<jiff::civil::Date>,
    pub value: Option<f64>,
    pub modality: Option<String>,
    pub kind: Option<String>,
    pub cancelled: bool,
    pub supplier: Option<String>,
    pub supplier_doc: Option<String>,
    pub url: Option<String>,
}

/// The contracts of a supplier: `(rows, truncated, total hits)`.
pub type Contracts = (Vec<Contract>, bool, Option<f64>);

fn row(it: &Value) -> Contract {
    Contract {
        id: text(it.get("numero_controle_pncp")).or_else(|| text(it.get("id"))),
        number: text(it.get("title")),
        object: text(it.get("description")),
        agency: text(it.get("orgao_nome")),
        unit: text(it.get("unidade_nome")),
        sphere: text(it.get("esfera_nome")),
        uf: text(it.get("uf")),
        city: text(it.get("municipio_nome")),
        signed: iso_date(it.get("data_assinatura")),
        start: iso_date(it.get("data_inicio_vigencia")),
        end: iso_date(it.get("data_fim_vigencia")),
        value: it
            .get("valor_global")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite()),
        modality: text(it.get("modalidade_licitacao_nome")),
        kind: text(it.get("tipo_contrato_nome")),
        cancelled: it
            .get("cancelado")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        supplier: text(it.get("fornecedor_nome")),
        supplier_doc: text(it.get("fornecedor_ni")),
        url: text(it.get("item_url")).map(|u| format!("{PNCP_SITE}{u}")),
    }
}

/// Parses one search page: `(rows of supplier root, items on the page, total)`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_page(
    body: &[u8],
    root: &str,
) -> Result<(Vec<Contract>, usize, Option<f64>), ProviderError> {
    let d = doc(body, PNCP)?;
    let items = d
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(PNCP, "no items"))?;
    let rows = items
        .iter()
        .filter(|it| {
            text(it.get("fornecedor_ni"))
                .map(|n| {
                    n.chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect::<String>()
                })
                .is_some_and(|n| n.starts_with(root))
        })
        .map(row)
        .collect();
    Ok((rows, items.len(), num(d.get("total"))))
}

/// The client.
#[derive(Debug, Clone)]
pub struct Pncp {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl Pncp {
    /// Client over `gateway`; `url` is [`PNCP_SEARCH`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    /// The contracts whose supplier is `cnpj14`'s root (its first 8 characters).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn contracts(&self, cnpj14: &str) -> Result<Contracts, ProviderError> {
        let root: String = cnpj14.chars().take(8).collect();
        let mut out = Vec::new();
        let mut total = None;
        for page in 1..=MAX_PAGES {
            let req = GatewayRequest::new(PNCP, &self.url)?
                .with_query("q", cnpj14)
                .with_query("tipos_documento", "contrato")
                .with_query("ordenacao", "-data")
                .with_query("pagina", page.to_string())
                .with_query("tam_pagina", PAGE_SIZE.to_string())
                .with_idempotent(true);
            let (rows, n, t) = parse_page(&self.gateway.get(&req).await?.body, &root)?;
            out.extend(rows);
            total = t.or(total);
            if n < PAGE_SIZE {
                return Ok((out, false, total));
            }
        }
        Ok((out, true, total))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn pages_keep_the_supplier_root() {
        let (rows, n, total) = parse_page(
            br#"{"total":2,"items":[
            {"numero_controle_pncp":"1","fornecedor_ni":"12345678000199","valor_global":10.5,"data_assinatura":"2026-01-02T00:00:00","item_url":"/contratos/1"},
            {"numero_controle_pncp":"2","fornecedor_ni":"99999999000199","valor_global":1}]}"#,
            "12345678",
        )
        .unwrap();
        assert_eq!((rows.len(), n, total), (1, 2, Some(2.0)));
        assert_eq!(rows[0].value, Some(10.5));
        assert_eq!(
            rows[0].url.as_deref(),
            Some("https://pncp.gov.br/app/contratos/1")
        );
    }
}
