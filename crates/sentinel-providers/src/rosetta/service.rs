//! Orchestrating Rosetta resolution service (`RosettaService<S>`, SPEC-0025 §4.3.5).
//!
//! Coordinates local `SharedRosettaIndex`, `RosettaStore` persistence, single-flight
//! OpenFIGI mapping, bounded background enrichment (GLEIF L1/L2, optional `OpenDataSource`,
//! opt-in BYOK OpenSanctions) and non-demoting TTL revalidation.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use sentinel_core::rosetta::{
    coalesce_listing_observations, composite_for_exch_code, composite_for_mic,
    normalize_alias_symbol, AliasNamespace, AliasObservation, EntityKey, EntityProfile,
    ExchangeToken, Generation, GleifParentLinks, IdentifierKind, IdentityFuture, IdentityLookup,
    IdentityResolution, IdentityResolutionPort, InstrumentRecord, ListingObservation, LookupHint,
    NegativeReason, ResolutionEvidence, ResolutionObservation, RevalidationSubject, RosettaIndex,
    RosettaStore, RosettaWriteBatch, SharedRosettaIndex, SymbolClass, UnavailableReason,
};
use sentinel_core::{
    AssetClass, Cnpj, CvmCode, Figi, Isin, Lei, OpenDataId, ProviderId, ResolutionState, SecCik,
};

use crate::error::ProviderError;
use crate::http::{HttpGateway, SecretString};
use crate::official::clock::Clock;
use crate::rosetta::error::RosettaError;
use crate::rosetta::gleif::GleifClient;
use crate::rosetta::opendata::OpenDataSource;
use crate::rosetta::openfigi::{
    record_unscoped_group, OpenFigiCandidateGroup, OpenFigiClient, OpenFigiConfig, OpenFigiJob,
    OpenFigiJobOutcome,
};
use crate::rosetta::opensanctions::{OpenSanctionsClient, ScreenResult};
use crate::rosetta::single_flight::RosettaSingleFlight;
use crate::rosetta::vendor_rules::apply_vendor_rule;

const NEGATIVE_CACHE_TTL_SECS: i64 = 24 * 3_600;

/// Configuration for [`RosettaService`] (§4.3.5).
#[derive(Clone)]
pub struct RosettaConfig {
    pub openfigi_key: Option<SecretString>,
    pub opensanctions_key: Option<SecretString>,
    pub sanctions_enabled: bool,
    pub ticker_revalidate_after: SignedDuration,
    pub identifier_revalidate_after: SignedDuration,
    pub entity_revalidate_after: SignedDuration,
    pub screening_revalidate_after: SignedDuration,
    pub enrichment_queue_capacity: usize,
}

impl Default for RosettaConfig {
    fn default() -> Self {
        Self {
            openfigi_key: None,
            opensanctions_key: None,
            sanctions_enabled: false,
            ticker_revalidate_after: SignedDuration::from_hours(7 * 24),
            identifier_revalidate_after: SignedDuration::from_hours(90 * 24),
            entity_revalidate_after: SignedDuration::from_hours(30 * 24),
            screening_revalidate_after: SignedDuration::from_hours(24),
            enrichment_queue_capacity: 4_096,
        }
    }
}

impl std::fmt::Debug for RosettaConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RosettaConfig")
            .field("has_openfigi_key", &self.openfigi_key.is_some())
            .field("has_opensanctions_key", &self.opensanctions_key.is_some())
            .field("sanctions_enabled", &self.sanctions_enabled)
            .field("enrichment_queue_capacity", &self.enrichment_queue_capacity)
            .finish_non_exhaustive()
    }
}

/// Injected outbound gateways for the three network Rosetta providers (§4.3.5).
/// OpenData.org is bulk-only and has no gateway.
#[derive(Clone, Debug)]
pub struct RosettaGateways {
    pub openfigi: HttpGateway,
    pub gleif: HttpGateway,
    pub opensanctions: HttpGateway,
}

/// External entity identifiers passed from connectors (e.g. SEC EDGAR, CVM) to
/// [`RosettaService::link_entity_identifiers`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityIdentifiers {
    pub lei: Option<Lei>,
    pub open_data_id: Option<OpenDataId>,
    pub cnpj: Option<Cnpj>,
    pub cvm_code: Option<CvmCode>,
    pub sec_cik: Option<SecCik>,
    pub legal_name: Option<String>,
    pub jurisdiction: Option<String>,
}

/// Summary returned by [`RosettaService::maintenance_tick`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaintenanceReport {
    pub enriched: u32,
    pub revalidated: u32,
    pub screened: u32,
    pub queue_remaining: usize,
    pub dropped_total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FlightKey {
    symbol: String,
    hint: LookupHint,
    asset_class: Option<AssetClass>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EnrichmentTask {
    canonical_figi: Figi,
    isin: Option<Isin>,
    lei: Option<Lei>,
}

/// Bounded drop-oldest enrichment queue (§5 RAM budget: default 4,096 entries).
struct EnrichmentQueue {
    cap: usize,
    queue: Mutex<VecDeque<EnrichmentTask>>,
    dropped: AtomicU64,
}

impl EnrichmentQueue {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            queue: Mutex::new(VecDeque::new()),
            dropped: AtomicU64::new(0),
        }
    }

    fn push(&self, task: EnrichmentTask) {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if q.len() >= self.cap {
            let _ = q.pop_front();
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        q.push_back(task);
    }

    fn pop(&self) -> Option<EnrichmentTask> {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
    }

    fn len(&self) -> usize {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn dropped_total(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Host-side Entity Resolution Service (§4.3.5).
pub struct RosettaService<S: RosettaStore> {
    store: S,
    index: Arc<SharedRosettaIndex>,
    openfigi: OpenFigiClient,
    gleif: GleifClient,
    opensanctions: OpenSanctionsClient,
    opendata: Option<Arc<dyn OpenDataSource>>,
    cfg: RosettaConfig,
    clock: Arc<dyn Clock>,
    flights: RosettaSingleFlight<FlightKey, IdentityResolution>,
    enrichment: EnrichmentQueue,
}

impl<S: RosettaStore> RosettaService<S> {
    /// Opens the service by loading the current Entity Master snapshot from `store`.
    pub async fn open(
        store: S,
        gateways: RosettaGateways,
        opendata: Option<Arc<dyn OpenDataSource>>,
        cfg: RosettaConfig,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, RosettaError> {
        let snap = store
            .snapshot()
            .await
            .map_err(|_| RosettaError::Store("snapshot load failed".into()))?;
        let gen = snap.generation;
        let index = Arc::new(SharedRosettaIndex::new(RosettaIndex::from_snapshot(snap)?));
        let openfigi = OpenFigiClient::new(
            gateways.openfigi,
            OpenFigiConfig {
                api_key: cfg.openfigi_key.clone(),
            },
        );
        let gleif = GleifClient::new(gateways.gleif);
        let opensanctions =
            OpenSanctionsClient::new(gateways.opensanctions, cfg.opensanctions_key.clone());
        let enrichment = EnrichmentQueue::new(cfg.enrichment_queue_capacity);
        tracing::info!(
            provider = "rosetta",
            generation = gen.0,
            "rosetta service opened"
        );
        Ok(Self {
            store,
            index,
            openfigi,
            gleif,
            opensanctions,
            opendata,
            cfg,
            clock,
            flights: RosettaSingleFlight::default(),
            enrichment,
        })
    }

    /// Shared read-only index handle suitable for passing as `&dyn EntityResolver`.
    #[must_use]
    pub fn index(&self) -> Arc<SharedRosettaIndex> {
        Arc::clone(&self.index)
    }

    /// Total enrichment tasks evicted because the bounded queue reached capacity.
    #[must_use]
    pub fn enrichment_dropped_total(&self) -> u64 {
        self.enrichment.dropped_total()
    }

    /// Current length of the background enrichment queue.
    #[must_use]
    pub fn enrichment_queue_len(&self) -> usize {
        self.enrichment.len()
    }

    /// Resolves a single lookup: local index -> negative cache -> single-flight OpenFIGI ->
    /// persist -> enqueue background enrichment (never runs GLEIF/OpenData/OpenSanctions inline).
    pub async fn resolve(&self, lookup: &IdentityLookup) -> IdentityResolution {
        if lookup.has_unknown_exchange() {
            return IdentityResolution::NotFound;
        }

        // 1. Local Entity Master check
        let local = self.index.load().resolve(lookup);
        match &local {
            IdentityResolution::Resolved(r) if r.evidence != ResolutionEvidence::CanonicalInput => {
                return local;
            }
            IdentityResolution::Ambiguous { .. } => return local,
            _ => {}
        }

        // 2. Negative cache check (24 h TTL)
        let now = self.clock.now();
        let not_before = now
            .checked_sub(SignedDuration::from_secs(NEGATIVE_CACHE_TTL_SECS))
            .unwrap_or(Timestamp::UNIX_EPOCH);
        if let Some(neg_ns) = negative_cache_namespace(lookup) {
            if let Ok(Some(_)) = self
                .store
                .negative(&neg_ns, &lookup.symbol, not_before)
                .await
            {
                tracing::debug!(
                    provider = "rosetta",
                    status = "negative_cache_hit",
                    "rosetta lookup answered by negative cache"
                );
                return if lookup.classify_symbol() == SymbolClass::Figi {
                    local
                } else {
                    IdentityResolution::NotFound
                };
            }
        }

        // 3. Single-flight remote OpenFIGI lookup
        let key = FlightKey {
            symbol: lookup.symbol.clone(),
            hint: lookup.namespace_hint.clone(),
            asset_class: lookup.asset_class,
        };
        let remote = self
            .flights
            .run(key, || self.resolve_remote_uncached(lookup))
            .await;

        match remote {
            IdentityResolution::NotFound | IdentityResolution::Unavailable { .. }
                if lookup.classify_symbol() == SymbolClass::Figi =>
            {
                local
            }
            other => other,
        }
    }

    async fn resolve_remote_uncached(&self, lookup: &IdentityLookup) -> IdentityResolution {
        // Re-check local index in case an earlier flight just populated it.
        let local = self.index.load().resolve(lookup);
        match &local {
            IdentityResolution::Resolved(r) if r.evidence != ResolutionEvidence::CanonicalInput => {
                return local;
            }
            IdentityResolution::Ambiguous { .. } => return local,
            _ => {}
        }

        let Some(job) = OpenFigiJob::from_lookup(lookup) else {
            return IdentityResolution::NotFound;
        };

        let outcomes = match self.openfigi.map_batch(&[job]).await {
            Ok(o) => o,
            Err(RosettaError::Provider(ProviderError::Throttled { .. })) => {
                return IdentityResolution::Unavailable {
                    reason: UnavailableReason::RateLimited,
                };
            }
            Err(RosettaError::OpenFigiShape { .. }) => {
                // Length mismatch: persist NOTHING (§4.3.2).
                tracing::warn!(
                    provider = "openfigi",
                    endpoint = "/v3/mapping",
                    status = "shape_mismatch",
                    "openfigi batch rejected without persisting"
                );
                return IdentityResolution::Unavailable {
                    reason: UnavailableReason::Upstream,
                };
            }
            Err(_) => {
                return IdentityResolution::Unavailable {
                    reason: UnavailableReason::Upstream,
                };
            }
        };

        let Some(outcome) = outcomes.into_iter().next() else {
            return IdentityResolution::Unavailable {
                reason: UnavailableReason::Upstream,
            };
        };

        let now = self.clock.now();
        let res = self.persist_openfigi_outcome(lookup, outcome, now).await;
        if let IdentityResolution::Resolved(ref id) = res {
            let isin = (lookup.classify_symbol() == SymbolClass::Isin)
                .then(|| Isin::parse(&lookup.symbol).ok())
                .flatten();
            self.enrichment.push(EnrichmentTask {
                canonical_figi: id.family.canonical.clone(),
                isin,
                lei: id.issuer_lei.clone(),
            });
        }
        res
    }

    async fn persist_openfigi_outcome(
        &self,
        lookup: &IdentityLookup,
        outcome: OpenFigiJobOutcome,
        now: Timestamp,
    ) -> IdentityResolution {
        let Ok(openfigi_src) = ProviderId::new("openfigi") else {
            return IdentityResolution::Unavailable {
                reason: UnavailableReason::Upstream,
            };
        };

        match outcome {
            OpenFigiJobOutcome::UpstreamError => IdentityResolution::Unavailable {
                reason: UnavailableReason::Upstream,
            },
            OpenFigiJobOutcome::NotFound => {
                if let Some(neg_ns) = negative_cache_namespace(lookup) {
                    let batch = self.index.load().plan_upsert(
                        ResolutionObservation::Negative {
                            namespace: neg_ns,
                            symbol: lookup.symbol.clone(),
                            reason: NegativeReason::NotFound,
                        },
                        now,
                    );
                    let _ = self.apply_and_sync(batch).await;
                }
                IdentityResolution::NotFound
            }
            OpenFigiJobOutcome::Matched(mut groups) => {
                // Filter by requested asset class when present (§4.1.3).
                if let Some(want) = lookup.asset_class {
                    groups.retain(|g| g.asset_class == Some(want));
                }
                if groups.is_empty() {
                    return IdentityResolution::NotFound;
                }

                let class = lookup.classify_symbol();
                let mut all_ops = Vec::new();
                let idx = self.index.load();

                if matches!(
                    class,
                    SymbolClass::Isin | SymbolClass::Cusip | SymbolClass::Sedol
                ) {
                    // Group by composite scope (§4.1.3, §4.1.5, §4.3.2):
                    // each composite scope with exactly 1 canonical FIGI yields ExactIdentifier.
                    let mut by_scope: BTreeMap<
                        sentinel_core::rosetta::FigiExchCode,
                        Vec<&OpenFigiCandidateGroup>,
                    > = BTreeMap::new();
                    for g in &groups {
                        if let Some(ref scope) = g.composite_scope {
                            by_scope.entry(scope.clone()).or_default().push(g);
                        } else {
                            record_unscoped_group();
                        }
                    }

                    let id_type = match class {
                        SymbolClass::Isin => IdentifierKind::Isin,
                        SymbolClass::Cusip => IdentifierKind::Cusip,
                        SymbolClass::Sedol => IdentifierKind::Sedol,
                        _ => unreachable!(),
                    };

                    for (scope, scope_groups) in by_scope {
                        let ns = match class {
                            SymbolClass::Isin => AliasNamespace::Isin(scope),
                            SymbolClass::Cusip => AliasNamespace::Cusip(scope),
                            SymbolClass::Sedol => AliasNamespace::Sedol(scope),
                            _ => unreachable!(),
                        };
                        let unique = scope_groups.len() == 1;
                        let n = u16::try_from(scope_groups.len()).unwrap_or(u16::MAX);
                        for g in scope_groups {
                            let ev = if unique {
                                ResolutionEvidence::ExactIdentifier { id_type }
                            } else {
                                ResolutionEvidence::AmbiguousCandidates { n }
                            };
                            let conf = (!unique).then(|| 1.0_f32 / f32::from(n));
                            let mut aliases = vec![AliasObservation {
                                namespace: ns.clone(),
                                symbol: lookup.symbol.clone(),
                                canonical_figi: g.canonical_figi.clone(),
                                valid_from: now,
                                valid_to: None,
                                evidence: ev,
                                confidence: conf,
                                source: openfigi_src.clone(),
                            }];
                            push_exchange_figi_aliases(g, now, &openfigi_src, &mut aliases);
                            let inst = build_instrument_record(
                                g,
                                class,
                                &lookup.symbol,
                                if unique {
                                    ResolutionState::DeterministicVerified
                                } else {
                                    ResolutionState::Pending
                                },
                                openfigi_src.clone(),
                                now,
                            );
                            let planned = idx.plan_upsert(
                                ResolutionObservation::InstrumentAndAliases {
                                    instrument: Some(inst),
                                    aliases,
                                },
                                now,
                            );
                            all_ops.extend(planned.0);
                        }
                    }
                } else {
                    let unique = groups.len() == 1;
                    let n = u16::try_from(groups.len()).unwrap_or(u16::MAX);
                    let target_namespaces = target_namespaces_for_lookup(lookup);

                    for g in &groups {
                        let ev = if !unique {
                            ResolutionEvidence::AmbiguousCandidates { n }
                        } else if class == SymbolClass::Figi {
                            ResolutionEvidence::ExactIdentifier {
                                id_type: IdentifierKind::Figi,
                            }
                        } else {
                            match &lookup.namespace_hint {
                                LookupHint::Vendor(p) => ResolutionEvidence::VendorRule {
                                    provider: p.clone(),
                                },
                                LookupHint::User { exchange: Some(_) } => {
                                    ResolutionEvidence::TickerExchangeUnique
                                }
                                LookupHint::User { exchange: None } => {
                                    ResolutionEvidence::TickerGlobalUnique
                                }
                            }
                        };
                        let conf = (!unique).then(|| 1.0_f32 / f32::from(n));
                        let mut aliases = Vec::new();
                        for ns in &target_namespaces {
                            aliases.push(AliasObservation {
                                namespace: ns.clone(),
                                symbol: lookup.symbol.clone(),
                                canonical_figi: g.canonical_figi.clone(),
                                valid_from: now,
                                valid_to: None,
                                evidence: ev.clone(),
                                confidence: conf,
                                source: openfigi_src.clone(),
                            });
                        }
                        if unique && target_namespaces.is_empty() {
                            if let Some(ref scope) = g.composite_scope {
                                aliases.push(AliasObservation {
                                    namespace: AliasNamespace::FigiExchCode(scope.clone()),
                                    symbol: lookup.symbol.clone(),
                                    canonical_figi: g.canonical_figi.clone(),
                                    valid_from: now,
                                    valid_to: None,
                                    evidence: ev.clone(),
                                    confidence: None,
                                    source: openfigi_src.clone(),
                                });
                            }
                        }
                        push_exchange_figi_aliases(g, now, &openfigi_src, &mut aliases);
                        let inst = build_instrument_record(
                            g,
                            class,
                            &lookup.symbol,
                            if unique {
                                ResolutionState::DeterministicVerified
                            } else {
                                ResolutionState::Pending
                            },
                            openfigi_src.clone(),
                            now,
                        );
                        let planned = idx.plan_upsert(
                            ResolutionObservation::InstrumentAndAliases {
                                instrument: Some(inst),
                                aliases,
                            },
                            now,
                        );
                        all_ops.extend(planned.0);
                    }
                }

                if !all_ops.is_empty()
                    && self
                        .apply_and_sync(RosettaWriteBatch(all_ops))
                        .await
                        .is_err()
                {
                    return IdentityResolution::Unavailable {
                        reason: UnavailableReason::Upstream,
                    };
                }

                // Resolve from the freshly updated index at `now` so all §4.1.5 scoping rules apply!
                let refreshed_lookup = IdentityLookup {
                    as_of: lookup.as_of.max(now),
                    ..lookup.clone()
                };
                self.index.load().resolve(&refreshed_lookup)
            }
        }
    }

    /// Batched vendor symbol resolution (Rule D1, <= 100 keyed / <= 10 keyless jobs per POST).
    pub async fn resolve_vendor_batch(
        &self,
        provider: &ProviderId,
        symbols: &[String],
    ) -> Vec<IdentityResolution> {
        let now = self.clock.now();
        let mut results = vec![IdentityResolution::NotFound; symbols.len()];

        // 1. Check local index and apply vendor rules for misses
        // Map unique (ticker, exchange) -> list of (result_idx, raw_normalized_vendor_symbol)
        struct PendingItem {
            ticker: String,
            exchange: ExchangeToken,
            vendor_sym: String,
            indices: Vec<usize>,
        }
        let mut pending: Vec<PendingItem> = Vec::new();
        let mut dedup: HashMap<(String, ExchangeToken, String), usize> = HashMap::new();

        let idx = self.index.load();
        for (i, raw) in symbols.iter().enumerate() {
            let Ok(norm_vendor) = normalize_alias_symbol(raw) else {
                continue;
            };
            let q = IdentityLookup {
                symbol: norm_vendor.clone(),
                namespace_hint: LookupHint::Vendor(provider.clone()),
                asset_class: None,
                as_of: now,
            };
            let local = idx.resolve(&q);
            if matches!(
                local,
                IdentityResolution::Resolved(_) | IdentityResolution::Ambiguous { .. }
            ) {
                results[i] = local;
                continue;
            }
            let Some((ticker, exchange)) = apply_vendor_rule(provider, raw) else {
                results[i] = IdentityResolution::NotFound;
                continue;
            };
            // Check if the exchange-level alias is already in the local index (e.g., eodhd:PETR4.SA
            // hitting an already-known BVMF:PETR4!).
            let exch_q = IdentityLookup {
                symbol: ticker.clone(),
                namespace_hint: LookupHint::User {
                    exchange: Some(exchange.clone()),
                },
                asset_class: None,
                as_of: now,
            };
            if let IdentityResolution::Resolved(resolved) = idx.resolve(&exch_q) {
                // Persist vendor alias linking raw vendor symbol to the known canonical FIGI
                if let Ok(src) = ProviderId::new("openfigi") {
                    let planned = idx.plan_upsert(
                        ResolutionObservation::InstrumentAndAliases {
                            instrument: None,
                            aliases: vec![AliasObservation {
                                namespace: AliasNamespace::Vendor(provider.clone()),
                                symbol: norm_vendor.clone(),
                                canonical_figi: resolved.family.canonical.clone(),
                                valid_from: now,
                                valid_to: None,
                                evidence: ResolutionEvidence::VendorRule {
                                    provider: provider.clone(),
                                },
                                confidence: None,
                                source: src,
                            }],
                        },
                        now,
                    );
                    let _ = self.apply_and_sync(planned).await;
                }
                results[i] = IdentityResolution::Resolved(resolved);
                continue;
            }

            let key = (ticker.clone(), exchange.clone(), norm_vendor.clone());
            if let Some(&pos) = dedup.get(&key) {
                pending[pos].indices.push(i);
            } else {
                let pos = pending.len();
                dedup.insert(key, pos);
                pending.push(PendingItem {
                    ticker,
                    exchange,
                    vendor_sym: norm_vendor,
                    indices: vec![i],
                });
            }
        }
        drop(idx);

        if pending.is_empty() {
            return results;
        }

        // 2. Dispatch in OpenFIGI-sized batches (100 keyed / 10 keyless)
        let chunk_size = self.openfigi.max_jobs_per_request();
        let Ok(openfigi_src) = ProviderId::new("openfigi") else {
            return results;
        };

        for chunk in pending.chunks(chunk_size) {
            let jobs: Vec<OpenFigiJob> = chunk
                .iter()
                .filter_map(|p| OpenFigiJob::for_ticker(p.ticker.clone(), &p.exchange))
                .collect();
            if jobs.len() != chunk.len() {
                continue;
            }
            let outcomes = match self.openfigi.map_batch(&jobs).await {
                Ok(o) => o,
                Err(RosettaError::Provider(ProviderError::Throttled { .. })) => {
                    for p in chunk {
                        for &idx_pos in &p.indices {
                            results[idx_pos] = IdentityResolution::Unavailable {
                                reason: UnavailableReason::RateLimited,
                            };
                        }
                    }
                    continue;
                }
                Err(_) => {
                    for p in chunk {
                        for &idx_pos in &p.indices {
                            results[idx_pos] = IdentityResolution::Unavailable {
                                reason: UnavailableReason::Upstream,
                            };
                        }
                    }
                    continue;
                }
            };

            let mut batch_ops = Vec::new();
            let cur_idx = self.index.load();

            for (item, outcome) in chunk.iter().zip(outcomes) {
                match outcome {
                    OpenFigiJobOutcome::UpstreamError => {
                        for &pos in &item.indices {
                            results[pos] = IdentityResolution::Unavailable {
                                reason: UnavailableReason::Upstream,
                            };
                        }
                    }
                    OpenFigiJobOutcome::NotFound => {
                        let neg = cur_idx.plan_upsert(
                            ResolutionObservation::Negative {
                                namespace: AliasNamespace::Vendor(provider.clone()),
                                symbol: item.vendor_sym.clone(),
                                reason: NegativeReason::NotFound,
                            },
                            now,
                        );
                        batch_ops.extend(neg.0);
                    }
                    OpenFigiJobOutcome::Matched(groups) => {
                        let unique = groups.len() == 1;
                        let n = u16::try_from(groups.len()).unwrap_or(u16::MAX);
                        let exch_ns = match &item.exchange {
                            ExchangeToken::Mic(m) => {
                                Some(AliasNamespace::ExchangeTicker(m.clone()))
                            }
                            ExchangeToken::FigiExch(c) => {
                                Some(AliasNamespace::FigiExchCode(c.clone()))
                            }
                            ExchangeToken::Unknown => None,
                        };
                        for g in &groups {
                            let ev = if unique {
                                ResolutionEvidence::VendorRule {
                                    provider: provider.clone(),
                                }
                            } else {
                                ResolutionEvidence::AmbiguousCandidates { n }
                            };
                            let conf = (!unique).then(|| 1.0_f32 / f32::from(n));
                            let mut aliases = vec![AliasObservation {
                                namespace: AliasNamespace::Vendor(provider.clone()),
                                symbol: item.vendor_sym.clone(),
                                canonical_figi: g.canonical_figi.clone(),
                                valid_from: now,
                                valid_to: None,
                                evidence: ev.clone(),
                                confidence: conf,
                                source: openfigi_src.clone(),
                            }];
                            if let Some(ref ens) = exch_ns {
                                aliases.push(AliasObservation {
                                    namespace: ens.clone(),
                                    symbol: item.ticker.clone(),
                                    canonical_figi: g.canonical_figi.clone(),
                                    valid_from: now,
                                    valid_to: None,
                                    evidence: if unique {
                                        ResolutionEvidence::TickerExchangeUnique
                                    } else {
                                        ResolutionEvidence::AmbiguousCandidates { n }
                                    },
                                    confidence: conf,
                                    source: openfigi_src.clone(),
                                });
                            }
                            push_exchange_figi_aliases(g, now, &openfigi_src, &mut aliases);
                            let inst = build_instrument_record(
                                g,
                                SymbolClass::Ticker,
                                &item.ticker,
                                if unique {
                                    ResolutionState::DeterministicVerified
                                } else {
                                    ResolutionState::Pending
                                },
                                openfigi_src.clone(),
                                now,
                            );
                            let planned = cur_idx.plan_upsert(
                                ResolutionObservation::InstrumentAndAliases {
                                    instrument: Some(inst),
                                    aliases,
                                },
                                now,
                            );
                            batch_ops.extend(planned.0);
                            if unique {
                                self.enrichment.push(EnrichmentTask {
                                    canonical_figi: g.canonical_figi.clone(),
                                    isin: None,
                                    lei: None,
                                });
                            }
                        }
                    }
                }
            }
            drop(cur_idx);

            if !batch_ops.is_empty() {
                let _ = self.apply_and_sync(RosettaWriteBatch(batch_ops)).await;
            }
            let updated = self.index.load();
            for item in chunk {
                let q = IdentityLookup {
                    symbol: item.vendor_sym.clone(),
                    namespace_hint: LookupHint::Vendor(provider.clone()),
                    asset_class: None,
                    as_of: now,
                };
                let resolved = updated.resolve(&q);
                for &pos in &item.indices {
                    if matches!(results[pos], IdentityResolution::NotFound) {
                        results[pos] = resolved.clone();
                    }
                }
            }
        }

        results
    }

    /// Links external issuer identifiers (CNPJ/CVM/SEC CIK from SPEC-0010 connectors).
    ///
    /// - SEC CIK NEVER calls GLEIF `registeredAs` (§4.3.3); it attaches only when paired
    ///   with an already-verified LEI or OpenDataId.
    /// - CNPJ without LEI calls GLEIF `lookup_by_cnpj` (`BR` + `RECEITA_FEDERAL_RA_CODE`).
    pub async fn link_entity_identifiers(
        &self,
        ids: EntityIdentifiers,
    ) -> Result<(), RosettaError> {
        let now = self.clock.now();
        let mut lei = ids.lei;
        let mut legal_name = ids.legal_name;
        let mut jurisdiction = ids.jurisdiction;
        let mut reg_status = None;

        if lei.is_none() && ids.open_data_id.is_none() {
            if let Some(ref cnpj) = ids.cnpj {
                if let Some(rec) = self.gleif.lookup_by_cnpj(cnpj).await? {
                    lei = Some(rec.lei);
                    if legal_name.is_none() {
                        legal_name = Some(rec.legal_name);
                    }
                    if jurisdiction.is_none() {
                        jurisdiction = rec.jurisdiction;
                    }
                    reg_status = Some(rec.registration_status);
                }
            }
        }

        if lei.is_none() && ids.open_data_id.is_none() {
            return Ok(());
        }

        let idx = self.index.load();
        let existing = lei
            .as_ref()
            .and_then(|l| idx.entity_profile_at(l, now))
            .cloned();
        let entity_key = existing.as_ref().map_or_else(
            || {
                if let Some(ref l) = lei {
                    EntityKey::from_canonical_id("lei", l.as_str())
                } else if let Some(ref od) = ids.open_data_id {
                    EntityKey::from_canonical_id("opendata", od.as_str())
                } else {
                    EntityKey(1)
                }
            },
            |e| e.entity_key,
        );

        let profile = EntityProfile {
            entity_key,
            open_data_id: ids
                .open_data_id
                .or_else(|| existing.as_ref().and_then(|e| e.open_data_id.clone())),
            lei: lei.or_else(|| existing.as_ref().and_then(|e| e.lei.clone())),
            cnpj: ids
                .cnpj
                .or_else(|| existing.as_ref().and_then(|e| e.cnpj.clone())),
            cvm_code: ids
                .cvm_code
                .or_else(|| existing.as_ref().and_then(|e| e.cvm_code.clone())),
            sec_cik: ids
                .sec_cik
                .or_else(|| existing.as_ref().and_then(|e| e.sec_cik.clone())),
            legal_name: legal_name
                .or_else(|| existing.as_ref().map(|e| e.legal_name.clone()))
                .unwrap_or_else(|| "Unknown Legal Entity".to_owned()),
            jurisdiction: jurisdiction
                .or_else(|| existing.as_ref().and_then(|e| e.jurisdiction.clone())),
            registration_status: reg_status.or_else(|| {
                existing
                    .as_ref()
                    .and_then(|e| e.registration_status.clone())
            }),
            parents: existing
                .as_ref()
                .map(|e| e.parents.clone())
                .unwrap_or_default(),
            sanctions: existing.as_ref().and_then(|e| e.sanctions.clone()),
            state: ResolutionState::DeterministicVerified,
            known_at: now,
            superseded_known_at: None,
        };
        let batch = idx.plan_upsert(ResolutionObservation::Entity(profile), now);
        drop(idx);
        self.apply_and_sync(batch).await?;
        Ok(())
    }

    /// Ingests authoritative dated listing history (e.g. B3 COTAHIST, §4.1.10).
    pub async fn ingest_listing_history(
        &self,
        obs: &[ListingObservation],
    ) -> Result<(), RosettaError> {
        let now = self.clock.now();
        let idx = self.index.load();
        let aliases = coalesce_listing_observations(obs, now, &|isin| {
            let q = IdentityLookup {
                symbol: isin.as_str().to_owned(),
                namespace_hint: LookupHint::User { exchange: None },
                asset_class: None,
                as_of: now,
            };
            match idx.resolve(&q) {
                IdentityResolution::Resolved(r) => Some(r.family.canonical),
                _ => None,
            }
        });
        let alias_obs: Vec<AliasObservation> = aliases
            .into_iter()
            .map(|a| AliasObservation {
                namespace: a.namespace,
                symbol: a.symbol,
                canonical_figi: a.canonical_figi,
                valid_from: a.valid_from,
                valid_to: a.valid_to,
                evidence: a.evidence,
                confidence: a.confidence,
                source: a.source,
            })
            .collect();
        let batch = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: alias_obs,
            },
            now,
        );
        drop(idx);
        self.apply_and_sync(batch).await?;
        Ok(())
    }

    /// Drains the bounded enrichment queue (GLEIF L1/L2, optional OpenData, opt-in OpenSanctions)
    /// and revalidates stale subjects without ever demoting on TTL expiry alone (§4.3.5).
    pub async fn maintenance_tick(
        &self,
        budget_jobs: u32,
    ) -> Result<MaintenanceReport, RosettaError> {
        let now = self.clock.now();
        let mut report = MaintenanceReport::default();
        let mut remaining = budget_jobs;

        // 1. Drain enrichment queue
        while remaining > 0 {
            let Some(task) = self.enrichment.pop() else {
                break;
            };
            remaining -= 1;

            let idx = self.index.load();
            let inst = idx.instrument_record_at(&task.canonical_figi, now).cloned();
            drop(idx);

            let mut lei = task
                .lei
                .or_else(|| inst.as_ref().and_then(|r| r.issuer_lei.clone()));
            let isin = task
                .isin
                .or_else(|| inst.as_ref().and_then(|r| r.isin.clone()));

            // GLEIF ISIN -> LEI
            let mut gleif_rec = None;
            if lei.is_none() {
                if let Some(ref isin_val) = isin {
                    if let Ok(Some(rec)) = self.gleif.lookup_by_isin(isin_val).await {
                        lei = Some(rec.lei.clone());
                        gleif_rec = Some(rec);
                    }
                }
            }

            // GLEIF L1 (when LEI known but not yet fetched above)
            if gleif_rec.is_none() {
                if let Some(ref l) = lei {
                    if let Ok(mut list) = self.gleif.fetch_l1_batch(std::slice::from_ref(l)).await {
                        gleif_rec = list.pop();
                    }
                }
            }

            // Optional OpenData.org cross-reference (only when an OpenDataSource is attached!)
            let mut open_data_id: Option<OpenDataId> =
                inst.as_ref().and_then(|r| r.issuer_open_data_id.clone());
            if open_data_id.is_none() {
                if let Some(ref od_src) = self.opendata {
                    let mut od_hits = Vec::new();
                    if let Some(ref l) = lei {
                        od_hits = od_src.by_identifier(IdentifierKind::Lei, l.as_str());
                    }
                    if od_hits.is_empty() {
                        if let Some(ref isin_val) = isin {
                            od_hits = od_src.by_identifier(IdentifierKind::Isin, isin_val.as_str());
                        }
                    }
                    if od_hits.len() == 1 {
                        open_data_id = Some(od_hits[0].id.clone());
                    }
                }
            }

            // Persist updated instrument version if issuer_lei or issuer_open_data_id learned
            if let Some(mut rec) = inst {
                let changed = (lei.is_some() && rec.issuer_lei != lei)
                    || (open_data_id.is_some() && rec.issuer_open_data_id != open_data_id);
                if changed {
                    if lei.is_some() {
                        rec.issuer_lei = lei.clone();
                    }
                    if open_data_id.is_some() {
                        rec.issuer_open_data_id = open_data_id.clone();
                    }
                    let batch = self.index.load().plan_upsert(
                        ResolutionObservation::InstrumentAndAliases {
                            instrument: Some(rec),
                            aliases: Vec::new(),
                        },
                        now,
                    );
                    let _ = self.apply_and_sync(batch).await;
                }
            }

            // Persist EntityProfile + GLEIF L2 + optional OpenSanctions screening
            if let Some(ref l) = lei {
                let entity_key = EntityKey::from_canonical_id("lei", l.as_str());
                let parents = self
                    .gleif
                    .fetch_l2_parents(l, now)
                    .await
                    .unwrap_or_else(|_| GleifParentLinks::default());
                let profile = EntityProfile {
                    entity_key,
                    open_data_id: open_data_id.clone(),
                    lei: Some(l.clone()),
                    cnpj: None,
                    cvm_code: None,
                    sec_cik: None,
                    legal_name: gleif_rec
                        .as_ref()
                        .map(|r| r.legal_name.clone())
                        .unwrap_or_else(|| "Unknown Legal Entity".to_owned()),
                    jurisdiction: gleif_rec.as_ref().and_then(|r| r.jurisdiction.clone()),
                    registration_status: gleif_rec.as_ref().map(|r| r.registration_status.clone()),
                    parents: parents.clone(),
                    sanctions: None,
                    state: ResolutionState::DeterministicVerified,
                    known_at: now,
                    superseded_known_at: None,
                };
                let mut ops = self
                    .index
                    .load()
                    .plan_upsert(ResolutionObservation::Entity(profile.clone()), now)
                    .0;
                ops.extend(
                    self.index
                        .load()
                        .plan_upsert(
                            ResolutionObservation::ParentLinks {
                                lei: l.clone(),
                                links: parents,
                            },
                            now,
                        )
                        .0,
                );
                ops.extend(
                    self.index
                        .load()
                        .plan_upsert(
                            ResolutionObservation::TouchValidated(RevalidationSubject::Entity(
                                entity_key,
                            )),
                            now,
                        )
                        .0,
                );
                let _ = self.apply_and_sync(RosettaWriteBatch(ops)).await;

                // OpenSanctions (opt-in only: sanctions_enabled && key present)
                if self.cfg.sanctions_enabled {
                    if let Ok(ScreenResult::Screened(screen_rec)) =
                        self.opensanctions.screen_entity(&profile, now).await
                    {
                        let batch = self
                            .index
                            .load()
                            .plan_upsert(ResolutionObservation::Screening(screen_rec), now);
                        if self.apply_and_sync(batch).await.is_ok() {
                            report.screened += 1;
                        }
                    }
                }
            }

            // Operational touch on the instrument
            let touch = self.index.load().plan_upsert(
                ResolutionObservation::TouchValidated(RevalidationSubject::Instrument(
                    task.canonical_figi,
                )),
                now,
            );
            let _ = self.apply_and_sync(touch).await;
            report.enriched += 1;
        }

        // 2. Non-demoting TTL revalidation of stale subjects
        if remaining > 0 {
            let cutoff = now
                .checked_sub(self.cfg.ticker_revalidate_after)
                .unwrap_or(Timestamp::UNIX_EPOCH);
            if let Ok(stale_items) = self.store.stale(cutoff, remaining).await {
                let mut touch_ops = Vec::new();
                for item in stale_items {
                    // TTL expiry never demotes; unchanged subjects only refresh TouchValidated.
                    touch_ops.extend(
                        self.index
                            .load()
                            .plan_upsert(ResolutionObservation::TouchValidated(item.subject), now)
                            .0,
                    );
                    report.revalidated += 1;
                }
                if !touch_ops.is_empty() {
                    let _ = self.apply_and_sync(RosettaWriteBatch(touch_ops)).await;
                }
            }
        }

        report.queue_remaining = self.enrichment.len();
        report.dropped_total = self.enrichment.dropped_total();
        tracing::debug!(
            provider = "rosetta",
            enriched = report.enriched,
            revalidated = report.revalidated,
            screened = report.screened,
            queue_remaining = report.queue_remaining,
            "rosetta maintenance tick complete"
        );
        Ok(report)
    }

    async fn apply_and_sync(&self, batch: RosettaWriteBatch) -> Result<Generation, RosettaError> {
        if batch.is_empty() {
            return Ok(self.index.load().generation());
        }
        let mut last_gen = self.index.load().generation();
        for chunk in batch.into_bounded_chunks() {
            let before = self.index.load().generation();
            last_gen = self
                .store
                .apply(chunk)
                .await
                .map_err(|_| RosettaError::Store("rosetta store apply failed".into()))?;
            let delta = self
                .store
                .delta_since(before)
                .await
                .map_err(|_| RosettaError::Store("rosetta store delta failed".into()))?;
            self.index.apply_delta(delta)?;
        }
        Ok(last_gen)
    }
}

impl<S: RosettaStore + 'static> IdentityResolutionPort for RosettaService<S> {
    fn resolve<'a>(&'a self, lookup: &'a IdentityLookup) -> IdentityFuture<'a> {
        Box::pin(async move { RosettaService::resolve(self, lookup).await })
    }
}

fn negative_cache_namespace(lookup: &IdentityLookup) -> Option<AliasNamespace> {
    match &lookup.namespace_hint {
        LookupHint::Vendor(p) => Some(AliasNamespace::Vendor(p.clone())),
        LookupHint::User { exchange } => match lookup.classify_symbol() {
            SymbolClass::Figi => Some(AliasNamespace::FigiAlias),
            SymbolClass::Isin | SymbolClass::Cusip | SymbolClass::Sedol => {
                let scope = match exchange {
                    Some(ExchangeToken::Mic(m)) => composite_for_mic(m),
                    Some(ExchangeToken::FigiExch(c)) => composite_for_exch_code(c),
                    _ => None,
                }?;
                Some(match lookup.classify_symbol() {
                    SymbolClass::Isin => AliasNamespace::Isin(scope),
                    SymbolClass::Cusip => AliasNamespace::Cusip(scope),
                    SymbolClass::Sedol => AliasNamespace::Sedol(scope),
                    _ => unreachable!(),
                })
            }
            SymbolClass::Ticker => match exchange {
                Some(ExchangeToken::Mic(m)) => Some(AliasNamespace::ExchangeTicker(m.clone())),
                Some(ExchangeToken::FigiExch(c)) => Some(AliasNamespace::FigiExchCode(c.clone())),
                _ => None,
            },
        },
    }
}

fn target_namespaces_for_lookup(lookup: &IdentityLookup) -> Vec<AliasNamespace> {
    match &lookup.namespace_hint {
        LookupHint::Vendor(p) => vec![AliasNamespace::Vendor(p.clone())],
        LookupHint::User { exchange } => match lookup.classify_symbol() {
            SymbolClass::Figi => vec![AliasNamespace::FigiAlias],
            SymbolClass::Ticker => match exchange {
                Some(ExchangeToken::Mic(m)) => vec![AliasNamespace::ExchangeTicker(m.clone())],
                Some(ExchangeToken::FigiExch(c)) => vec![AliasNamespace::FigiExchCode(c.clone())],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        },
    }
}

fn push_exchange_figi_aliases(
    group: &OpenFigiCandidateGroup,
    now: Timestamp,
    source: &ProviderId,
    aliases: &mut Vec<AliasObservation>,
) {
    // Only exchange-level FIGIs map 1:1 to a composite canonical FIGI; shareClassFIGI is
    // 1:N across composites and must never collide as a 1:1 verified FigiAlias.
    let mut seen = std::collections::HashSet::new();
    for row in &group.rows {
        if let Some(ref exch_figi) = row.family.exchange_level {
            if exch_figi != &group.canonical_figi && seen.insert(exch_figi.clone()) {
                aliases.push(AliasObservation {
                    namespace: AliasNamespace::FigiAlias,
                    symbol: exch_figi.as_str().to_owned(),
                    canonical_figi: group.canonical_figi.clone(),
                    valid_from: now,
                    valid_to: None,
                    evidence: ResolutionEvidence::ExactIdentifier {
                        id_type: IdentifierKind::Figi,
                    },
                    confidence: None,
                    source: source.clone(),
                });
            }
        }
    }
}

fn build_instrument_record(
    group: &OpenFigiCandidateGroup,
    class: SymbolClass,
    symbol: &str,
    state: ResolutionState,
    source: ProviderId,
    now: Timestamp,
) -> InstrumentRecord {
    InstrumentRecord {
        family: group.family.clone(),
        name: group.name.clone(),
        security_type: group.security_type.clone(),
        security_type2: group.security_type2.clone(),
        isin: (class == SymbolClass::Isin)
            .then(|| Isin::parse(symbol).ok())
            .flatten(),
        cusip: (class == SymbolClass::Cusip)
            .then(|| sentinel_core::Cusip::parse(symbol).ok())
            .flatten(),
        sedol: (class == SymbolClass::Sedol)
            .then(|| sentinel_core::Sedol::parse(symbol).ok())
            .flatten(),
        exchange: group.exchange_mic.clone(),
        currency: None,
        asset_class: group.asset_class,
        issuer_lei: None,
        issuer_open_data_id: None,
        state,
        source,
        known_at: now,
        superseded_known_at: None,
    }
}
