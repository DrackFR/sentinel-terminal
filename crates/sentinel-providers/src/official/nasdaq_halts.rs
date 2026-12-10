//! Nasdaq Trader trade halts RSS (`HALT`, SPEC-0021 Amendment A7): the official, public,
//! keyless feed `https://www.nasdaqtrader.com/rss.aspx?feed=tradehalts` (current and
//! recent halts of every US listing venue's securities halted by Nasdaq).
//!
//! The body goes through the fail-closed news XML guard ([`crate::news::xml`]: no
//! DOCTYPE, no custom entities, bounded depth and size). Each `<item>` carries
//! `ndaq:` fields; halt and resumption times are New York wall-clock times, converted
//! with `jiff` (DST-aware, `.later()` on ambiguity, Rule D3), never read as UTC.

use std::sync::Arc;

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::Timestamp;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::news::xml::{decode_xml_body, XmlGuard, XmlNode};

/// The feed URL.
pub const HALTS_URL: &str = "https://www.nasdaqtrader.com/rss.aspx?feed=tradehalts";
/// Provider id used in errors and provenance.
pub const NASDAQ_TRADER: &str = "nasdaq_trader";
/// Most items read from one feed.
const MAX_ITEMS: usize = 1_000;

/// One halt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeHalt {
    pub symbol: String,
    pub name: Option<String>,
    pub market: Option<String>,
    pub reason: String,
    pub halted_at: Option<Timestamp>,
    pub resume_quote_at: Option<Timestamp>,
    pub resume_trade_at: Option<Timestamp>,
}

fn us_date(text: &str) -> Option<Date> {
    let mut parts = text.trim().split('/');
    let m: i8 = parts.next()?.trim().parse().ok()?;
    let d: i8 = parts.next()?.trim().parse().ok()?;
    let y: i16 = parts.next()?.trim().parse().ok()?;
    Date::new(y, m, d).ok()
}

fn wall_time(text: &str) -> Option<Time> {
    let t = text.trim();
    let mut parts = t.split(':');
    let h: i8 = parts.next()?.parse().ok()?;
    let m: i8 = parts.next()?.parse().ok()?;
    let sec = parts.next().unwrap_or("0");
    let (s, frac) = sec.split_once('.').unwrap_or((sec, ""));
    let s: i8 = s.parse().ok()?;
    let ms: i32 = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(3).collect();
        format!("{digits:0<3}").parse().ok()?
    };
    Time::new(h, m, s, ms * 1_000_000).ok()
}

/// A New York wall-clock date and time as an instant (`.later()` on a DST fold).
fn new_york(date: Option<&str>, time: Option<&str>) -> Option<Timestamp> {
    let date = us_date(date?)?;
    let time = wall_time(time.filter(|t| !t.trim().is_empty())?)?;
    let tz = TimeZone::get("America/New_York").ok()?;
    tz.to_ambiguous_timestamp(DateTime::from_parts(date, time))
        .later()
        .ok()
}

#[derive(Default)]
struct Item {
    fields: Vec<(String, String)>,
}

impl Item {
    fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.trim().is_empty())
    }
}

/// Parses the halts feed. Items without a symbol or reason code are dropped.
///
/// # Errors
/// [`ProviderError::Parse`] when the XML guard refuses the body or it is not RSS.
pub fn parse_halts(body: &[u8]) -> Result<Vec<TradeHalt>, ProviderError> {
    let bad = |_| ProviderError::parse(NASDAQ_TRADER, "malformed halts feed");
    let text = decode_xml_body(body).map_err(bad)?;
    let mut guard = XmlGuard::new(&text);
    let mut items = Vec::new();
    let mut current: Option<Item> = None;
    let mut field: Option<String> = None;
    let mut value = String::new();
    while let Some(node) = guard
        .next_node()
        .map_err(|_| ProviderError::parse(NASDAQ_TRADER, "malformed halts feed"))?
    {
        match node {
            XmlNode::Start { name, .. } => {
                if name == "item" {
                    current = Some(Item::default());
                } else if current.is_some() {
                    field = Some(name.rsplit(':').next().unwrap_or(&name).to_owned());
                    value.clear();
                }
            }
            XmlNode::Text(t) => {
                if field.is_some() && value.len() < 512 {
                    value.push_str(&t);
                }
            }
            XmlNode::End { name } => {
                if name == "item" {
                    if let Some(item) = current.take() {
                        items.push(item);
                        if items.len() >= MAX_ITEMS {
                            break;
                        }
                    }
                } else if let (Some(item), Some(f)) = (current.as_mut(), field.take()) {
                    item.fields.push((f, value.trim().to_owned()));
                    value.clear();
                }
            }
        }
    }
    let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(items
        .iter()
        .filter_map(|item| {
            let symbol = item
                .get("IssueSymbol")
                .or_else(|| item.get("title"))?
                .trim();
            let reason = item.get("ReasonCode")?.trim();
            let symbol_ok = !symbol.is_empty()
                && symbol.len() <= 16
                && symbol
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-/ ".contains(&b));
            if !symbol_ok || reason.len() > 16 {
                return None;
            }
            let resume_date = item.get("ResumptionDate");
            Some(TradeHalt {
                symbol: symbol.to_owned(),
                name: item.get("IssueName").map(clean),
                market: item.get("Market").map(clean),
                reason: reason.to_owned(),
                halted_at: new_york(item.get("HaltDate"), item.get("HaltTime")),
                resume_quote_at: new_york(resume_date, item.get("ResumptionQuoteTime")),
                resume_trade_at: new_york(resume_date, item.get("ResumptionTradeTime")),
            })
        })
        .collect())
}

/// The halts feed client.
#[derive(Debug, Clone)]
pub struct NasdaqHalts {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl NasdaqHalts {
    /// Client over `gateway`; `url` is [`HALTS_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    /// The current halts.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn fetch(&self) -> Result<Vec<TradeHalt>, ProviderError> {
        let req = GatewayRequest::new(NASDAQ_TRADER, &self.url)?.with_idempotent(true);
        parse_halts(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    // Synthetic feed (never a vendor capture).
    const FEED: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel><title>Halts</title>
<item><title>XYZ</title><ndaq:HaltDate>12/08/2026</ndaq:HaltDate>
<ndaq:HaltTime>10:15:30.250</ndaq:HaltTime><ndaq:IssueSymbol>XYZ</ndaq:IssueSymbol>
<ndaq:IssueName>Xyz  Corp</ndaq:IssueName><ndaq:Market>NASDAQ</ndaq:Market>
<ndaq:ReasonCode>LUDP</ndaq:ReasonCode><ndaq:PauseThresholdPrice />
<ndaq:ResumptionDate>12/08/2026</ndaq:ResumptionDate>
<ndaq:ResumptionQuoteTime>10:20:30</ndaq:ResumptionQuoteTime>
<ndaq:ResumptionTradeTime>10:20:30</ndaq:ResumptionTradeTime>
<description><![CDATA[<table></table>]]></description></item>
<item><title>ABC</title><ndaq:HaltDate>07/01/2026</ndaq:HaltDate><ndaq:HaltTime>09:00:00</ndaq:HaltTime>
<ndaq:IssueSymbol>ABC</ndaq:IssueSymbol><ndaq:ReasonCode>T1</ndaq:ReasonCode>
<ndaq:ResumptionDate /><ndaq:ResumptionTradeTime /></item>
<item><title>NOREASON</title></item>
</channel></rss>";

    #[test]
    fn halts_convert_new_york_wall_clock_with_dst() {
        let halts = parse_halts(FEED.as_bytes()).unwrap();
        assert_eq!(halts.len(), 2);
        let xyz = &halts[0];
        assert_eq!(xyz.symbol, "XYZ");
        assert_eq!(xyz.name.as_deref(), Some("Xyz Corp"));
        assert_eq!(xyz.reason, "LUDP");
        // December: EST (UTC−5).
        assert_eq!(
            xyz.halted_at.unwrap().to_string(),
            "2026-12-08T15:15:30.25Z"
        );
        assert_eq!(
            xyz.resume_trade_at.unwrap().to_string(),
            "2026-12-08T15:20:30Z"
        );
        // July: EDT (UTC−4); no resumption yet.
        let abc = &halts[1];
        assert_eq!(abc.halted_at.unwrap().to_string(), "2026-07-01T13:00:00Z");
        assert_eq!(abc.resume_trade_at, None);
    }

    #[test]
    fn halts_refuse_a_doctype() {
        let evil =
            b"<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><rss version=\"2.0\"></rss>";
        assert!(parse_halts(evil).is_err());
    }
}
