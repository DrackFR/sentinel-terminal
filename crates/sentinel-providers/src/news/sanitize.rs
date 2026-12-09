//! Deterministic text sanitization for `headline`, `summary` and `source`
//! (SPEC-0032 §4.7.3). Output is plain text; consumers render it as text, never HTML.
//!
//! Derived from the owner's Soar-Terminal `plain_text()` and `lead()` behaviour
//! (SOAR-030, §4.14), written fresh and extended with bidi and control removal.

use sentinel_core::news::{is_forbidden_text_char, HEADLINE_MAX_CHARS, SUMMARY_MAX_CHARS};

use super::error::ItemReject;

/// Elements whose contents are dropped with the tags.
///
/// `img` and `source` are listed because §4.7.3 names them, but they are also in
/// [`VOID`]: they never have contents, so only their tag (and its attributes, such as
/// `src` and `alt`) is dropped and skip mode is never entered for them.
const DROP_CONTENT: &[&str] = &[
    "script",
    "style",
    "img",
    "figure",
    "figcaption",
    "picture",
    "source",
    "iframe",
    "object",
];

/// Void elements: never have content, so never enter skip mode.
const VOID: &[&str] = &[
    "img", "source", "br", "hr", "meta", "link", "input", "wbr", "area", "base", "col", "embed",
    "param", "track",
];

/// Tags replaced by a space (block boundaries), so adjacent words stay apart.
const BLOCK: &[&str] = &[
    "p",
    "br",
    "div",
    "li",
    "ul",
    "ol",
    "tr",
    "td",
    "th",
    "table",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "hr",
    "section",
    "article",
    "header",
    "footer",
    "dd",
    "dt",
    "dl",
    "pre",
];

/// Fixed HTML named-entity table (step 2). Unknown named entities stay literal.
const HTML_ENTITIES: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("reg", '\u{ae}'),
    ("copy", '\u{a9}'),
    ("trade", '\u{2122}'),
    ("ndash", '\u{2013}'),
    ("mdash", '\u{2014}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("ldquo", '\u{201c}'),
    ("rdquo", '\u{201d}'),
    ("hellip", '\u{2026}'),
];

/// Characters stripped from the end of a cut lead before `…` is appended.
const LEAD_TRAILING: &[char] = &['.', ',', ';', ':', '\u{2026}', '-'];

/// Lead cut position (characters) and the minimum position of a usable space.
pub const LEAD_MAX_CHARS: usize = SUMMARY_MAX_CHARS;
/// A space at or before this character index is not used as a cut point.
pub const LEAD_MIN_SPACE: usize = 200;

/// Parses a tag starting at `s[0] == '<'`. Returns `(tag length in bytes, lowercase
/// name, is_end, self_closing)`, or `None` when `<` does not start markup.
fn parse_tag(s: &str) -> Option<(usize, String, bool, bool)> {
    let bytes = s.as_bytes();
    let next = *bytes.get(1)?;
    if next == b'!' || next == b'?' {
        // Comment, CDATA leftovers, declarations: drop up to the closing marker.
        let end = if s.starts_with("<!--") {
            s.find("-->").map(|p| p + 3)
        } else {
            s.find('>').map(|p| p + 1)
        };
        return Some((end.unwrap_or(s.len()), String::new(), false, false));
    }
    let is_end = next == b'/';
    let name_start = if is_end { 2 } else { 1 };
    if !bytes.get(name_start)?.is_ascii_alphabetic() {
        return None;
    }
    let mut i = name_start;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    let name = s[name_start..i].to_ascii_lowercase();
    // Find the closing '>' outside quoted attribute values.
    let mut quote: Option<u8> = None;
    let mut j = i;
    while j < bytes.len() {
        let b = bytes[j];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => {
                // `/>` closes the tag only right after the name, after whitespace or after
                // a quoted value: in `<iframe src=a/>` the `/` belongs to the value.
                let self_closing = j > i
                    && bytes[j - 1] == b'/'
                    && (j - 1 == i
                        || matches!(bytes[j - 2], b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\''));
                return Some((j + 1, name, is_end, self_closing));
            }
            None => {}
        }
        j += 1;
    }
    // Unterminated tag: drop the rest (fail safe).
    Some((s.len(), name, is_end, false))
}

/// Elements whose content is raw text in HTML: only their literal end tag ends them.
const RAW_TEXT: &[&str] = &["script", "style", "iframe"];

/// Byte offset just past the end tag `</name ...>` of a raw-text element in `lower`
/// (an ASCII-lowercased copy of the input) at or after `from`; `None` if absent.
fn raw_text_end(lower: &str, from: usize, name: &str) -> Option<usize> {
    let needle = format!("</{name}");
    let mut at = from;
    while let Some(pos) = lower.get(at..)?.find(&needle) {
        let after = at + pos + needle.len();
        let boundary = lower
            .as_bytes()
            .get(after)
            .is_none_or(|b| matches!(b, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'));
        if boundary {
            return Some(
                lower[after..]
                    .find('>')
                    .map_or(lower.len(), |p| after + p + 1),
            );
        }
        at = after;
    }
    None
}

/// Step 2a: strips tags, dropping the contents of [`DROP_CONTENT`] elements. The
/// contents of raw-text elements (`script`, `style`, `iframe`) end only at their literal
/// end tag, so a `<` inside a script never ends the drop early or late.
#[must_use]
pub fn strip_tags(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut skip: Option<(String, usize)> = None;
    let mut i = 0;
    while i < html.len() {
        if let Some((name, _)) = &skip {
            if RAW_TEXT.contains(&name.as_str()) {
                match raw_text_end(&lower, i, name) {
                    Some(end) => {
                        i = end;
                        skip = None;
                        continue;
                    }
                    None => break,
                }
            }
        }
        let rest = &html[i..];
        let Some(lt) = rest.find('<') else {
            if skip.is_none() {
                out.push_str(rest);
            }
            break;
        };
        if skip.is_none() {
            out.push_str(&rest[..lt]);
        }
        let tag_text = &rest[lt..];
        match parse_tag(tag_text) {
            None => {
                if skip.is_none() {
                    out.push('<');
                }
                i += lt + 1;
            }
            Some((len, name, is_end, self_closing)) => {
                i += lt + len;
                if let Some((skip_name, depth)) = skip.as_mut() {
                    if *skip_name == name && !self_closing {
                        if is_end {
                            *depth -= 1;
                            if *depth == 0 {
                                skip = None;
                            }
                        } else {
                            *depth += 1;
                        }
                    }
                    continue;
                }
                if BLOCK.contains(&name.as_str()) {
                    out.push(' ');
                }
                let drops = DROP_CONTENT.contains(&name.as_str());
                if drops && !is_end && !self_closing && !VOID.contains(&name.as_str()) {
                    skip = Some((name, 1));
                }
            }
        }
    }
    out
}

/// Step 2b: decodes the fixed HTML entity table and numeric references; unknown or
/// invalid references stay literal.
#[must_use]
pub fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        // Only the 12 bytes after `&` can hold a reference name: bounded search keeps
        // decoding linear in the field length.
        let window = &after.as_bytes()[..after.len().min(13)];
        let semi = window
            .iter()
            .position(|&b| b == b';')
            .filter(|&p| p > 0 && p <= 12);
        let decoded = semi.and_then(|p| {
            let name = &after[..p];
            if let Some(num) = name.strip_prefix('#') {
                let (digits, radix) = match num.strip_prefix(['x', 'X']) {
                    Some(h) => (h, 16),
                    None => (num, 10),
                };
                if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                    return None;
                }
                u32::from_str_radix(digits, radix)
                    .ok()
                    .filter(|&u| u != 0)
                    .and_then(char::from_u32)
                    .map(|c| (c, p))
            } else {
                HTML_ENTITIES
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, c)| (*c, p))
            }
        });
        match decoded {
            Some((c, p)) => {
                out.push(c);
                rest = &after[p + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Steps 3–4: removes controls (tab, newline and carriage return become a space), bidi
/// and zero-width characters; collapses whitespace; trims; removes a space before
/// `.`, `,`, `;`, `:`, `!`, `?`, `)`.
#[must_use]
pub fn clean_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        let c = if matches!(c, '\t' | '\n' | '\r') {
            ' '
        } else {
            c
        };
        if is_forbidden_text_char(c) {
            continue;
        }
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space && !matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')') {
            out.push(' ');
        }
        pending_space = false;
        out.push(c);
    }
    out
}

/// Steps 2–4 for one field.
#[must_use]
pub fn sanitize_text(raw: &str, html: bool) -> String {
    if html {
        clean_plain(&decode_html_entities(&strip_tags(raw)))
    } else {
        clean_plain(raw)
    }
}

/// Step 5 (lead cut): text of at most 300 characters is kept; otherwise the first 299
/// characters are taken (so the result, with `…`, never exceeds 300), cut at the last
/// space when that space is after position 200, stripped of trailing whitespace and
/// `.,;:…-`, and `…` is appended.
#[must_use]
pub fn lead_cut(text: &str) -> String {
    if text.chars().count() <= LEAD_MAX_CHARS {
        return text.to_owned();
    }
    let prefix: String = text.chars().take(LEAD_MAX_CHARS - 1).collect();
    let cut = match prefix.char_indices().rfind(|(_, c)| *c == ' ') {
        Some((byte, _)) if prefix[..byte].chars().count() > LEAD_MIN_SPACE => &prefix[..byte],
        _ => prefix.as_str(),
    };
    let trimmed = cut
        .trim_end()
        .trim_end_matches(|c: char| c.is_whitespace() || LEAD_TRAILING.contains(&c));
    format!("{trimmed}\u{2026}")
}

/// Headline: steps 2–4 and 6. Never truncated.
pub fn sanitize_headline(raw: &str, html: bool) -> Result<String, ItemReject> {
    let text = sanitize_text(raw, html);
    if text.is_empty() {
        return Err(ItemReject::MissingHeadline);
    }
    if text.chars().count() > HEADLINE_MAX_CHARS {
        return Err(ItemReject::HeadlineTooLong);
    }
    Ok(text)
}

/// Lead: steps 2–5; `None` when empty after sanitization.
#[must_use]
pub fn sanitize_lead(raw: &str, html: bool) -> Option<String> {
    let text = sanitize_text(raw, html);
    if text.is_empty() {
        return None;
    }
    let cut = lead_cut(&text);
    (!cut.is_empty() && cut != "\u{2026}").then_some(cut)
}
