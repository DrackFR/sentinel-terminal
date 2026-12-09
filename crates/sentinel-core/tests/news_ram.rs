//! SPEC-0032 §5 RAM budget: `SeenIndex` at 20,000 entries estimates at most 16 MiB,
//! counting both indices, string capacity and map overhead (§7 N1 "Performance").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::mem::size_of;

use sentinel_core::news::{ContentHash, NewsItemId, Observation, SeenEntry, SeenIndex, UrlKey};
use sentinel_core::ProviderId;

const T0: i64 = 1_796_000_000_000_000_000;
const MIB: usize = 1024 * 1024;
const PROVIDER: &str = "fed_press";

/// Deterministic, well-spread lowercase hex (SplitMix64).
fn hex(seed: u64, chars: usize) -> String {
    let mut out = String::with_capacity(chars);
    let mut x = seed;
    while out.len() < chars {
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        out.push_str(&format!("{z:016x}"));
    }
    out.truncate(chars);
    out
}

fn full_index() -> SeenIndex {
    let mut idx = SeenIndex::new(SeenIndex::DEFAULT_CAPACITY, SeenIndex::DEFAULT_WINDOW);
    let provider = ProviderId::new(PROVIDER).unwrap();
    for i in 0..SeenIndex::DEFAULT_CAPACITY as u64 {
        let id = NewsItemId::new(hex(i, 32)).unwrap();
        let url = UrlKey::new(hex(i + 1_000_000, 32)).unwrap();
        let hash = ContentHash::new(hex(i + 2_000_000, 64)).unwrap();
        let now = T0 + i64::try_from(i).unwrap();
        assert_eq!(
            idx.observe(&id, &provider, &url, &hash, now),
            Observation::New
        );
    }
    idx
}

/// Independent lower bound: inline key/value sizes of both maps plus every string's bytes.
fn lower_bound(entries: usize) -> usize {
    let main_inline = size_of::<NewsItemId>() + size_of::<SeenEntry>();
    let url_inline = size_of::<UrlKey>() + size_of::<NewsItemId>();
    let main_strings = 32 + PROVIDER.len() + 32 + 64;
    let url_strings = 32 + 32;
    entries * (main_inline + url_inline + main_strings + url_strings)
}

#[test]
fn seen_index_at_capacity_fits_16_mib() {
    let idx = full_index();
    assert_eq!(idx.len(), 20_000);
    assert_eq!(idx.url_key_count(), 20_000);
    let estimate = idx.estimated_bytes();
    assert!(estimate <= 16 * MIB, "estimate {estimate} > 16 MiB");
    let floor = lower_bound(20_000);
    assert!(
        estimate >= floor,
        "estimate {estimate} below the independent floor {floor}"
    );
}

#[test]
fn estimate_after_eviction_and_restart_paths_stays_within_budget() {
    let mut idx = full_index();
    // One more item, then evict back to capacity.
    let provider = ProviderId::new(PROVIDER).unwrap();
    let extra = NewsItemId::new(hex(99_999_999, 32)).unwrap();
    let url = UrlKey::new(hex(98_999_999, 32)).unwrap();
    let hash = ContentHash::new(hex(97_999_999, 64)).unwrap();
    assert_eq!(
        idx.observe(&extra, &provider, &url, &hash, T0 + 1_000_000),
        Observation::New
    );
    assert_eq!(idx.len(), 20_001);
    idx.evict(T0 + 1_000_000);
    assert_eq!(idx.len(), 20_000);
    assert!(idx.estimated_bytes() <= 16 * MIB);
    assert!(idx.estimated_bytes() >= lower_bound(20_000));

    // Rows with over-allocated strings are re-owned at exact length by seed/from_entries,
    // so the estimate is identical whatever the caller's string capacity.
    let rows: Vec<(NewsItemId, SeenEntry)> = idx
        .entries()
        .map(|(i, e)| {
            let mut padded = String::with_capacity(4096);
            padded.push_str(i.as_str());
            (NewsItemId::new(padded).unwrap(), e.clone())
        })
        .collect();
    let rebuilt = SeenIndex::from_entries(idx.capacity(), idx.window(), rows.clone()).unwrap();
    assert_eq!(rebuilt, idx);
    assert_eq!(rebuilt.estimated_bytes(), idx.estimated_bytes());
    let mut seeded = SeenIndex::new(idx.capacity(), idx.window());
    seeded.seed(rows);
    assert_eq!(seeded.estimated_bytes(), idx.estimated_bytes());
}

#[test]
fn estimate_grows_with_entries() {
    let empty = SeenIndex::default();
    let base = empty.estimated_bytes();
    assert!(base >= size_of::<SeenIndex>());
    let mut idx = SeenIndex::default();
    let provider = ProviderId::new(PROVIDER).unwrap();
    let mut last = base;
    for i in 0..10u64 {
        let id = NewsItemId::new(hex(i, 32)).unwrap();
        let url = UrlKey::new(hex(i + 500, 32)).unwrap();
        let hash = ContentHash::new(hex(i + 900, 64)).unwrap();
        idx.observe(&id, &provider, &url, &hash, T0);
        let now = idx.estimated_bytes();
        assert!(now > last, "estimate must grow per entry");
        assert!(now - base >= lower_bound(usize::try_from(i).unwrap() + 1));
        last = now;
    }
}
