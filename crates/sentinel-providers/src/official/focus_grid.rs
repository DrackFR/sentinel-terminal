//! BCB Focus annual expectations, every indicator in one request (`ECFC`, PersonalBB
//! `ecfc.py` / `bcb_olinda.py`): the survey statistics (median, mean, s.d., min, max,
//! respondents) of every `(indicator, reference year)` for the survey dates since a day,
//! `baseCalculo` 0. Values carry no publication time; the caller stamps them with the
//! capture instant (Rule D3 upper bound).

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::bcb::olinda::odata_url;
use crate::official::jsonx::{doc, iso_date, num, text};

const PROVIDER: &str = "bcb";

/// One survey statistic.
#[derive(Debug, Clone, PartialEq)]
pub struct FocusAnnual {
    /// Olinda `Indicador` (`IPCA`, `PIB Total`, `Câmbio`, `Selic`, `IGP-M`, …).
    pub indicator: String,
    /// Survey date (`Data`).
    pub survey: Date,
    /// Reference year (`DataReferencia`).
    pub reference: i16,
    pub median: f64,
    pub mean: Option<f64>,
    pub sd: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub respondents: Option<f64>,
}

/// Parses an Olinda `{"value":[…]}` answer.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_focus_annual(body: &[u8]) -> Result<Vec<FocusAnnual>, ProviderError> {
    let d = doc(body, PROVIDER)?;
    let rows = d
        .get("value")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "no value list"))?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            Some(FocusAnnual {
                indicator: text(r.get("Indicador"))?,
                survey: iso_date(r.get("Data"))?,
                reference: text(r.get("DataReferencia"))?.get(..4)?.parse().ok()?,
                median: num(r.get("Mediana"))?,
                mean: num(r.get("Media")),
                sd: num(r.get("DesvioPadrao")),
                min: num(r.get("Minimo")),
                max: num(r.get("Maximo")),
                respondents: num(r.get("numeroRespondentes")),
            })
        })
        .collect())
}

/// The client.
#[derive(Debug, Clone)]
pub struct FocusGrid {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl FocusGrid {
    /// Client over the BCB gateway; `olinda_base` is
    /// [`crate::official::bcb::OLINDA_BASE_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, olinda_base: &str) -> Self {
        Self {
            gateway,
            base: olinda_base.trim_end_matches('/').to_owned(),
        }
    }

    /// Every annual statistic of the survey dates `≥ since`.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn since(&self, since: Date) -> Result<Vec<FocusAnnual>, ProviderError> {
        let url = odata_url(
            &format!(
                "{}/Expectativas/versao/v1/odata/ExpectativasMercadoAnuais",
                self.base
            ),
            &[
                (
                    "$filter",
                    &format!("Data ge '{since}' and baseCalculo eq 0"),
                ),
                ("$format", "json"),
                (
                    "$select",
                    "Indicador,Data,DataReferencia,Media,Mediana,DesvioPadrao,Minimo,Maximo,numeroRespondentes",
                ),
            ],
        );
        let req = GatewayRequest::new(PROVIDER, &url)?.with_idempotent(true);
        parse_focus_annual(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn parses_focus_rows() {
        let rows = parse_focus_annual(r#"{"value":[{"Indicador":"IPCA","Data":"2026-12-04","DataReferencia":"2027","Media":4.1,"Mediana":4.0,"numeroRespondentes":90},{"Indicador":"PIB Total","Data":"2026-12-04","DataReferencia":"x","Mediana":2}]}"#.as_bytes()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].reference, 2027);
        assert_eq!(rows[0].median, 4.0);
    }
}
