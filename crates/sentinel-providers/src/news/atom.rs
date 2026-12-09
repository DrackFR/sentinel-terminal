//! Atom 1.0 reader over the XML guard (SPEC-0032 §4.7.2, §4.12.2).
//!
//! Reads `feed/@xml:lang` and, per `feed/entry`, only `@xml:lang`, `id`, `title` (with
//! its `type`), the first `link` whose `rel` is absent or `alternate`, `published`,
//! `updated`, and — only when the descriptor allows a lead — `summary`, else
//! `content`. While `lead_allowed` is false, `content` is never read. At most 500
//! entries are read; the rest are counted.

use super::descriptor::{FeedEntry, ParseContext, MAX_ITEMS_PER_RESPONSE};
use super::error::{NewsError, XmlError};
use super::rss::ParsedFeed;
use super::time::TimeFormat;
use super::xml::{
    append_capped, append_child_boundary, decode_xml_body, XmlGuard, XmlNode, XmlRoot,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Id,
    Title,
    Published,
    Updated,
    Summary,
    Content,
}

/// `type="html"` text and `type="xhtml"` child markup both go through the HTML
/// sanitization of §4.7.3 (tags stripped, `script`/`img`/... contents dropped).
fn is_html(type_attr: Option<&str>) -> bool {
    matches!(type_attr, Some("html" | "xhtml"))
}

/// Reads an Atom 1.0 document.
pub fn parse_atom(
    body: &[u8],
    capture_lead: bool,
    ctx: &ParseContext,
) -> Result<ParsedFeed, NewsError> {
    let text = decode_xml_body(body)?;
    let mut guard = XmlGuard::new(&text);
    let mut feed = ParsedFeed::default();
    let mut depth = 0usize;
    let mut entry: Option<FeedEntry> = None;
    let mut published: Option<String> = None;
    let mut updated: Option<String> = None;
    let mut summary: Option<(String, bool)> = None;
    let mut content: Option<(String, bool)> = None;
    let mut skipping = false;
    let mut truncated: u32 = 0;
    // (field, depth of the field element, html, buffer)
    let mut field: Option<(Field, usize, bool, String)> = None;
    while let Some(node) = guard.next_node()? {
        if guard.root() != Some(XmlRoot::Atom) {
            return Err(NewsError::Xml(XmlError::UnsupportedRoot));
        }
        match node {
            XmlNode::Start { ref name, .. } => {
                if let Some((_, d, html, buf)) = field.as_mut() {
                    if depth > *d {
                        append_child_boundary(buf, name, false, *html);
                    }
                }
                if depth == 0 {
                    feed.lang = node.attr("xml:lang").map(str::to_owned);
                } else if depth == 1 && name == "entry" {
                    if feed.entries.len() + usize::from(entry.is_some()) >= MAX_ITEMS_PER_RESPONSE {
                        truncated += 1;
                        skipping = true;
                    } else {
                        entry = Some(FeedEntry {
                            lang: node.attr("xml:lang").map(str::to_owned),
                            ..FeedEntry::default()
                        });
                        published = None;
                        updated = None;
                        summary = None;
                        content = None;
                    }
                } else if depth == 2 && !skipping && field.is_none() {
                    if let Some(e) = entry.as_mut() {
                        let html = is_html(node.attr("type"));
                        let f = match name.as_str() {
                            "id" => Some(Field::Id),
                            "title" => Some(Field::Title),
                            "published" => Some(Field::Published),
                            "updated" => Some(Field::Updated),
                            "summary" if capture_lead => Some(Field::Summary),
                            "content" if capture_lead => Some(Field::Content),
                            "link" => {
                                let rel = node.attr("rel").unwrap_or("alternate");
                                if rel == "alternate" && e.link.is_none() {
                                    e.link = node.attr("href").map(str::to_owned);
                                }
                                None
                            }
                            _ => None,
                        };
                        if let Some(f) = f {
                            field = Some((f, depth, html, String::new()));
                        }
                    }
                }
                depth += 1;
            }
            XmlNode::Text(t) => {
                if let Some((_, _, _, buf)) = field.as_mut() {
                    append_capped(buf, &t);
                }
            }
            XmlNode::End { name } => {
                depth = depth.saturating_sub(1);
                if let Some((f, d, html, mut buf)) = field.take() {
                    if d != depth {
                        if depth > d {
                            append_child_boundary(&mut buf, &name, true, html);
                        }
                        field = Some((f, d, html, buf));
                    } else if let Some(e) = entry.as_mut() {
                        match f {
                            Field::Id => {
                                e.key.get_or_insert(buf);
                            }
                            Field::Title => {
                                if e.title.is_none() {
                                    e.title = Some(buf);
                                    e.title_html = html;
                                }
                            }
                            Field::Published => {
                                published.get_or_insert(buf);
                            }
                            Field::Updated => {
                                updated.get_or_insert(buf);
                            }
                            Field::Summary => {
                                summary.get_or_insert((buf, html));
                            }
                            Field::Content => {
                                content.get_or_insert((buf, html));
                            }
                        }
                    }
                }
                if depth == 1 && name == "entry" {
                    if skipping {
                        skipping = false;
                    } else if let Some(mut e) = entry.take() {
                        e.time = published
                            .take()
                            .or_else(|| updated.take())
                            .map(|t| (t, TimeFormat::Rfc3339));
                        if let Some((lead, html)) = summary.take().or_else(|| content.take()) {
                            e.lead = Some(lead);
                            e.lead_html = html;
                        }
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

/// Reads an Atom 1.0 body and normalizes every entry with the descriptor's rules.
pub fn atom_candidates(
    d: &super::descriptor::NewsSourceDescriptor,
    body: &[u8],
    severity_hint: Option<u8>,
    ctx: &ParseContext,
) -> Result<Vec<super::descriptor::RawCandidate>, NewsError> {
    let feed = parse_atom(body, d.lead_allowed, ctx)?;
    Ok(feed
        .entries
        .iter()
        .filter_map(|e| {
            super::descriptor::normalize_entry(d, e, feed.lang.as_deref(), severity_hint, ctx)
        })
        .collect())
}
