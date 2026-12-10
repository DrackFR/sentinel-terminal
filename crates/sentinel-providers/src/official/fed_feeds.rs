//! Federal Reserve Board publications for `FEDS` (PersonalBB parity batch T): the
//! official, keyless RSS feeds of monetary-policy press releases (statements, minutes
//! notices, implementation notes), speeches and testimony, and each document's text
//! (the `<div id="article">` of its page, tags stripped). Public domain (US government
//! work). A document's `known_at` is its feed publication instant (Rule D3).

use std::sync::Arc;

use jiff::Timestamp;
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::news::sanitize::{decode_html_entities, strip_tags};

/// Provider id.
pub const FED_BOARD: &str = "federalreserve";
/// Feed root.
pub const FED_FEEDS: &str = "https://www.federalreserve.gov/feeds";
/// Most characters of a document kept for scoring.
pub const MAX_DOC_CHARS: usize = 200_000;

/// The feeds read: `(file, kind)`.
pub const FED_KINDS: [(&str, &str); 3] = [
    ("press_monetary.xml", "statement"),
    ("speeches.xml", "speech"),
    ("testimony.xml", "testimony"),
];

/// One feed item.
#[derive(Debug, Clone, PartialEq)]
pub struct FedItem {
    /// `statement`, `minutes`, `speech` or `testimony`.
    pub kind: &'static str,
    pub title: String,
    pub link: String,
    pub published: Timestamp,
    pub summary: Option<String>,
}

fn kind_of(feed_kind: &'static str, title: &str) -> &'static str {
    let t = title.to_ascii_lowercase();
    if feed_kind == "statement" && t.contains("minutes") {
        "minutes"
    } else {
        feed_kind
    }
}

/// Parses a Fed RSS feed (items with a title, an https link on federalreserve.gov and a
/// pubDate; anything else is skipped).
///
/// # Errors
/// [`ProviderError::Parse`] on malformed XML.
pub fn parse_feed(body: &[u8], feed_kind: &'static str) -> Result<Vec<FedItem>, ProviderError> {
    let mut reader = Reader::from_reader(body);
    reader.config_mut().trim_text(true);
    let mut out = Vec::new();
    let mut in_item = false;
    let mut field: Option<String> = None;
    let (mut title, mut link, mut date, mut desc) =
        (String::new(), String::new(), String::new(), String::new());
    let mut buf = Vec::new();
    loop {
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| ProviderError::parse(FED_BOARD, format!("feed xml: {e}")))?;
        match ev {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if name == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    date.clear();
                    desc.clear();
                } else if in_item {
                    field = Some(name);
                }
            }
            Event::Text(t) => {
                if let (true, Some(f)) = (in_item, field.as_deref()) {
                    let s = t.as_ref().to_owned();
                    let s = decode_html_entities(&s);
                    match f {
                        "title" => title.push_str(&s),
                        "link" => link.push_str(&s),
                        "pubdate" => date.push_str(&s),
                        "description" => desc.push_str(&s),
                        _ => {}
                    }
                }
            }
            Event::CData(t) => {
                if let (true, Some(f)) = (in_item, field.as_deref()) {
                    let s = t.as_ref().to_owned();
                    match f {
                        "title" => title.push_str(&s),
                        "description" => desc.push_str(&s),
                        _ => {}
                    }
                }
            }
            Event::End(e) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if name == "item" {
                    in_item = false;
                    // The weekday is redundant and sometimes wrong in feeds: parse without it.
                    let bare = date
                        .trim()
                        .split_once(',')
                        .map_or(date.trim(), |(_, rest)| rest.trim());
                    let published = jiff::fmt::rfc2822::parse(bare).map(|z| z.timestamp());
                    let link = link.trim().to_owned();
                    if let (Ok(published), false) = (published, title.trim().is_empty()) {
                        if link.starts_with("https://www.federalreserve.gov/") {
                            let summary = strip_tags(&desc).trim().to_owned();
                            out.push(FedItem {
                                kind: kind_of(feed_kind, &title),
                                title: title.trim().chars().take(300).collect(),
                                link,
                                published,
                                summary: (!summary.is_empty())
                                    .then(|| summary.chars().take(600).collect()),
                            });
                        }
                    }
                } else {
                    field = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.published));
    Ok(out)
}

/// The plain text of a document page: the `id="article"` block when present, else the
/// body, tags stripped and whitespace collapsed.
#[must_use]
pub fn page_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let start = lower
        .find("id=\"article\"")
        .or_else(|| lower.find("<body"))
        .map_or(0, |at| lower[at..].find('>').map_or(at, |gt| at + gt + 1));
    let end = lower[start..]
        .find("id=\"lastupdate\"")
        .map_or(html.len(), |e| start + e);
    let text = strip_tags(html.get(start..end).unwrap_or(html));
    let mut out = String::with_capacity(text.len());
    for w in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.len() >= MAX_DOC_CHARS {
            break;
        }
    }
    out
}

/// The client.
#[derive(Debug, Clone)]
pub struct FedFeeds {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl FedFeeds {
    /// Client over `gateway`; `base` is [`FED_FEEDS`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// One feed's items, newest first.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn feed(
        &self,
        file: &str,
        kind: &'static str,
    ) -> Result<Vec<FedItem>, ProviderError> {
        let req =
            GatewayRequest::new(FED_BOARD, &format!("{}/{file}", self.base))?.with_idempotent(true);
        parse_feed(&self.gateway.get(&req).await?.body, kind)
    }

    /// A document's text (only federalreserve.gov links).
    ///
    /// # Errors
    /// [`ProviderError::Unsupported`] for another host; gateway errors.
    pub async fn document(&self, link: &str) -> Result<String, ProviderError> {
        if !link.starts_with("https://www.federalreserve.gov/") {
            return Err(ProviderError::Unsupported(
                "not a federalreserve.gov link".into(),
            ));
        }
        let req = GatewayRequest::new(FED_BOARD, link)?.with_idempotent(true);
        let body = self.gateway.get(&req).await?.body;
        Ok(page_text(&String::from_utf8_lossy(&body)))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn feed_items_and_page_text() {
        let xml = br#"<?xml version="1.0"?><rss version="2.0"><channel><title>x</title>
<item><title>Minutes of the Federal Open Market Committee, October 28-29, 2026</title>
<link>https://www.federalreserve.gov/newsevents/pressreleases/monetary20261119a.htm</link>
<description><![CDATA[<p>Minutes released</p>]]></description>
<pubDate>Wed, 19 Nov 2026 19:00:00 GMT</pubDate></item>
<item><title>Elsewhere</title><link>https://example.com/x</link><pubDate>Wed, 19 Nov 2026 19:00:00 GMT</pubDate></item>
</channel></rss>"#;
        let items = parse_feed(xml, "statement").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "minutes");
        assert_eq!(items[0].summary.as_deref(), Some("Minutes released"));
        let html = r#"<html><body><nav>menu</nav><div id="article"><p>Inflation remains elevated.</p></div><div id="lastUpdate">x</div></body></html>"#;
        assert_eq!(page_text(html), "Inflation remains elevated.");
    }
}
