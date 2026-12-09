#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.6.3 (item language): descriptor default, overridden by RSS
//! `<language>` or Atom `xml:lang` (feed or entry; entry wins) when the primary subtag is
//! allow-listed; any other value is `und`. No text-based detection.

use sentinel_core::news::NewsLang;
use sentinel_providers::news::atom::parse_atom;
use sentinel_providers::news::descriptor::{resolve_lang, NewsSource, ParseContext};
use sentinel_providers::news::rss::parse_rss;
use sentinel_providers::news::sources::bcb_press::BcbPress;
use sentinel_providers::news::sources::fed_press::FedPress;

/// 2026-12-08T13:00:00Z.
const RECEIVED_NS: i64 = 1_796_734_800_000_000_000;

fn rss(language: Option<&str>) -> String {
    let lang = language.map_or(String::new(), |l| format!("<language>{l}</language>"));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel><title>SYNTHETIC feed</title>{lang}
<item><title>SYNTHETIC language item</title><link>https://www.federalreserve.gov/newsevents/synthetic-lang.htm</link><guid>synthetic-lang</guid><pubDate>Mon, 07 Dec 2026 15:00:00 GMT</pubDate></item>
</channel></rss>"#
    )
}

fn atom(feed_lang: Option<&str>, entry_lang: Option<&str>) -> String {
    let attr = |l: Option<&str>| l.map_or(String::new(), |l| format!(r#" xml:lang="{l}""#));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"{}><title>SYNTHETIC feed</title><id>synthetic-feed</id>
<entry{}><id>synthetic-entry-1</id><title type="text">SYNTHETIC nota de imprensa</title><link href="https://www.bcb.gov.br/detalhenoticia/synthetic/nota-1"/><updated>2026-12-07T12:00:00-03:00</updated></entry>
</feed>"#,
        attr(feed_lang),
        attr(entry_lang)
    )
}

fn fed_lang(language: Option<&str>) -> NewsLang {
    let ctx = ParseContext::new(RECEIVED_NS);
    let items = FedPress.parse(0, rss(language).as_bytes(), &ctx).unwrap();
    assert_eq!(items.len(), 1, "{language:?}");
    items[0].lang
}

fn bcb_lang(feed_lang: Option<&str>, entry_lang: Option<&str>) -> NewsLang {
    let ctx = ParseContext::new(RECEIVED_NS);
    let items = BcbPress
        .parse(0, atom(feed_lang, entry_lang).as_bytes(), &ctx)
        .unwrap();
    assert_eq!(items.len(), 1, "{feed_lang:?} {entry_lang:?}");
    items[0].lang
}

#[test]
fn resolve_lang_rules() {
    assert_eq!(
        resolve_lang(NewsLang::Pt, Some("en-us"), None),
        NewsLang::En
    );
    assert_eq!(
        resolve_lang(NewsLang::En, Some("pt-BR"), None),
        NewsLang::Pt
    );
    assert_eq!(resolve_lang(NewsLang::En, Some("zz"), None), NewsLang::Und);
    assert_eq!(resolve_lang(NewsLang::En, None, None), NewsLang::En);
    assert_eq!(resolve_lang(NewsLang::Pt, None, None), NewsLang::Pt);
    // Entry overrides feed, in both directions.
    assert_eq!(
        resolve_lang(NewsLang::En, Some("en"), Some("pt-BR")),
        NewsLang::Pt
    );
    assert_eq!(
        resolve_lang(NewsLang::En, Some("pt-BR"), Some("zz")),
        NewsLang::Und
    );
    assert_eq!(
        resolve_lang(NewsLang::Und, Some("zz"), Some("EN")),
        NewsLang::En
    );
    // Case-insensitive primary subtag; whitespace-only or empty is "absent".
    for (tag, lang) in [
        ("EN-US", NewsLang::En),
        ("Pt_br", NewsLang::Pt),
        (" es-ES ", NewsLang::Es),
        ("de", NewsLang::De),
        ("fr-CA", NewsLang::Fr),
        ("it", NewsLang::It),
        ("eng", NewsLang::Und),
        ("en2", NewsLang::Und),
        ("ptbr", NewsLang::Und),
        ("x-en", NewsLang::Und),
    ] {
        assert_eq!(resolve_lang(NewsLang::Pt, Some(tag), None), lang, "{tag:?}");
    }
    assert_eq!(resolve_lang(NewsLang::Pt, Some(""), None), NewsLang::Pt);
    assert_eq!(resolve_lang(NewsLang::Pt, Some("  "), None), NewsLang::Pt);
    assert_eq!(NewsLang::Und.as_str(), "und");
}

#[test]
fn rss_channel_language() {
    let ctx = ParseContext::new(RECEIVED_NS);
    let feed = parse_rss(rss(Some("en-us")).as_bytes(), false, false, &ctx).unwrap();
    assert_eq!(feed.lang.as_deref(), Some("en-us"));
    assert_eq!(
        resolve_lang(NewsLang::Pt, feed.lang.as_deref(), None),
        NewsLang::En
    );

    let feed = parse_rss(rss(None).as_bytes(), false, false, &ctx).unwrap();
    assert_eq!(feed.lang, None);

    // Through fed_press (default En).
    assert_eq!(fed_lang(Some("en-us")), NewsLang::En);
    assert_eq!(fed_lang(Some("pt-BR")), NewsLang::Pt);
    assert_eq!(fed_lang(Some("zz")), NewsLang::Und);
    assert_eq!(fed_lang(None), NewsLang::En);
    // A headline in another language does not change anything (no detection).
    let body = rss(None).replace(
        "SYNTHETIC language item",
        "SYNTHETIC nota sobre política monetária",
    );
    let ctx = ParseContext::new(RECEIVED_NS);
    let items = FedPress.parse(0, body.as_bytes(), &ctx).unwrap();
    assert_eq!(items[0].lang, NewsLang::En);
}

#[test]
fn atom_feed_and_entry_xml_lang() {
    let ctx = ParseContext::new(RECEIVED_NS);
    let feed = parse_atom(atom(Some("pt-BR"), Some("en")).as_bytes(), false, &ctx).unwrap();
    assert_eq!(feed.lang.as_deref(), Some("pt-BR"));
    assert_eq!(feed.entries[0].lang.as_deref(), Some("en"));
    assert_eq!(
        resolve_lang(
            NewsLang::Und,
            feed.lang.as_deref(),
            feed.entries[0].lang.as_deref()
        ),
        NewsLang::En
    );

    // Through bcb_press (default Pt).
    assert_eq!(bcb_lang(Some("pt-BR"), None), NewsLang::Pt);
    assert_eq!(bcb_lang(Some("en"), None), NewsLang::En);
    assert_eq!(bcb_lang(Some("zz"), None), NewsLang::Und);
    assert_eq!(bcb_lang(None, None), NewsLang::Pt);
    // Entry xml:lang overrides the feed xml:lang.
    assert_eq!(bcb_lang(Some("en"), Some("pt-BR")), NewsLang::Pt);
    assert_eq!(bcb_lang(Some("pt-BR"), Some("en-GB")), NewsLang::En);
    assert_eq!(bcb_lang(Some("pt-BR"), Some("zz")), NewsLang::Und);
    assert_eq!(bcb_lang(None, Some("zz")), NewsLang::Und);
    assert_eq!(bcb_lang(None, Some("es")), NewsLang::Es);
}
