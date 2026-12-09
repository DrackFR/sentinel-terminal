//! Versioned restart state (SPEC-0032 §4.11).
//!
//! The encoding is JSON through `sonic-rs`: fields in declaration order, cursors
//! sorted by `(provider, endpoint_index)`, seen entries sorted by `id`, plus the
//! index's `capacity` and `window_secs`, so equal states encode to identical bytes and
//! `decode(encode(s)) == s`. The state holds hashes and identifiers only, never text.

use std::time::Duration;

use sentinel_core::news::{ContentHash, NewsItemId, SeenEntry, SeenIndex, UrlKey};
use sentinel_core::ProviderId;
use serde::{Deserialize, Serialize};

use super::error::NewsError;

/// Current state schema.
pub const STATE_SCHEMA: u16 = 1;
/// Largest accepted encoded state.
pub const MAX_STATE_BYTES: usize = 8 * 1024 * 1024;

/// Poll cursor of one `(provider, endpoint)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsCursor {
    /// Provider.
    pub provider: ProviderId,
    /// Endpoint index in the descriptor.
    pub endpoint_index: u8,
    /// Last attempt (any outcome).
    pub last_attempt_ns: Option<i64>,
    /// Last successful cycle.
    pub last_success_ns: Option<i64>,
    /// Consecutive failed cycles (Blocked cycles are not failures).
    pub consecutive_failures: u32,
    /// Body SHA-256 of the last successful cycle.
    pub last_body_sha256: Option<String>,
}

impl NewsCursor {
    /// Fresh cursor.
    #[must_use]
    pub fn new(provider: ProviderId, endpoint_index: u8) -> Self {
        Self {
            provider,
            endpoint_index,
            last_attempt_ns: None,
            last_success_ns: None,
            consecutive_failures: 0,
            last_body_sha256: None,
        }
    }
}

/// Restart state: cursors and the seen index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsState {
    /// Always [`STATE_SCHEMA`].
    pub schema: u16,
    /// Cursors, kept sorted by `(provider, endpoint_index)`.
    pub cursors: Vec<NewsCursor>,
    /// De-duplication index.
    pub seen: SeenIndex,
}

impl Default for NewsState {
    fn default() -> Self {
        Self::new(SeenIndex::default())
    }
}

impl NewsState {
    /// Empty state over `seen`.
    #[must_use]
    pub fn new(seen: SeenIndex) -> Self {
        Self {
            schema: STATE_SCHEMA,
            cursors: Vec::new(),
            seen,
        }
    }

    /// Cursor of `(provider, endpoint_index)`, inserted in sorted position if absent.
    pub fn cursor_mut(&mut self, provider: &ProviderId, endpoint_index: u8) -> &mut NewsCursor {
        let key = (provider, endpoint_index);
        let pos = self
            .cursors
            .binary_search_by(|c| (&c.provider, c.endpoint_index).cmp(&key));
        let idx = match pos {
            Ok(i) => i,
            Err(i) => {
                self.cursors
                    .insert(i, NewsCursor::new(provider.clone(), endpoint_index));
                i
            }
        };
        &mut self.cursors[idx]
    }

    /// Cursor of `(provider, endpoint_index)`, if any.
    #[must_use]
    pub fn cursor(&self, provider: &ProviderId, endpoint_index: u8) -> Option<&NewsCursor> {
        self.cursors
            .iter()
            .find(|c| &c.provider == provider && c.endpoint_index == endpoint_index)
    }

    /// Whether any cursor of `provider` recorded a successful cycle.
    #[must_use]
    pub fn has_success(&self, provider: &ProviderId) -> bool {
        self.cursors
            .iter()
            .any(|c| &c.provider == provider && c.last_success_ns.is_some())
    }
}

/// Wire form. `S` is `&str` when encoding (no copies) and `String` when decoding.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorDto<S> {
    provider: S,
    endpoint_index: u8,
    last_attempt_ns: Option<i64>,
    last_success_ns: Option<i64>,
    consecutive_failures: u32,
    last_body_sha256: Option<S>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryDto<S> {
    id: S,
    provider: S,
    url_key: S,
    version: u32,
    content_hash: S,
    first_received_ns: i64,
    last_seen_ns: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeenDto<S> {
    capacity: u64,
    window_secs: u64,
    entries: Vec<EntryDto<S>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateDto<S> {
    schema: u16,
    cursors: Vec<CursorDto<S>>,
    seen: SeenDto<S>,
}

fn is_body_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Deterministic encoding. Refuses a schema other than 1, a sub-second window and an
/// encoding above 8 MiB.
pub fn encode_state(state: &NewsState) -> Result<Vec<u8>, NewsError> {
    if state.schema != STATE_SCHEMA {
        return Err(NewsError::State("schema"));
    }
    let window = state.seen.window();
    if window.subsec_nanos() != 0 {
        return Err(NewsError::State("window"));
    }
    let mut cursors: Vec<&NewsCursor> = state.cursors.iter().collect();
    cursors.sort_by(|a, b| (&a.provider, a.endpoint_index).cmp(&(&b.provider, b.endpoint_index)));
    let dto = StateDto {
        schema: state.schema,
        cursors: cursors
            .into_iter()
            .map(|c| CursorDto {
                provider: c.provider.as_str(),
                endpoint_index: c.endpoint_index,
                last_attempt_ns: c.last_attempt_ns,
                last_success_ns: c.last_success_ns,
                consecutive_failures: c.consecutive_failures,
                last_body_sha256: c.last_body_sha256.as_deref(),
            })
            .collect(),
        seen: SeenDto {
            capacity: u64::try_from(state.seen.capacity())
                .map_err(|_| NewsError::State("capacity"))?,
            window_secs: window.as_secs(),
            // `entries()` iterates in ascending id order.
            entries: state
                .seen
                .entries()
                .map(|(id, e)| EntryDto {
                    id: id.as_str(),
                    provider: e.provider.as_str(),
                    url_key: e.url_key.as_str(),
                    version: e.version,
                    content_hash: e.content_hash.as_str(),
                    first_received_ns: e.first_received_ns,
                    last_seen_ns: e.last_seen_ns,
                })
                .collect(),
        },
    };
    let bytes = sonic_rs::to_vec(&dto).map_err(|_| NewsError::State("encode"))?;
    if bytes.len() > MAX_STATE_BYTES {
        return Err(NewsError::State("too_large"));
    }
    Ok(bytes)
}

/// Decodes and validates a state. Refuses inputs above 8 MiB, a schema other than 1,
/// unknown fields, invalid identifiers, duplicate cursors and a URL key with more than
/// one owner. Errors carry a fixed reason only.
pub fn decode_state(bytes: &[u8]) -> Result<NewsState, NewsError> {
    if bytes.len() > MAX_STATE_BYTES {
        return Err(NewsError::State("too_large"));
    }
    // Borrowed strings: every string field is an identifier or lowercase hex, which the
    // encoder never escapes; an escaped string fails to borrow and the state is refused.
    let dto: StateDto<&str> = sonic_rs::from_slice(bytes).map_err(|_| NewsError::State("json"))?;
    if dto.schema != STATE_SCHEMA {
        return Err(NewsError::State("schema"));
    }
    let mut cursors = Vec::with_capacity(dto.cursors.len());
    for c in dto.cursors {
        if c.last_body_sha256.is_some_and(|s| !is_body_sha(s)) {
            return Err(NewsError::State("cursor.last_body_sha256"));
        }
        cursors.push(NewsCursor {
            provider: ProviderId::new(c.provider)
                .map_err(|_| NewsError::State("cursor.provider"))?,
            endpoint_index: c.endpoint_index,
            last_attempt_ns: c.last_attempt_ns,
            last_success_ns: c.last_success_ns,
            consecutive_failures: c.consecutive_failures,
            last_body_sha256: c.last_body_sha256.map(str::to_owned),
        });
    }
    cursors.sort_by(|a, b| (&a.provider, a.endpoint_index).cmp(&(&b.provider, b.endpoint_index)));
    if cursors
        .windows(2)
        .any(|w| w[0].provider == w[1].provider && w[0].endpoint_index == w[1].endpoint_index)
    {
        return Err(NewsError::State("cursor.duplicate"));
    }
    let capacity = usize::try_from(dto.seen.capacity).map_err(|_| NewsError::State("capacity"))?;
    let mut rows = Vec::with_capacity(dto.seen.entries.len());
    // One validation per distinct provider id (a state holds a handful of providers).
    let mut providers: Vec<(&str, ProviderId)> = Vec::new();
    for e in dto.seen.entries {
        let id = NewsItemId::new(e.id).map_err(|_| NewsError::State("seen.id"))?;
        let provider = match providers.iter().find(|(raw, _)| *raw == e.provider) {
            Some((_, p)) => p.clone(),
            None => {
                let p =
                    ProviderId::new(e.provider).map_err(|_| NewsError::State("seen.provider"))?;
                providers.push((e.provider, p.clone()));
                p
            }
        };
        rows.push((
            id,
            SeenEntry {
                provider,
                url_key: UrlKey::new(e.url_key).map_err(|_| NewsError::State("seen.url_key"))?,
                version: e.version,
                content_hash: ContentHash::new(e.content_hash)
                    .map_err(|_| NewsError::State("seen.content_hash"))?,
                first_received_ns: e.first_received_ns,
                last_seen_ns: e.last_seen_ns,
            },
        ));
    }
    let seen = SeenIndex::from_entries(capacity, Duration::from_secs(dto.seen.window_secs), rows)
        .map_err(|_| NewsError::State("seen"))?;
    Ok(NewsState {
        schema: STATE_SCHEMA,
        cursors,
        seen,
    })
}
