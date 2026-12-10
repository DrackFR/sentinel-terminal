//! New York Fed Markets Data API (`FEDM`, PersonalBB `fedm.ts`): reference rates (SOFR,
//! EFFR, OBFR, TGCR, BGCR with percentiles and volume), overnight reverse repo operation
//! results and the SOMA holdings summary. Official, keyless, JSON
//! (`https://markets.newyorkfed.org/api`). Dollar amounts are returned in USD billions.

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, iso_date, num, text};

/// Provider id.
pub const NYFED: &str = "nyfed";
/// API root.
pub const NYFED_API: &str = "https://markets.newyorkfed.org/api";

/// One reference rate print.
#[derive(Debug, Clone, PartialEq)]
pub struct RefRate {
    /// `SOFR`, `EFFR`, `OBFR`, `TGCR`, `BGCR`.
    pub kind: String,
    pub date: Date,
    pub rate: Option<f64>,
    pub p1: Option<f64>,
    pub p25: Option<f64>,
    pub p75: Option<f64>,
    pub p99: Option<f64>,
    pub volume_bn: Option<f64>,
}

/// One reverse repo operation.
#[derive(Debug, Clone, PartialEq)]
pub struct RrpOp {
    pub id: String,
    pub date: Date,
    pub term: Option<String>,
    pub maturity: Option<Date>,
    pub award_rate: Option<f64>,
    pub submitted_bn: Option<f64>,
    pub accepted_bn: Option<f64>,
    pub counterparties: Option<f64>,
}

/// One SOMA summary row (USD billions).
#[derive(Debug, Clone, PartialEq)]
pub struct SomaRow {
    pub date: Date,
    pub total: Option<f64>,
    pub bills: Option<f64>,
    pub notesbonds: Option<f64>,
    pub tips: Option<f64>,
    pub frn: Option<f64>,
    pub agencies: Option<f64>,
    pub mbs: Option<f64>,
    pub cmbs: Option<f64>,
}

fn list<'a>(d: &'a Value, path: &[&str]) -> Result<Vec<&'a Value>, ProviderError> {
    let mut cur = d;
    for p in path {
        cur = cur
            .get(*p)
            .ok_or_else(|| ProviderError::parse(NYFED, "unexpected shape"))?;
    }
    Ok(cur
        .as_array()
        .ok_or_else(|| ProviderError::parse(NYFED, "unexpected shape"))?
        .iter()
        .collect())
}

fn bn(v: Option<&Value>) -> Option<f64> {
    num(v).map(|x| x / 1e9)
}

/// Parses `{"refRates":[…]}`, newest first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_rates(body: &[u8]) -> Result<Vec<RefRate>, ProviderError> {
    let d = doc(body, NYFED)?;
    let mut out: Vec<RefRate> = list(&d, &["refRates"])?
        .into_iter()
        .filter_map(|r| {
            Some(RefRate {
                kind: text(r.get("type"))?.to_ascii_uppercase(),
                date: iso_date(r.get("effectiveDate"))?,
                rate: num(r.get("percentRate")),
                p1: num(r.get("percentPercentile1")),
                p25: num(r.get("percentPercentile25")),
                p75: num(r.get("percentPercentile75")),
                p99: num(r.get("percentPercentile99")),
                volume_bn: num(r.get("volumeInBillions")),
            })
        })
        .collect();
    out.sort_by(|a, b| b.date.cmp(&a.date).then(a.kind.cmp(&b.kind)));
    Ok(out)
}

/// Parses `{"repo":{"operations":[…]}}` (reverse repos only), newest first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_rrp(body: &[u8]) -> Result<Vec<RrpOp>, ProviderError> {
    let d = doc(body, NYFED)?;
    let mut out: Vec<RrpOp> = list(&d, &["repo", "operations"])?
        .into_iter()
        .filter(|o| {
            text(o.get("operationType")).is_none_or(|t| t.to_ascii_lowercase().contains("reverse"))
        })
        .filter_map(|o| {
            let award = o
                .get("details")
                .and_then(|d| d.as_array())
                .and_then(|d| d.iter().find_map(|x| num(x.get("percentAwardRate"))));
            Some(RrpOp {
                id: text(o.get("operationId"))?,
                date: iso_date(o.get("operationDate"))?,
                term: text(o.get("term")),
                maturity: iso_date(o.get("maturityDate")),
                award_rate: award,
                submitted_bn: bn(o.get("totalAmtSubmitted")),
                accepted_bn: bn(o.get("totalAmtAccepted")),
                counterparties: num(o.get("participatingCpty"))
                    .or_else(|| num(o.get("acceptedCpty"))),
            })
        })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.date));
    Ok(out)
}

/// Parses `{"soma":{"summary":[…]}}`, newest first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_soma(body: &[u8]) -> Result<Vec<SomaRow>, ProviderError> {
    let d = doc(body, NYFED)?;
    let mut out: Vec<SomaRow> = list(&d, &["soma", "summary"])?
        .into_iter()
        .filter_map(|r| {
            Some(SomaRow {
                date: iso_date(r.get("asOfDate"))?,
                total: bn(r.get("total")),
                bills: bn(r.get("bills")),
                notesbonds: bn(r.get("notesbonds")),
                tips: bn(r.get("tips")),
                frn: bn(r.get("frn")),
                agencies: bn(r.get("agencies")),
                mbs: bn(r.get("mbs")),
                cmbs: bn(r.get("cmbs")),
            })
        })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.date));
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct NyFed {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl NyFed {
    /// Client over `gateway`; `base` is [`NYFED_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>, ProviderError> {
        let req =
            GatewayRequest::new(NYFED, &format!("{}/{path}", self.base))?.with_idempotent(true);
        Ok(self.gateway.get(&req).await?.body)
    }

    /// The latest print of every reference rate.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn rates_latest(&self) -> Result<Vec<RefRate>, ProviderError> {
        parse_rates(&self.get("rates/all/latest.json").await?)
    }

    /// The last `n` (1–250) SOFR prints.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn sofr_last(&self, n: u32) -> Result<Vec<RefRate>, ProviderError> {
        parse_rates(
            &self
                .get(&format!("rates/secured/sofr/last/{}.json", n.clamp(1, 250)))
                .await?,
        )
    }

    /// The last `n` (1–100) reverse repo operations.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn rrp_last(&self, n: u32) -> Result<Vec<RrpOp>, ProviderError> {
        parse_rrp(
            &self
                .get(&format!(
                    "rp/reverserepo/all/results/last/{}.json",
                    n.clamp(1, 100)
                ))
                .await?,
        )
    }

    /// The SOMA holdings summary (weekly history).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn soma_summary(&self) -> Result<Vec<SomaRow>, ProviderError> {
        parse_soma(&self.get("soma/summary.json").await?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn parses_rates_rrp_and_soma() {
        let r = parse_rates(br#"{"refRates":[{"effectiveDate":"2026-12-08","type":"SOFR","percentRate":3.61,"percentPercentile1":3.55,"volumeInBillions":2900},{"effectiveDate":"2026-12-09","type":"effr","percentRate":"3.64"},{"type":"BAD"}]}"#).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].kind, "EFFR");
        assert_eq!(r[1].volume_bn, Some(2900.0));
        let o = parse_rrp(br#"{"repo":{"operations":[{"operationId":"RP 1","operationDate":"2026-12-09","operationType":"Reverse Repo","term":"Overnight","totalAmtSubmitted":125000000000,"totalAmtAccepted":"125000000000","participatingCpty":40,"details":[{"percentAwardRate":3.5}]},{"operationId":"R 2","operationDate":"2026-12-09","operationType":"Repo"}]}}"#).unwrap();
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].accepted_bn, Some(125.0));
        assert_eq!(o[0].award_rate, Some(3.5));
        let s = parse_soma(br#"{"soma":{"summary":[{"asOfDate":"2026-12-03","total":"6500000000000","bills":"200000000000"}]}}"#).unwrap();
        assert_eq!(s[0].total, Some(6500.0));
        assert!(parse_soma(b"{}").is_err());
    }
}
