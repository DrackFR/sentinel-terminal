//! IBGE SIDRA aggregates by classification (`WMA`, PersonalBB `wma_datasets.py`): the
//! values of some variables of a table for every category of one classification, Brazil
//! level (`N1`), the last `n` periods. Used for the IPCA / IPCA-15 / INPC group tables
//! (classification 315: monthly change and monthly weight per group).
//!
//! `GET {base}/{table}/periodos/-{n}/variaveis/{v1}|{v2}?localidades=N1[all]&classificacao={c}[all]`

use std::sync::Arc;

use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

const PROVIDER: &str = "ibge";

/// One value: variable × period × category.
#[derive(Debug, Clone, PartialEq)]
pub struct SidraCell {
    pub variable: String,
    /// SIDRA period code (`202611`).
    pub period: String,
    pub category_id: String,
    pub category: String,
    /// `None` for `-`, `...`, `X`.
    pub value: Option<f64>,
}

/// Parses a v3 `/agregados/…/variaveis/…` answer.
///
/// # Errors
/// [`ProviderError::Parse`] when the answer is not the expected list.
pub fn parse_cells(body: &[u8]) -> Result<Vec<SidraCell>, ProviderError> {
    let d = doc(body, PROVIDER)?;
    let vars = d
        .as_array()
        .ok_or_else(|| ProviderError::parse(PROVIDER, "expected a list of variables"))?;
    let mut out = Vec::new();
    for v in vars.iter() {
        let Some(var) = text(v.get("id")) else {
            continue;
        };
        let Some(results) = v.get("resultados").and_then(|r| r.as_array()) else {
            continue;
        };
        for r in results.iter() {
            let cat = r
                .get("classificacoes")
                .and_then(|c| c.as_array())
                .and_then(|c| c.iter().next())
                .and_then(|c| c.get("categoria"))
                .and_then(|c| c.as_object())
                .and_then(|o| o.iter().next())
                .map(|(k, v)| (k.to_owned(), v.as_str().unwrap_or("").trim().to_owned()));
            let Some((cat_id, cat_name)) = cat else {
                continue;
            };
            let Some(series) = r.get("series").and_then(|s| s.as_array()) else {
                continue;
            };
            for s in series.iter() {
                let Some(serie) = s.get("serie").and_then(|x| x.as_object()) else {
                    continue;
                };
                for (period, value) in serie.iter() {
                    out.push(SidraCell {
                        variable: var.clone(),
                        period: period.to_owned(),
                        category_id: cat_id.clone(),
                        category: cat_name.clone(),
                        value: num(Some(value)),
                    });
                }
            }
        }
    }
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct SidraGroups {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl SidraGroups {
    /// Client over `gateway`; `base` is [`crate::official::ibge::DEFAULT_BASE_URL`] in
    /// production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// `variables` of `table` for every category of `classification`, the last
    /// `periods` (1–120) periods, Brazil.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn fetch(
        &self,
        table: u32,
        variables: &[u32],
        periods: u32,
        classification: u32,
    ) -> Result<Vec<SidraCell>, ProviderError> {
        let vars: Vec<String> = variables.iter().map(u32::to_string).collect();
        let url = format!(
            "{}/{table}/periodos/-{}/variaveis/{}",
            self.base,
            periods.clamp(1, 120),
            vars.join("|")
        );
        let req = GatewayRequest::new(PROVIDER, &url)?
            .with_query("localidades", "N1[all]")
            .with_query("classificacao", format!("{classification}[all]"))
            .with_idempotent(true);
        parse_cells(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn parses_categories_and_periods() {
        let body = br#"[{"id":"63","variavel":"IPCA - Variacao mensal","unidade":"%","resultados":[
          {"classificacoes":[{"id":"315","categoria":{"7169":"Indice geral"}}],"series":[{"serie":{"202610":"0.09","202611":"-"}}]},
          {"classificacoes":[{"id":"315","categoria":{"7170":"1.Alimentacao e bebidas"}}],"series":[{"serie":{"202610":"0.31"}}]}]}]"#;
        let c = parse_cells(body).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c[1].value, None);
        assert_eq!(c[2].category, "1.Alimentacao e bebidas");
        assert!(parse_cells(b"{}").is_err());
    }
}
