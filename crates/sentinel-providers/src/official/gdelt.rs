//! GDELT DOC 2.0 API (`GEO`; PersonalBB `sources/gdelt.py`, the geopolitics layer of
//! `MAPS` / `KRNS`): free, keyless, `https://api.gdeltproject.org/api/v2/doc/doc`.
//! GDELT asks for at most one request every five seconds.
//!
//! * `mode=artlist`: recent articles — title, link, domain, language, source country and
//!   the time GDELT saw it (`seendate`, its publication instant here, Rule D3). Titles
//!   and links only, never the text.
//! * `mode=timelinetone` / `mode=timelinevol`: the daily average tone and the share of
//!   global coverage of the query.

use std::sync::Arc;

use jiff::Timestamp;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id.
pub const GDELT: &str = "gdelt";
/// API URL.
pub const GDELT_DOC_API: &str = "https://api.gdeltproject.org/api/v2/doc/doc";
/// Most articles asked.
pub const MAX_ARTICLES: u32 = 250;

/// One article.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdeltArticle {
    pub seen: Timestamp,
    pub title: String,
    pub url: String,
    pub domain: Option<String>,
    pub language: Option<String>,
    pub country: Option<String>,
}

/// One timeline point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GdeltPoint {
    pub at: Timestamp,
    pub value: f64,
}

/// `YYYYMMDDTHHMMSSZ` → instant.
#[must_use]
pub fn parse_stamp(s: &str) -> Option<Timestamp> {
    let s = s.trim().trim_end_matches('Z');
    if s.len() != 15 || s.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let iso = format!(
        "{}-{}-{}T{}:{}:{}Z",
        s.get(0..4)?,
        s.get(4..6)?,
        s.get(6..8)?,
        s.get(9..11)?,
        s.get(11..13)?,
        s.get(13..15)?
    );
    iso.parse().ok()
}

/// Parses an `artlist` answer, newest first.
///
/// # Errors
/// [`ProviderError::Parse`] (GDELT answers its rate-limit notice as plain text).
pub fn parse_articles(body: &[u8]) -> Result<Vec<GdeltArticle>, ProviderError> {
    let d = doc(body, GDELT)?;
    let Some(list) = d.get("articles").and_then(|v| v.as_array()) else {
        // A query without matches answers `{}`.
        return Ok(Vec::new());
    };
    let mut out: Vec<GdeltArticle> = list
        .iter()
        .filter_map(|a| {
            let url = text(a.get("url"))
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))?;
            Some(GdeltArticle {
                seen: parse_stamp(a.get("seendate").and_then(|v| v.as_str())?)?,
                title: text(a.get("title"))?,
                url,
                domain: text(a.get("domain")),
                language: text(a.get("language")),
                country: text(a.get("sourcecountry")),
            })
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.seen));
    Ok(out)
}

/// Parses a `timelinetone` / `timelinevol` answer (the first series), ascending.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_timeline(body: &[u8]) -> Result<Vec<GdeltPoint>, ProviderError> {
    let d = doc(body, GDELT)?;
    let Some(series) = d.get("timeline").and_then(|v| v.as_array()) else {
        return Ok(Vec::new());
    };
    let Some(first) = series.iter().next() else {
        return Ok(Vec::new());
    };
    let mut out: Vec<GdeltPoint> = first
        .get("data")
        .and_then(|v| v.as_array())
        .map(|data| {
            data.iter()
                .filter_map(|p| {
                    Some(GdeltPoint {
                        at: parse_stamp(p.get("date").and_then(|v| v.as_str())?)?,
                        value: num(p.get("value"))?,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|p| p.at);
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct Gdelt {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl Gdelt {
    /// Client over `gateway` (one request per five seconds); `url` is
    /// [`GDELT_DOC_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    fn req(
        &self,
        query: &str,
        mode: &str,
        timespan: &str,
    ) -> Result<GatewayRequest, ProviderError> {
        Ok(GatewayRequest::new(GDELT, &self.url)?
            .with_query("query", query)
            .with_query("mode", mode)
            .with_query("format", "json")
            .with_query("timespan", timespan)
            .with_idempotent(true))
    }

    /// The latest `max` articles of `query` over `timespan` (e.g. `7d`).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn articles(
        &self,
        query: &str,
        timespan: &str,
        max: u32,
    ) -> Result<Vec<GdeltArticle>, ProviderError> {
        let req = self
            .req(query, "artlist", timespan)?
            .with_query("maxrecords", max.clamp(1, MAX_ARTICLES).to_string())
            .with_query("sort", "datedesc");
        parse_articles(&self.gateway.get(&req).await?.body)
    }

    /// The daily timeline of `query`: `tone` (average tone) or `vol` (share of coverage, %).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn timeline(
        &self,
        query: &str,
        kind: &str,
        timespan: &str,
    ) -> Result<Vec<GdeltPoint>, ProviderError> {
        let mode = if kind == "tone" {
            "timelinetone"
        } else {
            "timelinevol"
        };
        let req = self
            .req(query, mode, timespan)?
            .with_query("timelinesmooth", "0");
        parse_timeline(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn articles_and_timelines_parse() {
        let a = parse_articles(
            br#"{"articles":[{"url":"https://x.example/a","title":"Old","seendate":"20261209T100000Z","domain":"x.example","language":"English","sourcecountry":"France"},
            {"url":"https://x.example/b","title":"New","seendate":"20261210T150000Z"},
            {"url":"javascript:x","title":"Bad","seendate":"20261210T150000Z"}]}"#,
        )
        .unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].title, "New");
        assert_eq!(a[1].country.as_deref(), Some("France"));
        assert!(parse_articles(b"{}").unwrap().is_empty());
        assert!(parse_articles(b"Please limit requests to one every 5 seconds").is_err());
        let t = parse_timeline(
            br#"{"query_details":{},"timeline":[{"series":"Average Tone","data":[{"date":"20261209T000000Z","value":-2.5},{"date":"20261208T000000Z","value":-1}]}]}"#,
        )
        .unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[1].value, -2.5);
        assert_eq!(
            parse_stamp("20261208T000000Z").unwrap().to_string(),
            "2026-12-08T00:00:00Z"
        );
    }
}
