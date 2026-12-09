//! Poll pipeline (SPEC-0032 §4.9.3), split so that no `&mut NewsState` (or a lock
//! over a shared one) is ever held across `.await` (Rule S2):
//!
//! - [`fetch_poll`] is async, network only, and reads no state: status gate,
//!   requests through the gateway, admission (§4.7.1) and body hashing.
//! - [`ingest_poll`] is a plain `fn` that never awaits: parse, normalize, derive
//!   identity and hashes, merge the cycle, observe in the `SeenIndex`, build the frame,
//!   evict, and commit cursors only when the whole cycle succeeded.
//!
//! Logs carry only the provider id, endpoint index, HTTP status, body length, the
//! first 12 hex characters of the body SHA-256, counters and reject reasons (§4.7.6).

use std::collections::BTreeMap;

use sentinel_core::news::{
    frame_order, NewsFrame, NewsItem, NewsItemId, Observation, PublishedBasis, MAX_FIGIS,
};
use sentinel_core::{EntityResolver, Figi, NewsChannel, ProviderId, ResolutionState};

use super::descriptor::{NewsSource, ParseContext, RawCandidate};
use super::error::{ItemReject, ItemRejectKind, NewsError};
use super::identity::{body_sha256, content_hash, item_id, ContentFields};
use super::state::NewsState;
use super::url::url_key;
use crate::http::HttpGateway;
use crate::official::clock::Clock;

/// Largest admitted body, after decompression.
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// One admitted body.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchedBody {
    /// Endpoint index in the descriptor.
    pub endpoint_index: u8,
    /// Lowercase hex SHA-256 of `body`.
    pub body_sha256: String,
    /// The body (never logged, never persisted).
    pub body: Vec<u8>,
}

impl std::fmt::Debug for FetchedBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchedBody")
            .field("endpoint_index", &self.endpoint_index)
            .field("len", &self.body.len())
            .field("sha256_12", &self.body_sha256.get(..12).unwrap_or(""))
            .finish()
    }
}

/// Result of the network half of one cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedPoll {
    /// Provider id (the descriptor's `'static` id).
    pub provider: &'static str,
    /// Clock read before the first request.
    pub attempted_at_ns: i64,
    /// Clock read once after the last body was admitted.
    pub received_ns: i64,
    /// One body per endpoint, in endpoint order, or the first error.
    pub outcome: Result<Vec<FetchedBody>, NewsError>,
}

/// Counters of one cycle (§4.9.4). For host health and logs; not published to the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewsPollStats {
    /// Bytes admitted.
    pub bytes: u64,
    /// Items read (at most 500 per response).
    pub items_seen: u32,
    /// Items skipped beyond 500 per response.
    pub items_truncated: u32,
    /// Candidates that passed normalization.
    pub accepted: u32,
    /// `New` observations.
    pub new: u32,
    /// `Revised` observations.
    pub revised: u32,
    /// `Unchanged` observations.
    pub unchanged: u32,
    /// `DuplicateOf` observations.
    pub duplicates: u32,
    /// `RevisionCapReached` observations.
    pub revision_cap: u32,
    /// 1 when every endpoint body equaled the last committed one (nothing parsed).
    pub unchanged_body: u32,
    /// Structured symbols dropped as unresolved or `Pending`.
    pub unresolved_symbols: u32,
    /// Rejected candidates by reason (including `DuplicateInResponse`).
    pub rejected: BTreeMap<ItemRejectKind, u32>,
}

impl NewsPollStats {
    fn reject(&mut self, reason: ItemReject, n: u32) {
        if n > 0 {
            *self.rejected.entry(reason).or_insert(0) += n;
        }
    }
}

fn now_ns(clock: &dyn Clock) -> i64 {
    i64::try_from(clock.now().as_nanosecond()).unwrap_or(i64::MAX)
}

fn sha12(sha: &str) -> &str {
    sha.get(..12).unwrap_or("")
}

/// Network half: status gate, gateway requests and admission. Reads no `NewsState`.
pub async fn fetch_poll(
    source: &dyn NewsSource,
    gateway: &HttpGateway,
    clock: &dyn Clock,
) -> FetchedPoll {
    let d = source.descriptor();
    let attempted_at_ns = now_ns(clock);
    let outcome = fetch_bodies(source, gateway).await;
    FetchedPoll {
        provider: d.id,
        attempted_at_ns,
        received_ns: now_ns(clock),
        outcome,
    }
}

async fn fetch_bodies(
    source: &dyn NewsSource,
    gateway: &HttpGateway,
) -> Result<Vec<FetchedBody>, NewsError> {
    let d = source.descriptor();
    // Step 1: the status gate. A blocked source builds no request at all.
    if let Some(blocked) = d.blocked_error() {
        tracing::debug!(provider = d.id, "news source blocked; no request");
        return Err(blocked);
    }
    let requests = source.requests()?;
    if requests.len() != d.endpoints.len() {
        return Err(NewsError::Config("request count"));
    }
    let mut bodies = Vec::with_capacity(requests.len());
    for (index, req) in requests.iter().enumerate() {
        let endpoint_index = u8::try_from(index).map_err(|_| NewsError::Endpoint(index))?;
        // §4.7.5: only descriptor endpoints are ever requested.
        if req.url.as_str() != d.endpoints[index] || !req.query.is_empty() {
            return Err(NewsError::Config("request url"));
        }
        let resp = match gateway.get(req).await {
            Ok(resp) => resp,
            Err(err) => {
                let mapped = NewsError::from_gateway(&err);
                tracing::warn!(
                    provider = d.id,
                    endpoint_index,
                    error = %mapped,
                    "news fetch failed"
                );
                return Err(mapped);
            }
        };
        if !(200..=299).contains(&resp.status) {
            tracing::warn!(
                provider = d.id,
                endpoint_index,
                status = resp.status,
                "news http status"
            );
            return Err(NewsError::Http {
                status: resp.status,
            });
        }
        if resp.body.len() > MAX_BODY_BYTES {
            tracing::warn!(
                provider = d.id,
                endpoint_index,
                body_len = resp.body.len(),
                "news body too large"
            );
            return Err(NewsError::TooLarge {
                len: resp.body.len(),
            });
        }
        let body_sha256 = body_sha256(&resp.body);
        tracing::info!(
            provider = d.id,
            endpoint_index,
            status = resp.status,
            body_len = resp.body.len(),
            body_sha256_12 = sha12(&body_sha256),
            "news body admitted"
        );
        bodies.push(FetchedBody {
            endpoint_index,
            body_sha256,
            body: resp.body,
        });
    }
    Ok(bodies)
}

/// Number of cursors of a source (one per endpoint, at least one).
fn cursor_count(source: &dyn NewsSource) -> u8 {
    u8::try_from(source.descriptor().endpoints.len().max(1)).unwrap_or(u8::MAX)
}

fn record_attempt(state: &mut NewsState, provider: &ProviderId, n: u8, at: i64, failed: bool) {
    for i in 0..n {
        let c = state.cursor_mut(provider, i);
        c.last_attempt_ns = Some(at);
        if failed {
            c.consecutive_failures = c.consecutive_failures.saturating_add(1);
        }
    }
}

/// One normalized candidate with its identity, ready for the batch merge.
struct Prepared {
    endpoint_index: u8,
    item: NewsItem,
}

/// Resolves structured vendor symbols (§4.6.4): only deterministic mappings are kept;
/// unresolved, `Pending` or `Rejected` symbols are dropped and counted. Raw vendor
/// symbols are never emitted.
fn resolve_symbols(
    provider: &ProviderId,
    symbols: &[String],
    resolver: &dyn EntityResolver,
    stats: &mut NewsPollStats,
) -> (Vec<Figi>, Vec<String>) {
    let mut by_figi: BTreeMap<Figi, String> = BTreeMap::new();
    for symbol in symbols {
        match resolver.resolve_vendor_ticker(provider, symbol) {
            Ok(Some(m)) if m.state == ResolutionState::DeterministicVerified => {
                by_figi.entry(m.figi).or_insert(m.vendor_symbol);
            }
            _ => stats.unresolved_symbols += 1,
        }
    }
    by_figi.into_iter().take(MAX_FIGIS).unzip()
}

fn prepare(
    source: &dyn NewsSource,
    provider: &ProviderId,
    endpoint_index: u8,
    c: RawCandidate,
    received_ns: i64,
    resolver: &dyn EntityResolver,
    stats: &mut NewsPollStats,
) -> Result<Option<Prepared>, NewsError> {
    let d = source.descriptor();
    let (figis, tickers) = resolve_symbols(provider, &c.symbols, resolver, stats);
    let (id, _) = item_id(
        d.id,
        d.guid_stable,
        c.native_key.as_deref(),
        &c.link.canonical,
    )?;
    let url_key = url_key(&c.link.canonical)?;
    let hash = content_hash(&ContentFields {
        headline: &c.headline,
        summary: c.summary.as_deref(),
        url: &c.link.display,
        published_ns: c.published_ns,
        basis: c.published_basis,
        category: d.category,
        region: d.region,
        lang: c.lang,
        severity_hint: c.severity_hint,
        figis: &figis,
        source: d.display_source,
    })?;
    let item = NewsItem {
        id,
        provider: provider.clone(),
        source: d.display_source.to_owned(),
        source_class: d.source_class,
        headline: c.headline,
        summary: c.summary,
        url: c.link.display,
        published_ns: c.published_ns,
        published_basis: c.published_basis,
        received_ns,
        category: d.category,
        region: d.region,
        sector: None,
        lang: c.lang,
        severity_hint: c.severity_hint,
        figis,
        tickers,
        version: 1,
        content_hash: hash,
        url_key,
        attribution: d.attribution.map(str::to_owned),
        export_class: d.export_class,
    };
    if item.validate().is_err() {
        // A normalized candidate that still fails validation is dropped, never emitted.
        stats.reject(ItemReject::Invalid, 1);
        return Ok(None);
    }
    Ok(Some(Prepared {
        endpoint_index,
        item,
    }))
}

/// §4.4.3 rule 4: one candidate per `id` (highest `endpoint_index`, then the
/// bytewise-smallest `content_hash`); the others count as `DuplicateInResponse`. The
/// kept candidates are returned in `(published_ns, id)` ascending order, so the outcome
/// does not depend on the order of candidates inside a response.
pub fn merge_cycle(candidates: Vec<(u8, NewsItem)>) -> (Vec<NewsItem>, u32) {
    let mut kept: BTreeMap<NewsItemId, (u8, NewsItem)> = BTreeMap::new();
    let mut duplicates = 0u32;
    for (endpoint, item) in candidates {
        match kept.get(&item.id) {
            None => {
                kept.insert(item.id.clone(), (endpoint, item));
            }
            Some((kept_endpoint, kept_item)) => {
                duplicates += 1;
                let better = endpoint > *kept_endpoint
                    || (endpoint == *kept_endpoint
                        && item.content_hash.as_str() < kept_item.content_hash.as_str());
                if better {
                    kept.insert(item.id.clone(), (endpoint, item));
                }
            }
        }
    }
    let mut out: Vec<NewsItem> = kept.into_values().map(|(_, item)| item).collect();
    out.sort_by(|a, b| {
        a.published_ns
            .cmp(&b.published_ns)
            .then_with(|| a.id.cmp(&b.id))
    });
    (out, duplicates)
}

/// Sync half: applies one fetched cycle to the state. Never awaits, performs no I/O.
pub fn ingest_poll(
    source: &dyn NewsSource,
    fetched: FetchedPoll,
    resolver: &dyn EntityResolver,
    state: &mut NewsState,
) -> Result<(NewsFrame, NewsPollStats), NewsError> {
    let d = source.descriptor();
    if fetched.provider != d.id {
        return Err(NewsError::Config("provider mismatch"));
    }
    let provider = d.provider_id()?;
    let channel = NewsChannel::new(d.channel).map_err(|_| NewsError::Config("channel"))?;
    let n = cursor_count(source);
    // §4.11: cold start iff no successful cursor and no seen entry for the provider.
    let cold_start = !state.has_success(&provider) && !state.seen.has_provider(&provider);

    let bodies = match fetched.outcome {
        Err(err) => {
            // Step 3 (Blocked: attempt only) and step 4 (failure counted).
            record_attempt(
                state,
                &provider,
                n,
                fetched.attempted_at_ns,
                !err.is_blocked(),
            );
            return Err(err);
        }
        Ok(bodies) => bodies,
    };
    let fail = |state: &mut NewsState, err: NewsError| {
        record_attempt(state, &provider, n, fetched.attempted_at_ns, true);
        tracing::warn!(provider = d.id, error = %err, "news ingest failed");
        Err(err)
    };
    let in_order = bodies.len() == d.endpoints.len()
        && bodies
            .iter()
            .enumerate()
            .all(|(i, b)| usize::from(b.endpoint_index) == i);
    if !in_order {
        return fail(state, NewsError::Config("endpoint bodies"));
    }
    // `FetchedPoll` and `FetchedBody` are public: admission (§4.7.1) and the body hash
    // are re-checked here, so a hand-built poll cannot skip the size cap or spoof the
    // unchanged-body short-circuit.
    if let Some(big) = bodies.iter().find(|b| b.body.len() > MAX_BODY_BYTES) {
        let len = big.body.len();
        return fail(state, NewsError::TooLarge { len });
    }
    if bodies.iter().any(|b| body_sha256(&b.body) != b.body_sha256) {
        return fail(state, NewsError::Config("body sha256"));
    }

    let mut stats = NewsPollStats {
        bytes: bodies.iter().map(|b| b.body.len() as u64).sum(),
        ..NewsPollStats::default()
    };
    let received_ns = fetched.received_ns;
    let commit = |state: &mut NewsState| {
        for b in &bodies {
            let c = state.cursor_mut(&provider, b.endpoint_index);
            c.last_attempt_ns = Some(fetched.attempted_at_ns);
            c.last_success_ns = Some(received_ns);
            c.consecutive_failures = 0;
            c.last_body_sha256 = Some(b.body_sha256.clone());
        }
    };

    // Step 5: every body equals its last committed body → no parse, empty frame.
    let all_unchanged = !bodies.is_empty()
        && bodies.iter().all(|b| {
            state
                .cursor(&provider, b.endpoint_index)
                .and_then(|c| c.last_body_sha256.as_deref())
                == Some(b.body_sha256.as_str())
        });
    if all_unchanged {
        stats.unchanged_body = 1;
        // The items of an unchanged feed are still present: refresh the entries seen by
        // the last successful cycle so the window never evicts them (§4.4.3 rule 5).
        if let Some(prev) = state
            .cursors
            .iter()
            .filter(|c| c.provider == provider)
            .filter_map(|c| c.last_success_ns)
            .max()
        {
            state.seen.refresh_provider(&provider, prev, received_ns);
        }
        state.seen.evict(received_ns);
        commit(state);
        tracing::info!(provider = d.id, unchanged_body = 1, "news poll unchanged");
        let frame = NewsFrame {
            provider,
            channel,
            polled_at_ns: received_ns,
            cold_start,
            items: Vec::new(),
        };
        return Ok((frame, stats));
    }

    // Step 6: parse every endpoint (all of them, for the cross-endpoint merge).
    let mut prepared: Vec<(u8, NewsItem)> = Vec::new();
    for b in &bodies {
        let ctx = ParseContext::new(received_ns);
        let candidates = match source.parse(usize::from(b.endpoint_index), &b.body, &ctx) {
            Ok(c) => c,
            Err(err) => return fail(state, err),
        };
        let counters = ctx.counters();
        stats.items_seen += counters.items_seen;
        stats.items_truncated += counters.items_truncated;
        for (reason, count) in counters.rejected {
            stats.reject(reason, count);
        }
        for c in candidates {
            match prepare(
                source,
                &provider,
                b.endpoint_index,
                c,
                received_ns,
                resolver,
                &mut stats,
            ) {
                Ok(Some(p)) => {
                    stats.accepted += 1;
                    prepared.push((p.endpoint_index, p.item));
                }
                Ok(None) => {}
                Err(err) => return fail(state, err),
            }
        }
    }

    // Step 7: merge the cycle and observe.
    let (kept, dup_in_response) = merge_cycle(prepared);
    stats.reject(ItemReject::DuplicateInResponse, dup_in_response);
    let mut items = Vec::new();
    for mut item in kept {
        match state.seen.observe(
            &item.id,
            &provider,
            &item.url_key,
            &item.content_hash,
            received_ns,
        ) {
            Observation::New => {
                stats.new += 1;
                items.push(item);
            }
            Observation::Revised {
                version,
                first_received_ns,
            } => {
                stats.revised += 1;
                item.version = version;
                if item.published_basis == PublishedBasis::Capture {
                    // §4.5.2: hashed with the `capture` literal, emitted at first receipt.
                    item.published_ns = first_received_ns;
                }
                items.push(item);
            }
            Observation::Unchanged => stats.unchanged += 1,
            Observation::DuplicateOf(_) => stats.duplicates += 1,
            Observation::RevisionCapReached => stats.revision_cap += 1,
        }
    }

    // Step 8: frame, then eviction.
    items.sort_by(frame_order);
    state.seen.evict(received_ns);
    // Step 9: commit cursors only now that the whole cycle succeeded.
    commit(state);
    tracing::info!(
        provider = d.id,
        bytes = stats.bytes,
        items_seen = stats.items_seen,
        items_truncated = stats.items_truncated,
        accepted = stats.accepted,
        new = stats.new,
        revised = stats.revised,
        unchanged = stats.unchanged,
        duplicates = stats.duplicates,
        revision_cap = stats.revision_cap,
        rejected = ?stats
            .rejected
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        "news poll ingested"
    );
    let frame = NewsFrame {
        provider,
        channel,
        polled_at_ns: received_ns,
        cold_start,
        items,
    };
    Ok((frame, stats))
}
