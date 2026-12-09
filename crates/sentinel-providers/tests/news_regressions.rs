//! SPEC-0032 §4.4.3, §4.6.1, §4.7.2–§4.7.4: regression tests for defects found by the
//! N1 adversarial review (raw-text script contents, unquoted `/>`, quadratic entity
//! scan, text-node truncation prefix, nested HTML in feed fields, RFC 3339 offset range,
//! monotonic `last_seen_ns`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use sentinel_core::news::{ContentHash, NewsItemId, Observation, SeenIndex, UrlKey};
use sentinel_core::{news::PublishedBasis, ProviderId};
use sentinel_providers::news::descriptor::{NewsSource, ParseContext};
use sentinel_providers::news::sanitize::{decode_html_entities, sanitize_lead, strip_tags};
use sentinel_providers::news::sources::fed_press::FedPress;
use sentinel_providers::news::state::{decode_state, encode_state, NewsState};
use sentinel_providers::news::time::{resolve_published, TimeFormat};
use sentinel_providers::news::xml::{decode_xml_body, XmlGuard, XmlNode};

/// 2026-12-08T12:00:00Z.
const RECEIVED_NS: i64 = 1_796_731_200_000_000_000;

#[test]
fn script_contents_with_less_than_do_not_swallow_the_rest() {
    let out = strip_tags("<script>for(i=0;i<n;i++){}</script><p>SYNTHETIC Fed raises rates</p>");
    assert!(out.contains("SYNTHETIC Fed raises rates"), "{out:?}");
    assert!(!out.contains("for("));
    let out = strip_tags("<script>x='<b';</script>SYNTHETIC Body");
    assert_eq!(out.trim(), "SYNTHETIC Body");
    let out = strip_tags("<STYLE>p{a:b}</Style >SYNTHETIC styled");
    assert_eq!(out.trim(), "SYNTHETIC styled");
}

#[test]
fn unquoted_value_ending_in_slash_is_not_self_closing() {
    let out = strip_tags("<iframe src=a/>hidden frame</iframe>SYNTHETIC visible");
    assert!(!out.contains("hidden"), "{out:?}");
    assert!(out.contains("SYNTHETIC visible"));
    // A genuinely self-closed drop element does not hide what follows.
    let out = strip_tags("<object data=\"x\" />SYNTHETIC after");
    assert!(out.contains("SYNTHETIC after"), "{out:?}");
}

#[test]
fn entity_decoding_is_linear_on_a_field_of_ampersands() {
    let input = "&".repeat(65_536);
    let start = Instant::now();
    let out = decode_html_entities(&input);
    assert_eq!(out, input);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_cut_text_node_is_a_prefix_of_the_decoded_node() {
    let mut doc = String::from("<rss version=\"2.0\"><channel><title>");
    doc.push_str(&"a".repeat(65_535));
    doc.push_str("\u{e9}&amp;tail</title></channel></rss>");
    let text = decode_xml_body(doc.as_bytes()).unwrap();
    let mut guard = XmlGuard::new(&text);
    let mut texts = Vec::new();
    while let Some(node) = guard.next_node().unwrap() {
        if let XmlNode::Text(t) = node {
            texts.push(t);
        }
    }
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].len(), 65_535);
    assert!(texts[0].bytes().all(|b| b == b'a'));
}

#[test]
fn nested_markup_in_an_html_description_is_sanitized() {
    let body = "<rss version=\"2.0\"><channel><title>SYNTHETIC feed</title><item>\
         <title>SYNTHETIC nested markup</title>\
         <link>https://www.federalreserve.gov/synthetic/nested.htm</link>\
         <guid>synthetic-nested-1</guid>\
         <description><p>SYNTHETIC lead</p><figcaption>credit line</figcaption>\
         <script>var a=1</script><p>second</p></description>\
         <pubDate>Tue, 08 Dec 2026 10:00:00 GMT</pubDate></item></channel></rss>";
    let ctx = ParseContext::new(RECEIVED_NS);
    let items = FedPress.parse(0, body.as_bytes(), &ctx).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].summary.as_deref(), Some("SYNTHETIC lead second"));
    // The same rule applied to the flattened text.
    assert_eq!(
        sanitize_lead("<p>SYNTHETIC a</p><img src=x>b", true).as_deref(),
        Some("SYNTHETIC a b")
    );
}

#[test]
fn rfc3339_offset_outside_the_allowed_range_is_capture() {
    for raw in [
        "2026-12-07T15:00:00+25:00",
        "2026-12-07T15:00:00-24:00",
        "2026-12-07T15:00:00+01:60",
    ] {
        let t = resolve_published(Some(raw), TimeFormat::Rfc3339, None, RECEIVED_NS);
        assert_eq!(t.basis, PublishedBasis::Capture, "{raw}");
        assert_eq!(t.published_ns, RECEIVED_NS);
    }
    let t = resolve_published(
        Some("2026-12-07T15:00:00+23:59"),
        TimeFormat::Rfc3339,
        None,
        RECEIVED_NS,
    );
    assert_eq!(t.basis, PublishedBasis::Source);
}

#[test]
fn last_seen_never_moves_backwards_and_state_still_roundtrips() {
    let provider = ProviderId::new("fed_press").unwrap();
    let id = NewsItemId::new("0".repeat(32)).unwrap();
    let alias = NewsItemId::new("1".repeat(32)).unwrap();
    let url = UrlKey::new("2".repeat(32)).unwrap();
    let hash = ContentHash::new("3".repeat(64)).unwrap();
    let other = ContentHash::new("4".repeat(64)).unwrap();
    let mut seen = SeenIndex::default();
    assert_eq!(
        seen.observe(&id, &provider, &url, &hash, 1_000),
        Observation::New
    );
    // The clock steps back for each outcome that touches the entry.
    assert_eq!(
        seen.observe(&id, &provider, &url, &hash, 500),
        Observation::Unchanged
    );
    assert!(matches!(
        seen.observe(&alias, &provider, &url, &hash, 400),
        Observation::DuplicateOf(_)
    ));
    assert!(matches!(
        seen.observe(&id, &provider, &url, &other, 300),
        Observation::Revised {
            version: 2,
            first_received_ns: 1_000
        }
    ));
    let entry = seen.get(&id).unwrap();
    assert_eq!(entry.last_seen_ns, 1_000);
    assert!(entry.first_received_ns <= entry.last_seen_ns);
    let state = NewsState::new(seen);
    let back = decode_state(&encode_state(&state).unwrap()).unwrap();
    assert_eq!(back, state);
}
