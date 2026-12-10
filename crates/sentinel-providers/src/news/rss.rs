//! RSS 2.0 reader over the XML guard (SPEC-0032 §4.7.2, §4.12.2).
//!
//! Reads `rss/channel/language` and, per `rss/channel/item`, only `title`, `link`,
//! `guid`, `pubDate`, `dc:date` and (when the descriptor allows a lead) `description`.
//! Every other element, including `dc:creator`, enclosures and media tags, is skipped
//! without keeping its text. At most 500 items are read; the rest are counted.

use super::descriptor::{FeedEntry, ParseContext, MAX_ITEMS_PER_RESPONSE};
use super::error::{NewsError, XmlError};
use super::time::TimeFormat;
use super::xml::{
    append_capped, append_child_boundary, decode_xml_body, XmlGuard, XmlNode, XmlRoot,
};

/// Result of reading one feed document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFeed {
    /// Feed-level language tag (RSS `channel/language`, Atom `feed/@xml:lang`).
    pub lang: Option<String>,
    /// Entries in document order (at most 500).
    pub entries: Vec<FeedEntry>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Link,
    Guid,
    Description,
    PubDate,
    DcDate,
    Language,
}

/// Reads an RSS 2.0 document.
pub fn parse_rss(
    body: &[u8],
    capture_lead: bool,
    lead_html: bool,
    ctx: &ParseContext,
) -> Result<ParsedFeed, NewsError> {
    parse_rss_guarded(body, capture_lead, lead_html, false, ctx)
}

/// Reads an RSS 2.0, 0.91/0.92 or 1.0 (`rdf:RDF`) document through the lenient guard
/// (personal-use media feeds only; see [`XmlGuard::lenient`]).
pub fn parse_rss_lenient(
    body: &[u8],
    capture_lead: bool,
    lead_html: bool,
    ctx: &ParseContext,
) -> Result<ParsedFeed, NewsError> {
    parse_rss_guarded(body, capture_lead, lead_html, true, ctx)
}

fn parse_rss_guarded(
    body: &[u8],
    capture_lead: bool,
    lead_html: bool,
    lenient: bool,
    ctx: &ParseContext,
) -> Result<ParsedFeed, NewsError> {
    let text = decode_xml_body(body)?;
    let mut guard = if lenient {
        XmlGuard::lenient(&text)
    } else {
        XmlGuard::new(&text)
    };
    // Depth of `item`: 2 under `rss/channel`, 1 under an RSS 1.0 `rdf:RDF` root.
    let mut item_depth = 2usize;
    let mut feed = ParsedFeed::default();
    let mut path: Vec<String> = Vec::new();
    let mut entry: Option<FeedEntry> = None;
    let mut pub_date: Option<String> = None;
    let mut dc_date: Option<String> = None;
    let mut skipping_item = false;
    let mut truncated: u32 = 0;
    // (field, depth of the field element, buffer)
    let mut field: Option<(Field, usize, String)> = None;
    while let Some(node) = guard.next_node()? {
        if !matches!(guard.root(), Some(XmlRoot::Rss | XmlRoot::Rdf)) {
            return Err(NewsError::Xml(XmlError::UnsupportedRoot));
        }
        match node {
            XmlNode::Start { name, .. } => {
                let depth = path.len();
                if let Some((f, d, buf)) = field.as_mut() {
                    if depth > *d {
                        let html = *f == Field::Description && lead_html;
                        append_child_boundary(buf, &name, false, html);
                    }
                }
                let in_channel = path.len() == 2 && path[0] == "rss" && path[1] == "channel";
                let in_rdf = path.len() == 1 && path[0] == "rdf:RDF";
                if (in_channel || in_rdf) && name == "item" {
                    item_depth = path.len();
                    if feed.entries.len() + usize::from(entry.is_some()) >= MAX_ITEMS_PER_RESPONSE {
                        truncated += 1;
                        skipping_item = true;
                    } else {
                        entry = Some(FeedEntry::default());
                        pub_date = None;
                        dc_date = None;
                    }
                } else if in_channel && name == "language" && feed.lang.is_none() {
                    field = Some((Field::Language, depth, String::new()));
                } else if entry.is_some()
                    && !skipping_item
                    && depth == item_depth + 1
                    && field.is_none()
                {
                    let f = match name.as_str() {
                        "title" => Some(Field::Title),
                        "link" => Some(Field::Link),
                        "guid" => Some(Field::Guid),
                        "description" if capture_lead => Some(Field::Description),
                        "pubDate" => Some(Field::PubDate),
                        "dc:date" => Some(Field::DcDate),
                        _ => None,
                    };
                    if let Some(f) = f {
                        field = Some((f, depth, String::new()));
                    }
                }
                path.push(name);
            }
            XmlNode::Text(t) => {
                if let Some((_, _, buf)) = field.as_mut() {
                    append_capped(buf, &t);
                }
            }
            XmlNode::End { name } => {
                path.pop();
                let depth = path.len();
                if let Some((f, d, mut buf)) = field.take() {
                    if d != depth {
                        if depth > d {
                            let html = f == Field::Description && lead_html;
                            append_child_boundary(&mut buf, &name, true, html);
                        }
                        field = Some((f, d, buf));
                    } else {
                        store(
                            f,
                            buf,
                            &mut feed,
                            entry.as_mut(),
                            &mut pub_date,
                            &mut dc_date,
                        );
                    }
                }
                if depth == item_depth && name == "item" {
                    if skipping_item {
                        skipping_item = false;
                    } else if let Some(mut e) = entry.take() {
                        e.time = pub_date
                            .take()
                            .map(|t| (t, TimeFormat::Rfc2822))
                            .or_else(|| dc_date.take().map(|t| (t, TimeFormat::DcDate)));
                        e.lead_html = lead_html;
                        feed.entries.push(e);
                    }
                }
            }
        }
    }
    for _ in 0..feed.entries.len() {
        ctx.seen();
    }
    ctx.truncated(truncated);
    Ok(feed)
}

fn store(
    f: Field,
    buf: String,
    feed: &mut ParsedFeed,
    entry: Option<&mut FeedEntry>,
    pub_date: &mut Option<String>,
    dc_date: &mut Option<String>,
) {
    if f == Field::Language {
        feed.lang = Some(buf);
        return;
    }
    if f == Field::PubDate {
        pub_date.get_or_insert(buf);
        return;
    }
    if f == Field::DcDate {
        dc_date.get_or_insert(buf);
        return;
    }
    let Some(e) = entry else {
        return;
    };
    let slot = match f {
        Field::Title => &mut e.title,
        Field::Link => &mut e.link,
        Field::Guid => &mut e.key,
        Field::Description => &mut e.lead,
        _ => return,
    };
    if slot.is_none() {
        *slot = Some(buf);
    }
}

/// Reads an RSS 2.0 body and normalizes every entry with the descriptor's rules.
pub fn rss_candidates(
    d: &super::descriptor::NewsSourceDescriptor,
    body: &[u8],
    severity_hint: Option<u8>,
    ctx: &ParseContext,
) -> Result<Vec<super::descriptor::RawCandidate>, NewsError> {
    let feed = parse_rss(body, d.lead_allowed, d.html_description, ctx)?;
    Ok(feed
        .entries
        .iter()
        .filter_map(|e| {
            super::descriptor::normalize_entry(d, e, feed.lang.as_deref(), severity_hint, ctx)
        })
        .collect())
}
