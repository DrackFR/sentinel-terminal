//! Unofficial Nasdaq.com IPO calendar (`IPO`, SPEC-0021 Amendment A6) — personal use
//! only (owner decision 2026-12-09).
//!
//! - **Personal-use compliance:** `provider.toml` declares `use_class = "personal_use"`;
//!   `providers.toml` enforces `fetch_mode = "opt_in_download"` and
//!   `default_enabled = false`, so the registry gateway's fetch gate refuses every request
//!   (zero transport calls) while the setting is off.
//! - **Endpoint:** `GET https://api.nasdaq.com/api/ipo/calendar?date=YYYY-MM` →
//!   `{"data": {"priced": {"rows"}, "upcoming": {"upcomingTable": {"rows"}},
//!   "filed": {"rows"}, "withdrawn": {"rows"}}}`; numbers are display strings
//!   (`"$80,000,000"`, `"8,000,000"`, `"14.00-16.00"`), dates `M/D/YYYY`.
//! - Display references only (never stored).

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const NASDAQ: &str = "nasdaq";
/// Manifest source.
pub const NASDAQ_TOML: &str = include_str!("provider.toml");
/// API base.
pub const NASDAQ_API: &str = "https://api.nasdaq.com";

/// One IPO deal.
#[derive(Debug, Clone, PartialEq)]
pub struct IpoDeal {
    /// `priced`, `upcoming`, `filed` or `withdrawn`.
    pub status: &'static str,
    pub deal_id: Option<String>,
    pub symbol: Option<String>,
    pub company: String,
    pub exchange: Option<String>,
    /// Price, or the midpoint of a published range.
    pub price: Option<f64>,
    /// The published price text when it is a range.
    pub price_range: Option<String>,
    pub shares: Option<f64>,
    pub amount: Option<f64>,
    pub date: Option<Date>,
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty() && s.len() <= 256)
}

/// `"$80,000,000.00"` → `80000000.0`.
fn amount(v: Option<&Value>) -> Option<f64> {
    let s = v?.as_str()?;
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    cleaned.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// `"10.00"` → `(10, None)`; `"14.00-16.00"` → `(15, Some("14.00-16.00"))`.
fn price(v: Option<&Value>) -> (Option<f64>, Option<String>) {
    let Some(s) = text(v) else {
        return (None, None);
    };
    let parts: Vec<f64> = s
        .split('-')
        .filter_map(|p| {
            p.trim()
                .trim_start_matches('$')
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x > 0.0)
        })
        .collect();
    match parts.as_slice() {
        [one] => (Some(*one), None),
        [lo, hi] => (Some((lo + hi) / 2.0), Some(s)),
        _ => (None, None),
    }
}

/// `"2/13/2026"` → 2026-02-13.
fn us_date(v: Option<&Value>) -> Option<Date> {
    let s = v?.as_str()?;
    let mut p = s.trim().split('/');
    let m: i8 = p.next()?.parse().ok()?;
    let d: i8 = p.next()?.parse().ok()?;
    let y: i16 = p.next()?.parse().ok()?;
    Date::new(y, m, d).ok()
}

fn rows(v: Option<&Value>, status: &'static str, date_key: &str, out: &mut Vec<IpoDeal>) {
    let Some(list) = v.and_then(|r| r.as_array()) else {
        return;
    };
    for r in list.iter() {
        let Some(company) = text(r.get("companyName")) else {
            continue;
        };
        let (price, price_range) = price(r.get("proposedSharePrice"));
        out.push(IpoDeal {
            status,
            deal_id: text(r.get("dealID")),
            symbol: text(r.get("proposedTickerSymbol")).filter(|s| s.len() <= 16),
            company,
            exchange: text(r.get("proposedExchange")),
            price,
            price_range,
            shares: amount(r.get("sharesOffered")),
            amount: amount(r.get("dollarValueOfSharesOffered")),
            date: us_date(r.get(date_key)),
        });
    }
}

/// Parses one calendar month.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body or a missing `data` object.
pub fn parse_ipo_calendar(body: &[u8]) -> Result<Vec<IpoDeal>, ProviderError> {
    let doc: Value = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(NASDAQ, "malformed IPO calendar"))?;
    let data = doc
        .get("data")
        .filter(|d| d.is_object())
        .ok_or_else(|| ProviderError::parse(NASDAQ, "missing `data` object"))?;
    let mut out = Vec::new();
    rows(
        data.get("priced").and_then(|p| p.get("rows")),
        "priced",
        "pricedDate",
        &mut out,
    );
    rows(
        data.get("upcoming")
            .and_then(|u| u.get("upcomingTable"))
            .and_then(|t| t.get("rows")),
        "upcoming",
        "expectedPriceDate",
        &mut out,
    );
    rows(
        data.get("filed").and_then(|f| f.get("rows")),
        "filed",
        "filedDate",
        &mut out,
    );
    rows(
        data.get("withdrawn").and_then(|w| w.get("rows")),
        "withdrawn",
        "withdrawDate",
        &mut out,
    );
    Ok(out)
}

/// The IPO calendar client (browser `User-Agent`, as the site requires).
#[derive(Debug, Clone)]
pub struct NasdaqIpo {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl NasdaqIpo {
    /// Client over the provider's registry gateway; `base` is [`NASDAQ_API`] in
    /// production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// Every deal of one calendar month.
    ///
    /// # Errors
    /// Gateway errors (`OptInRequired` while personal use is off) or parse errors.
    pub async fn month(&self, year: i16, month: i8) -> Result<Vec<IpoDeal>, ProviderError> {
        let req = GatewayRequest::new(NASDAQ, &format!("{}/api/ipo/calendar", self.base))?
            .with_user_agent(crate::personal::yahoo::BROWSER_USER_AGENT)?
            .with_query("date", format!("{year:04}-{month:02}"))
            .with_idempotent(true);
        parse_ipo_calendar(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn calendar_parses_every_table() {
        // Synthetic shape (never a vendor capture).
        let body = br#"{"data":{
          "priced":{"rows":[{"dealID":"1","proposedTickerSymbol":"XYZU","companyName":"Xyz Acquisition Corp",
            "proposedExchange":"NASDAQ Global","proposedSharePrice":"10.00","sharesOffered":"8,000,000",
            "pricedDate":"12/04/2026","dollarValueOfSharesOffered":"$80,000,000"}]},
          "upcoming":{"upcomingTable":{"rows":[{"dealID":"2","proposedTickerSymbol":"ABC","companyName":"Abc Inc",
            "proposedExchange":"NYSE","proposedSharePrice":"14.00-16.00","sharesOffered":"1,000,000",
            "expectedPriceDate":"12/11/2026","dollarValueOfSharesOffered":"$16,000,000"}]}},
          "filed":{"rows":[{"dealID":"3","proposedTickerSymbol":null,"companyName":"Def Ltd",
            "filedDate":"2/3/2026","dollarValueOfSharesOffered":"$75,000,000.00"}]},
          "withdrawn":{"rows":null}},"status":{"rCode":200}}"#;
        let deals = parse_ipo_calendar(body).unwrap();
        assert_eq!(deals.len(), 3);
        assert_eq!(deals[0].status, "priced");
        assert_eq!(deals[0].price, Some(10.0));
        assert_eq!(deals[0].shares, Some(8_000_000.0));
        assert_eq!(deals[0].amount, Some(80_000_000.0));
        assert_eq!(deals[0].date, Some(Date::constant(2026, 12, 4)));
        assert_eq!(deals[1].price, Some(15.0));
        assert_eq!(deals[1].price_range.as_deref(), Some("14.00-16.00"));
        assert_eq!(deals[2].symbol, None);
        assert_eq!(deals[2].date, Some(Date::constant(2026, 2, 3)));
        assert!(parse_ipo_calendar(br#"{"data":null}"#).is_err());
    }
}
