#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.4 and §4.5 (identity, de-duplication, versions) through the providers
//! path: `identity::item_id`, `url::url_key`, `identity::content_hash`,
//! `pipeline::merge_cycle` and `SeenIndex::observe`, plus the identity fixtures run
//! through `fetch_poll` / `ingest_poll` (§4.12.3 "identity").

#[path = "news_support.rs"]
mod support;

use sentinel_core::news::{
    ContentHash, NewsCategory, NewsItem, NewsItemId, NewsLang, NewsRegion, NewsSourceClass,
    Observation, PublishedBasis, SeenIndex,
};
use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::news::identity::{content_hash, item_id, ContentFields};
use sentinel_providers::news::pipeline::merge_cycle;
use sentinel_providers::news::sources::{bcb_press, fed_press};
use sentinel_providers::news::url::{url_key, validate_link};
use sentinel_providers::news::{
    ItemReject, NewsSource, NewsSourceDescriptor, NewsState, ParseContext, RawCandidate,
    SourceStatus,
};
use support::{
    assert_only_endpoints, by_headline, clock, news_fixture, ns, ok, pid, poll, rejected,
    scripted_gateway, TestSource, T0, T1, T2,
};

const BASE: &str = "https://www.federalreserve.gov/newsevents/pressreleases";

/// A second provider sharing the Fed link host, for cross-provider duplicates.
const MIRROR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "test_mirror",
    endpoints: &["https://www.federalreserve.gov/feeds/mirror_test.xml"],
    status: SourceStatus::Enabled,
    ..fed_press::DESCRIPTOR
};

/// One candidate built through the providers identity path (no parser involved).
#[allow(clippy::too_many_arguments)]
fn item(
    provider: &str,
    guid: &str,
    path: &str,
    headline: &str,
    published_ns: i64,
    received_ns: i64,
    severity_hint: Option<u8>,
) -> NewsItem {
    let link = validate_link(&format!("{BASE}/{path}"), &["www.federalreserve.gov"]).unwrap();
    let (id, _) = item_id(provider, true, Some(guid), &link.canonical).unwrap();
    let hash = content_hash(&ContentFields {
        headline,
        summary: None,
        url: &link.display,
        published_ns,
        basis: PublishedBasis::Source,
        category: NewsCategory::CentralBanks,
        region: Some(NewsRegion::Americas),
        lang: NewsLang::En,
        severity_hint,
        figis: &[],
        source: "Federal Reserve Board",
    })
    .unwrap();
    let it = NewsItem {
        id,
        provider: pid(provider),
        source: "Federal Reserve Board".to_owned(),
        source_class: NewsSourceClass::CentralBank,
        headline: headline.to_owned(),
        summary: None,
        url: link.display.clone(),
        published_ns,
        published_basis: PublishedBasis::Source,
        received_ns,
        category: NewsCategory::CentralBanks,
        region: Some(NewsRegion::Americas),
        sector: None,
        lang: NewsLang::En,
        severity_hint,
        figis: Vec::new(),
        tickers: Vec::new(),
        version: 1,
        content_hash: hash,
        url_key: url_key(&link.canonical).unwrap(),
        attribution: Some("Source: Board of Governors of the Federal Reserve System".to_owned()),
        export_class: sentinel_core::news::NewsExportClass::AttributionRequired,
    };
    it.validate().unwrap();
    it
}

fn hour(h: i64) -> i64 {
    ns("2026-12-07T00:00:00Z") + h * 3_600_000_000_000
}

fn at(step: i64) -> i64 {
    ns(T0) + step * 60_000_000_000
}

type Batch = Vec<(u8, NewsItem)>;

/// The scripted sequence of §7 (`news_dedup`), one batch per poll cycle.
fn scripted_batches() -> Vec<(i64, Batch)> {
    let a = |n: u32, t: i64| {
        item(
            "fed_press",
            "guid-a",
            "synthetic-dedup-a.htm",
            &format!("SYNTHETIC dedup item A content {n}"),
            hour(9),
            t,
            None,
        )
    };
    let x1 = |t| {
        item(
            "fed_press",
            "guid-x",
            "synthetic-dedup-x.htm",
            "SYNTHETIC X one",
            hour(10),
            t,
            None,
        )
    };
    let x2 = |t| {
        item(
            "fed_press",
            "guid-x",
            "synthetic-dedup-x.htm",
            "SYNTHETIC X two",
            hour(10),
            t,
            None,
        )
    };
    let x_min = |t| {
        let (p, q) = (x1(t), x2(t));
        if p.content_hash.as_str() < q.content_hash.as_str() {
            p
        } else {
            q
        }
    };
    let mut batches = vec![
        // 1: A new, X new (two conflicting same-guid candidates → one kept).
        (
            at(0),
            vec![(0, a(1, at(0))), (0, x1(at(0))), (0, x2(at(0)))],
        ),
        // 2: unchanged.
        (at(1), vec![(0, a(1, at(1))), (0, x_min(at(1)))]),
        // 3: A revised; B = same provider, new guid, same URL, edited; Y new.
        (
            at(2),
            vec![
                (0, a(2, at(2))),
                (
                    0,
                    item(
                        "fed_press",
                        "guid-b",
                        "synthetic-dedup-a.htm",
                        "SYNTHETIC B edited under a new guid",
                        hour(11),
                        at(2),
                        None,
                    ),
                ),
                (
                    0,
                    item(
                        "fed_press",
                        "guid-y",
                        "synthetic-dedup-y.htm",
                        "SYNTHETIC Y",
                        hour(12),
                        at(2),
                        None,
                    ),
                ),
            ],
        ),
        // 4: another provider, same URL.
        (
            at(3),
            vec![(
                0,
                item(
                    "test_mirror",
                    "guid-a",
                    "synthetic-dedup-a.htm",
                    "SYNTHETIC dedup item A content 2",
                    hour(9),
                    at(3),
                    None,
                ),
            )],
        ),
    ];
    // 5..=18: versions 3..=16; 19: the 17th distinct content hits the cap.
    for n in 3..=17u32 {
        let t = at(i64::from(n) + 1);
        batches.push((t, vec![(0, a(n, t))]));
    }
    batches
}

#[derive(Debug, PartialEq)]
struct RunResult {
    observations: Vec<Vec<(NewsItemId, Observation)>>,
    dup_in_response: Vec<u32>,
    index: SeenIndex,
}

fn run(batches: Vec<(i64, Batch)>) -> RunResult {
    let mut index = SeenIndex::default();
    let mut observations = Vec::new();
    let mut dup_in_response = Vec::new();
    for (now, batch) in batches {
        let (kept, dups) = merge_cycle(batch);
        dup_in_response.push(dups);
        let obs = kept
            .iter()
            .map(|i| {
                let o = index.observe(&i.id, &i.provider, &i.url_key, &i.content_hash, now);
                (i.id.clone(), o)
            })
            .collect();
        observations.push(obs);
    }
    RunResult {
        observations,
        dup_in_response,
        index,
    }
}

/// The `k`-th permutation (factorial number system) of `v`.
fn permute<T>(mut v: Vec<T>, mut k: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(v.len());
    while !v.is_empty() {
        let n = v.len();
        out.push(v.remove(k % n));
        k /= n;
    }
    out
}

#[test]
fn scripted_sequence_yields_every_observation_kind() {
    let batches = scripted_batches();
    let a_id = batches[0].1[0].1.id.clone();
    let x_id = batches[0].1[1].1.id.clone();
    let y_id = batches[2].1[2].1.id.clone();
    let b_id = batches[2].1[1].1.id.clone();
    let c_id = batches[3].1[0].1.id.clone();
    assert_ne!(a_id, b_id);
    assert_ne!(a_id, c_id, "the provider is part of the id");
    let r = run(batches);

    assert_eq!(r.dup_in_response[0], 1, "conflicting same-guid candidates");
    assert!(r.dup_in_response[1..].iter().all(|d| *d == 0));
    assert_eq!(
        r.observations[0],
        [
            (a_id.clone(), Observation::New),
            (x_id.clone(), Observation::New)
        ]
    );
    assert_eq!(
        r.observations[1],
        [
            (a_id.clone(), Observation::Unchanged),
            (x_id, Observation::Unchanged)
        ]
    );
    assert_eq!(
        r.observations[2],
        [
            (
                a_id.clone(),
                Observation::Revised {
                    version: 2,
                    first_received_ns: at(0)
                }
            ),
            (b_id.clone(), Observation::DuplicateOf(a_id.clone())),
            (y_id, Observation::New),
        ]
    );
    assert_eq!(
        r.observations[3],
        [(c_id.clone(), Observation::DuplicateOf(a_id.clone()))]
    );
    for (i, version) in (3..=16u32).enumerate() {
        assert_eq!(
            r.observations[4 + i],
            [(
                a_id.clone(),
                Observation::Revised {
                    version,
                    first_received_ns: at(0)
                }
            )]
        );
    }
    assert_eq!(
        r.observations[18],
        [(a_id.clone(), Observation::RevisionCapReached)],
        "17th distinct content"
    );
    assert_eq!(r.observations.len(), 19);
    // Suppressed aliases are never indexed.
    assert!(r.index.get(&b_id).is_none());
    assert!(r.index.get(&c_id).is_none());
    assert_eq!(r.index.get(&a_id).unwrap().version, 16);
    assert_eq!(r.index.len(), 3);
}

#[test]
fn shuffled_batches_give_the_same_result() {
    let baseline = run(scripted_batches());
    for k in 0..24 {
        let shuffled: Vec<(i64, Batch)> = scripted_batches()
            .into_iter()
            .map(|(t, b)| (t, permute(b, k)))
            .collect();
        assert_eq!(run(shuffled), baseline, "permutation {k}");
    }
}

#[test]
fn conflicting_same_guid_keeps_the_smallest_content_hash() {
    let p = item(
        "fed_press",
        "guid-z",
        "synthetic-z.htm",
        "SYNTHETIC Z one",
        hour(1),
        at(0),
        None,
    );
    let q = item(
        "fed_press",
        "guid-z",
        "synthetic-z.htm",
        "SYNTHETIC Z two",
        hour(1),
        at(0),
        None,
    );
    let r = item(
        "fed_press",
        "guid-z",
        "synthetic-z.htm",
        "SYNTHETIC Z three",
        hour(1),
        at(0),
        None,
    );
    assert_eq!(p.id, q.id);
    let min = [&p, &q, &r]
        .iter()
        .map(|i| i.content_hash.clone())
        .min()
        .unwrap();
    for k in 0..6 {
        let batch = permute(vec![(0u8, p.clone()), (0, q.clone()), (0, r.clone())], k);
        let (kept, dups) = merge_cycle(batch);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].content_hash, min);
        assert_eq!(dups, 2);
    }
}

#[test]
fn highest_endpoint_wins_over_the_smallest_hash() {
    let notas = item(
        "bcb_like",
        "sitefeeds_1",
        "synthetic-e.htm",
        "SYNTHETIC E",
        hour(1),
        at(0),
        None,
    );
    let copom = item(
        "bcb_like",
        "sitefeeds_1",
        "synthetic-e.htm",
        "SYNTHETIC E",
        hour(1),
        at(0),
        Some(3),
    );
    assert_eq!(notas.id, copom.id);
    for batch in [
        vec![(0u8, notas.clone()), (1, copom.clone())],
        vec![(1u8, copom.clone()), (0, notas.clone())],
    ] {
        let (kept, dups) = merge_cycle(batch);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].severity_hint, Some(3));
        assert_eq!(dups, 1);
    }
}

#[test]
fn kept_candidates_are_ordered_by_published_then_id() {
    let items: Vec<NewsItem> = (0..4)
        .map(|n| {
            item(
                "fed_press",
                &format!("guid-o{n}"),
                &format!("synthetic-o{n}.htm"),
                "SYNTHETIC ordering",
                hour(i64::from(n % 2)),
                at(0),
                None,
            )
        })
        .collect();
    for k in 0..24 {
        let batch = permute(items.iter().cloned().map(|i| (0u8, i)).collect(), k);
        let (kept, _) = merge_cycle(batch);
        let order: Vec<(i64, NewsItemId)> = kept
            .iter()
            .map(|i| (i.published_ns, i.id.clone()))
            .collect();
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(order, sorted);
    }
}

#[test]
fn duplicate_of_refreshes_only_the_owner_last_seen() {
    let mut idx = SeenIndex::default();
    let a = item(
        "fed_press",
        "guid-a",
        "synthetic-a.htm",
        "SYNTHETIC A",
        hour(1),
        at(0),
        None,
    );
    let other = item(
        "fed_press",
        "guid-o",
        "synthetic-o.htm",
        "SYNTHETIC O",
        hour(1),
        at(0),
        None,
    );
    let b = item(
        "test_mirror",
        "guid-a",
        "synthetic-a.htm",
        "SYNTHETIC A",
        hour(1),
        at(0),
        None,
    );
    idx.observe(&a.id, &a.provider, &a.url_key, &a.content_hash, at(0));
    idx.observe(
        &other.id,
        &other.provider,
        &other.url_key,
        &other.content_hash,
        at(0),
    );
    let before = idx.clone();
    let o = idx.observe(&b.id, &b.provider, &b.url_key, &b.content_hash, at(5));
    assert_eq!(o, Observation::DuplicateOf(a.id.clone()));
    let mut expected = before.get(&a.id).unwrap().clone();
    expected.last_seen_ns = at(5);
    assert_eq!(idx.get(&a.id).unwrap(), &expected);
    assert_eq!(idx.get(&other.id), before.get(&other.id));
    assert_eq!(idx.len(), 2);
}

/// Content hash of a parsed fed_press candidate, as the pipeline derives it.
fn fed_hash(c: &RawCandidate) -> ContentHash {
    let d = fed_press::DESCRIPTOR;
    content_hash(&ContentFields {
        headline: &c.headline,
        summary: c.summary.as_deref(),
        url: &c.link.display,
        published_ns: c.published_ns,
        basis: c.published_basis,
        category: d.category,
        region: d.region,
        lang: c.lang,
        severity_hint: c.severity_hint,
        figis: &[],
        source: d.display_source,
    })
    .unwrap()
}

#[tokio::test]
async fn duplicate_guid_fixture_emits_one_canonical_item() {
    let body = news_fixture("identity/duplicate_guid.xml");
    let ctx = ParseContext::new(ns(T0));
    let cands = fed_press::FedPress.parse(0, &body, &ctx).unwrap();
    assert_eq!(cands.len(), 2);
    let min = cands.iter().map(fed_hash).min().unwrap();

    // The same two items in the other document order (generated from the fixture).
    let text = String::from_utf8(body.clone()).unwrap();
    let first = text.find("    <item>").unwrap();
    let second = text[first + 1..].find("    <item>").unwrap() + first + 1;
    let end = text.find("  </channel>").unwrap();
    let swapped = format!(
        "{}{}{}{}",
        &text[..first],
        &text[second..end],
        &text[first..second],
        &text[end..]
    );
    assert_ne!(swapped, text);

    for doc in [body, swapped.into_bytes()] {
        let t = ScriptedTransport::new();
        t.push(ok(doc));
        let gw = scripted_gateway(&t);
        let mut state = NewsState::default();
        let (frame, stats) = poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
            .await
            .unwrap();
        assert_eq!(frame.items.len(), 1);
        assert_eq!(frame.items[0].content_hash, min);
        assert_eq!(
            rejected(&stats.rejected, ItemReject::DuplicateInResponse),
            1
        );
        assert_eq!(stats.new, 1);
        assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
    }
}

#[tokio::test]
async fn same_url_under_another_guid_yields_one_item() {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("identity/same_url_other_guid.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (frame, stats) = poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
        .await
        .unwrap();
    assert_eq!(frame.items.len(), 1);
    assert_eq!(
        frame.items[0].headline,
        "SYNTHETIC same url under the first guid"
    );
    assert_eq!(stats.duplicates, 1);
    assert_eq!(stats.new, 1);
    assert_eq!(state.seen.len(), 1);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn edited_content_under_a_new_guid_with_a_known_url_is_suppressed() {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(ok(news_fixture("identity/new_guid_same_url.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let (first, _) = poll(&fed_press::FedPress, &gw, &clock(T0), &mut state)
        .await
        .unwrap();
    let alpha = by_headline(&first)["SYNTHETIC Board announces synthetic action alpha"].clone();
    let (frame, stats) = poll(&fed_press::FedPress, &gw, &clock(T1), &mut state)
        .await
        .unwrap();
    assert!(frame.items.is_empty());
    assert_eq!(stats.duplicates, 1);
    assert_eq!(stats.new + stats.revised, 0);
    assert_eq!(state.seen.len(), 3);
    let owner = state.seen.get(&alpha.id).unwrap();
    assert_eq!(owner.version, 1);
    assert_eq!(owner.content_hash, alpha.content_hash);
    assert_eq!(owner.last_seen_ns, ns(T1));
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}

#[tokio::test]
async fn same_url_from_two_providers_yields_one_item() {
    for fed_first in [true, false] {
        let mirror = TestSource::with_descriptor(fed_press::FedPress, MIRROR);
        let fed = fed_press::FedPress;
        let (s1, s2, f1, f2): (&dyn NewsSource, &dyn NewsSource, &str, &str) = if fed_first {
            (
                &fed,
                &mirror,
                "identity/cross_provider_fed.xml",
                "identity/cross_provider_mirror.xml",
            )
        } else {
            (
                &mirror,
                &fed,
                "identity/cross_provider_mirror.xml",
                "identity/cross_provider_fed.xml",
            )
        };
        let t = ScriptedTransport::new();
        t.push(ok(news_fixture(f1)));
        t.push(ok(news_fixture(f2)));
        let gw = scripted_gateway(&t);
        let mut state = NewsState::default();
        let (a, sa) = poll(s1, &gw, &clock(T0), &mut state).await.unwrap();
        let (b, sb) = poll(s2, &gw, &clock(T1), &mut state).await.unwrap();
        assert_eq!(a.items.len() + b.items.len(), 1, "exactly one emitted item");
        assert_eq!(a.items.len(), 1);
        assert_eq!(a.items[0].provider.as_str(), s1.descriptor().id);
        assert_eq!(sa.duplicates, 0);
        assert_eq!(sb.duplicates, 1);
        assert!(b.cold_start, "first frame of the second provider");
        assert_eq!(b.provider.as_str(), s2.descriptor().id);
        assert_eq!(state.seen.len(), 1);
        assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR, &MIRROR]);
    }
}

#[tokio::test]
async fn bcb_same_id_in_both_endpoints_keeps_the_copom_candidate() {
    let src = TestSource::enabled(bcb_press::BcbPress);
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("identity/bcb_pair_notas.xml")));
    t.push(ok(news_fixture("identity/bcb_pair_copom.xml")));
    t.push(ok(news_fixture("identity/bcb_pair_notas_changed.xml")));
    t.push(ok(news_fixture("identity/bcb_pair_copom.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();

    let (frame, stats) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    let items = by_headline(&frame);
    assert_eq!(frame.items.len(), 2);
    let shared = &items["SYNTHETIC Copom decide taxa sintetica 301"];
    assert_eq!(shared.severity_hint, Some(3));
    assert_eq!(shared.version, 1);
    assert_eq!(
        items["SYNTHETIC BCB divulga nota sintetica 302"].severity_hint,
        None
    );
    assert_eq!(
        rejected(&stats.rejected, ItemReject::DuplicateInResponse),
        1
    );
    let shared_id = shared.id.clone();

    // Only the notasImprensa body changes: no revision of the shared item.
    let (frame2, stats2) = poll(&src, &gw, &clock(T1), &mut state).await.unwrap();
    assert_eq!(src.parse_count(), 4, "a changed endpoint re-parses both");
    assert!(frame2.items.iter().all(|i| i.id != shared_id));
    assert!(frame2.items.is_empty());
    assert_eq!(stats2.revised, 0);
    assert_eq!(
        rejected(&stats2.rejected, ItemReject::DuplicateInResponse),
        1
    );
    assert_eq!(state.seen.get(&shared_id).unwrap().version, 1);
    assert_only_endpoints(&t, &[&bcb_press::DESCRIPTOR]);
}

#[tokio::test]
async fn zone_less_item_new_then_unchanged_then_one_revision_at_first_receipt() {
    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("identity/capture_a.xml")));
    t.push(ok(news_fixture("identity/capture_b.xml")));
    t.push(ok(news_fixture("identity/capture_c.xml")));
    let gw = scripted_gateway(&t);
    let mut state = NewsState::default();
    let src = fed_press::FedPress;

    let (f1, _) = poll(&src, &gw, &clock(T0), &mut state).await.unwrap();
    let z = by_headline(&f1)["SYNTHETIC zone-less item zulu"].clone();
    assert_eq!(z.published_basis, PublishedBasis::Capture);
    assert_eq!(z.published_ns, ns(T0));
    assert_eq!(z.received_ns, ns(T0));
    assert_eq!(f1.items.len(), 2);

    // A different body at a different clock value: the zone-less item is Unchanged.
    let (f2, s2) = poll(&src, &gw, &clock(T1), &mut state).await.unwrap();
    assert_eq!(s2.unchanged_body, 0);
    assert!(f2.items.iter().all(|i| i.id != z.id));
    assert_eq!(f2.items.len(), 1, "only the new kilo two item");
    assert_eq!(s2.unchanged, 2);
    assert_eq!(state.seen.get(&z.id).unwrap().last_seen_ns, ns(T1));

    // Changing its headline emits exactly one revision.
    let (f3, s3) = poll(&src, &gw, &clock(T2), &mut state).await.unwrap();
    assert_eq!(f3.items.len(), 1);
    assert_eq!(s3.revised, 1);
    let rev = &f3.items[0];
    assert_eq!(rev.id, z.id);
    assert_eq!(rev.version, 2);
    assert_eq!(
        rev.headline,
        "SYNTHETIC zone-less item zulu with an edited headline"
    );
    assert_eq!(rev.published_basis, PublishedBasis::Capture);
    assert_eq!(rev.published_ns, ns(T0), "original first receipt");
    assert_eq!(rev.received_ns, ns(T2), "this poll's capture");
    rev.validate().unwrap();
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR]);
}
