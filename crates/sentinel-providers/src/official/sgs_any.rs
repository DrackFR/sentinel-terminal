//! BCB SGS by code for display boards (PersonalBB parity batch T: `USD`, `LIQ`, `FLOW`,
//! `FXFC`): `GET {SGS_BASE_URL}.{code}/dados?formato=json&dataInicial=…&dataFinal=…`,
//! keyless and official. Unlike the curated [`super::bcb`] connector (which feeds the
//! persisted macro store), this reads any code as `(date, value)` pairs for in-memory
//! screens; the caller stamps the capture time (Rule D3). Daily series are served at
//! most ten years per call, so longer windows are split.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::ToSpan;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::bcb::SGS_BASE_URL;
use crate::official::jsonx::doc;

const PROVIDER: &str = "bcb";
/// Years per SGS request.
const WINDOW_YEARS: i16 = 9;

/// `dd/MM/yyyy`.
fn br(d: Date) -> String {
    format!("{:02}/{:02}/{:04}", d.day(), d.month(), d.year())
}

/// Parses an SGS JSON answer into ascending `(date, value)` pairs (blank values dropped).
///
/// # Errors
/// [`ProviderError::Parse`] when the body is not the SGS array.
pub fn parse_sgs(body: &[u8]) -> Result<Vec<(Date, f64)>, ProviderError> {
    let v = doc(body, PROVIDER)?;
    let list = v
        .as_array()
        .ok_or_else(|| ProviderError::parse(PROVIDER, "sgs: not an array"))?;
    let mut out: Vec<(Date, f64)> = list
        .iter()
        .filter_map(|row| {
            let d = row.get("data")?.as_str()?;
            let mut it = d.split('/');
            let (day, month, year) = (it.next()?, it.next()?, it.next()?);
            let date =
                Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()?;
            let raw = row.get("valor")?;
            let value = raw
                .as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .or_else(|| raw.as_f64())?;
            value.is_finite().then_some((date, value))
        })
        .collect();
    out.sort_by_key(|p| p.0);
    out.dedup_by_key(|p| p.0);
    Ok(out)
}

/// One weekly Focus annual-expectations row (`baseCalculo` 0: answers of the last 30 days).
#[derive(Debug, Clone, PartialEq)]
pub struct FocusStat {
    /// Survey date (`Data`).
    pub date: Date,
    /// Reference year (`DataReferencia`).
    pub reference: i16,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    pub sd: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub respondents: Option<f64>,
}

/// Parses an Olinda `ExpectativasMercadoAnuais` answer.
///
/// # Errors
/// [`ProviderError::Parse`] when `value` is missing.
pub fn parse_focus_annual(body: &[u8]) -> Result<Vec<FocusStat>, ProviderError> {
    let v = doc(body, PROVIDER)?;
    let list = v
        .get("value")
        .and_then(|x| x.as_array())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "focus: no value"))?;
    let n = |row: &sonic_rs::Value, k: &str| crate::official::jsonx::num(row.get(k));
    let mut out: Vec<FocusStat> = list
        .iter()
        .filter_map(|row| {
            Some(FocusStat {
                date: row.get("Data")?.as_str()?.get(..10)?.parse().ok()?,
                reference: row.get("DataReferencia")?.as_str()?.trim().parse().ok()?,
                mean: n(row, "Media"),
                median: n(row, "Mediana"),
                sd: n(row, "DesvioPadrao"),
                min: n(row, "Minimo"),
                max: n(row, "Maximo"),
                respondents: n(row, "numeroRespondentes"),
            })
        })
        .collect();
    out.sort_by_key(|r| (r.date, r.reference));
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct SgsAny {
    gateway: Arc<HttpGateway>,
    base: String,
    olinda: String,
}

impl SgsAny {
    /// Client over the BCB gateway; `base` is [`SGS_BASE_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
            olinda: crate::official::bcb::olinda::OLINDA_BASE_URL.to_owned(),
        }
    }

    /// The same client with another Olinda root (tests).
    #[must_use]
    pub fn with_olinda(mut self, base: &str) -> Self {
        self.olinda = base.trim_end_matches('/').to_owned();
        self
    }

    /// Focus annual expectations of `indicator` (Olinda name, e.g. `Câmbio`) surveyed
    /// since `since`, every reference year.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn focus_annual(
        &self,
        indicator: &str,
        since: Date,
    ) -> Result<Vec<FocusStat>, ProviderError> {
        let entity = format!(
            "{}/Expectativas/versao/v1/odata/ExpectativasMercadoAnuais",
            self.olinda
        );
        let filter =
            format!("Indicador eq '{indicator}' and baseCalculo eq 0 and Data ge '{since}'");
        let url = crate::official::bcb::olinda::odata_url(
            &entity,
            &[
                ("$filter", &filter),
                ("$format", "json"),
                (
                    "$select",
                    "Indicador,Data,DataReferencia,Media,Mediana,DesvioPadrao,Minimo,Maximo,numeroRespondentes,baseCalculo",
                ),
            ],
        );
        let req = GatewayRequest::new(PROVIDER, &url)?.with_idempotent(true);
        parse_focus_annual(&self.gateway.get(&req).await?.body)
    }

    /// The production client.
    #[must_use]
    pub fn official(gateway: Arc<HttpGateway>) -> Self {
        Self::new(gateway, SGS_BASE_URL)
    }

    /// Observations of `code` in `[start, end]`, ascending.
    ///
    /// # Errors
    /// Gateway or parse errors (a 404 means no observation in the window and is empty).
    pub async fn series(
        &self,
        code: u32,
        start: Date,
        end: Date,
    ) -> Result<Vec<(Date, f64)>, ProviderError> {
        let mut out = Vec::new();
        let mut from = start;
        while from <= end {
            let to = from
                .checked_add((WINDOW_YEARS * 12).months())
                .map_or(end, |d| d.min(end));
            let url = format!("{}.{code}/dados", self.base);
            let req = GatewayRequest::new(PROVIDER, &url)?
                .with_query("formato", "json")
                .with_query("dataInicial", br(from))
                .with_query("dataFinal", br(to))
                .with_idempotent(true);
            match self.gateway.get(&req).await {
                Ok(resp) => out.extend(parse_sgs(&resp.body)?),
                Err(ProviderError::Status { status: 404, .. }) => {}
                Err(e) => return Err(e),
            }
            match to.checked_add(1.day()) {
                Ok(next) if to < end => from = next,
                _ => break,
            }
        }
        out.sort_by_key(|p| p.0);
        out.dedup_by_key(|p| p.0);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn rows_parse_ascending_and_blank_values_drop() {
        let p = parse_sgs(
            br#"[{"data":"03/01/2024","valor":"-12.5"},{"data":"02/01/2024","valor":"4.8"},{"data":"04/01/2024","valor":""}]"#,
        )
        .unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], (Date::constant(2024, 1, 2), 4.8));
        assert_eq!(br(Date::constant(2024, 1, 2)), "02/01/2024");
        assert!(parse_sgs(b"{}").is_err());
        let f = parse_focus_annual(
            br#"{"value":[{"Indicador":"x","Data":"2026-12-04","DataReferencia":"2027","Media":5.5,"Mediana":5.45,"Minimo":5.0,"Maximo":6.2,"numeroRespondentes":90}]}"#,
        )
        .unwrap();
        assert_eq!(f[0].reference, 2027);
        assert_eq!(f[0].median, Some(5.45));
    }
}
