//! SPEC-0032 §4.4.3 rules 1–3, 5 (seed) and 6 and §4.5.2: `SeenIndex::observe`
//! outcomes, `last_seen_ns` updates, URL ownership, seed and `from_entries`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use sentinel_core::news::{ContentHash, NewsItemId, Observation, SeenEntry, SeenIndex, UrlKey};
use sentinel_core::{CoreError, ProviderId};

const T0: i64 = 1_796_000_000_000_000_000;
const SEC: i64 = 1_000_000_000;

fn id(n: u64) -> NewsItemId {
    NewsItemId::new(format!("{n:032x}")).unwrap()
}

fn url(n: u64) -> UrlKey {
    UrlKey::new(format!("{:032x}", 0xabc0_0000 + n)).unwrap()
}

fn hash(n: u64) -> ContentHash {
    ContentHash::new(format!("{n:064x}")).unwrap()
}

fn prov(name: &str) -> ProviderId {
    ProviderId::new(name).unwrap()
}

fn index() -> SeenIndex {
    SeenIndex::new(1_000, SeenIndex::DEFAULT_WINDOW)
}

fn entry(provider: &str, u: u64, version: u32, h: u64, first: i64, last: i64) -> SeenEntry {
    SeenEntry {
        provider: prov(provider),
        url_key: url(u),
        version,
        content_hash: hash(h),
        first_received_ns: first,
        last_seen_ns: last,
    }
}

fn snapshot(idx: &SeenIndex) -> Vec<(NewsItemId, SeenEntry)> {
    idx.entries().map(|(i, e)| (i.clone(), e.clone())).collect()
}

/// Every live entry owns exactly its current URL key and nothing else.
fn assert_consistent(idx: &SeenIndex) {
    assert_eq!(idx.url_key_count(), idx.len());
    for (i, e) in idx.entries() {
        assert_eq!(idx.url_owner(&e.url_key), Some(i));
    }
}

/// Asserts `after` equals `before` except that `x.last_seen_ns == now`.
fn assert_only_last_seen_of(
    before: &[(NewsItemId, SeenEntry)],
    after: &SeenIndex,
    x: &NewsItemId,
    now: i64,
) {
    let after = snapshot(after);
    assert_eq!(after.len(), before.len(), "no entry added or removed");
    for ((bid, be), (aid, ae)) in before.iter().zip(&after) {
        assert_eq!(bid, aid);
        if bid == x {
            let mut expected = be.clone();
            expected.last_seen_ns = now;
            assert_eq!(ae, &expected, "owner entry: only last_seen_ns changes");
        } else {
            assert_eq!(ae, be, "other entry {bid} must be untouched");
        }
    }
}

#[test]
fn defaults_match_the_spec() {
    assert_eq!(SeenIndex::DEFAULT_CAPACITY, 20_000);
    assert_eq!(SeenIndex::DEFAULT_WINDOW, Duration::from_secs(30 * 86_400));
    let d = SeenIndex::default();
    assert_eq!(d, SeenIndex::new(20_000, Duration::from_secs(30 * 86_400)));
    assert_eq!(d.capacity(), 20_000);
    assert_eq!(d.window(), Duration::from_secs(2_592_000));
    assert!(d.is_empty());
    let custom = SeenIndex::new(7, Duration::from_secs(9));
    assert_eq!(custom.capacity(), 7);
    assert_eq!(custom.window(), Duration::from_secs(9));
}

#[test]
fn scripted_sequence_new_unchanged_revised_duplicates() {
    let mut idx = index();
    let fed = prov("fed_press");
    let ecb = prov("ecb_press");
    let (a, t1) = (id(1), T0);

    // Rule 3: New, version 1.
    assert_eq!(
        idx.observe(&a, &fed, &url(1), &hash(1), t1),
        Observation::New
    );
    assert_eq!(idx.get(&a), Some(&entry("fed_press", 1, 1, 1, t1, t1)));
    assert_eq!(idx.url_owner(&url(1)), Some(&a));

    // Rule 1: identical content → Unchanged, last_seen refreshed only.
    let t2 = t1 + 60 * SEC;
    assert_eq!(
        idx.observe(&a, &fed, &url(1), &hash(1), t2),
        Observation::Unchanged
    );
    assert_eq!(idx.get(&a), Some(&entry("fed_press", 1, 1, 1, t1, t2)));

    // Rule 1: changed content → Revised { version: 2, first_received_ns }.
    let t3 = t2 + 60 * SEC;
    assert_eq!(
        idx.observe(&a, &fed, &url(1), &hash(2), t3),
        Observation::Revised {
            version: 2,
            first_received_ns: t1
        }
    );
    assert_eq!(idx.get(&a), Some(&entry("fed_press", 1, 2, 2, t1, t3)));

    // Rule 2: same provider, new guid, same URL → DuplicateOf(a); no mapping added.
    let t4 = t3 + 60 * SEC;
    let b = id(2);
    assert_eq!(
        idx.observe(&b, &fed, &url(1), &hash(3), t4),
        Observation::DuplicateOf(a.clone())
    );
    assert!(idx.get(&b).is_none());
    assert_eq!(idx.get(&a), Some(&entry("fed_press", 1, 2, 2, t1, t4)));

    // Rule 2: other provider, same URL → DuplicateOf(a).
    let t5 = t4 + 60 * SEC;
    let c = id(3);
    assert_eq!(
        idx.observe(&c, &ecb, &url(1), &hash(4), t5),
        Observation::DuplicateOf(a.clone())
    );
    assert!(idx.get(&c).is_none());
    assert!(!idx.has_provider(&ecb));
    assert_eq!(idx.get(&a), Some(&entry("fed_press", 1, 2, 2, t1, t5)));
    assert_eq!(idx.len(), 1);
    assert_consistent(&idx);

    // The duplicate is still a duplicate when replayed.
    assert_eq!(
        idx.observe(&b, &fed, &url(1), &hash(3), t5 + 1),
        Observation::DuplicateOf(a.clone())
    );
}

#[test]
fn revision_cap_reached_on_the_17th_distinct_content() {
    let mut idx = index();
    let fed = prov("fed_press");
    let d = id(4);
    let mut now = T0;
    assert_eq!(
        idx.observe(&d, &fed, &url(4), &hash(100), now),
        Observation::New
    );
    for v in 2..=16u32 {
        now += SEC;
        assert_eq!(
            idx.observe(&d, &fed, &url(4), &hash(100 + u64::from(v)), now),
            Observation::Revised {
                version: v,
                first_received_ns: T0
            }
        );
    }
    assert_eq!(idx.get(&d).unwrap().version, 16);
    // 17th distinct content.
    now += SEC;
    assert_eq!(
        idx.observe(&d, &fed, &url(4), &hash(999), now),
        Observation::RevisionCapReached
    );
    assert_eq!(idx.get(&d), Some(&entry("fed_press", 4, 16, 116, T0, now)));
    // Still capped for further contents; the 16th content is still Unchanged.
    now += SEC;
    assert_eq!(
        idx.observe(&d, &fed, &url(4), &hash(1000), now),
        Observation::RevisionCapReached
    );
    assert_eq!(idx.get(&d).unwrap().last_seen_ns, now);
    now += SEC;
    assert_eq!(
        idx.observe(&d, &fed, &url(4), &hash(116), now),
        Observation::Unchanged
    );
    assert_eq!(idx.get(&d), Some(&entry("fed_press", 4, 16, 116, T0, now)));
}

#[test]
fn a_b_a_content_yields_versions_1_2_3() {
    let mut idx = index();
    let fed = prov("fed_press");
    let a = id(1);
    assert_eq!(
        idx.observe(&a, &fed, &url(1), &hash(1), T0),
        Observation::New
    );
    assert_eq!(
        idx.observe(&a, &fed, &url(1), &hash(2), T0 + 1),
        Observation::Revised {
            version: 2,
            first_received_ns: T0
        }
    );
    assert_eq!(
        idx.observe(&a, &fed, &url(1), &hash(1), T0 + 2),
        Observation::Revised {
            version: 3,
            first_received_ns: T0
        }
    );
}

fn populated() -> SeenIndex {
    let mut idx = index();
    let fed = prov("fed_press");
    let ecb = prov("ecb_press");
    assert_eq!(
        idx.observe(&id(1), &fed, &url(1), &hash(1), T0),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(2), &fed, &url(2), &hash(2), T0 + SEC),
        Observation::New
    );
    assert_eq!(
        idx.observe(&id(3), &ecb, &url(3), &hash(3), T0 + 2 * SEC),
        Observation::New
    );
    assert!(matches!(
        idx.observe(&id(2), &fed, &url(2), &hash(22), T0 + 3 * SEC),
        Observation::Revised { version: 2, .. }
    ));
    idx
}

#[test]
fn duplicate_of_new_id_refreshes_only_the_owner_last_seen() {
    for (dup_provider, owner) in [("fed_press", 2u64), ("ecb_press", 1), ("bcb_press", 3)] {
        let mut idx = populated();
        let before = snapshot(&idx);
        let now = T0 + 100 * SEC;
        let got = idx.observe(&id(50), &prov(dup_provider), &url(owner), &hash(50), now);
        assert_eq!(got, Observation::DuplicateOf(id(owner)));
        assert_only_last_seen_of(&before, &idx, &id(owner), now);
        assert_consistent(&idx);
        assert!(idx.get(&id(50)).is_none());
    }
}

#[test]
fn same_id_content_change_onto_another_ids_url_is_duplicate_without_altering_entries() {
    let mut idx = populated();
    let before = snapshot(&idx);
    let now = T0 + 100 * SEC;
    // id 1 changes content and now points at id 3's URL.
    let got = idx.observe(&id(1), &prov("fed_press"), &url(3), &hash(77), now);
    assert_eq!(got, Observation::DuplicateOf(id(3)));
    // id 1 keeps its version, hash, URL and last_seen; id 3 gets last_seen = now only.
    assert_only_last_seen_of(&before, &idx, &id(3), now);
    assert_eq!(idx.url_owner(&url(1)), Some(&id(1)));
    assert_eq!(idx.url_owner(&url(3)), Some(&id(3)));
    assert_consistent(&idx);
}

#[test]
fn url_change_on_revision_moves_the_url_mapping() {
    let mut idx = populated();
    let now = T0 + 100 * SEC;
    let got = idx.observe(&id(1), &prov("fed_press"), &url(10), &hash(11), now);
    assert_eq!(
        got,
        Observation::Revised {
            version: 2,
            first_received_ns: T0
        }
    );
    assert_eq!(idx.url_owner(&url(1)), None, "old key no longer owned");
    assert_eq!(idx.url_owner(&url(10)), Some(&id(1)));
    assert_eq!(idx.get(&id(1)).unwrap().url_key, url(10));
    assert_consistent(&idx);
    // The freed URL is available to a new item.
    assert_eq!(
        idx.observe(&id(60), &prov("fed_press"), &url(1), &hash(60), now + 1),
        Observation::New
    );
    assert_consistent(&idx);
}

#[test]
fn new_and_revised_set_last_seen_to_now() {
    let mut idx = index();
    let fed = prov("fed_press");
    idx.observe(&id(1), &fed, &url(1), &hash(1), T0);
    assert_eq!(idx.get(&id(1)).unwrap().last_seen_ns, T0);
    idx.observe(&id(1), &fed, &url(1), &hash(2), T0 + 7);
    assert_eq!(idx.get(&id(1)).unwrap().last_seen_ns, T0 + 7);
    assert_eq!(idx.get(&id(1)).unwrap().first_received_ns, T0);
}

#[test]
fn seed_orders_by_first_received_then_id_and_drops_url_conflicts() {
    let rows = vec![
        (id(9), entry("fed_press", 1, 1, 9, T0, T0 + 50)),
        (id(3), entry("fed_press", 1, 2, 3, T0 + 10, T0 + 60)),
        (id(5), entry("ecb_press", 1, 1, 5, T0, T0 + 70)),
        (id(7), entry("ecb_press", 2, 3, 7, T0 + 20, T0 + 80)),
        (id(8), entry("fed_press", 2, 1, 8, T0 + 30, T0 + 90)),
    ];
    let mut idx = index();
    idx.seed(rows.clone());
    // URL 1: (T0, id5) < (T0, id9) < (T0+10, id3) → id 5 wins. URL 2: id 7 wins.
    let ids: Vec<NewsItemId> = idx.entries().map(|(i, _)| i.clone()).collect();
    assert_eq!(ids, [id(5), id(7)]);
    assert_eq!(idx.url_owner(&url(1)), Some(&id(5)));
    assert_eq!(idx.url_owner(&url(2)), Some(&id(7)));
    // last_seen_ns and every other field stored as given.
    assert_eq!(idx.get(&id(5)), Some(&rows[2].1));
    assert_eq!(idx.get(&id(7)), Some(&rows[3].1));
    assert_consistent(&idx);

    // Input order does not matter.
    for rotation in 1..rows.len() {
        let mut shuffled = rows.clone();
        shuffled.rotate_left(rotation);
        let mut other = index();
        other.seed(shuffled);
        assert_eq!(other, idx);
    }
    let mut reversed = rows;
    reversed.reverse();
    let mut other = index();
    other.seed(reversed);
    assert_eq!(other, idx);
}

#[test]
fn seed_drops_rows_whose_url_or_id_is_already_indexed() {
    let mut idx = index();
    let fed = prov("fed_press");
    idx.observe(&id(1), &fed, &url(1), &hash(1), T0 + 1_000);
    idx.seed(vec![
        // URL owned by a live entry, even though this row is older.
        (id(2), entry("fed_press", 1, 1, 2, T0, T0)),
        // Same id as the live entry with another URL.
        (id(1), entry("fed_press", 9, 4, 4, T0, T0)),
        // Free URL.
        (id(3), entry("fed_press", 3, 1, 3, T0, T0)),
    ]);
    let ids: Vec<NewsItemId> = idx.entries().map(|(i, _)| i.clone()).collect();
    assert_eq!(ids, [id(1), id(3)]);
    assert_eq!(idx.get(&id(1)).unwrap().version, 1);
    assert_eq!(idx.url_owner(&url(9)), None);
    assert_consistent(&idx);
    // A seeded item observed again with the same content is Unchanged.
    assert_eq!(
        idx.observe(&id(3), &fed, &url(3), &hash(3), T0 + 2_000),
        Observation::Unchanged
    );
}

#[test]
fn from_entries_rebuilds_and_rejects_corrupt_rows() {
    let rows = vec![
        (id(1), entry("fed_press", 1, 1, 1, T0, T0 + 5)),
        (id(2), entry("ecb_press", 2, 16, 2, T0, T0)),
    ];
    let idx = SeenIndex::from_entries(5, Duration::from_secs(60), rows.clone()).unwrap();
    assert_eq!(idx.len(), 2);
    assert_eq!(idx.capacity(), 5);
    assert_eq!(idx.window(), Duration::from_secs(60));
    assert_consistent(&idx);
    let mut seeded = SeenIndex::new(5, Duration::from_secs(60));
    seeded.seed(rows.clone());
    assert_eq!(idx, seeded);

    let reject = |rows: Vec<(NewsItemId, SeenEntry)>, field: &str| {
        let err = SeenIndex::from_entries(5, Duration::from_secs(60), rows).unwrap_err();
        assert_eq!(err, CoreError::InvalidPayload(field.into()));
    };
    // Two owners of one URL key.
    reject(
        vec![
            (id(1), entry("fed_press", 1, 1, 1, T0, T0)),
            (id(2), entry("ecb_press", 1, 1, 2, T0, T0)),
        ],
        "seen.url_key",
    );
    // Duplicate id.
    reject(
        vec![
            (id(1), entry("fed_press", 1, 1, 1, T0, T0)),
            (id(1), entry("fed_press", 2, 1, 2, T0, T0)),
        ],
        "seen.id",
    );
    reject(
        vec![(id(1), entry("fed_press", 1, 0, 1, T0, T0))],
        "seen.version",
    );
    reject(
        vec![(id(1), entry("fed_press", 1, 17, 1, T0, T0))],
        "seen.version",
    );
    reject(
        vec![(id(1), entry("fed_press", 1, 1, 1, T0, T0 - 1))],
        "seen.last_seen_ns",
    );
}

#[test]
fn has_provider_tracks_indexed_entries_only() {
    let mut idx = index();
    let fed = prov("fed_press");
    let ecb = prov("ecb_press");
    assert!(!idx.has_provider(&fed));
    idx.observe(&id(1), &fed, &url(1), &hash(1), T0);
    assert!(idx.has_provider(&fed));
    assert!(!idx.has_provider(&ecb));
    // A suppressed duplicate adds nothing for its provider.
    assert!(matches!(
        idx.observe(&id(2), &ecb, &url(1), &hash(2), T0 + 1),
        Observation::DuplicateOf(_)
    ));
    assert!(!idx.has_provider(&ecb));
    idx.observe(&id(3), &ecb, &url(3), &hash(3), T0 + 2);
    assert!(idx.has_provider(&ecb));
    // Eviction removes it again.
    let mut small = SeenIndex::new(1, SeenIndex::DEFAULT_WINDOW);
    small.observe(&id(1), &fed, &url(1), &hash(1), T0);
    small.observe(&id(2), &ecb, &url(2), &hash(2), T0 + 1);
    small.evict(T0 + 2);
    assert!(!small.has_provider(&fed));
    assert!(small.has_provider(&ecb));
}
