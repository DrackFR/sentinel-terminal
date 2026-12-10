//! DBnomics dataset search with observations (`DSET`; PersonalBB `dbnomics.py`): the
//! free, keyless `https://api.db.nomics.world/v22/series/<provider>/<dataset>?q=…
//! &observations=1`, which aggregates official publishers (EIA, Eurostat, IMF, BIS,
//! the Fed, …). Values are each publisher's own; `NA` is a gap, never a zero.

use std::sync::Arc;

use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id (the registry's `dbnomics` manifest).
pub const DBNOMICS: &str = "dbnomics";
/// API base.
pub const DBNOMICS_API: &str = "https://api.db.nomics.world/v22";
/// Most series per search.
pub const MAX_DBN_SERIES: u32 = 60;

/// One series with its observations.
#[derive(Debug, Clone, PartialEq)]
pub struct DbnSeries {
    pub code: String,
    pub name: String,
    pub frequency: Option<String>,
    pub periods: Vec<String>,
    pub values: Vec<Option<f64>>,
    /// When DBnomics indexed the series (RFC 3339 text, informative).
    pub indexed_at: Option<String>,
}

/// A provider or dataset code: 1–64 of `A-Z a-z 0-9 _ - . :`.
#[must_use]
pub fn is_dbn_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 64
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
}

/// Parses a series answer.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_series(body: &[u8]) -> Result<Vec<DbnSeries>, ProviderError> {
    let d = doc(body, DBNOMICS)?;
    let docs = d
        .get("series")
        .and_then(|s| s.get("docs"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(DBNOMICS, "no series"))?;
    Ok(docs
        .iter()
        .filter_map(|s| {
            let periods: Vec<String> = s
                .get("period")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|p| text(Some(p))).collect())
                .unwrap_or_default();
            let values: Vec<Option<f64>> = s
                .get("value")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| num(Some(x))).collect())
                .unwrap_or_default();
            if periods.len() != values.len() {
                return None;
            }
            Some(DbnSeries {
                code: text(s.get("series_code"))?,
                name: text(s.get("series_name")).unwrap_or_default(),
                frequency: text(s.get("@frequency")),
                indexed_at: text(s.get("indexed_at")),
                periods,
                values,
            })
        })
        .collect())
}

/// The DBnomics client.
#[derive(Debug, Clone)]
pub struct DbnomicsSearch {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl DbnomicsSearch {
    /// Client over `gateway`; `base` is [`DBNOMICS_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The series of `provider/dataset` matching `query` (empty = any), with their
    /// observations.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn search(
        &self,
        provider: &str,
        dataset: &str,
        query: &str,
        limit: u32,
    ) -> Result<Vec<DbnSeries>, ProviderError> {
        if !is_dbn_code(provider) || !is_dbn_code(dataset) || query.len() > 200 {
            return Err(ProviderError::parse(DBNOMICS, "bad dataset"));
        }
        let mut req = GatewayRequest::new(
            DBNOMICS,
            &format!("{}/series/{provider}/{dataset}", self.base),
        )?
        .with_query("observations", "1")
        .with_query("limit", limit.clamp(1, MAX_DBN_SERIES).to_string())
        .with_idempotent(true);
        if !query.is_empty() {
            req = req.with_query("q", query);
        }
        parse_series(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn series_parse_with_gaps() {
        let s = parse_series(
            br#"{"series":{"docs":[{"series_code":"BREPUUS.M","series_name":"Brent","@frequency":"monthly",
            "period":["2026-10","2026-11"],"value":[61.5,"NA"]},{"series_code":"BAD","period":["x"],"value":[]}]}}"#,
        )
        .unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].values, vec![Some(61.5), None]);
        assert!(!is_dbn_code("a/b"));
    }
}
