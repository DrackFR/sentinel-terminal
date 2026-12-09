#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.7.3 (text sanitization, lead cut, headline rules) and the §4.2.2
//! control / bidi / zero-width character set, through direct calls and RSS fixtures.

use std::path::PathBuf;

use sentinel_core::news::is_forbidden_text_char;
use sentinel_providers::news::descriptor::{NewsSource, ParseContext};
use sentinel_providers::news::sanitize::{
    clean_plain, decode_html_entities, lead_cut, sanitize_headline, sanitize_lead, sanitize_text,
    strip_tags, LEAD_MAX_CHARS, LEAD_MIN_SPACE,
};
use sentinel_providers::news::sources::fed_press::FedPress;
use sentinel_providers::news::ItemReject;

/// 2026-12-08T13:00:00Z.
const RECEIVED_NS: i64 = 1_796_734_800_000_000_000;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/news")
        .join("shared")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

/// The §4.2.2 sets, written out independently of `is_forbidden_text_char`.
fn forbidden_set() -> Vec<char> {
    let mut v = Vec::new();
    let ranges: &[(u32, u32)] = &[
        (0x00, 0x1F),     // C0
        (0x7F, 0x9F),     // DEL + C1
        (0x202A, 0x202E), // bidi embeddings / overrides
        (0x2066, 0x2069), // bidi isolates
        (0x200E, 0x200F), // LRM, RLM
        (0x200B, 0x200D), // ZWSP, ZWNJ, ZWJ
        (0x2060, 0x2060), // word joiner
        (0xFEFF, 0xFEFF), // BOM / ZWNBSP
    ];
    for (lo, hi) in ranges {
        for u in *lo..=*hi {
            v.push(char::from_u32(u).unwrap());
        }
    }
    v
}

#[test]
fn every_forbidden_char_is_removed_tab_newline_become_space() {
    let set = forbidden_set();
    assert_eq!(set.len(), 32 + 33 + 5 + 4 + 2 + 3 + 1 + 1);
    for c in set {
        assert!(
            is_forbidden_text_char(c),
            "U+{:04X} not in core set",
            u32::from(c)
        );
        let raw = format!("SYNTHETIC a{c}b");
        let expected = if matches!(c, '\t' | '\n' | '\r') {
            "SYNTHETIC a b"
        } else {
            "SYNTHETIC ab"
        };
        for html in [false, true] {
            assert_eq!(
                sanitize_text(&raw, html),
                expected,
                "U+{:04X} html={html}",
                u32::from(c)
            );
        }
        assert_eq!(clean_plain(&raw), expected, "U+{:04X}", u32::from(c));
        assert_eq!(sanitize_headline(&raw, false).unwrap(), expected);
        assert_eq!(sanitize_lead(&raw, false).as_deref(), Some(expected));
        // A field made only of forbidden characters is empty.
        assert_eq!(
            sanitize_headline(&format!("{c}{c}"), false),
            Err(ItemReject::MissingHeadline)
        );
    }
    // All of them at once, in one string, plus a full scan of the output.
    let all: String = forbidden_set().into_iter().collect();
    let raw = format!("SYNTHETIC {all} text {all}");
    let out = sanitize_text(&raw, false);
    assert_eq!(out, "SYNTHETIC text");
    assert!(!out.chars().any(is_forbidden_text_char));
}

#[test]
fn neighbouring_chars_are_kept() {
    // Characters adjacent to the forbidden ranges survive.
    for c in [
        '\u{a1}', '\u{2010}', '\u{206a}', '\u{2061}', '\u{fefe}', '\u{ff01}', '\u{e9}',
    ] {
        assert!(!is_forbidden_text_char(c));
        let raw = format!("SYNTHETIC a{c}b");
        assert_eq!(sanitize_text(&raw, false), raw, "U+{:04X}", u32::from(c));
    }
}

#[test]
fn drop_content_elements() {
    for tag in [
        "script",
        "style",
        "iframe",
        "object",
        "figure",
        "figcaption",
        "picture",
    ] {
        let raw = format!("SYNTHETIC a<{tag} class=\"x\">hidden <b>inner</b> text</{tag}> b");
        assert_eq!(sanitize_text(&raw, true), "SYNTHETIC a b", "{tag}");
        let upper = tag.to_ascii_uppercase();
        let raw = format!("SYNTHETIC a<{upper}>hidden</{upper}> b");
        assert_eq!(sanitize_text(&raw, true), "SYNTHETIC a b", "{upper}");
    }
    // `img` and `source` are void: their attributes (alt, src) never leak.
    let raw = r#"SYNTHETIC a<img src="https://www.federalreserve.gov/synthetic.png" alt="SYNTHETIC alt"> b<img alt="x"/> c"#;
    assert_eq!(sanitize_text(raw, true), "SYNTHETIC a b c");
    let raw = r#"SYNTHETIC a<picture><source srcset="synthetic.webp"><img src="synthetic.png" alt="alt"></picture> b"#;
    assert_eq!(sanitize_text(raw, true), "SYNTHETIC a b");
    let raw = r#"SYNTHETIC a<figure><img src="synthetic.png"><figcaption>SYNTHETIC caption</figcaption></figure> b"#;
    assert_eq!(sanitize_text(raw, true), "SYNTHETIC a b");
    // A '>' inside a quoted attribute does not end the tag.
    let raw = r#"SYNTHETIC a<img alt="x > y" src="synthetic.png"> b"#;
    assert_eq!(sanitize_text(raw, true), "SYNTHETIC a b");
    // Nested same-name drop elements.
    let raw = "SYNTHETIC a<object>x<object>y</object>z</object> b";
    assert_eq!(sanitize_text(raw, true), "SYNTHETIC a b");
    // Plain inline markup keeps its text; block markup separates words.
    assert_eq!(
        sanitize_text(
            "<p>SYNTHETIC <b>bold</b> <i>it</i></p><p>next</p>line<br>break<br/>end",
            true
        ),
        "SYNTHETIC bold it next line break end"
    );
    assert_eq!(
        strip_tags("SYNTHETIC <!-- comment <b>x</b> -->text"),
        "SYNTHETIC text"
    );
    // A '<' that does not start markup is kept.
    assert_eq!(sanitize_text("SYNTHETIC 1 < 2", true), "SYNTHETIC 1 < 2");
}

#[test]
fn html_entities_fixed_table_and_numeric() {
    let cases: &[(&str, &str)] = &[
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&reg;", "\u{ae}"),
        ("&copy;", "\u{a9}"),
        ("&trade;", "\u{2122}"),
        ("&ndash;", "\u{2013}"),
        ("&mdash;", "\u{2014}"),
        ("&lsquo;", "\u{2018}"),
        ("&rsquo;", "\u{2019}"),
        ("&ldquo;", "\u{201c}"),
        ("&rdquo;", "\u{201d}"),
        ("&hellip;", "\u{2026}"),
        ("&#233;", "\u{e9}"),
        ("&#xE9;", "\u{e9}"),
        ("&#xe9;", "\u{e9}"),
        ("&#X41;", "A"),
        ("&#8364;", "\u{20ac}"),
    ];
    for (entity, decoded) in cases {
        assert_eq!(decode_html_entities(entity), *decoded, "{entity}");
        assert_eq!(
            sanitize_text(&format!("SYNTHETIC x{entity}y"), true),
            format!("SYNTHETIC x{decoded}y"),
            "{entity}"
        );
    }
    // &nbsp; decodes to U+00A0, which then collapses as whitespace.
    assert_eq!(decode_html_entities("a&nbsp;b"), "a\u{a0}b");
    assert_eq!(
        sanitize_text("SYNTHETIC a&nbsp;&nbsp; b", true),
        "SYNTHETIC a b"
    );
    // Unknown named entities and invalid numeric references stay literal.
    for literal in [
        "&bogus;",
        "&eacute;",
        "&#0;",
        "&#xD800;",
        "&#x110000;",
        "&#;",
        "& amp;",
        "&amp",
    ] {
        let raw = format!("SYNTHETIC {literal} end");
        assert_eq!(sanitize_text(&raw, true), raw, "{literal}");
    }
    // Non-HTML fields are not entity-decoded (the XML reader already did it).
    assert_eq!(sanitize_text("SYNTHETIC &reg;", false), "SYNTHETIC &reg;");
    // Decoded markup is text, never re-parsed as tags.
    assert_eq!(
        sanitize_text("SYNTHETIC &lt;script&gt;x&lt;/script&gt;", true),
        "SYNTHETIC <script>x</script>"
    );
}

#[test]
fn whitespace_collapse_and_space_before_punctuation() {
    assert_eq!(
        sanitize_text("  SYNTHETIC   a \t\n\r b \u{2003} c  ", false),
        "SYNTHETIC a b c"
    );
    assert_eq!(
        sanitize_text("SYNTHETIC a . b , c ; d : e ! f ? (g ) h", false),
        "SYNTHETIC a. b, c; d: e! f? (g) h"
    );
    // Only the listed punctuation pulls the space; others keep it.
    assert_eq!(
        sanitize_text("SYNTHETIC a - b ( c ] d", false),
        "SYNTHETIC a - b ( c ] d"
    );
    assert_eq!(sanitize_text("SYNTHETIC end .", false), "SYNTHETIC end.");
    assert_eq!(sanitize_text(" \t\n ", false), "");
}

#[test]
fn lead_cut_boundaries() {
    assert_eq!(LEAD_MAX_CHARS, 300);
    assert_eq!(LEAD_MIN_SPACE, 200);
    let ellipsis = '\u{2026}';

    // Exactly 300 chars (one space at 9): kept unchanged.
    let t300 = format!("SYNTHETIC {}", "x".repeat(290));
    assert_eq!(t300.chars().count(), 300);
    assert_eq!(lead_cut(&t300), t300);
    // 300 multibyte chars: still kept (chars, not bytes).
    let t300_mb = format!("SYNTHETIC{}", "\u{e9}".repeat(291));
    assert_eq!(t300_mb.chars().count(), 300);
    assert_eq!(lead_cut(&t300_mb), t300_mb);

    // 301 chars with the last space at index 250 (> 200): cut there.
    let t301 = format!("SYNTHETIC{} {}", "a".repeat(241), "b".repeat(50));
    assert_eq!(t301.chars().count(), 301);
    assert_eq!(t301.chars().position(|c| c == ' '), Some(250));
    let out = lead_cut(&t301);
    assert_eq!(out, format!("SYNTHETIC{}{ellipsis}", "a".repeat(241)));
    assert!(out.chars().count() <= 300);
    assert!(out.ends_with(ellipsis));

    // 301 chars, no space after position 200: no space cut, 299 chars + '…' = 300.
    let t301_nospace = format!("SYNTHETIC {}", "x".repeat(291));
    assert_eq!(t301_nospace.chars().count(), 301);
    let out = lead_cut(&t301_nospace);
    assert_eq!(out, format!("SYNTHETIC {}{ellipsis}", "x".repeat(289)));
    assert_eq!(out.chars().count(), 300);

    // No space after 200 and trailing punctuation at the cut: stripped before '…'.
    let punct = format!("SYNTHETIC {}.,;:-.{}", "x".repeat(283), " tail".repeat(10));
    // Chars 293..=298 are ".,;:-." — the last six of the 299-char prefix.
    assert_eq!(punct.chars().nth(298), Some('.'));
    assert_eq!(punct.chars().nth(299), Some(' '));
    let out = lead_cut(&punct);
    assert_eq!(out, format!("SYNTHETIC {}{ellipsis}", "x".repeat(283)));

    // Trailing whitespace mixed with punctuation, and an existing '…', are stripped.
    let mixed = format!(
        "SYNTHETIC {} . ,\u{2026}-{}",
        "y".repeat(283),
        "z".repeat(20)
    );
    let prefix: String = mixed.chars().take(299).collect();
    assert!(prefix.ends_with(" . ,\u{2026}-"));
    // The last space in the prefix (index 295) is after 200, so the cut is there; the
    // remaining " ." is stripped.
    let out = lead_cut(&mixed);
    assert_eq!(out, format!("SYNTHETIC {}{ellipsis}", "y".repeat(283)));

    // Space exactly at index 200: not a cut point (must be after 200).
    let at200 = format!("SYNTHETIC{} {}", "a".repeat(191), "b".repeat(150));
    assert_eq!(at200.chars().position(|c| c == ' '), Some(200));
    let out = lead_cut(&at200);
    assert_eq!(
        out,
        format!("SYNTHETIC{} {}{ellipsis}", "a".repeat(191), "b".repeat(98))
    );
    assert_eq!(out.chars().count(), 300);

    // Space at index 201: cut at the space.
    let at201 = format!("SYNTHETIC{} {}", "a".repeat(192), "b".repeat(150));
    assert_eq!(at201.chars().position(|c| c == ' '), Some(201));
    let out = lead_cut(&at201);
    assert_eq!(out, format!("SYNTHETIC{}{ellipsis}", "a".repeat(192)));

    // A space at index 299 (just outside the 299-char prefix) is not used.
    let at299 = format!("SYNTHETIC{} {}", "a".repeat(290), "b".repeat(10));
    assert_eq!(at299.chars().position(|c| c == ' '), Some(299));
    let out = lead_cut(&at299);
    assert_eq!(out, format!("SYNTHETIC{}{ellipsis}", "a".repeat(290)));

    // Multibyte without spaces: 301 chars → 299 + '…'.
    let mb = format!("SYNTHETIC{}", "\u{e9}".repeat(292));
    let out = lead_cut(&mb);
    assert_eq!(out, format!("SYNTHETIC{}{ellipsis}", "\u{e9}".repeat(290)));
    assert_eq!(out.chars().count(), 300);

    // Long lead through sanitize_lead: result ≤ 300 chars.
    let long = format!("SYNTHETIC {}", "word ".repeat(200));
    let lead = sanitize_lead(&long, false).unwrap();
    assert!(lead.chars().count() <= 300);
    assert!(lead.ends_with(ellipsis));
    assert_eq!(lead, format!("SYNTHETIC{}{ellipsis}", " word".repeat(57)));
}

#[test]
fn lead_empty_is_none() {
    assert_eq!(sanitize_lead("", false), None);
    assert_eq!(sanitize_lead(" \t\n", false), None);
    assert_eq!(
        sanitize_lead("<script>SYNTHETIC x</script><img src=x>", true),
        None
    );
    assert_eq!(sanitize_lead("\u{200b}\u{202e}", false), None);
    assert_eq!(
        sanitize_lead("SYNTHETIC lead", false).as_deref(),
        Some("SYNTHETIC lead")
    );
}

#[test]
fn headline_rules() {
    assert_eq!(
        sanitize_headline("", false),
        Err(ItemReject::MissingHeadline)
    );
    assert_eq!(
        sanitize_headline("  \t\n ", false),
        Err(ItemReject::MissingHeadline)
    );
    assert_eq!(
        sanitize_headline("<img src=\"synthetic.png\"><script>x</script>", true),
        Err(ItemReject::MissingHeadline)
    );
    let h400 = format!("SYNTHETIC {}", "h".repeat(390));
    assert_eq!(h400.chars().count(), 400);
    assert_eq!(
        sanitize_headline(&h400, false).as_deref(),
        Ok(h400.as_str())
    );
    // Collapsible whitespace does not count.
    let padded = format!("   {h400}   \n");
    assert_eq!(
        sanitize_headline(&padded, false).as_deref(),
        Ok(h400.as_str())
    );
    let h401 = format!("SYNTHETIC {}", "h".repeat(391));
    assert_eq!(h401.chars().count(), 401);
    assert_eq!(
        sanitize_headline(&h401, false),
        Err(ItemReject::HeadlineTooLong)
    );
    // 400 multibyte characters are fine (chars, not bytes).
    let mb = format!("SYNTHETIC {}", "\u{e9}".repeat(390));
    assert!(sanitize_headline(&mb, false).is_ok());
    // Never truncated.
    let long = format!("SYNTHETIC {}", "h ".repeat(300));
    assert_eq!(
        sanitize_headline(&long, false),
        Err(ItemReject::HeadlineTooLong)
    );
}

/// RSS fixture: CDATA description with `<script>`, `<img>`, `<style>`, `&reg;`,
/// `&mdash;` and `&nbsp;`, through the `fed_press` parser (`html_description = true`).
#[test]
fn fixture_html_description_through_fed_press() {
    let body = fixture("sanitize_html_description.xml");
    let ctx = ParseContext::new(RECEIVED_NS);
    let items = FedPress.parse(0, &body, &ctx).unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.headline, "SYNTHETIC HTML description item");
    let summary = item.summary.as_deref().unwrap();
    assert_eq!(
        summary,
        "SYNTHETIC Board\u{ae} lead with an image \u{2014} and bold text."
    );
    for leaked in ["script", "document", "chart", "png", "color", "<", ">", "&"] {
        assert!(!summary.contains(leaked), "summary leaks {leaked:?}");
    }
}

/// RSS fixture: bidi and zero-width characters in a title are removed.
#[test]
fn fixture_bidi_zero_width_headline() {
    let body = fixture("text_bidi_zero_width.xml");
    let raw = String::from_utf8(body.clone()).unwrap();
    for c in [
        '\u{202e}', '\u{200b}', '\u{2066}', '\u{feff}', '\u{200f}', '\u{200c}', '\u{200d}',
        '\u{2060}', '\u{200e}', '\u{202a}', '\u{2069}',
    ] {
        assert!(raw.contains(c), "fixture lacks U+{:04X}", u32::from(c));
    }
    let ctx = ParseContext::new(RECEIVED_NS);
    let items = FedPress.parse(0, &body, &ctx).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].headline, "SYNTHETIC rate decision text end");
    assert!(!items[0].headline.chars().any(is_forbidden_text_char));
}
