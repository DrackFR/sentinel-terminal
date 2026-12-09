//! SPEC-0032 §5 provider news benchmarks (synthetic inputs generated here).
//!
//! | bench id                       | ceiling                                  |
//! | ------------------------------ | ---------------------------------------- |
//! | `news_bench/parse_rss_500`     | p95 <= 40 ms (500 items, about 1.9 MiB)  |
//! | `news_bench/state_roundtrip`   | p95 <= 60 ms; encoded size <= 8 MiB      |
//!
//! Criterion does not report p95, so each bench records per-iteration durations with
//! `iter_custom`, computes the nearest-rank 95th percentile and prints `p95_ns=<n>`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{criterion_group, criterion_main, Criterion};
use sentinel_core::news::{ContentHash, NewsItemId, SeenEntry, SeenIndex, UrlKey};
use sentinel_core::ProviderId;
use sentinel_providers::news::descriptor::{NewsSource, ParseContext};
use sentinel_providers::news::identity::{content_hash, item_id, ContentFields};
use sentinel_providers::news::sources::fed_press::{FedPress, DESCRIPTOR};
use sentinel_providers::news::state::{decode_state, encode_state, NewsCursor, NewsState};
use sentinel_providers::news::url::url_key;

const MAX_SAMPLES: usize = 200_000;
/// 2026-12-08T12:00:00Z in ns.
const RECEIVED_NS: i64 = 1_796_731_200_000_000_000;

fn hex(n: u64, salt: u64, len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt;
    while out.len() < len {
        x ^= x >> 31;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 29;
        let _ = write!(out, "{x:016x}");
    }
    out.truncate(len);
    out
}

fn p95_ns(samples: &mut [u64]) -> u64 {
    samples.sort_unstable();
    let rank = (samples.len() * 95).div_ceil(100).max(1);
    samples[rank - 1]
}

fn bench_p95(c: &mut Criterion, id: &str, mut run: impl FnMut()) {
    let mut samples: Vec<u64> = Vec::new();
    c.bench_function(id, |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                run();
                let elapsed = start.elapsed();
                total += elapsed;
                if samples.len() < MAX_SAMPLES {
                    samples.push(u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX));
                }
            }
            total
        });
    });
    if !samples.is_empty() {
        println!(
            "{id} p95_ns={} samples={}",
            p95_ns(&mut samples),
            samples.len()
        );
    }
}

/// A 500-item RSS 2.0 document of about 1.9 MiB, shaped like the Fed feed (BOM,
/// CDATA `pubDate` with trailing whitespace, HTML description with entities).
fn rss_500() -> Vec<u8> {
    let mut doc = String::from("\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    doc.push_str("<rss version=\"2.0\"><channel><title>SYNTHETIC bench feed</title>");
    doc.push_str("<language>en-us</language>\n");
    let paragraph =
        "SYNTHETIC lead paragraph with &lt;b&gt;markup&lt;/b&gt;, entities &amp;reg; and \
                     enough words to resemble a press release body that a feed may carry. ";
    for i in 0..500u32 {
        let minute = i % 600;
        let hour = 11 - minute / 60;
        let min = 59 - minute % 60;
        let _ = write!(
            doc,
            "<item><title><![CDATA[SYNTHETIC Federal Reserve Board announces item {i}]]></title>\
             <link><![CDATA[https://www.federalreserve.gov/newsevents/pressreleases/synthetic{i}.htm]]></link>\
             <guid isPermaLink=\"true\"><![CDATA[https://www.federalreserve.gov/newsevents/pressreleases/synthetic{i}.htm]]></guid>\
             <description>"
        );
        for _ in 0..23 {
            doc.push_str(paragraph);
        }
        let _ = writeln!(
            doc,
            "<script>ignored()</script></description>\
             <category><![CDATA[Press Release]]></category>\
             <pubDate><![CDATA[Tue, 08 Dec 2026 {hour:02}:{min:02}:00 GMT  ]]></pubDate></item>"
        );
    }
    doc.push_str("</channel></rss>\n");
    doc.into_bytes()
}

fn parse_rss_500(c: &mut Criterion) {
    let body = rss_500();
    let source = FedPress;
    {
        let ctx = ParseContext::new(RECEIVED_NS);
        let n = source.parse(0, &body, &ctx).unwrap().len();
        assert_eq!(n, 500, "bench document must yield 500 candidates");
    }
    println!(
        "news_bench/parse_rss_500 body_bytes={} body_mib={:.2}",
        body.len(),
        body.len() as f64 / (1024.0 * 1024.0)
    );
    bench_p95(c, "news_bench/parse_rss_500", || {
        let ctx = ParseContext::new(RECEIVED_NS);
        let candidates = source.parse(0, &body, &ctx).unwrap();
        for cand in &candidates {
            let (id, _) = item_id(
                DESCRIPTOR.id,
                DESCRIPTOR.guid_stable,
                cand.native_key.as_deref(),
                &cand.link.canonical,
            )
            .unwrap();
            let key = url_key(&cand.link.canonical).unwrap();
            let hash = content_hash(&ContentFields {
                headline: &cand.headline,
                summary: cand.summary.as_deref(),
                url: &cand.link.display,
                published_ns: cand.published_ns,
                basis: cand.published_basis,
                category: DESCRIPTOR.category,
                region: DESCRIPTOR.region,
                lang: cand.lang,
                severity_hint: cand.severity_hint,
                figis: &[],
                source: DESCRIPTOR.display_source,
            })
            .unwrap();
            black_box((id, key, hash));
        }
    });
}

fn state_20k() -> NewsState {
    let provider = ProviderId::new("fed_press").unwrap();
    let rows = (0..20_000u64).map(|i| {
        (
            NewsItemId::new(hex(i, 1, 32)).unwrap(),
            SeenEntry {
                provider: provider.clone(),
                url_key: UrlKey::new(hex(i, 3, 32)).unwrap(),
                version: 1 + (i % 4) as u32,
                content_hash: ContentHash::new(hex(i, 2, 64)).unwrap(),
                first_received_ns: RECEIVED_NS - 1_000_000_000 * i as i64,
                last_seen_ns: RECEIVED_NS,
            },
        )
    });
    let mut seen = SeenIndex::default();
    seen.seed(rows);
    let mut state = NewsState::new(seen);
    let cursor = state.cursor_mut(&provider, 0);
    *cursor = NewsCursor {
        last_attempt_ns: Some(RECEIVED_NS),
        last_success_ns: Some(RECEIVED_NS),
        last_body_sha256: Some(hex(7, 7, 64)),
        ..NewsCursor::new(provider.clone(), 0)
    };
    state
}

fn state_roundtrip(c: &mut Criterion) {
    let state = state_20k();
    assert_eq!(state.seen.len(), 20_000);
    let encoded = encode_state(&state).unwrap();
    assert!(encoded.len() <= 8 * 1024 * 1024);
    assert_eq!(decode_state(&encoded).unwrap(), state);
    println!(
        "news_bench/state_roundtrip encoded_bytes={} encoded_mib={:.2}",
        encoded.len(),
        encoded.len() as f64 / (1024.0 * 1024.0)
    );
    bench_p95(c, "news_bench/state_roundtrip", || {
        let bytes = encode_state(&state).unwrap();
        let back = decode_state(&bytes).unwrap();
        black_box(back.seen.len());
    });
}

criterion_group!(benches, parse_rss_500, state_roundtrip);
criterion_main!(benches);
