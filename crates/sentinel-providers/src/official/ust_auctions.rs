//! US Treasury auction results (`AUCT`; PersonalBB `sources/treasury_auctions.py`) from
//! the Fiscal Data `auctions_query` dataset, keyless:
//! `https://api.fiscaldata.treasury.gov/services/api/fiscal_service/v1/accounting/od/auctions_query`.
//! Fields come as strings with `"null"` for none; an announced auction has no results
//! yet (no `total_tendered`).

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, iso_date, num, text};

/// Provider id.
pub const FISCAL_DATA: &str = "fiscal_data";
/// Dataset endpoint.
pub const AUCTIONS_URL: &str =
    "https://api.fiscaldata.treasury.gov/services/api/fiscal_service/v1/accounting/od/auctions_query";
/// Most rows asked in one page.
pub const PAGE_SIZE: u32 = 1000;

/// One auction (a security on an auction date).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UstAuction {
    pub auction_date: Option<Date>,
    pub issue_date: Option<Date>,
    pub maturity_date: Option<Date>,
    pub cusip: String,
    /// `Bill`, `Note`, `Bond`, `TIPS`, `FRN`, `CMB`.
    pub kind: String,
    pub term: String,
    pub offering: Option<f64>,
    pub tendered: Option<f64>,
    pub accepted: Option<f64>,
    pub comp_tendered: Option<f64>,
    pub comp_accepted: Option<f64>,
    pub bid_to_cover: Option<f64>,
    /// High yield (notes/bonds/TIPS), investment rate (bills) or discount margin (FRN).
    pub high: Option<f64>,
    pub median: Option<f64>,
    pub low: Option<f64>,
    /// % allotted at the high.
    pub allotted_at_high: Option<f64>,
    pub indirect: Option<f64>,
    pub direct: Option<f64>,
    pub dealers: Option<f64>,
}

fn field<'a>(row: &'a Value, k: &str) -> Option<&'a Value> {
    row.get(k).filter(|v| v.as_str() != Some("null"))
}

fn first(row: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| num(field(row, k)))
}

/// Parses one page of `auctions_query`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_auctions(body: &[u8]) -> Result<Vec<UstAuction>, ProviderError> {
    let v = doc(body, FISCAL_DATA)?;
    let data = v
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| ProviderError::parse(FISCAL_DATA, "no data array"))?;
    let mut out = Vec::with_capacity(data.len());
    for row in data.iter() {
        let kind = text(field(row, "security_type")).unwrap_or_default();
        let bill = kind == "Bill"
            || field(row, "cash_management_bill_cmb").and_then(|v| v.as_str()) == Some("Yes");
        let frn =
            kind == "FRN" || field(row, "floating_rate").and_then(|v| v.as_str()) == Some("Yes");
        let (high, median, low) = if frn {
            (
                first(row, &["high_discnt_margin"]),
                first(row, &["avg_med_discnt_margin"]),
                first(row, &["low_discnt_margin"]),
            )
        } else if bill {
            (
                first(row, &["high_investment_rate", "high_discnt_rate"]),
                first(row, &["avg_med_investment_rate", "avg_med_discnt_rate"]),
                first(row, &["low_investment_rate", "low_discnt_rate"]),
            )
        } else {
            (
                first(row, &["high_yield"]),
                first(row, &["avg_med_yield"]),
                first(row, &["low_yield"]),
            )
        };
        out.push(UstAuction {
            auction_date: iso_date(field(row, "auction_date")),
            issue_date: iso_date(field(row, "issue_date")),
            maturity_date: iso_date(field(row, "maturity_date")),
            cusip: text(field(row, "cusip")).unwrap_or_default(),
            kind: if frn && kind != "FRN" {
                format!("{kind} FRN")
            } else {
                kind
            },
            term: text(field(row, "security_term")).unwrap_or_default(),
            offering: num(field(row, "offering_amt")),
            tendered: num(field(row, "total_tendered")),
            accepted: num(field(row, "total_accepted")),
            comp_tendered: num(field(row, "comp_tendered")),
            comp_accepted: num(field(row, "comp_accepted")),
            bid_to_cover: num(field(row, "bid_to_cover_ratio")),
            high,
            median,
            low,
            allotted_at_high: num(field(row, "allocation_pctage")),
            indirect: num(field(row, "indirect_bidder_accepted")),
            direct: num(field(row, "direct_bidder_accepted")),
            dealers: num(field(row, "primary_dealer_accepted")),
        });
    }
    Ok(out)
}

/// The keyless Fiscal Data auctions client.
#[derive(Debug, Clone)]
pub struct UstAuctions {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl UstAuctions {
    /// Client over `gateway`; `url` is [`AUCTIONS_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    /// Auctions dated on or after `since`, newest first (one page of [`PAGE_SIZE`]).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn since(&self, since: Date) -> Result<Vec<UstAuction>, ProviderError> {
        let req = GatewayRequest::new(FISCAL_DATA, &self.url)?
            .with_query("filter", format!("auction_date:gte:{since}"))
            .with_query("sort", "-auction_date")
            .with_query("page[size]", PAGE_SIZE.to_string())
            .with_idempotent(true);
        parse_auctions(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn results_and_announced_rows_parse() {
        let body = br#"{"data":[
          {"auction_date":"2026-10-07","cusip":"ZZZ000001","security_type":"Note","security_term":"7-Year",
           "offering_amt":"39000000000","total_tendered":"108000000000","total_accepted":"40000000000",
           "comp_accepted":"38000000000","bid_to_cover_ratio":"2.770000","high_yield":"5.3000","avg_med_yield":"5.255000",
           "low_yield":"null","allocation_pctage":"57.600000","indirect_bidder_accepted":"31000000000",
           "direct_bidder_accepted":"6600000000","primary_dealer_accepted":"400000000","floating_rate":"No"},
          {"auction_date":"2026-10-08","cusip":"ZZZ000002","security_type":"Bill","security_term":"13-Week",
           "high_investment_rate":"null","total_tendered":"null","floating_rate":"No","cash_management_bill_cmb":"No"}]}"#;
        let rows = parse_auctions(body).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].bid_to_cover, Some(2.77));
        assert_eq!(rows[0].high, Some(5.3));
        assert_eq!(rows[0].low, None);
        assert_eq!(rows[1].tendered, None);
        assert!(parse_auctions(b"{}").is_err());
    }
}
