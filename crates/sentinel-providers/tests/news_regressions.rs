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

// ---------------------------------------------------------------------------------------
// Second review round (Neon): strict offset grammar, `.later()` for date-only folds,
// attribute-count cap, defensive `ingest_poll` admission, eviction on unchanged bodies.
// ---------------------------------------------------------------------------------------

/// Resolver that knows nothing (official sources carry no symbols).
struct NoResolver;

impl sentinel_core::EntityResolver for NoResolver {
    fn resolve_vendor_ticker(
        &self,
        _provider: &ProviderId,
        _vendor_symbol: &str,
    ) -> Result<Option<sentinel_core::VendorTickerMapping>, sentinel_core::CoreError> {
        Ok(None)
    }

    fn instrument(
        &self,
        _figi: &sentinel_core::Figi,
    ) -> Result<Option<sentinel_core::InstrumentNode>, sentinel_core::CoreError> {
        Ok(None)
    }

    fn entity_by_lei(
        &self,
        _lei: &sentinel_core::Lei,
    ) -> Result<Option<sentinel_core::EntityNode>, sentinel_core::CoreError> {
        Ok(None)
    }
}

/// 2026-12-08T13:00:00Z: one hour after `RECEIVED_NS`.
const LATER_NS: i64 = RECEIVED_NS + 3_600_000_000_000;

fn fed_success() -> Vec<u8> {
    std::fs::read(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/news/fed_press/success.xml"),
    )
    .unwrap()
}

fn fetched(body: Vec<u8>, at: i64) -> sentinel_providers::news::pipeline::FetchedPoll {
    use sentinel_providers::news::identity::body_sha256;
    use sentinel_providers::news::pipeline::{FetchedBody, FetchedPoll};
    FetchedPoll {
        provider: "fed_press",
        attempted_at_ns: at,
        received_ns: at,
        outcome: Ok(vec![FetchedBody {
            endpoint_index: 0,
            body_sha256: body_sha256(&body),
            body,
        }]),
    }
}

#[test]
fn lenient_offsets_are_never_source() {
    // Each would move the instant by about a day if jiff's leniency were trusted.
    let iso = [
        "2026-12-07T12:00:00+25:00:00",
        "2026-12-07T12:00:00+2500",
        "2026-12-07T12:00:00+25",
        "2026-12-07T12:00:00+25:00[UTC]",
        "2026-12-07T12:00:00+25:00",
        "2026-12-07T12:00:00+01:00[Europe/Paris]",
        "2026-12-07T12:00:00+0100",
        "2026-12-07T12:00:00+01",
        "2026-12-07T12:00:00+01:00:00",
        "2026-12-07T12:00+01:00",
        "2026-12-07T12:00:00.1234567890Z",
    ];
    for raw in iso {
        for format in [TimeFormat::Rfc3339, TimeFormat::DcDate] {
            let t = resolve_published(Some(raw), format, None, LATER_NS);
            assert_eq!(t.basis, PublishedBasis::Capture, "{raw} ({format:?})");
            assert_eq!(t.published_ns, LATER_NS, "{raw}");
        }
    }
    for raw in [
        "Mon, 07 Dec 2026 12:00:00 +2500",
        "Mon, 07 Dec 2026 12:00:00 -2400",
        "Mon, 07 Dec 2026 12:00:00 +0160",
    ] {
        for format in [TimeFormat::Rfc2822, TimeFormat::DcDate] {
            let t = resolve_published(Some(raw), format, None, LATER_NS);
            assert_eq!(t.basis, PublishedBasis::Capture, "{raw} ({format:?})");
            assert_eq!(t.published_ns, LATER_NS, "{raw}");
        }
    }
}

#[test]
fn strict_offset_grammar_still_accepts_valid_stamps() {
    // 2026-12-07T11:00:00Z.
    let expected = RECEIVED_NS - 25 * 3_600_000_000_000;
    for raw in [
        "2026-12-07T11:00:00Z",
        "2026-12-07t11:00:00z",
        "2026-12-07 11:00:00Z",
        "2026-12-07T12:00:00+01:00",
        "2026-12-07T08:00:00-03:00",
        "2026-12-07T11:00:00.000000000Z",
        "2026-12-08T10:59:00+23:59",
    ] {
        let t = resolve_published(Some(raw), TimeFormat::Rfc3339, None, LATER_NS);
        assert_eq!(t.basis, PublishedBasis::Source, "{raw}");
        assert_eq!(t.published_ns, expected, "{raw}");
    }
    let t = resolve_published(
        Some("Mon, 07 Dec 2026 06:00:00 -0500"),
        TimeFormat::Rfc2822,
        None,
        LATER_NS,
    );
    assert_eq!(
        (t.basis, t.published_ns),
        (PublishedBasis::Source, expected)
    );
}

#[test]
fn date_only_in_a_fall_back_fold_at_midnight_takes_the_later_instant() {
    use jiff::tz::TimeZone;
    use sentinel_providers::news::time::date_only_instant;
    let tz = TimeZone::get("America/Havana").expect("America/Havana in the bundled tzdb");
    // (D, expected D3 instant, earlier instant): `D+1 00:00` local is
    // - a fall-back fold on 2025-11-02 (00:00-00:59 happens twice: CDT, then CST);
    // - a spring-forward gap on 2026-03-08 (00:00 CST jumps to 01:00 CDT).
    // `.later()` gives the upper bound in both cases; Compatible picks the earlier
    // instant in a fold, an hour of look-ahead.
    let cases = [
        (
            (2025, 11, 1),
            "2025-11-02T05:00:00Z",
            "2025-11-02T04:00:00Z",
        ),
        ((2026, 3, 7), "2026-03-08T05:00:00Z", "2026-03-08T04:00:00Z"),
    ];
    for ((y, m, d), later, earlier) in cases {
        let next = jiff::civil::date(y, m, d).tomorrow().unwrap();
        let ambiguous = tz.to_ambiguous_zoned_datetime(next.at(0, 0, 0, 0));
        assert!(
            ambiguous.is_ambiguous(),
            "{next} is a fold or a gap in Havana"
        );
        assert_eq!(
            ambiguous.clone().earlier().unwrap().timestamp().to_string(),
            earlier
        );
        assert_eq!(ambiguous.later().unwrap().timestamp().to_string(), later);
        let got = date_only_instant(jiff::civil::date(y, m, d), Some("America/Havana")).unwrap();
        let expected: jiff::Timestamp = later.parse().unwrap();
        assert_eq!(i128::from(got), expected.as_nanosecond(), "{y}-{m}-{d}");
    }
    let fold = tz.to_ambiguous_zoned_datetime(jiff::civil::date(2025, 11, 2).at(0, 0, 0, 0));
    assert!(fold.is_ambiguous());
    // A non-ambiguous zone is unchanged: Sao Paulo midnight = 03:00Z.
    let sp = date_only_instant(jiff::civil::date(2026, 12, 7), Some("America/Sao_Paulo")).unwrap();
    let expected: jiff::Timestamp = "2026-12-08T03:00:00Z".parse().unwrap();
    assert_eq!(i128::from(sp), expected.as_nanosecond());
}

#[test]
fn attribute_count_is_capped() {
    use sentinel_providers::news::error::{NewsError, XmlError};
    use sentinel_providers::news::xml::{guard_scan, MAX_ATTRIBUTES};
    assert_eq!(MAX_ATTRIBUTES, 128);
    let doc = |extra: usize| {
        let mut d = String::from("<rss version=\"2.0\"");
        for i in 0..extra {
            d.push_str(&format!(" a{i}=\"x\""));
        }
        d.push_str("><channel/></rss>");
        d.into_bytes()
    };
    // `version` plus 127 more = 128 attributes: accepted.
    assert!(guard_scan(&doc(MAX_ATTRIBUTES - 1)).0.is_ok());
    // 129 attributes: refused.
    assert_eq!(
        guard_scan(&doc(MAX_ATTRIBUTES)).0,
        Err(NewsError::Xml(XmlError::Malformed))
    );
}

#[test]
fn ingest_poll_rechecks_body_size_and_body_hash() {
    use sentinel_providers::news::error::NewsError;
    use sentinel_providers::news::pipeline::{ingest_poll, MAX_BODY_BYTES};
    let provider = ProviderId::new("fed_press").unwrap();
    // A hand-built poll above 2 MiB is refused and counted as a failure.
    let mut state = NewsState::default();
    let big = fetched(vec![b' '; MAX_BODY_BYTES + 1], LATER_NS);
    let err = ingest_poll(&FedPress, big, &NoResolver, &mut state).unwrap_err();
    assert_eq!(
        err,
        NewsError::TooLarge {
            len: MAX_BODY_BYTES + 1
        }
    );
    assert_eq!(state.cursor(&provider, 0).unwrap().consecutive_failures, 1);
    assert!(state.seen.is_empty());
    // A body hash that does not match the body cannot trigger the unchanged path.
    let mut state = NewsState::default();
    let mut spoofed = fetched(fed_success(), LATER_NS);
    if let Ok(bodies) = spoofed.outcome.as_mut() {
        bodies[0].body_sha256 = "0".repeat(64);
    }
    let err = ingest_poll(&FedPress, spoofed, &NoResolver, &mut state).unwrap_err();
    assert_eq!(err, NewsError::Config("body sha256"));
    assert_eq!(state.cursor(&provider, 0).unwrap().last_body_sha256, None);
}

/// An Enabled source with no endpoint (only reachable through a hand-built descriptor).
struct NoEndpoints;

static NO_ENDPOINTS: sentinel_providers::news::descriptor::NewsSourceDescriptor =
    sentinel_providers::news::descriptor::NewsSourceDescriptor {
        endpoints: &[],
        ..sentinel_providers::news::sources::fed_press::DESCRIPTOR
    };

impl NewsSource for NoEndpoints {
    fn descriptor(&self) -> &sentinel_providers::news::descriptor::NewsSourceDescriptor {
        &NO_ENDPOINTS
    }
    fn requests(
        &self,
    ) -> Result<
        Vec<sentinel_providers::http::GatewayRequest>,
        sentinel_providers::news::error::NewsError,
    > {
        Ok(Vec::new())
    }
    fn parse(
        &self,
        _endpoint_index: usize,
        _body: &[u8],
        _ctx: &ParseContext,
    ) -> Result<
        Vec<sentinel_providers::news::descriptor::RawCandidate>,
        sentinel_providers::news::error::NewsError,
    > {
        Ok(Vec::new())
    }
}

#[test]
fn zero_bodies_are_not_an_unchanged_body_cycle() {
    use sentinel_providers::news::pipeline::{ingest_poll, FetchedPoll};
    let mut state = NewsState::default();
    let poll = FetchedPoll {
        provider: "fed_press",
        attempted_at_ns: LATER_NS,
        received_ns: LATER_NS,
        outcome: Ok(Vec::new()),
    };
    let (frame, stats) = ingest_poll(&NoEndpoints, poll, &NoResolver, &mut state).unwrap();
    assert_eq!(stats.unchanged_body, 0);
    assert!(frame.items.is_empty());
}

#[test]
fn unchanged_body_cycle_still_evicts() {
    use sentinel_core::news::SeenEntry;
    use sentinel_providers::news::pipeline::ingest_poll;
    let mut state = NewsState::default();
    let (frame, _) = ingest_poll(
        &FedPress,
        fetched(fed_success(), LATER_NS),
        &NoResolver,
        &mut state,
    )
    .unwrap();
    assert!(!frame.items.is_empty());
    let kept = state.seen.len();
    // A stale entry of another provider, older than the 30-day window.
    let stale = NewsItemId::new("f".repeat(32)).unwrap();
    state.seen.seed([(
        stale.clone(),
        SeenEntry {
            provider: ProviderId::new("other_feed").unwrap(),
            url_key: UrlKey::new("e".repeat(32)).unwrap(),
            version: 1,
            content_hash: ContentHash::new("d".repeat(64)).unwrap(),
            first_received_ns: 1,
            last_seen_ns: 1,
        },
    )]);
    assert_eq!(state.seen.len(), kept + 1);
    let next = LATER_NS + 900_000_000_000;
    let (frame, stats) = ingest_poll(
        &FedPress,
        fetched(fed_success(), next),
        &NoResolver,
        &mut state,
    )
    .unwrap();
    assert_eq!(stats.unchanged_body, 1);
    assert!(frame.items.is_empty());
    assert!(
        state.seen.get(&stale).is_none(),
        "stale entry evicted on the unchanged path"
    );
    assert_eq!(state.seen.len(), kept);
    // The still-present items were refreshed, not evicted.
    assert!(state.seen.entries().all(|(_, e)| e.last_seen_ns == next));
}
