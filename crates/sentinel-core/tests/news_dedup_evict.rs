//! SPEC-0032 §4.4.3 rule 5: `SeenIndex::evict` by window then by capacity, predicted by
//! `(last_seen_ns, id)`, with no orphan URL key (§7 N1 "Core model").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::time::Duration;

use sentinel_core::news::{ContentHash, NewsItemId, Observation, SeenEntry, SeenIndex, UrlKey};
use sentinel_core::ProviderId;

const T0: i64 = 1_796_000_000_000_000_000;
const SEC: i64 = 1_000_000_000;

fn id(n: u64) -> NewsItemId {
    NewsItemId::new(format!("{n:032x}")).unwrap()
}

fn url(n: u64) -> UrlKey {
    UrlKey::new(format!("{:032x}", 0xfeed_0000_0000 + n)).unwrap()
}

fn hash(n: u64) -> ContentHash {
    ContentHash::new(format!("{n:064x}")).unwrap()
}

fn fed() -> ProviderId {
    ProviderId::new("fed_press").unwrap()
}

fn entry(u: u64, first: i64, last: i64) -> SeenEntry {
    SeenEntry {
        provider: fed(),
        url_key: url(u),
        version: 1,
        content_hash: hash(u),
        first_received_ns: first,
        last_seen_ns: last,
    }
}

fn ids(idx: &SeenIndex) -> BTreeSet<NewsItemId> {
    idx.entries().map(|(i, _)| i.clone()).collect()
}

fn assert_no_orphan(idx: &SeenIndex) {
    assert_eq!(idx.url_key_count(), idx.len());
    for (i, e) in idx.entries() {
        assert_eq!(idx.url_owner(&e.url_key), Some(i));
    }
}

/// Model of rule 5: window first, then the smallest `(last_seen_ns, id)` until `<= capacity`.
fn predict(
    rows: &[(u64, i64)],
    capacity: usize,
    window: Duration,
    now: i64,
) -> BTreeSet<NewsItemId> {
    let w = i128::try_from(window.as_nanos()).unwrap();
    let mut live: Vec<(i64, NewsItemId)> = rows
        .iter()
        .filter(|(_, last)| i128::from(now) - i128::from(*last) <= w)
        .map(|(n, last)| (*last, id(*n)))
        .collect();
    live.sort();
    let excess = live.len().saturating_sub(capacity);
    live.into_iter().skip(excess).map(|(_, i)| i).collect()
}

fn build(rows: &[(u64, i64)], capacity: usize, window: Duration) -> SeenIndex {
    SeenIndex::from_entries(
        capacity,
        window,
        rows.iter()
            .map(|&(n, last)| (id(n), entry(n, last - SEC, last))),
    )
    .unwrap()
}

#[test]
fn window_boundary_keeps_exactly_window_and_drops_window_plus_1ns() {
    let window = Duration::from_secs(3_600);
    let w = 3_600 * SEC;
    let now = T0 + 10 * w;
    let mut idx = SeenIndex::new(100, window);
    assert_eq!(
        idx.observe(&id(1), &fed(), &url(1), &hash(1), now - w),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(2), &fed(), &url(2), &hash(2), now - w - 1),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(3), &fed(), &url(3), &hash(3), now - w + 1),
        Observation::New
    );
    idx.evict(now);
    assert_eq!(ids(&idx), BTreeSet::from([id(1), id(3)]));
    assert_eq!(idx.url_owner(&url(2)), None);
    assert_no_orphan(&idx);
}

#[test]
fn window_uses_last_seen_not_first_received() {
    let window = Duration::from_secs(30);
    let mut idx = SeenIndex::new(100, window);
    assert_eq!(
        idx.observe(&id(1), &fed(), &url(1), &hash(1), T0),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(2), &fed(), &url(2), &hash(2), T0),
        Observation::New
    );
    // Still in the feed: Unchanged refreshes last_seen.
    assert_eq!(
        idx.observe(&id(1), &fed(), &url(1), &hash(1), T0 + 20 * SEC),
        Observation::Unchanged
    );
    idx.evict(T0 + 45 * SEC);
    assert_eq!(ids(&idx), BTreeSet::from([id(1)]));
    assert_eq!(idx.get(&id(1)).unwrap().first_received_ns, T0);
    // The evicted item reappears as New.
    assert_eq!(
        idx.observe(&id(2), &fed(), &url(2), &hash(2), T0 + 46 * SEC),
        Observation::New
    );
    assert_no_orphan(&idx);
}

#[test]
fn capacity_eviction_removes_smallest_last_seen_then_id() {
    // Ties on last_seen are broken by id ascending.
    let rows = [
        (10, T0 + 5),
        (4, T0 + 1),
        (7, T0 + 1),
        (2, T0 + 3),
        (9, T0 + 3),
        (1, T0 + 9),
        (6, T0 + 3),
        (3, T0 + 2),
    ];
    let window = Duration::from_secs(86_400);
    let mut idx = build(&rows, 4, window);
    assert_eq!(idx.len(), 8);
    idx.evict(T0 + 10);
    let expected = predict(&rows, 4, window, T0 + 10);
    // Removed: (T0+1,4), (T0+1,7), (T0+2,3), (T0+3,2).
    assert_eq!(expected, BTreeSet::from([id(6), id(9), id(10), id(1)]));
    assert_eq!(ids(&idx), expected);
    for n in [4, 7, 3, 2] {
        assert_eq!(idx.url_owner(&url(n)), None);
    }
    assert_no_orphan(&idx);
}

#[test]
fn window_then_capacity_matches_the_model() {
    let window = Duration::from_secs(100);
    let w = 100 * SEC;
    let now = T0 + 1_000 * SEC;
    let rows = [
        (1, now - w - 1),
        (2, now - w),
        (3, now - 3 * w),
        (4, now - 10),
        (5, now - 10),
        (6, now),
        (7, now - 50),
    ];
    let mut idx = build(&rows, 3, window);
    idx.evict(now);
    let expected = predict(&rows, 3, window, now);
    // Window drops 1 and 3; capacity then drops (now-w, 2) and (now-50, 7).
    assert_eq!(expected, BTreeSet::from([id(4), id(5), id(6)]));
    assert_eq!(ids(&idx), expected);
    assert_no_orphan(&idx);
}

#[test]
fn pseudo_random_eviction_matches_the_model() {
    let mut state: u64 = 0x5eed_1234_abcd_0001;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state >> 33
    };
    for round in 0..20 {
        let n = 50 + (next() % 50) as usize;
        let mut used = BTreeSet::new();
        let mut rows = Vec::new();
        while rows.len() < n {
            let key = next() % 10_000;
            if used.insert(key) {
                let last = T0 + i64::try_from(next() % 40).unwrap() * SEC;
                rows.push((key, last));
            }
        }
        let capacity = (next() % 60) as usize;
        let window = Duration::from_secs(10 + next() % 30);
        let now = T0 + 40 * SEC;
        let mut idx = build(&rows, capacity, window);
        idx.evict(now);
        assert_eq!(
            ids(&idx),
            predict(&rows, capacity, window, now),
            "round {round}"
        );
        assert!(idx.len() <= capacity);
        assert_no_orphan(&idx);
    }
}

#[test]
fn changed_url_then_eviction_leaves_no_orphan_url_key() {
    let window = Duration::from_secs(60);
    let mut idx = SeenIndex::new(10, window);
    assert_eq!(
        idx.observe(&id(1), &fed(), &url(1), &hash(1), T0),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(2), &fed(), &url(2), &hash(2), T0 + 100 * SEC),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(1), &fed(), &url(11), &hash(11), T0 + SEC),
        Observation::Revised {
            version: 2,
            first_received_ns: T0
        }
    );
    assert_eq!(idx.url_key_count(), idx.len());
    // id 1 ages out by window; id 2 stays.
    idx.evict(T0 + 100 * SEC);
    assert_eq!(ids(&idx), BTreeSet::from([id(2)]));
    assert_eq!(idx.url_key_count(), idx.len());
    assert_eq!(idx.url_owner(&url(1)), None);
    assert_eq!(idx.url_owner(&url(11)), None);
    assert_no_orphan(&idx);

    // Same through capacity eviction.
    let mut idx = SeenIndex::new(1, SeenIndex::DEFAULT_WINDOW);
    idx.observe(&id(1), &fed(), &url(1), &hash(1), T0);
    idx.observe(&id(1), &fed(), &url(11), &hash(11), T0 + 1);
    idx.observe(&id(2), &fed(), &url(2), &hash(2), T0 + 2);
    idx.evict(T0 + 3);
    assert_eq!(ids(&idx), BTreeSet::from([id(2)]));
    assert_eq!(idx.url_owner(&url(1)), None);
    assert_eq!(idx.url_owner(&url(11)), None);
    assert_eq!(idx.url_key_count(), 1);
}

#[test]
fn evict_within_bounds_is_a_no_op() {
    let rows = [(1, T0), (2, T0 + 1), (3, T0 + 2)];
    let mut idx = build(&rows, 3, Duration::from_secs(60));
    let before = idx.clone();
    idx.evict(T0 + 2);
    assert_eq!(idx, before);
    // Capacity 0 empties the index.
    let mut zero = build(&rows, 0, Duration::from_secs(60));
    zero.evict(T0 + 2);
    assert!(zero.is_empty());
    assert_eq!(zero.url_key_count(), 0);
}

#[test]
fn extreme_clock_values_do_not_overflow() {
    let rows = [(1, 1), (2, i64::MAX)];
    let mut huge = build(&rows, 10, Duration::MAX);
    huge.evict(i64::MAX);
    assert_eq!(huge.len(), 2);
    let mut zero_window = build(&rows, 10, Duration::ZERO);
    zero_window.evict(i64::MAX);
    assert_eq!(ids(&zero_window), BTreeSet::from([id(2)]));
    let mut past = build(&rows, 10, Duration::ZERO);
    past.evict(i64::MIN);
    assert_eq!(past.len(), 2, "entries seen after `now` are never expired");
}
