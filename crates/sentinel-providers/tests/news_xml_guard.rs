#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.7.2 (XML guard, fail closed) and §7 "Ingestion safety": every malformed
//! XML fixture of §4.12.3 maps to exactly one `NewsError::Xml(kind)`, DOCTYPEs deliver
//! zero nodes, limits are exact at their boundary, and nothing panics on any fixture.

use std::path::PathBuf;

use sentinel_providers::news::atom::parse_atom;
use sentinel_providers::news::descriptor::{NewsSource, ParseContext};
use sentinel_providers::news::rss::parse_rss;
use sentinel_providers::news::sources::bcb_press::BcbPress;
use sentinel_providers::news::sources::fed_press::FedPress;
use sentinel_providers::news::xml::{
    decode_xml_body, guard_scan, XmlGuard, XmlNode, XmlRoot, MAX_ATTRIBUTE_BYTES, MAX_DEPTH,
    MAX_EVENTS, MAX_TEXT_BYTES,
};
use sentinel_providers::news::{NewsError, XmlError};

/// 2026-12-08T13:00:00Z.
const RECEIVED_NS: i64 = 1_796_734_800_000_000_000;

fn shared_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/news/shared")
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(shared_dir().join(name)).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn xml_err(kind: XmlError) -> Result<Option<XmlRoot>, NewsError> {
    Err(NewsError::Xml(kind))
}

#[test]
fn received_constant_is_2026_12_08_1300z() {
    let t: jiff::Timestamp = "2026-12-08T13:00:00Z".parse().unwrap();
    assert_eq!(i64::try_from(t.as_nanosecond()).unwrap(), RECEIVED_NS);
}

/// The §7 table: each malformed fixture yields exactly one expected guard outcome.
#[test]
fn guard_table_maps_each_fixture_to_one_outcome() {
    let table: &[(&str, Result<Option<XmlRoot>, NewsError>)] = &[
        (
            "xml_doctype_internal_subset.xml",
            xml_err(XmlError::Doctype),
        ),
        ("xml_doctype_xxe.xml", xml_err(XmlError::Doctype)),
        ("xml_doctype_billion_laughs.xml", xml_err(XmlError::Doctype)),
        ("xml_unknown_entity.xml", xml_err(XmlError::UnknownEntity)),
        ("xml_charref_zero.xml", xml_err(XmlError::InvalidCharRef)),
        (
            "xml_charref_surrogate.xml",
            xml_err(XmlError::InvalidCharRef),
        ),
        (
            "xml_charref_above_max.xml",
            xml_err(XmlError::InvalidCharRef),
        ),
        ("xml_depth_33.xml", xml_err(XmlError::TooDeep)),
        ("xml_depth_32.xml", Ok(Some(XmlRoot::Rss))),
        (
            "xml_attribute_8193.xml",
            xml_err(XmlError::AttributeTooLong),
        ),
        ("xml_attribute_8192.xml", Ok(Some(XmlRoot::Rss))),
        (
            "xml_pi_after_root.xml",
            xml_err(XmlError::ProcessingInstruction),
        ),
        ("xml_root_html.xml", xml_err(XmlError::UnsupportedRoot)),
        ("xml_root_rss_091.xml", xml_err(XmlError::UnsupportedRoot)),
        (
            "xml_encoding_shift_jis.xml",
            xml_err(XmlError::UnsupportedEncoding),
        ),
        (
            "xml_invalid_utf8_undeclared.xml",
            xml_err(XmlError::InvalidUtf8),
        ),
        ("xml_encoding_windows_1252.xml", Ok(Some(XmlRoot::Rss))),
        ("xml_text_node_65537.xml", Ok(Some(XmlRoot::Rss))),
    ];
    for (name, expected) in table {
        let (got, _) = guard_scan(&fixture(name));
        assert_eq!(&got, expected, "fixture {name}");
    }
}

/// DOCTYPE refusal happens at the DocType event: zero element or text nodes reach the
/// reader (whitespace-only prolog text before `<!DOCTYPE` is not delivered).
#[test]
fn doctype_fixtures_deliver_zero_nodes() {
    for name in [
        "xml_doctype_internal_subset.xml",
        "xml_doctype_xxe.xml",
        "xml_doctype_billion_laughs.xml",
    ] {
        let body = fixture(name);
        let (got, delivered) = guard_scan(&body);
        assert_eq!(got, xml_err(XmlError::Doctype), "{name}");
        assert_eq!(
            delivered, 0,
            "{name}: nodes delivered before DOCTYPE refusal"
        );

        // Same through the pull API: the very first `next_node` call refuses.
        let text = decode_xml_body(&body).unwrap();
        let mut guard = XmlGuard::new(&text);
        assert_eq!(
            guard.next_node(),
            Err(NewsError::Xml(XmlError::Doctype)),
            "{name}"
        );
        assert_eq!(guard.delivered(), 0, "{name}");
        assert_eq!(guard.root(), None, "{name}");
    }
    // The internal-subset fixture really has whitespace (including a tab) before the DOCTYPE.
    let body = fixture("xml_doctype_internal_subset.xml");
    let text = String::from_utf8(body).unwrap();
    let decl_end = text.find("?>").unwrap() + 2;
    let doctype = text.find("<!DOCTYPE").unwrap();
    let gap = &text[decl_end..doctype];
    assert!(gap.len() >= 4 && gap.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')));
    assert!(gap.contains('\t'));
}

/// The rss readers and the sources refuse the same fixtures with the same kind.
#[test]
fn readers_and_sources_refuse_with_the_guard_kind() {
    let refused: &[(&str, XmlError)] = &[
        ("xml_doctype_internal_subset.xml", XmlError::Doctype),
        ("xml_doctype_xxe.xml", XmlError::Doctype),
        ("xml_doctype_billion_laughs.xml", XmlError::Doctype),
        ("xml_unknown_entity.xml", XmlError::UnknownEntity),
        ("xml_charref_zero.xml", XmlError::InvalidCharRef),
        ("xml_charref_surrogate.xml", XmlError::InvalidCharRef),
        ("xml_charref_above_max.xml", XmlError::InvalidCharRef),
        ("xml_depth_33.xml", XmlError::TooDeep),
        ("xml_attribute_8193.xml", XmlError::AttributeTooLong),
        ("xml_pi_after_root.xml", XmlError::ProcessingInstruction),
        ("xml_root_html.xml", XmlError::UnsupportedRoot),
        ("xml_root_rss_091.xml", XmlError::UnsupportedRoot),
        ("xml_encoding_shift_jis.xml", XmlError::UnsupportedEncoding),
        ("xml_invalid_utf8_undeclared.xml", XmlError::InvalidUtf8),
    ];
    for (name, kind) in refused {
        let body = fixture(name);
        let ctx = ParseContext::new(RECEIVED_NS);
        assert_eq!(
            parse_rss(&body, true, true, &ctx),
            Err(NewsError::Xml(*kind)),
            "parse_rss {name}"
        );
        assert_eq!(
            FedPress.parse(0, &body, &ctx).map(|v| v.len()),
            Err(NewsError::Xml(*kind)),
            "FedPress::parse {name}"
        );
        assert_eq!(
            ctx.counters().items_seen,
            0,
            "{name}: no item counted on refusal"
        );
    }
}

#[test]
fn generated_event_count_limit_is_exact() {
    assert_eq!(MAX_EVENTS, 200_000);
    // `<rss version="2.0">` + n × `<a/>` + `</rss>`: n + 2 events (Eof not counted).
    let doc = |n: usize| {
        let mut s = String::with_capacity(n * 4 + 32);
        s.push_str(r#"<rss version="2.0">"#);
        for _ in 0..n {
            s.push_str("<a/>");
        }
        s.push_str("</rss>");
        s
    };
    let over = doc(199_999);
    let (got, _) = guard_scan(over.as_bytes());
    assert_eq!(got, xml_err(XmlError::TooManyEvents));

    let at = doc(199_998);
    let (got, delivered) = guard_scan(at.as_bytes());
    assert_eq!(got, Ok(Some(XmlRoot::Rss)));
    // Start + End per element (199,998 children plus the root).
    assert_eq!(delivered, 2 * 199_999);
    let mut guard = XmlGuard::new(&at);
    while guard.next_node().unwrap().is_some() {}
    assert_eq!(guard.events(), MAX_EVENTS);

    // Whitespace text events count too: 199,998 elements separated by one space each.
    let mut spaced = String::from(r#"<rss version="2.0">"#);
    for _ in 0..100_000 {
        spaced.push_str("<a/> ");
    }
    spaced.push_str("</rss>");
    let (got, _) = guard_scan(spaced.as_bytes());
    assert_eq!(got, xml_err(XmlError::TooManyEvents));
}

#[test]
fn depth_limit_is_exact() {
    assert_eq!(MAX_DEPTH, 32);
    let doc = |depth: usize| {
        let mut s = String::from(r#"<rss version="2.0">"#);
        for _ in 1..depth {
            s.push_str("<d>");
        }
        for _ in 1..depth {
            s.push_str("</d>");
        }
        s.push_str("</rss>");
        s
    };
    assert_eq!(guard_scan(doc(32).as_bytes()).0, Ok(Some(XmlRoot::Rss)));
    assert_eq!(guard_scan(doc(33).as_bytes()).0, xml_err(XmlError::TooDeep));
    // The committed fixtures really have 32 and 33 levels.
    for (name, levels) in [("xml_depth_32.xml", 32), ("xml_depth_33.xml", 33)] {
        let text = String::from_utf8(fixture(name)).unwrap();
        assert_eq!(text.matches("<d>").count() + 2, levels, "{name}");
    }
    // Self-closing element at depth 33 is refused as well.
    let mut s = String::from(r#"<rss version="2.0">"#);
    for _ in 0..31 {
        s.push_str("<d>");
    }
    s.push_str("<e/>");
    for _ in 0..31 {
        s.push_str("</d>");
    }
    s.push_str("</rss>");
    assert_eq!(guard_scan(s.as_bytes()).0, xml_err(XmlError::TooDeep));
}

#[test]
fn attribute_limit_is_exact() {
    assert_eq!(MAX_ATTRIBUTE_BYTES, 8_192);
    let doc = |n: usize| format!(r#"<rss version="2.0"><c x="{}"/></rss>"#, "s".repeat(n));
    assert_eq!(guard_scan(doc(8_192).as_bytes()).0, Ok(Some(XmlRoot::Rss)));
    assert_eq!(
        guard_scan(doc(8_193).as_bytes()).0,
        xml_err(XmlError::AttributeTooLong)
    );
    // Fixture attribute sizes.
    for (name, n) in [
        ("xml_attribute_8192.xml", 8_192usize),
        ("xml_attribute_8193.xml", 8_193),
    ] {
        let text = String::from_utf8(fixture(name)).unwrap();
        let start = text.find("domain=\"").unwrap() + "domain=\"".len();
        let len = text[start..].find('"').unwrap();
        assert_eq!(len, n, "{name}");
    }
}

#[test]
fn entities_and_char_refs_inline() {
    let doc = |t: &str| {
        format!(r#"<rss version="2.0"><channel><title>SYNTHETIC {t}</title></channel></rss>"#)
    };
    // The five predefined entities and valid numeric references are accepted.
    for ok in [
        "&amp;&lt;&gt;&apos;&quot;",
        "&#9;&#xA;&#xD;&#x20;",
        "&#xD7FF;&#xE000;&#xFFFD;",
        "&#x10000;&#x10FFFF;&#65;",
    ] {
        assert_eq!(
            guard_scan(doc(ok).as_bytes()).0,
            Ok(Some(XmlRoot::Rss)),
            "{ok}"
        );
    }
    for bad in [
        "&#0;",
        "&#x0;",
        "&#xD800;",
        "&#xDFFF;",
        "&#x110000;",
        "&#1114112;",
        "&#xFFFE;",
        "&#xFFFF;",
        "&#x1;",
        "&#99999999999999;",
    ] {
        assert_eq!(
            guard_scan(doc(bad).as_bytes()).0,
            xml_err(XmlError::InvalidCharRef),
            "{bad}"
        );
    }
    for bad in ["&foo;", "&nbsp;", "&reg;", "&mdash;"] {
        assert_eq!(
            guard_scan(doc(bad).as_bytes()).0,
            xml_err(XmlError::UnknownEntity),
            "{bad}"
        );
    }
    // Same rules inside attribute values.
    let attr = |v: &str| format!(r#"<rss version="2.0"><c x="{v}"/></rss>"#);
    assert_eq!(
        guard_scan(attr("&foo;").as_bytes()).0,
        xml_err(XmlError::UnknownEntity)
    );
    assert_eq!(
        guard_scan(attr("&#0;").as_bytes()).0,
        xml_err(XmlError::InvalidCharRef)
    );
    assert_eq!(
        guard_scan(attr("&amp;&#65;").as_bytes()).0,
        Ok(Some(XmlRoot::Rss))
    );

    // Decoded values reach the reader.
    let text = doc("a &amp; b &#xE9;");
    let mut guard = XmlGuard::new(&text);
    let mut texts = Vec::new();
    while let Some(node) = guard.next_node().unwrap() {
        if let XmlNode::Text(t) = node {
            texts.push(t);
        }
    }
    assert_eq!(texts, vec!["SYNTHETIC a & b \u{e9}".to_owned()]);
}

#[test]
fn processing_instructions_and_roots_inline() {
    // Leading XML declaration is fine; any other PI (before or after the root) is not.
    let ok = r#"<?xml version="1.0"?><rss version="2.0"></rss>"#;
    assert_eq!(guard_scan(ok.as_bytes()).0, Ok(Some(XmlRoot::Rss)));
    let before =
        r#"<?xml version="1.0"?><?xml-stylesheet href="synthetic.xsl"?><rss version="2.0"></rss>"#;
    assert_eq!(
        guard_scan(before.as_bytes()).0,
        xml_err(XmlError::ProcessingInstruction)
    );
    let after = r#"<rss version="2.0"><channel/><?synthetic x?></rss>"#;
    assert_eq!(
        guard_scan(after.as_bytes()).0,
        xml_err(XmlError::ProcessingInstruction)
    );

    for bad_root in [
        r#"<rss><channel/></rss>"#,
        r#"<rss version="2.01"><channel/></rss>"#,
        r#"<rss version="0.91"><channel/></rss>"#,
        r#"<feed><entry/></feed>"#,
        r#"<feed xmlns="http://purl.org/atom/ns#"><entry/></feed>"#,
        r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>"#,
        r#"<html><body/></html>"#,
    ] {
        assert_eq!(
            guard_scan(bad_root.as_bytes()).0,
            xml_err(XmlError::UnsupportedRoot),
            "{bad_root}"
        );
    }
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"></feed>"#;
    assert_eq!(guard_scan(atom.as_bytes()).0, Ok(Some(XmlRoot::Atom)));

    // A reader for the other root refuses it.
    let ctx = ParseContext::new(RECEIVED_NS);
    assert_eq!(
        parse_rss(atom.as_bytes(), false, false, &ctx),
        Err(NewsError::Xml(XmlError::UnsupportedRoot))
    );
    assert_eq!(
        parse_atom(br#"<rss version="2.0"><channel/></rss>"#, false, &ctx),
        Err(NewsError::Xml(XmlError::UnsupportedRoot))
    );
}

#[test]
fn encodings_inline() {
    // UTF-8 with and without BOM, declared or not.
    let plain = r#"<rss version="2.0"><channel><title>SYNTHETIC caf&#233;</title></channel></rss>"#;
    assert_eq!(decode_xml_body(plain.as_bytes()).unwrap(), plain);
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(plain.as_bytes());
    assert_eq!(decode_xml_body(&bom).unwrap(), plain);
    assert_eq!(guard_scan(&bom).0, Ok(Some(XmlRoot::Rss)));

    // Declared utf-8 with invalid bytes is never repaired.
    let mut bad =
        br#"<?xml version="1.0" encoding="utf-8"?><rss version="2.0"><channel><title>SYNTHETIC "#
            .to_vec();
    bad.extend_from_slice(b"\xC3\x28</title></channel></rss>");
    assert_eq!(decode_xml_body(&bad), Err(XmlError::InvalidUtf8));

    // Latin-1 aliases decode 0xE9 to é.
    for enc in [
        "iso-8859-1",
        "ISO-8859-1",
        "latin1",
        "windows-1252",
        "Windows-1252",
    ] {
        let mut body = format!(r#"<?xml version="1.0" encoding="{enc}"?><rss version="2.0"><channel><title>SYNTHETIC caf"#).into_bytes();
        body.extend_from_slice(b"\xE9</title></channel></rss>");
        let text = decode_xml_body(&body).unwrap();
        assert!(text.contains("SYNTHETIC caf\u{e9}<"), "{enc}");
    }
    // Every other declared encoding is refused, and so is a UTF-16 BOM.
    for enc in [
        "shift_jis",
        "Shift_JIS",
        "utf-16",
        "euc-jp",
        "koi8-r",
        "gb2312",
    ] {
        let body = format!(r#"<?xml version="1.0" encoding="{enc}"?><rss version="2.0"></rss>"#);
        assert_eq!(
            decode_xml_body(body.as_bytes()),
            Err(XmlError::UnsupportedEncoding),
            "{enc}"
        );
    }
    assert_eq!(
        decode_xml_body(b"\xFF\xFE<\x00r\x00"),
        Err(XmlError::UnsupportedEncoding)
    );
}

/// The declared windows-1252 fixture is accepted and its headline decodes exactly.
#[test]
fn windows_1252_fixture_decodes_expected_headline() {
    let body = fixture("xml_encoding_windows_1252.xml");
    let expected =
        "SYNTHETIC Pol\u{ed}tica monet\u{e1}ria \u{201c}caf\u{e9}\u{201d} \u{20ac} decision";

    let ctx = ParseContext::new(RECEIVED_NS);
    let feed = parse_rss(&body, true, true, &ctx).unwrap();
    assert_eq!(feed.entries.len(), 1);
    assert_eq!(feed.entries[0].title.as_deref(), Some(expected));

    let ctx = ParseContext::new(RECEIVED_NS);
    let items = FedPress.parse(0, &body, &ctx).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].headline, expected);
    assert_eq!(
        items[0].link.display,
        "https://www.federalreserve.gov/newsevents/pressreleases/synthetic-1252.htm"
    );
}

/// The 65,537-byte text node (last char 2-byte UTF-8 straddling 65,536) is delivered
/// as exactly 65,535 bytes of valid UTF-8; no error.
#[test]
fn oversized_text_node_cut_at_char_boundary() {
    assert_eq!(MAX_TEXT_BYTES, 65_536);
    let body = fixture("xml_text_node_65537.xml");
    let text = decode_xml_body(&body).unwrap();

    // The raw node in the fixture: 65,537 bytes, 'é' at bytes 65,535..65,537.
    let start = text.rfind("<description>").unwrap() + "<description>".len();
    let end = text.rfind("</description>").unwrap();
    let raw = &text[start..end];
    assert_eq!(raw.len(), 65_537);
    assert!(raw.starts_with("SYNTHETIC "));
    assert!(raw.ends_with('\u{e9}'));
    assert!(!raw.is_char_boundary(65_536));

    let mut guard = XmlGuard::new(&text);
    let mut in_description = false;
    let mut delivered = None;
    while let Some(node) = guard.next_node().unwrap() {
        match node {
            XmlNode::Start { name, .. } => in_description = name == "description",
            XmlNode::Text(t) if in_description => delivered = Some(t),
            _ => in_description = false,
        }
    }
    let delivered = delivered.expect("description text delivered");
    assert_eq!(delivered.len(), 65_535);
    assert!(std::str::from_utf8(delivered.as_bytes()).is_ok());
    assert_eq!(delivered, raw[..65_535]);
    assert!(!delivered.contains('\u{e9}'));
}

/// A text node assembled from several pieces (text, CDATA, references) is cut once,
/// at a char boundary, when it crosses the limit.
#[test]
fn multi_piece_text_node_cut() {
    let head = "a".repeat(65_534);
    let doc = format!(
        r#"<rss version="2.0"><channel><title>{head}<![CDATA[]]>&#xE9;&#xE9;tail</title></channel></rss>"#
    );
    let mut guard = XmlGuard::new(&doc);
    let mut texts = Vec::new();
    while let Some(node) = guard.next_node().unwrap() {
        if let XmlNode::Text(t) = node {
            texts.push(t);
        }
    }
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].len(), 65_536);
    assert_eq!(texts[0], format!("{head}\u{e9}"));
}

/// Nothing panics on any shared fixture, through every entry point.
#[test]
fn no_panic_on_any_shared_fixture() {
    let mut count = 0;
    let mut entries: Vec<_> = std::fs::read_dir(shared_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if !path.is_file() {
            continue;
        }
        let body = std::fs::read(&path).unwrap();
        let _ = guard_scan(&body);
        let _ = decode_xml_body(&body);
        let ctx = ParseContext::new(RECEIVED_NS);
        let _ = parse_rss(&body, true, true, &ctx);
        let _ = parse_atom(&body, true, &ctx);
        let _ = FedPress.parse(0, &body, &ctx);
        let _ = BcbPress.parse(0, &body, &ctx);
        let _ = BcbPress.parse(1, &body, &ctx);
        // Every prefix truncation of small fixtures is also refused without a panic.
        if body.len() <= 4_096 {
            for cut in 0..body.len() {
                let _ = guard_scan(&body[..cut]);
            }
        }
        count += 1;
    }
    assert!(count >= 18, "expected the shared fixtures, found {count}");
}
