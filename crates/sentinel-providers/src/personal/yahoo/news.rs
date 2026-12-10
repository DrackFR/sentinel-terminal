//! Ticker news (`/v1/finance/search?newsCount=`) and trending tickers
//! (`/v1/finance/trending/{region}`) for the `N` and `TREND` monitors (SPEC-0021
//! Amendment A7). Personal use only: display references, never stored.
//!
//! Headlines are plain text (never parsed as HTML); a link must be `https://`, else the
//! item is dropped. Yahoo publishes `providerPublishTime` (unix seconds) per story.

use jiff::Timestamp;
use serde::Deserialize;

use super::PROVIDER;
use crate::error::ProviderError;

/// One story about a ticker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YahooNewsItem {
    /// Vendor story id.
    pub id: String,
    pub title: String,
    pub publisher: Option<String>,
    /// `https://` link to the story.
    pub link: String,
    pub published_at: Timestamp,
    /// Tickers the vendor relates to the story.
    pub related: Vec<String>,
}

#[derive(Deserialize)]
struct SearchEnvelope {
    #[serde(default)]
    news: Vec<WireNews>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireNews {
    uuid: Option<String>,
    title: Option<String>,
    publisher: Option<String>,
    link: Option<String>,
    provider_publish_time: Option<i64>,
    #[serde(default)]
    related_tickers: Vec<String>,
}

fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses the `news` array of a `/v1/finance/search` body. Items without an id, title,
/// `https://` link or publication time are dropped.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_news(body: &[u8]) -> Result<Vec<YahooNewsItem>, ProviderError> {
    let env: SearchEnvelope = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "malformed search body"))?;
    Ok(env
        .news
        .into_iter()
        .filter_map(|n| {
            let link = n
                .link
                .filter(|l| l.starts_with("https://") && l.len() <= 2_048)?;
            let title = clean(&n.title?);
            if title.is_empty() {
                return None;
            }
            Some(YahooNewsItem {
                id: n.uuid.filter(|u| !u.is_empty() && u.len() <= 128)?,
                title,
                publisher: n.publisher.map(|p| clean(&p)).filter(|p| !p.is_empty()),
                link,
                published_at: Timestamp::from_second(n.provider_publish_time?).ok()?,
                related: n
                    .related_tickers
                    .into_iter()
                    .filter(|t| t.len() <= 24)
                    .collect(),
            })
        })
        .collect())
}

#[derive(Deserialize)]
struct TrendingEnvelope {
    finance: Option<TrendingFinance>,
}

#[derive(Deserialize)]
struct TrendingFinance {
    #[serde(default)]
    result: Vec<TrendingResult>,
}

#[derive(Deserialize)]
struct TrendingResult {
    #[serde(default)]
    quotes: Vec<TrendingQuote>,
}

#[derive(Deserialize)]
struct TrendingQuote {
    symbol: Option<String>,
}

/// Parses a `/v1/finance/trending/{region}` body into symbols, most trending first.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_trending(body: &[u8]) -> Result<Vec<String>, ProviderError> {
    let env: TrendingEnvelope = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "malformed trending body"))?;
    let finance = env
        .finance
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing `finance` object"))?;
    let mut out: Vec<String> = Vec::new();
    for q in finance.result.into_iter().flat_map(|r| r.quotes) {
        if let Some(s) = q.symbol.filter(|s| super::validate_yahoo_symbol(s).is_ok()) {
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn news_keeps_https_stories_with_a_time() {
        let body = br#"{"quotes":[],"news":[
          {"uuid":"a-1","title":"  Synthetic   headline ","publisher":"Wire","link":"https://example.org/a",
           "providerPublishTime":1796856708,"relatedTickers":["XYZ","ABC"]},
          {"uuid":"a-2","title":"No link","link":"http://example.org/b","providerPublishTime":1},
          {"uuid":"a-3","title":"No time","link":"https://example.org/c"}]}"#;
        let items = parse_news(body).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Synthetic headline");
        assert_eq!(items[0].related, ["XYZ", "ABC"]);
        assert_eq!(items[0].published_at.as_second(), 1_796_856_708);
        assert!(parse_news(b"{}").unwrap().is_empty());
        assert!(parse_news(b"[").is_err());
    }

    #[test]
    fn trending_lists_valid_unique_symbols_in_order() {
        let body = br#"{"finance":{"result":[{"count":3,"quotes":[{"symbol":"XYZ"},
            {"symbol":"bad symbol!"},{"symbol":"ABC"},{"symbol":"XYZ"}]}],"error":null}}"#;
        assert_eq!(parse_trending(body).unwrap(), ["XYZ", "ABC"]);
        assert!(parse_trending(b"{}").is_err());
    }
}
