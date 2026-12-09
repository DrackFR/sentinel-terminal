//! SPEC-0032 §5 core news benchmarks (synthetic inputs generated here).
//!
//! | bench id                  | ceiling              |
//! | ------------------------- | -------------------- |
//! | `news_bench/observe_20k`  | p95 <= 5 us per call |
//! | `news_bench/batch_5k`     | p95 <= 15 ms         |
//! | `news_bench/backlog_20k`  | p95 <= 20 ms         |
//!
//! Criterion does not report p95, so each bench records per-iteration durations with
//! `iter_custom`, computes the nearest-rank 95th percentile and prints `p95_ns=<n>`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{criterion_group, criterion_main, Criterion};
use sentinel_core::news::{
    news_items_to_batch, select_backlog, BacklogQuery, ContentHash, NewsCategory, NewsExportClass,
    NewsItem, NewsItemId, NewsLang, NewsRegion, NewsSourceClass, PublishedBasis, SeenIndex, UrlKey,
};
use sentinel_core::{NewsChannel, ProviderId};

/// Upper bound of recorded samples per bench (memory guard).
const MAX_SAMPLES: usize = 2_000_000;
const BASE_NS: i64 = 1_796_000_000_000_000_000;

/// Deterministic lowercase hex of `n` padded to `len` (a splitmix-style spread).
fn hex(n: u64, salt: u64, len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt;
    while out.len() < len {
        x ^= x >> 31;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 29;
        out.push_str(&format!("{x:016x}"));
    }
    out.truncate(len);
    out
}

fn item(i: u64, provider: &ProviderId) -> NewsItem {
    let headline = if i.is_multiple_of(7) {
        format!("SYNTHETIC Inflação headline number {i} for the bench")
    } else {
        format!("SYNTHETIC Policy headline number {i} for the bench")
    };
    NewsItem {
        id: NewsItemId::new(hex(i, 1, 32)).unwrap(),
        provider: provider.clone(),
        source: "Federal Reserve Board".into(),
        source_class: NewsSourceClass::CentralBank,
        headline,
        summary: Some("SYNTHETIC lead text of moderate length for the bench rows.".into()),
        url: format!("https://www.federalreserve.gov/synthetic/{i}.htm"),
        published_ns: BASE_NS + (i as i64 % 5_000) * 1_000_000_000,
        published_basis: PublishedBasis::Source,
        received_ns: BASE_NS + 6_000_000_000_000 + i as i64,
        category: NewsCategory::CentralBanks,
        region: Some(NewsRegion::Americas),
        sector: None,
        lang: NewsLang::En,
        severity_hint: None,
        figis: Vec::new(),
        tickers: Vec::new(),
        version: 1 + (i % 3) as u32,
        content_hash: ContentHash::new(hex(i, 2, 64)).unwrap(),
        url_key: UrlKey::new(hex(i, 3, 32)).unwrap(),
        attribution: Some("Source: Board of Governors of the Federal Reserve System".into()),
        export_class: NewsExportClass::AttributionRequired,
    }
}

fn p95_ns(samples: &mut [u64]) -> u64 {
    samples.sort_unstable();
    let rank = (samples.len() * 95).div_ceil(100).max(1);
    samples[rank - 1]
}

fn bench_p95(c: &mut Criterion, id: &str, mut run: impl FnMut(u64)) {
    let mut samples: Vec<u64> = Vec::new();
    let mut counter = 0u64;
    c.bench_function(id, |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                run(counter);
                let elapsed = start.elapsed();
                counter = counter.wrapping_add(1);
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

fn observe_20k(c: &mut Criterion) {
    let provider = ProviderId::new("fed_press").unwrap();
    let n = SeenIndex::DEFAULT_CAPACITY as u64;
    let mut index = SeenIndex::default();
    let ids: Vec<NewsItemId> = (0..n)
        .map(|i| NewsItemId::new(hex(i, 1, 32)).unwrap())
        .collect();
    let urls: Vec<UrlKey> = (0..n)
        .map(|i| UrlKey::new(hex(i, 3, 32)).unwrap())
        .collect();
    let hashes: Vec<ContentHash> = (0..n)
        .map(|i| ContentHash::new(hex(i, 2, 64)).unwrap())
        .collect();
    for i in 0..n as usize {
        index.observe(&ids[i], &provider, &urls[i], &hashes[i], BASE_NS);
    }
    assert_eq!(index.len(), n as usize);
    // Fresh ids pointing at indexed URLs: `DuplicateOf`, so the index never grows.
    let aliases: Vec<NewsItemId> = (0..n)
        .map(|i| NewsItemId::new(hex(i, 9, 32)).unwrap())
        .collect();
    bench_p95(c, "news_bench/observe_20k", |k| {
        let i = (k.wrapping_mul(7_919) % n) as usize;
        let now = BASE_NS + k as i64;
        let outcome = if k.is_multiple_of(2) {
            index.observe(&ids[i], &provider, &urls[i], &hashes[i], now)
        } else {
            index.observe(&aliases[i], &provider, &urls[i], &hashes[i], now)
        };
        black_box(outcome);
    });
    assert_eq!(index.len(), n as usize);
}

fn batch_5k(c: &mut Criterion) {
    let provider = ProviderId::new("fed_press").unwrap();
    let items: Vec<NewsItem> = (0..5_000).map(|i| item(i, &provider)).collect();
    bench_p95(c, "news_bench/batch_5k", |_| {
        black_box(news_items_to_batch(&items).unwrap());
    });
}

fn backlog_20k(c: &mut Criterion) {
    let provider = ProviderId::new("fed_press").unwrap();
    let rows: Vec<NewsItem> = (0..20_000).map(|i| item(i, &provider)).collect();
    let channel = NewsChannel::new("cb.fed").unwrap();
    let query = BacklogQuery {
        as_of_ns: BASE_NS + 6_000_000_000_000 + 15_000,
        channels: vec![channel.clone()],
        category: Some(NewsCategory::CentralBanks),
        region: None,
        coverage: None,
        query: Some("INFLACAO".into()),
        limit: 500,
    };
    bench_p95(c, "news_bench/backlog_20k", |_| {
        let out = select_backlog(&rows, |_| channel.clone(), &query).unwrap();
        black_box(out.len());
    });
}

criterion_group!(benches, observe_20k, batch_5k, backlog_20k);
criterion_main!(benches);
