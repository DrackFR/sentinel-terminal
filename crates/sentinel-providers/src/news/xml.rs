//! Fail-closed XML guard over `quick-xml` (SPEC-0032 §4.7.2).
//!
//! The body is first decoded to UTF-8 ([`decode_xml_body`]): UTF-8 (BOM optional)
//! without a declared encoding or with `utf-8`; `iso-8859-1`, `latin1` and
//! `windows-1252` through `encoding_rs`; anything else is refused, and invalid UTF-8 is
//! never repaired. [`XmlGuard`] then pulls `quick-xml` events and refuses, before any
//! element or text node reaches the reader:
//!
//! - any `<!DOCTYPE` (internal subsets, external entities and nested entity
//!   definitions are all refused by this one rule; no entity is ever expanded);
//! - any entity reference other than the five predefined ones, and any numeric
//!   character reference naming a character XML 1.0 forbids;
//! - any processing instruction other than the leading XML declaration;
//! - element depth above 32, more than 200,000 parse events, attribute values above
//!   8,192 bytes, and any root other than `<rss version="2.0">` or an Atom `<feed>`.
//!
//! A text node (consecutive text, CDATA and references between two markup events) is
//! cut to the largest UTF-8 boundary at or below 65,536 bytes; that is not an error.

use std::borrow::Cow;
use std::collections::VecDeque;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::error::{NewsError, XmlError};

/// Maximum element depth (the root is depth 1).
pub const MAX_DEPTH: usize = 32;
/// Maximum parse events per document.
pub const MAX_EVENTS: u64 = 200_000;
/// Maximum attribute value length in bytes (raw and decoded).
pub const MAX_ATTRIBUTE_BYTES: usize = 8_192;
/// Maximum attributes on one element (a 2 MiB start tag could otherwise carry about
/// 200k attributes within every other limit); more is `Malformed`.
pub const MAX_ATTRIBUTES: usize = 128;
/// Maximum text node length in bytes before sanitization.
pub const MAX_TEXT_BYTES: usize = 65_536;
/// The Atom 1.0 namespace.
pub const ATOM_NS: &str = "http://www.w3.org/2005/Atom";

/// Longest XML declaration scanned for an `encoding` pseudo-attribute.
const MAX_DECL_BYTES: usize = 512;

/// Accepted document roots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlRoot {
    /// `<rss version="2.0">`.
    Rss,
    /// Atom 1.0 `<feed xmlns="http://www.w3.org/2005/Atom">`.
    Atom,
    /// RSS 1.0 `<rdf:RDF>` (lenient guard only, personal-use media feeds).
    Rdf,
}

/// One node delivered to a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    /// Start tag (an empty element is delivered as `Start` then `End`).
    Start {
        /// Qualified name, e.g. `item`, `dc:creator`.
        name: String,
        /// Attributes `(qualified name, decoded value)`.
        attrs: Vec<(String, String)>,
    },
    /// End tag.
    End {
        /// Qualified name.
        name: String,
    },
    /// Decoded character data (at most [`MAX_TEXT_BYTES`]).
    Text(String),
}

impl XmlNode {
    /// Value of attribute `name` on a `Start` node.
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        match self {
            Self::Start { attrs, .. } => attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str()),
            _ => None,
        }
    }
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Extracts the `encoding` pseudo-attribute of a leading XML declaration, lowercased.
fn declared_encoding(body: &[u8]) -> Result<Option<String>, XmlError> {
    if !body.starts_with(b"<?xml") {
        return Ok(None);
    }
    if !body
        .get(5)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        // `<?xml-stylesheet ...?>` and the like: a PI, refused by the guard.
        return Ok(None);
    }
    let window = &body[..body.len().min(MAX_DECL_BYTES)];
    let end = window
        .windows(2)
        .position(|w| w == b"?>")
        .ok_or(XmlError::Malformed)?;
    let decl = std::str::from_utf8(&window[..end]).map_err(|_| XmlError::Malformed)?;
    if !decl.is_ascii() {
        return Err(XmlError::Malformed);
    }
    let Some(pos) = decl.find("encoding") else {
        return Ok(None);
    };
    let rest = decl[pos + "encoding".len()..].trim_start();
    let rest = rest
        .strip_prefix('=')
        .ok_or(XmlError::Malformed)?
        .trim_start();
    let quote = rest.chars().next().ok_or(XmlError::Malformed)?;
    if quote != '"' && quote != '\'' {
        return Err(XmlError::Malformed);
    }
    let value = &rest[1..];
    let close = value.find(quote).ok_or(XmlError::Malformed)?;
    Ok(Some(value[..close].to_ascii_lowercase()))
}

/// Decodes a response body to UTF-8 text (§4.7.2 "Encoding"). No silent fallback.
pub fn decode_xml_body(body: &[u8]) -> Result<Cow<'_, str>, XmlError> {
    if body.starts_with(b"\xFE\xFF") || body.starts_with(b"\xFF\xFE") {
        return Err(XmlError::UnsupportedEncoding);
    }
    let (has_bom, bytes) = match body.strip_prefix(UTF8_BOM) {
        Some(rest) => (true, rest),
        None => (false, body),
    };
    match declared_encoding(bytes)?.as_deref() {
        None | Some("utf-8") => std::str::from_utf8(bytes)
            .map(Cow::Borrowed)
            .map_err(|_| XmlError::InvalidUtf8),
        Some("iso-8859-1" | "latin1" | "windows-1252") if !has_bom => {
            let (text, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
            Ok(text)
        }
        Some(_) => Err(XmlError::UnsupportedEncoding),
    }
}

/// Whether `u` is a character XML 1.0 allows.
fn is_xml_char(u: u32) -> bool {
    matches!(u, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF)
}

/// Resolves the body of one reference (`amp`, `#38`, `#x26`).
fn resolve_reference(name: &str) -> Result<char, XmlError> {
    if let Some(num) = name.strip_prefix('#') {
        let (digits, radix) = match num.strip_prefix('x') {
            Some(hex) => (hex, 16),
            None => (num, 10),
        };
        if digits.is_empty() || digits.len() > 10 || !digits.chars().all(|c| c.is_digit(radix)) {
            return Err(XmlError::InvalidCharRef);
        }
        let value = u32::from_str_radix(digits, radix).map_err(|_| XmlError::InvalidCharRef)?;
        if !is_xml_char(value) {
            return Err(XmlError::InvalidCharRef);
        }
        return char::from_u32(value).ok_or(XmlError::InvalidCharRef);
    }
    match name {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "apos" => Ok('\''),
        "quot" => Ok('"'),
        _ => Err(XmlError::UnknownEntity),
    }
}

/// Decodes the references of a raw attribute value with the same rules as text.
fn unescape_attribute(raw: &str) -> Result<String, XmlError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let semi = after.find(';').ok_or(XmlError::Malformed)?;
        out.push(resolve_reference(&after[..semi])?);
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Pull-based guarded reader. Build it over [`decode_xml_body`] output.
pub struct XmlGuard<'a> {
    reader: Reader<&'a [u8]>,
    events: u64,
    depth: usize,
    delivered: u64,
    root: Option<XmlRoot>,
    root_closed: bool,
    started: bool,
    done: bool,
    text: String,
    has_text: bool,
    /// The current text node was already cut: later pieces of it are ignored, so the
    /// delivered text is always a prefix of the decoded node.
    text_cut: bool,
    queue: VecDeque<XmlNode>,
    /// Lenient mode ([`XmlGuard::lenient`]).
    lenient: bool,
}

impl std::fmt::Debug for XmlGuard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never prints document content (§4.7.6).
        f.debug_struct("XmlGuard")
            .field("events", &self.events)
            .field("depth", &self.depth)
            .field("delivered", &self.delivered)
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl<'a> XmlGuard<'a> {
    /// Guard over decoded document text.
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        let mut reader = Reader::from_str(text);
        let config = reader.config_mut();
        config.check_end_names = true;
        config.check_comments = true;
        config.allow_unmatched_ends = false;
        config.allow_dangling_amp = false;
        config.expand_empty_elements = false;
        config.trim_text(false);
        Self {
            reader,
            events: 0,
            depth: 0,
            delivered: 0,
            root: None,
            root_closed: false,
            started: false,
            done: false,
            text: String::new(),
            has_text: false,
            text_cut: false,
            queue: VecDeque::new(),
            lenient: false,
        }
    }

    /// Guard for personal-use media feeds: every limit and refusal of [`XmlGuard::new`]
    /// holds (DOCTYPE, entities, depth, sizes, a PI inside or after the root), and it also
    /// accepts RSS 0.91/0.92 and RSS 1.0 (`rdf:RDF`) roots and a leading
    /// `<?xml-stylesheet ...?>` instruction, which is skipped without being read.
    #[must_use]
    pub fn lenient(text: &'a str) -> Self {
        let mut guard = Self::new(text);
        guard.lenient = true;
        guard
    }

    /// Element and text nodes delivered so far (DOCTYPE tests assert zero).
    #[must_use]
    pub fn delivered(&self) -> u64 {
        self.delivered
    }

    /// Parse events read so far.
    #[must_use]
    pub fn events(&self) -> u64 {
        self.events
    }

    /// The accepted root, once the root start tag was read.
    #[must_use]
    pub fn root(&self) -> Option<XmlRoot> {
        self.root
    }

    fn inside_root(&self) -> bool {
        self.depth > 0
    }

    fn push_text(&mut self, s: &str) {
        self.has_text = true;
        if self.text_cut {
            return;
        }
        let room = MAX_TEXT_BYTES.saturating_sub(self.text.len());
        if s.len() <= room {
            self.text.push_str(s);
        } else {
            let mut cut = room;
            while cut > 0 && !s.is_char_boundary(cut) {
                cut -= 1;
            }
            self.text.push_str(&s[..cut]);
            self.text_cut = true;
        }
    }

    fn flush_text(&mut self) {
        self.text_cut = false;
        if self.has_text {
            self.has_text = false;
            let text = std::mem::take(&mut self.text);
            self.queue.push_back(XmlNode::Text(text));
        }
    }

    fn element(&mut self, e: &BytesStart<'_>) -> Result<XmlNode, XmlError> {
        if self.root_closed {
            return Err(XmlError::Malformed);
        }
        if self.depth + 1 > MAX_DEPTH {
            return Err(XmlError::TooDeep);
        }
        let name = e.name().0.to_owned();
        let mut attrs = Vec::new();
        for attr in e.attributes() {
            if attrs.len() == MAX_ATTRIBUTES {
                return Err(XmlError::Malformed);
            }
            let attr = attr.map_err(|_| XmlError::Malformed)?;
            if attr.value.len() > MAX_ATTRIBUTE_BYTES {
                return Err(XmlError::AttributeTooLong);
            }
            let value = unescape_attribute(&attr.value)?;
            if value.len() > MAX_ATTRIBUTE_BYTES {
                return Err(XmlError::AttributeTooLong);
            }
            attrs.push((attr.key.0.to_owned(), value));
        }
        let node = XmlNode::Start { name, attrs };
        if self.depth == 0 {
            let root = match &node {
                XmlNode::Start { name, .. } if name == "rss" => {
                    let version = node.attr("version");
                    let ok = version == Some("2.0")
                        || (self.lenient && matches!(version, Some("0.91" | "0.92")));
                    ok.then_some(XmlRoot::Rss)
                }
                XmlNode::Start { name, .. } if self.lenient && name == "rdf:RDF" => {
                    Some(XmlRoot::Rdf)
                }
                XmlNode::Start { name, .. } if name == "feed" => {
                    (node.attr("xmlns") == Some(ATOM_NS)).then_some(XmlRoot::Atom)
                }
                _ => None,
            };
            self.root = Some(root.ok_or(XmlError::UnsupportedRoot)?);
        }
        Ok(node)
    }

    fn end_element(&mut self, name: String) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            self.root_closed = true;
        }
        self.queue.push_back(XmlNode::End { name });
    }

    /// Next node, `Ok(None)` at the end of a well-formed document.
    pub fn next_node(&mut self) -> Result<Option<XmlNode>, NewsError> {
        loop {
            if let Some(node) = self.queue.pop_front() {
                self.delivered += 1;
                return Ok(Some(node));
            }
            if self.done {
                return Ok(None);
            }
            self.step().map_err(NewsError::Xml)?;
        }
    }

    /// Reads one `quick-xml` event and applies the guard rules.
    fn step(&mut self) -> Result<(), XmlError> {
        let event = self.reader.read_event().map_err(|_| XmlError::Malformed)?;
        if !matches!(event, Event::Eof) {
            self.events += 1;
            if self.events > MAX_EVENTS {
                return Err(XmlError::TooManyEvents);
            }
        }
        let first = !self.started;
        self.started = true;
        match event {
            Event::DocType(_) => return Err(XmlError::Doctype),
            Event::PI(ref p)
                if self.lenient
                    && self.root.is_none()
                    && self.depth == 0
                    && p.starts_with(b"xml-stylesheet") => {}
            Event::PI(_) => return Err(XmlError::ProcessingInstruction),
            Event::Decl(_) if !first => return Err(XmlError::ProcessingInstruction),
            Event::Decl(_) => {}
            Event::Comment(_) => self.flush_text(),
            Event::Text(t) => {
                let raw: &str = &t;
                if self.inside_root() {
                    if raw.contains('&') {
                        return Err(XmlError::Malformed);
                    }
                    self.push_text(raw);
                } else if !raw.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
                    return Err(XmlError::Malformed);
                }
            }
            Event::CData(c) => {
                if !self.inside_root() {
                    return Err(XmlError::Malformed);
                }
                let raw: &str = &c;
                self.push_text(raw);
            }
            Event::GeneralRef(r) => {
                let name: &str = &r;
                // Validate first, so an unknown entity outside the root is still named.
                let ch = resolve_reference(name)?;
                if !self.inside_root() {
                    return Err(XmlError::Malformed);
                }
                let mut buf = [0u8; 4];
                self.push_text(ch.encode_utf8(&mut buf));
            }
            Event::Start(e) => {
                self.flush_text();
                let node = self.element(&e)?;
                self.depth += 1;
                self.queue.push_back(node);
            }
            Event::Empty(e) => {
                self.flush_text();
                let node = self.element(&e)?;
                let name = match &node {
                    XmlNode::Start { name, .. } => name.clone(),
                    _ => String::new(),
                };
                self.depth += 1;
                self.queue.push_back(node);
                self.end_element(name);
            }
            Event::End(e) => {
                self.flush_text();
                if self.depth == 0 {
                    return Err(XmlError::Malformed);
                }
                self.end_element(e.name().0.to_owned());
            }
            Event::Eof => {
                self.flush_text();
                if self.root.is_none() || self.depth != 0 {
                    return Err(XmlError::Malformed);
                }
                self.done = true;
            }
        }
        Ok(())
    }
}

/// Appends `s` to a field buffer without letting it exceed [`MAX_TEXT_BYTES`]; the
/// overflow is cut at a UTF-8 boundary.
pub fn append_capped(buf: &mut String, s: &str) {
    let room = MAX_TEXT_BYTES.saturating_sub(buf.len());
    let mut cut = s.len().min(room);
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    buf.push_str(&s[..cut]);
}

/// Records a child element boundary inside an open field. For an HTML field the tag is
/// re-emitted (`<name>` / `</name>`) so the §4.7.3 tag stripper sees it and drops the
/// contents of `script`, `img`, `figcaption` and the like; for a plain field a space
/// keeps adjacent words apart.
pub fn append_child_boundary(buf: &mut String, name: &str, end: bool, html: bool) {
    if html {
        let local = name.rsplit(':').next().unwrap_or(name);
        if end {
            append_capped(buf, &format!("</{local}>"));
        } else {
            append_capped(buf, &format!("<{local}>"));
        }
    } else {
        append_capped(buf, " ");
    }
}

/// Runs the guard over a whole body and reports the refusal (if any) and the number of
/// nodes delivered. Used by tests and by the fixture gate.
pub fn guard_scan(body: &[u8]) -> (Result<Option<XmlRoot>, NewsError>, u64) {
    let text = match decode_xml_body(body) {
        Ok(t) => t,
        Err(e) => return (Err(NewsError::Xml(e)), 0),
    };
    let mut guard = XmlGuard::new(&text);
    loop {
        match guard.next_node() {
            Ok(Some(_)) => {}
            Ok(None) => return (Ok(guard.root()), guard.delivered()),
            Err(e) => return (Err(e), guard.delivered()),
        }
    }
}
