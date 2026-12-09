//! Deterministic de-duplication and versioning index (SPEC-0032 §4.4.3).
//!
//! Pure and bounded: at most `capacity` entries after [`SeenIndex::evict`], each
//! owning exactly one current URL key. The per-cycle batch order (rule 4) is applied
//! by the caller before [`SeenIndex::observe`].

use std::collections::BTreeMap;
use std::mem::size_of;
use std::time::Duration;

use crate::error::CoreError;
use crate::provider::ProviderId;

use super::item::{ContentHash, NewsItemId, UrlKey, MAX_VERSION};

/// One indexed item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenEntry {
    /// Provider that first emitted the item.
    pub provider: ProviderId,
    /// Current canonical-URL key (owned by this entry in the URL index).
    pub url_key: UrlKey,
    /// Latest emitted version.
    pub version: u32,
    /// Content hash of the latest emitted version.
    pub content_hash: ContentHash,
    /// Capture instant of version 1.
    pub first_received_ns: i64,
    /// Last observation that saw this item (any outcome but eviction).
    pub last_seen_ns: i64,
}

/// Outcome of one [`SeenIndex::observe`] call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    /// Emit with version 1.
    New,
    /// Emit nothing; `last_seen_ns` refreshed.
    Unchanged,
    /// Emit with this incremented version; `first_received_ns` of version 1.
    Revised {
        /// The new version.
        version: u32,
        /// Capture instant of version 1.
        first_received_ns: i64,
    },
    /// Emit nothing; alias of an existing item.
    DuplicateOf(NewsItemId),
    /// Emit nothing; the item already has 16 versions (anti-flapping).
    RevisionCapReached,
}

/// Seen-item index: `id → entry` plus the `url_key → id` owner map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenIndex {
    capacity: usize,
    window: Duration,
    entries: BTreeMap<NewsItemId, SeenEntry>,
    urls: BTreeMap<UrlKey, NewsItemId>,
}

impl Default for SeenIndex {
    fn default() -> Self {
        Self::new(Self::DEFAULT_CAPACITY, Self::DEFAULT_WINDOW)
    }
}

/// Re-allocates every string at its exact length, so [`SeenIndex::estimated_bytes`]
/// is an upper bound whatever capacity the caller's strings had.
fn own(id: NewsItemId, entry: SeenEntry) -> (NewsItemId, SeenEntry) {
    // A hex id whose capacity already equals its length is kept as is (no copy).
    fn exact<T: Clone>(value: T, capacity: usize, len: usize) -> T {
        if capacity == len {
            value
        } else {
            value.clone()
        }
    }
    let id_cap = id.heap_capacity();
    let url_cap = entry.url_key.heap_capacity();
    let hash_cap = entry.content_hash.heap_capacity();
    (
        exact(id, id_cap, NewsItemId::LEN),
        SeenEntry {
            // `ProviderId` exposes no capacity: always an exact-size copy.
            provider: entry.provider.clone(),
            url_key: exact(entry.url_key, url_cap, UrlKey::LEN),
            content_hash: exact(entry.content_hash, hash_cap, ContentHash::LEN),
            ..entry
        },
    )
}

fn window_ns(window: Duration) -> i128 {
    i128::try_from(window.as_nanos()).unwrap_or(i128::MAX)
}

impl SeenIndex {
    /// Default capacity (entries).
    pub const DEFAULT_CAPACITY: usize = 20_000;
    /// Default window (30 days, measured on `last_seen_ns`).
    pub const DEFAULT_WINDOW: Duration = Duration::from_secs(30 * 86_400);

    /// Empty index.
    #[must_use]
    pub fn new(capacity: usize, window: Duration) -> Self {
        Self {
            capacity,
            window,
            entries: BTreeMap::new(),
            urls: BTreeMap::new(),
        }
    }

    /// Rebuilds an index from complete entries (restart-state decode, §4.11). Unlike
    /// [`SeenIndex::seed`] it never drops a row: a second owner of one URL key is an
    /// error, so a corrupt state is refused instead of silently repaired.
    pub fn from_entries(
        capacity: usize,
        window: Duration,
        rows: impl IntoIterator<Item = (NewsItemId, SeenEntry)>,
    ) -> Result<Self, CoreError> {
        let mut index = Self::new(capacity, window);
        for (id, entry) in rows {
            if entry.version == 0 || entry.version > MAX_VERSION {
                return Err(CoreError::InvalidPayload("seen.version".into()));
            }
            if entry.last_seen_ns < entry.first_received_ns {
                return Err(CoreError::InvalidPayload("seen.last_seen_ns".into()));
            }
            if index.entries.contains_key(&id) {
                return Err(CoreError::InvalidPayload("seen.id".into()));
            }
            if index.urls.contains_key(&entry.url_key) {
                return Err(CoreError::InvalidPayload("seen.url_key".into()));
            }
            let (id, entry) = own(id, entry);
            index.urls.insert(entry.url_key.clone(), id.clone());
            index.entries.insert(id, entry);
        }
        Ok(index)
    }

    /// Configured capacity.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Configured window.
    #[must_use]
    pub fn window(&self) -> Duration {
        self.window
    }

    /// Whether any entry belongs to `provider` (§4.11 `cold_start`).
    #[must_use]
    pub fn has_provider(&self, provider: &ProviderId) -> bool {
        self.entries.values().any(|e| &e.provider == provider)
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries in ascending `id` order.
    pub fn entries(&self) -> impl Iterator<Item = (&NewsItemId, &SeenEntry)> {
        self.entries.iter()
    }

    /// Entry of `id`, if indexed.
    #[must_use]
    pub fn get(&self, id: &NewsItemId) -> Option<&SeenEntry> {
        self.entries.get(id)
    }

    /// Current owner of `url_key`, if any.
    #[must_use]
    pub fn url_owner(&self, url_key: &UrlKey) -> Option<&NewsItemId> {
        self.urls.get(url_key)
    }

    /// Number of URL keys in the owner map (equals `len()` while the index is consistent).
    #[must_use]
    pub fn url_key_count(&self) -> usize {
        self.urls.len()
    }

    /// Refreshes `last_seen_ns`. It never moves backwards (a clock step back keeps the
    /// later value), so `first_received_ns <= last_seen_ns` always holds.
    fn touch(&mut self, id: &NewsItemId, now_ns: i64) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.last_seen_ns = entry.last_seen_ns.max(now_ns);
        }
    }

    /// Refreshes `last_seen_ns` of every entry of `provider` seen at or after `since_ns`:
    /// used when a cycle's bodies equal the last parsed ones (§4.9.3 step 5), so items
    /// still present in an unchanged feed are not evicted by the window.
    pub fn refresh_provider(&mut self, provider: &ProviderId, since_ns: i64, now_ns: i64) {
        for entry in self.entries.values_mut() {
            if &entry.provider == provider && entry.last_seen_ns >= since_ns {
                entry.last_seen_ns = entry.last_seen_ns.max(now_ns);
            }
        }
    }

    /// Applies rules 1–3 and 6 of §4.4.3 to one candidate.
    pub fn observe(
        &mut self,
        id: &NewsItemId,
        provider: &ProviderId,
        url_key: &UrlKey,
        content_hash: &ContentHash,
        now_ns: i64,
    ) -> Observation {
        // Rule 1: same id.
        if let Some(entry) = self.entries.get(id) {
            if &entry.content_hash == content_hash {
                self.touch(id, now_ns);
                return Observation::Unchanged;
            }
            if let Some(owner) = self.urls.get(url_key) {
                if owner != id {
                    let owner = owner.clone();
                    // Rule 6: refresh the owner only; the observed entry is untouched.
                    self.touch(&owner, now_ns);
                    return Observation::DuplicateOf(owner);
                }
            }
            if entry.version >= MAX_VERSION {
                self.touch(id, now_ns);
                return Observation::RevisionCapReached;
            }
            let old_url = entry.url_key.clone();
            let version = entry.version + 1;
            let first_received_ns = entry.first_received_ns;
            if let Some(entry) = self.entries.get_mut(id) {
                entry.version = version;
                entry.content_hash = content_hash.clone();
                entry.url_key = url_key.clone();
                entry.last_seen_ns = entry.last_seen_ns.max(now_ns);
            }
            if &old_url != url_key {
                if self.urls.get(&old_url) == Some(id) {
                    self.urls.remove(&old_url);
                }
                self.urls.insert(url_key.clone(), id.clone());
            }
            return Observation::Revised {
                version,
                first_received_ns,
            };
        }
        // Rule 2: new id, known URL.
        if let Some(owner) = self.urls.get(url_key) {
            let owner = owner.clone();
            self.touch(&owner, now_ns);
            return Observation::DuplicateOf(owner);
        }
        // Rule 3: new item.
        self.urls.insert(url_key.clone(), id.clone());
        self.entries.insert(
            id.clone(),
            SeenEntry {
                provider: provider.clone(),
                url_key: url_key.clone(),
                version: 1,
                content_hash: content_hash.clone(),
                first_received_ns: now_ns,
                last_seen_ns: now_ns,
            },
        );
        Observation::New
    }

    fn remove(&mut self, id: &NewsItemId) {
        if let Some(entry) = self.entries.remove(id) {
            if self.urls.get(&entry.url_key) == Some(id) {
                self.urls.remove(&entry.url_key);
            }
        }
    }

    /// Rule 5: drops every entry with `now_ns - last_seen_ns > window` (an entry exactly
    /// `window` old is kept), then the smallest `(last_seen_ns, id)` until
    /// `len() <= capacity`. Removing an entry also removes its owned URL key.
    pub fn evict(&mut self, now_ns: i64) {
        let window = window_ns(self.window);
        let expired: Vec<NewsItemId> = self
            .entries
            .iter()
            .filter(|(_, e)| i128::from(now_ns) - i128::from(e.last_seen_ns) > window)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &expired {
            self.remove(id);
        }
        if self.entries.len() > self.capacity {
            let excess = self.entries.len() - self.capacity;
            let mut order: Vec<(i64, NewsItemId)> = self
                .entries
                .iter()
                .map(|(id, e)| (e.last_seen_ns, id.clone()))
                .collect();
            order.sort_unstable();
            for (_, id) in order.into_iter().take(excess) {
                self.remove(&id);
            }
        }
    }

    /// Cold-start seed (§4.11): rows are applied in `(first_received_ns, id)` order; a row
    /// whose id is already indexed or whose URL key already has an owner is dropped.
    /// Each row's `last_seen_ns` is stored as given.
    pub fn seed(&mut self, rows: impl IntoIterator<Item = (NewsItemId, SeenEntry)>) {
        let mut rows: Vec<(NewsItemId, SeenEntry)> = rows.into_iter().collect();
        rows.sort_by(|a, b| {
            a.1.first_received_ns
                .cmp(&b.1.first_received_ns)
                .then_with(|| a.0.cmp(&b.0))
        });
        for (id, entry) in rows {
            if self.entries.contains_key(&id) || self.urls.contains_key(&entry.url_key) {
                continue;
            }
            let (id, entry) = own(id, entry);
            self.urls.insert(entry.url_key.clone(), id.clone());
            self.entries.insert(id, entry);
        }
    }

    /// Upper bound of the heap and inline bytes held by the index (§5 RAM budget).
    ///
    /// Counts both maps: every key and value inline at twice its size (a B-tree node is
    /// at least half full, so slot waste is at most 2×), plus a per-node header share,
    /// plus each owned string's capacity and a 16-byte allocator header.
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        const ALLOC_HEADER: usize = 16;
        // B-tree leaves hold at most 11 slots; a node header (parent pointer, index,
        // length, edges) is charged as 128 bytes per 5 entries (half-full worst case).
        const NODE_SHARE: usize = 128 / 5 + 1;
        let main_slot = 2 * (size_of::<NewsItemId>() + size_of::<SeenEntry>()) + NODE_SHARE;
        let url_slot = 2 * (size_of::<UrlKey>() + size_of::<NewsItemId>()) + NODE_SHARE;
        let mut total = size_of::<Self>();
        for (id, entry) in &self.entries {
            // Provider ids are stored as exact-capacity clones (see `own`).
            total += main_slot
                + id.heap_capacity()
                + entry.provider.as_str().len()
                + entry.url_key.heap_capacity()
                + entry.content_hash.heap_capacity()
                + 4 * ALLOC_HEADER;
        }
        for (url, id) in &self.urls {
            total += url_slot + url.heap_capacity() + id.heap_capacity() + 2 * ALLOC_HEADER;
        }
        total
    }
}
