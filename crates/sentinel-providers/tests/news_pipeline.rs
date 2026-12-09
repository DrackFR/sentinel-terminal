#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.7.1, §4.9.2–§4.9.4 and §7 "Sources and pipeline": `fetch_poll` /
//! `ingest_poll` over `ScriptedTransport` with synthetic fixtures (offline).

#[path = "news_support.rs"]
mod support;

use std::time::Duration;

use sentinel_core::news::{NewsCategory, NewsExportClass, NewsRegion, PublishedBasis};
use sentinel_core::{EntityResolver, NewsChannel};
use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::news::schedule::{effective_interval, jitter_secs};
use sentinel_providers::news::sources::{bcb_press, fed_press};
use sentinel_providers::news::{
    fetch_poll, ingest_poll, next_due, FetchedPoll, ItemReject, NewsCursor, NewsError, NewsSource,
    NewsState,
};
use support::{
    assert_only_endpoints, by_headline, clock, news_fixture, ns, ok, pid, poll, rejected,
    scripted_gateway, status, NoResolver, TestSource, T0, T1, T2,
};

const FED_ATTRIBUTION: &str = "Source: Board of Governors of the Federal Reserve System";

#[test]
fn ingest_poll_is_a_plain_fn_and_fetch_poll_takes_no_state() {
    let _: fn(&dyn NewsSource, FetchedPoll, &dyn EntityResolver, &mut NewsState) -> _ = ingest_poll;
}

#[tokio::test]
async fn fetch_poll_three_argument_call_compiles_and_runs() {
    let src = fed_press::FedPress;
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let clock = clock(T0);
    let fetched = fetch_poll(&src, &gw, &clock).await;
    assert_eq!(fetched.provider, "fed_press");
    assert_eq!(fetched.attempted_at_ns, ns(T0));
    assert_eq!(fetched.received_ns, ns(T0));
    let bodies = fetched.outcome.unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].endpoint_index, 0);
    assert_eq!(bodies[0].body_sha256.len(), 64);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test]
async fn fed_press_success_emits_every_synthetic_item() {
    let src = fed_press::FedPress;
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (frame, stats) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();

    assert_eq!(frame.provider.as_str(), "fed_press");
    assert_eq!(frame.channel, NewsChannel::new("cb.fed").unwrap());
    assert_eq!(frame.polled_at_ns, ns(T0));
    assert!(frame.cold_start);
    assert_eq!(frame.items.len(), 3);
    assert_eq!(stats.new, 3);
    assert_eq!(stats.items_seen, 3);
    assert_eq!(stats.accepted, 3);
    assert!(stats.rejected.is_empty(), "{:?}", stats.rejected);
    for item in &frame.items {
        item.validate().unwrap();
        assert_eq!(item.provider.as_str(), "fed_press");
        assert_eq!(item.source, "Federal Reserve Board");
        assert!(item.headline.starts_with("SYNTHETIC "), "{}", item.headline);
        assert_eq!(item.category, NewsCategory::CentralBanks);
        assert_eq!(item.category.as_str(), "Central banks");
        assert_eq!(item.region, Some(NewsRegion::Americas));
        assert_eq!(item.export_class, NewsExportClass::AttributionRequired);
        assert_eq!(item.export_class.as_str(), "attribution_required");
        assert_eq!(item.attribution.as_deref(), Some(FED_ATTRIBUTION));
        assert_eq!(item.version, 1);
        assert_eq!(item.received_ns, ns(T0));
        assert_eq!(item.published_basis, PublishedBasis::Source);
        assert!(item.figis.is_empty() && item.tickers.is_empty());
        let lead = item.summary.as_deref().expect("fed_press keeps a lead");
        assert!(lead.starts_with("SYNTHETIC "), "{lead}");
        assert!(
            lead.chars().count() <= 300,
            "lead of {} chars",
            lead.chars().count()
        );
        assert!(item.url.starts_with("https://www.federalreserve.gov/"));
    }
    // Frame order: published_ns desc.
    let published: Vec<i64> = frame.items.iter().map(|i| i.published_ns).collect();
    let mut sorted = published.clone();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(published, sorted);

    let items = by_headline(&frame);
    let alpha = &items["SYNTHETIC Board announces synthetic action alpha"];
    // CDATA pubDate with trailing whitespace parses with the Source basis.
    assert_eq!(alpha.published_ns, ns("2026-12-07T15:00:00Z"));
    // `&reg;` inside a CDATA description is decoded; tags are stripped.
    assert_eq!(
        alpha.summary.as_deref(),
        Some("SYNTHETIC lead for the Fedwire\u{ae} Funds Service notice alpha.")
    );
    let bravo = &items["SYNTHETIC Board issues synthetic statement bravo"];
    let bravo_lead = bravo.summary.as_deref().unwrap();
    assert!(bravo_lead.ends_with('\u{2026}'), "{bravo_lead}");
    assert!(bravo_lead.chars().count() <= 300);
    assert_eq!(bravo.published_ns, ns("2026-12-04T19:30:00Z"));
    let charlie = &items["SYNTHETIC Board releases synthetic report charlie"];
    assert_eq!(charlie.published_ns, ns("2026-12-03T14:00:00Z"));

    let cursor = state.cursor(&pid("fed_press"), 0).unwrap();
    assert_eq!(cursor.last_success_ns, Some(ns(T0)));
    assert_eq!(cursor.last_attempt_ns, Some(ns(T0)));
    assert_eq!(cursor.consecutive_failures, 0);
    assert!(cursor.last_body_sha256.is_some());
    assert_eq!(state.seen.len(), 3);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test]
async fn identical_second_response_is_an_empty_frame_without_parse() {
    let src = TestSource::wrap(fed_press::FedPress);
    let t = ScriptedTransport::new();
    let body = news_fixture("fed_press/success.xml");
    t.push(ok(body.clone()));
    t.push(ok(body));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (first, _) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    assert_eq!(first.items.len(), 3);
    assert_eq!(src.parse_count(), 1);
    let seen_before = state.seen.clone();

    let (second, stats) = poll(&src, &gw, &clock(T1), &mut state).await.unwrap();
    assert!(second.items.is_empty());
    assert!(!second.cold_start);
    assert_eq!(second.polled_at_ns, ns(T1));
    assert_eq!(stats.unchanged_body, 1);
    assert_eq!(stats.new + stats.revised + stats.unchanged, 0);
    assert_eq!(src.parse_count(), 1, "an unchanged body is never parsed");
    // Only `last_seen_ns` is refreshed (items still present in the feed).
    assert_eq!(state.seen.len(), seen_before.len());
    for (id, before) in seen_before.entries() {
        let mut expected = before.clone();
        expected.last_seen_ns = ns(T1);
        assert_eq!(state.seen.get(id), Some(&expected));
    }
    let cursor = state.cursor(&pid("fed_press"), 0).unwrap();
    assert_eq!(cursor.last_success_ns, Some(ns(T1)));
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn revision_fixture_emits_only_the_revised_item_as_version_2() {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(ok(news_fixture("fed_press/revision.xml")));
    let gw = scripted_gateway(&t);
    let src = fed_press::FedPress;
    let mut state = NewsState::default();
    let (first, _) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    let original = by_headline(&first)["SYNTHETIC Board issues synthetic statement bravo"].clone();

    let (frame, stats) = poll(&src, &gw, &clock(T1), &mut state).await.unwrap();
    assert_eq!(frame.items.len(), 1, "only the revised item");
    let revised = &frame.items[0];
    assert_eq!(
        revised.headline,
        "SYNTHETIC Board issues corrected synthetic statement bravo"
    );
    assert_eq!(revised.id, original.id);
    assert_eq!(revised.version, 2);
    assert_eq!(revised.received_ns, ns(T1));
    assert_eq!(revised.published_ns, original.published_ns);
    assert_ne!(revised.content_hash, original.content_hash);
    assert_eq!(revised.url_key, original.url_key);
    assert_eq!(stats.revised, 1);
    assert_eq!(stats.unchanged, 2);
    assert_eq!(stats.new, 0);
    assert_eq!(stats.unchanged_body, 0);
    assert_eq!(state.seen.get(&original.id).unwrap().version, 2);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn http_503_counts_a_failure_and_changes_no_seen_entry_or_body_hash() {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(status(503));
    t.push(status(503));
    t.push(status(503));
    let gw = scripted_gateway(&t);
    let src = TestSource::wrap(fed_press::FedPress);
    let mut state = NewsState::default();
    poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    let seen_before = state.seen.clone();
    let sha_before = state
        .cursor(&pid("fed_press"), 0)
        .unwrap()
        .last_body_sha256
        .clone();
    assert!(sha_before.is_some());

    let times = [T1, T2, "2026-12-08T14:00:00Z"];
    for (i, at) in times.iter().enumerate() {
        let fetched = fetch_poll(&src, &gw, &clock(at)).await;
        assert_eq!(fetched.outcome, Err(NewsError::Http { status: 503 }));
        let err = ingest_poll(&src, fetched, &NoResolver, &mut state).unwrap_err();
        assert_eq!(err, NewsError::Http { status: 503 });
        let cursor = state.cursor(&pid("fed_press"), 0).unwrap();
        assert_eq!(cursor.consecutive_failures, u32::try_from(i + 1).unwrap());
        assert_eq!(cursor.last_attempt_ns, Some(ns(at)));
        assert_eq!(cursor.last_success_ns, Some(ns(T0)));
        assert_eq!(cursor.last_body_sha256, sha_before);
        assert_eq!(state.seen, seen_before, "SeenIndex equal by value");
    }
    assert_eq!(src.parse_count(), 1);
    assert_eq!(t.requests().len(), 4, "the pipeline adds no retry loop");
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);

    // next_due doubles the interval up to x4 (after 2 and 3 failures).
    let d = fed_press::DESCRIPTOR;
    let jitter = i64::from(jitter_secs("fed_press")) * 1_000_000_000;
    let base = i64::try_from(d.poll_interval.as_nanos()).unwrap();
    let last_attempt = ns("2026-12-08T14:00:00Z");
    let now = ns("2026-12-08T14:05:00Z");
    let mut cursor = state.cursor(&pid("fed_press"), 0).unwrap().clone();
    for (failures, mult) in [(0u32, 1i64), (1, 2), (2, 4), (3, 4), (9, 4)] {
        cursor.consecutive_failures = failures;
        let due = next_due(&cursor, d.poll_interval, d.min_interval, now);
        assert_eq!(
            due - last_attempt,
            base * mult + jitter,
            "failures={failures}"
        );
    }
    assert_eq!(
        effective_interval(d.poll_interval, d.min_interval, 3),
        Duration::from_secs(3600)
    );
    // Without a recorded attempt the schedule starts at `now`.
    let fresh = NewsCursor::new(pid("fed_press"), 0);
    assert_eq!(
        next_due(&fresh, d.poll_interval, d.min_interval, now),
        now + base + jitter
    );
}

#[tokio::test]
async fn bcb_press_partial_cycle_commits_nothing_then_full_cycle_parses_both() {
    let src = TestSource::enabled(bcb_press::BcbPress);
    let t = ScriptedTransport::new();
    // Cycle 0: both endpoints empty (commits both body hashes).
    t.push(ok(news_fixture("bcb_press/notas_empty.xml")));
    t.push(ok(news_fixture("bcb_press/copom_empty.xml")));
    // Cycle 1: endpoint 0 success, endpoint 1 HTTP 503.
    t.push(ok(news_fixture("bcb_press/notas_success.xml")));
    t.push(status(503));
    // Cycle 2: both success.
    t.push(ok(news_fixture("bcb_press/notas_success.xml")));
    t.push(ok(news_fixture("bcb_press/copom_success.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let bcb = pid("bcb_press");

    let (frame0, _) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    assert!(frame0.items.is_empty());
    assert_eq!(src.parse_count(), 2);
    let sha0: Vec<Option<String>> = (0..2)
        .map(|i| state.cursor(&bcb, i).unwrap().last_body_sha256.clone())
        .collect();
    assert!(sha0.iter().all(Option::is_some));
    let seen_before = state.seen.clone();

    let err = poll(&src, &gw, &clock(T1), &mut state).await.unwrap_err();
    assert_eq!(err, NewsError::Http { status: 503 });
    assert_eq!(src.parse_count(), 2, "a failed cycle parses nothing");
    for i in 0..2u8 {
        let c = state.cursor(&bcb, i).unwrap();
        assert_eq!(c.last_body_sha256, sha0[usize::from(i)], "endpoint {i}");
        assert_eq!(c.consecutive_failures, 1);
        assert_eq!(c.last_success_ns, Some(ns(T0)));
    }
    assert_eq!(state.seen, seen_before);

    let (frame2, stats) = poll(&src, &gw, &clock(T2), &mut state).await.unwrap();
    assert_eq!(src.parse_count(), 4, "both endpoints parsed");
    let items = by_headline(&frame2);
    for headline in [
        "SYNTHETIC BCB divulga nota sintetica 101",
        "SYNTHETIC BCB divulga nota sintetica 102",
    ] {
        let item = items
            .get(headline)
            .unwrap_or_else(|| panic!("missing {headline}"));
        assert_eq!(item.severity_hint, None);
        assert_eq!(item.version, 1);
    }
    for headline in [
        "SYNTHETIC Copom mantem a taxa sintetica",
        "SYNTHETIC Copom publica comunicado sintetico 202",
    ] {
        assert_eq!(items[headline].severity_hint, Some(3));
    }
    assert_eq!(frame2.items.len(), 4);
    assert_eq!(stats.new, 4);
    for i in 0..2u8 {
        let c = state.cursor(&bcb, i).unwrap();
        assert_eq!(c.consecutive_failures, 0);
        assert_ne!(c.last_body_sha256, sha0[usize::from(i)]);
    }
    assert_eq!(t.requests().len(), 6);
    assert_only_endpoints(&t, &[&bcb_press::DESCRIPTOR]);
}

#[tokio::test]
async fn body_of_2_mib_plus_one_is_refused_before_any_parse() {
    let src = TestSource::wrap(fed_press::FedPress);
    let t = ScriptedTransport::new();
    t.push(ok(vec![b' '; 2 * 1024 * 1024 + 1]));
    let gw = scripted_gateway(&t);
    let fetched = fetch_poll(&src, &gw, &clock(T0)).await;
    assert_eq!(
        fetched.outcome,
        Err(NewsError::TooLarge {
            len: 2 * 1024 * 1024 + 1
        })
    );
    assert_eq!(src.parse_count(), 0);
    let mut state = NewsState::default();
    let err = ingest_poll(&src, fetched, &NoResolver, &mut state).unwrap_err();
    assert!(matches!(err, NewsError::TooLarge { .. }));
    assert_eq!(src.parse_count(), 0, "still no parse after ingest_poll");
    let c = state.cursor(&pid("fed_press"), 0).unwrap();
    assert_eq!(c.consecutive_failures, 1);
    assert_eq!(c.last_body_sha256, None);
    assert!(state.seen.is_empty());

    // Exactly 2 MiB is admitted (and then fails to parse as XML).
    t.push(ok(vec![b' '; 2 * 1024 * 1024]));
    let fetched = fetch_poll(&src, &gw, &clock(T1)).await;
    assert!(fetched.outcome.is_ok());
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn six_hundred_item_feed_parses_500_and_counts_100_truncated() {
    let src = TestSource::wrap(fed_press::FedPress);
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("volume/rss_600.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (frame, stats) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    assert_eq!(stats.items_seen, 500);
    assert_eq!(stats.items_truncated, 100);
    assert_eq!(stats.accepted, 500);
    assert_eq!(frame.items.len(), 500);
    assert!(frame
        .items
        .iter()
        .all(|i| i.headline.as_str() <= "SYNTHETIC volume item 500"));
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn parse_error_counts_a_failure_and_commits_nothing() {
    let src = TestSource::wrap(fed_press::FedPress);
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(ok(news_fixture("fed_press/error.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    let before = state.clone();
    let err = poll(&src, &gw, &clock(T1), &mut state).await.unwrap_err();
    assert!(matches!(err, NewsError::Xml(_)), "{err:?}");
    assert_eq!(state.seen, before.seen);
    let c = state.cursor(&pid("fed_press"), 0).unwrap();
    let b = before.cursor(&pid("fed_press"), 0).unwrap();
    assert_eq!(c.last_body_sha256, b.last_body_sha256);
    assert_eq!(c.consecutive_failures, 1);
    assert_eq!(c.last_attempt_ns, Some(ns(T1)));
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn fed_press_empty_feed_is_an_empty_successful_frame() {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/empty.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (frame, stats) = poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
        .await
        .unwrap();
    assert!(frame.items.is_empty());
    assert!(frame.cold_start);
    assert_eq!(stats.items_seen, 0);
    assert_eq!(
        rejected(&stats.rejected, ItemReject::DuplicateInResponse),
        0
    );
    assert_eq!(
        state.cursor(&pid("fed_press"), 0).unwrap().last_success_ns,
        Some(ns(T0))
    );
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}
