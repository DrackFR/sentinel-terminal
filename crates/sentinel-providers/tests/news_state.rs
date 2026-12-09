#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.11 (restart state): deterministic `encode_state` / `decode_state`,
//! warm restart, cold start with and without `SeenIndex::seed`, and the `cold_start`
//! derivation of `ingest_poll`.

#[path = "news_support.rs"]
mod support;

use std::time::Duration;

use sentinel_core::news::{ContentHash, NewsFrame, SeenEntry, SeenIndex};
use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::news::identity::{body_sha256, item_id};
use sentinel_providers::news::sources::{bcb_press, fed_press};
use sentinel_providers::news::url::url_key;
use sentinel_providers::news::{
    decode_state, encode_state, NewsError, NewsSourceDescriptor, NewsState, SourceStatus,
};
use support::{
    assert_only_endpoints, clock, news_fixture, ns, ok, pid, poll, scripted_gateway, status,
    TestSource, T0, T1, T2,
};

fn hash(n: u8) -> ContentHash {
    ContentHash::new(format!("{n:02x}").repeat(32)).unwrap()
}

/// Observes `n` synthetic entries in the given order.
fn observe_all(state: &mut NewsState, order: &[usize]) {
    for &i in order {
        let provider = if i % 2 == 0 { "fed_press" } else { "bcb_press" };
        let canonical = format!("https://www.federalreserve.gov/synthetic-{i}.htm");
        let (id, _) = item_id(provider, true, Some(&format!("guid-{i}")), &canonical).unwrap();
        let key = url_key(&canonical).unwrap();
        let t = ns(T0) + i64::try_from(i).unwrap();
        state.seen.observe(
            &id,
            &pid(provider),
            &key,
            &hash(u8::try_from(i).unwrap()),
            t,
        );
    }
}

fn set_cursor(state: &mut NewsState, provider: &str, endpoint: u8, k: i64) {
    let c = state.cursor_mut(&pid(provider), endpoint);
    c.last_attempt_ns = Some(k);
    c.last_success_ns = Some(k + 1);
    c.consecutive_failures = u32::from(endpoint);
    c.last_body_sha256 = Some(body_sha256(provider.as_bytes()));
}

fn sample_state(order: &[usize], cursor_order: &[(&str, u8)]) -> NewsState {
    let mut s = NewsState::default();
    for (p, e) in cursor_order {
        set_cursor(&mut s, p, *e, 100);
    }
    observe_all(&mut s, order);
    s
}

#[test]
fn encoding_is_byte_identical_for_equal_states_built_in_different_orders() {
    let a = sample_state(
        &[0, 1, 2, 3, 4, 5],
        &[("fed_press", 0), ("bcb_press", 1), ("bcb_press", 0)],
    );
    let b = sample_state(
        &[5, 3, 1, 4, 2, 0],
        &[("bcb_press", 0), ("fed_press", 0), ("bcb_press", 1)],
    );
    assert_eq!(a, b);
    let ea = encode_state(&a).unwrap();
    let eb = encode_state(&b).unwrap();
    assert_eq!(ea, eb);
    assert_eq!(encode_state(&a).unwrap(), ea, "encoding twice is stable");

    // Cursors pushed out of order directly still encode in sorted order.
    let mut c = a.clone();
    c.cursors.reverse();
    assert_eq!(encode_state(&c).unwrap(), ea);
    // The state holds hashes and identifiers only.
    let text = String::from_utf8(ea).unwrap();
    assert!(!text.contains("synthetic"));
    assert!(!text.contains("https://"));
}

#[test]
fn decode_of_encode_is_identity_including_non_default_capacity_and_window() {
    for seen in [
        SeenIndex::default(),
        SeenIndex::new(123, Duration::from_secs(7 * 86_400)),
        SeenIndex::new(1, Duration::from_secs(1)),
    ] {
        let mut s = NewsState::new(seen.clone());
        set_cursor(&mut s, "fed_press", 0, 42);
        set_cursor(&mut s, "bcb_press", 1, -7);
        s.cursor_mut(&pid("ibge_news"), 0).last_attempt_ns = Some(9);
        observe_all(&mut s, &[0]);
        let bytes = encode_state(&s).unwrap();
        let back = decode_state(&bytes).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.seen.capacity(), seen.capacity());
        assert_eq!(back.seen.window(), seen.window());
        assert_eq!(encode_state(&back).unwrap(), bytes);
    }
    let empty = NewsState::default();
    assert_eq!(decode_state(&encode_state(&empty).unwrap()).unwrap(), empty);
}

#[test]
fn schema_2_and_a_9_mib_input_are_rejected() {
    let mut s = NewsState::default();
    observe_all(&mut s, &[0, 1]);
    let bytes = encode_state(&s).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("{\"schema\":1,"), "{text}");
    let schema2 = text.replacen("{\"schema\":1,", "{\"schema\":2,", 1);
    assert_eq!(
        decode_state(schema2.as_bytes()).unwrap_err(),
        NewsError::State("schema")
    );
    let mut s2 = s.clone();
    s2.schema = 2;
    assert!(matches!(encode_state(&s2), Err(NewsError::State(_))));

    let big = vec![b' '; 9 * 1024 * 1024];
    assert!(matches!(decode_state(&big), Err(NewsError::State(_))));
    assert!(decode_state(b"not json").is_err());
}

async fn first_poll(state: &mut NewsState) -> NewsFrame {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let (frame, _) = poll(&fed_press::FedPress, &gw, &clock(T0), state)
        .await
        .unwrap();
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
    frame
}

#[tokio::test]
async fn warm_restart_replay_emits_nothing() {
    let mut state = NewsState::default();
    let first = first_poll(&mut state).await;
    assert_eq!(first.items.len(), 3);
    let bytes = encode_state(&state).unwrap();

    // Replay of the identical response: unchanged body short-circuit.
    let mut warm = decode_state(&bytes).unwrap();
    assert_eq!(warm, state);
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let src = TestSource::wrap(fed_press::FedPress);
    let (frame, stats) = poll(&src, &gw, &clock(T1), &mut warm).await.unwrap();
    assert!(frame.items.is_empty());
    assert!(!frame.cold_start);
    assert_eq!(stats.unchanged_body, 1);
    assert_eq!(src.parse_count(), 0);

    // Same items behind a different body hash: every item is Unchanged.
    let mut warm = decode_state(&bytes).unwrap();
    let mut body = news_fixture("fed_press/success.xml");
    body.extend_from_slice(b"\n\n");
    t.push(ok(body));
    let (frame, stats) = poll(&src, &gw, &clock(T1), &mut warm).await.unwrap();
    assert_eq!(src.parse_count(), 1);
    assert!(frame.items.is_empty(), "zero emitted items");
    assert_eq!(stats.unchanged, 3);
    assert_eq!(
        stats.new + stats.revised + stats.duplicates,
        0,
        "zero new versions"
    );
    assert!(warm.seen.entries().all(|(_, e)| e.version == 1));

    // Clearing the stored body hashes gives the same result.
    let mut warm = decode_state(&bytes).unwrap();
    for c in &mut warm.cursors {
        c.last_body_sha256 = None;
    }
    t.push(ok(news_fixture("fed_press/success.xml")));
    let (frame, stats) = poll(&src, &gw, &clock(T1), &mut warm).await.unwrap();
    assert!(frame.items.is_empty());
    assert_eq!(stats.unchanged, 3);
    assert!(!frame.cold_start);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn cold_start_with_seed_matches_the_warm_path() {
    // Warm path: success at T0, then revision at T1.
    let mut warm = NewsState::default();
    let first = first_poll(&mut warm).await;
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/revision.xml")));
    t.push(ok(news_fixture("fed_press/revision.xml")));
    let gw = scripted_gateway(&t);
    let (warm_frame, _) = poll(&fed_press::FedPress, &gw, &clock(T1), &mut warm)
        .await
        .unwrap();

    // Cold path: no bytes; seed from the previously emitted (persisted) items.
    let mut cold = NewsState::default();
    cold.seen.seed(first.items.iter().map(|i| {
        (
            i.id.clone(),
            SeenEntry {
                provider: i.provider.clone(),
                url_key: i.url_key.clone(),
                version: i.version,
                content_hash: i.content_hash.clone(),
                first_received_ns: i.received_ns,
                last_seen_ns: i.received_ns,
            },
        )
    }));
    assert_eq!(cold.seen.len(), 3);
    let (cold_frame, _) = poll(&fed_press::FedPress, &gw, &clock(T1), &mut cold)
        .await
        .unwrap();
    assert!(!cold_frame.cold_start);
    assert!(!warm_frame.cold_start);
    assert_eq!(cold_frame, warm_frame);
    assert_eq!(cold_frame.items.len(), 1);
    assert_eq!(cold_frame.items[0].version, 2);
    assert_eq!(cold.seen, warm.seen);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn cold_start_without_seed_flags_only_the_first_frame_of_each_provider() {
    let bcb = TestSource::enabled(bcb_press::BcbPress);
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(ok(news_fixture("bcb_press/notas_success.xml")));
    t.push(ok(news_fixture("bcb_press/copom_success.xml")));
    t.push(ok(news_fixture("fed_press/revision.xml")));
    t.push(ok(news_fixture("bcb_press/notas_revision.xml")));
    t.push(ok(news_fixture("bcb_press/copom_success.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (f1, _) = poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
        .await
        .unwrap();
    let (b1, _) = poll(&bcb, &gw, &clock(T0), &mut state).await.unwrap();
    let (f2, _) = poll(&fed_press::FedPress, &gw, &clock(T1), &mut state)
        .await
        .unwrap();
    let (b2, _) = poll(&bcb, &gw, &clock(T1), &mut state).await.unwrap();
    assert!(f1.cold_start);
    assert!(b1.cold_start);
    assert!(!f2.cold_start);
    assert!(!b2.cold_start);
    assert_eq!(f2.items.len(), 1);
    assert_eq!(b2.items.len(), 1);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR, &bcb_press::DESCRIPTOR]);
}

#[tokio::test]
async fn a_successful_cursor_without_entries_is_not_a_cold_start() {
    let mut state = NewsState::default();
    state.cursor_mut(&pid("fed_press"), 0).last_success_ns = Some(ns(T0) - 1);
    assert!(!state.seen.has_provider(&pid("fed_press")));
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let (frame, _) = poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
        .await
        .unwrap();
    assert!(!frame.cold_start);
    assert_eq!(frame.items.len(), 3);
}

/// `fed_press` as an opt-in-blocked descriptor (same provider id).
const FED_BLOCKED: NewsSourceDescriptor = NewsSourceDescriptor {
    status: SourceStatus::OptInBlocked { reason: "test" },
    ..fed_press::DESCRIPTOR
};

#[tokio::test]
async fn failed_or_blocked_cursors_keep_the_cold_start_flag() {
    // A failed cycle first.
    let t = ScriptedTransport::new();
    t.push(status(503));
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
        .await
        .unwrap_err();
    assert_eq!(state.cursors.len(), 1);
    assert_eq!(state.cursors[0].last_success_ns, None);
    assert!(state.seen.is_empty());
    let (frame, _) = poll(&fed_press::FedPress, &gw, &clock(T1), &mut state)
        .await
        .unwrap();
    assert!(frame.cold_start);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);

    // A blocked cycle first.
    let blocked = TestSource::with_descriptor(fed_press::FedPress, FED_BLOCKED);
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let err = poll(&blocked, &gw, &clock(T0), &mut state)
        .await
        .unwrap_err();
    assert!(err.is_blocked());
    assert!(t.requests().is_empty());
    assert_eq!(state.cursors.len(), 1);
    assert_eq!(state.cursors[0].last_attempt_ns, Some(ns(T0)));
    assert_eq!(state.cursors[0].last_success_ns, None);
    // Round-trip through bytes, as after a restart.
    let mut state = decode_state(&encode_state(&state).unwrap()).unwrap();
    let (frame, _) = poll(&fed_press::FedPress, &gw, &clock(T2), &mut state)
        .await
        .unwrap();
    assert!(frame.cold_start);
    assert_eq!(frame.items.len(), 3);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}
