//! Orchestrating Rosetta resolution service (`RosettaService<S>`, SPEC-0025 §4.3.5).
//!
//! Coordinates local `SharedRosettaIndex`, `RosettaStore` persistence, single-flight
//! OpenFIGI mapping, bounded background enrichment (GLEIF L1/L2, optional `OpenDataSource`,
//! opt-in BYOK OpenSanctions) and non-demoting TTL revalidation.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use sentinel_core::rosetta::{
    coalesce_listing_observations, composite_for_exch_code, composite_for_mic,
    normalize_alias_symbol, AliasLineage, AliasNamespace, AliasObservation, EntityKey,
    EntityProfile, ExchangeToken, FigiExchCode, Generation, GleifParentLinks, IdentifierKind,
    IdentityFuture, IdentityLookup, IdentityResolution, IdentityResolutionPort, InstrumentRecord,
    ListingObservation, LookupHint, NegativeReason, ResolutionEvidence, ResolutionObservation,
    RevalidationSubject, RosettaIndex, RosettaSnapshot, RosettaStore, RosettaWriteBatch,
    RosettaWriteOp, ScreeningSubject, SharedRosettaIndex, SymbolClass, UnavailableReason,
};
use sentinel_core::{
    AssetClass, Cnpj, CvmCode, Figi, Isin, Lei, OpenDataId, ProviderId, ResolutionState, SecCik,
};

use crate::error::{ProviderError, TransportKind};
use crate::http::{HttpGateway, SecretString};
use crate::official::clock::Clock;
use crate::rosetta::error::RosettaError;
use crate::rosetta::gleif::{GleifClient, GleifL1Record};
use crate::rosetta::opendata::OpenDataSource;
use crate::rosetta::openfigi::{
    record_unscoped_group, OpenFigiCandidateGroup, OpenFigiClient, OpenFigiConfig, OpenFigiJob,
    OpenFigiJobOutcome,
};
use crate::rosetta::opensanctions::{OpenSanctionsClient, ScreenResult};
use crate::rosetta::single_flight::RosettaSingleFlight;
use crate::rosetta::vendor_rules::apply_vendor_rule;

const NEGATIVE_CACHE_TTL_SECS: i64 = 24 * 3_600;

/// Rows read from [`RosettaStore::stale`] per TTL class and tick, as a multiple of the
/// remaining job budget. The store takes one cutoff and no subject filter, so subjects that
/// are older than a short TTL but not yet due under their own longer TTL share the scan
/// window; reading more rows than the budget keeps them from starving due subjects.
const STALE_SCAN_FACTOR: u32 = 4;

/// Hard cap on rows read from [`RosettaStore::stale`] per TTL class and tick.
const STALE_SCAN_MAX: u32 = 4_096;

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
    /// OpenData.org name-route candidates seen this tick (§4.3.4). Always `Pending`
    /// (`FuzzyName`): they are counted only and never set any `open_data_id`.
    pub opendata_pending_candidates: u32,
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

    #[cfg(test)]
    fn queued_figis(&self) -> Vec<Figi> {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|t| t.canonical_figi.clone())
            .collect()
    }
}

/// What a revalidation needs to re-resolve one alias lineage.
#[derive(Debug, Clone)]
struct LineageEntry {
    namespace: AliasNamespace,
    symbol: String,
    /// Current version is open (`valid_to == None`) and not `Rejected`.
    open: bool,
}

/// Operational side table mapping revalidation subjects back to their natural keys.
///
/// `RevalidationSubject::AliasLineage` and `RevalidationSubject::Entity` carry opaque
/// hashes; re-resolving them needs the namespace and symbol (aliases) or the LEI / OpenDataId
/// (entities). Filled from the snapshot at `open` and from every applied delta. Never
/// persisted and never read by a point-in-time query.
#[derive(Debug, Default)]
struct SubjectDirectory {
    lineages: HashMap<AliasLineage, LineageEntry>,
    entities: HashMap<EntityKey, (Option<Lei>, Option<OpenDataId>)>,
}

impl SubjectDirectory {
    fn record(&mut self, rows: &RosettaSnapshot) {
        for stored in &rows.aliases {
            let a = &stored.alias;
            let entry = LineageEntry {
                namespace: a.namespace.clone(),
                symbol: a.symbol.clone(),
                open: a.valid_to.is_none() && a.state != ResolutionState::Rejected,
            };
            if a.superseded_known_at.is_none() {
                self.lineages.insert(a.lineage, entry);
            } else {
                self.lineages.entry(a.lineage).or_insert(entry);
            }
        }
        for e in &rows.entities {
            if e.superseded_known_at.is_none() {
                self.entities
                    .insert(e.entity_key, (e.lei.clone(), e.open_data_id.clone()));
            }
        }
    }

    /// Whether a current entity other than `owner` already holds `od` (the Entity Master
    /// allows one current holder per OpenDataId).
    fn open_data_held_elsewhere(&self, od: &OpenDataId, owner: Option<EntityKey>) -> bool {
        self.entities
            .iter()
            .any(|(key, (_, held))| held.as_ref() == Some(od) && Some(*key) != owner)
    }

    fn lei_for_open_data(&self, od: &OpenDataId) -> Option<Lei> {
        self.entities
            .values()
            .find(|(_, held)| held.as_ref() == Some(od))
            .and_then(|(lei, _)| lei.clone())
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
    directory: Mutex<SubjectDirectory>,
    opendata_pending_total: AtomicU64,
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
        let mut directory = SubjectDirectory::default();
        directory.record(&snap);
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
            directory: Mutex::new(directory),
            opendata_pending_total: AtomicU64::new(0),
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

    /// Total OpenData.org name-route candidates seen since `open` (always `Pending`, never
    /// persisted as an identity, §4.3.4).
    #[must_use]
    pub fn opendata_pending_candidates_total(&self) -> u64 {
        self.opendata_pending_total.load(Ordering::Relaxed)
    }

    /// Test seam: queues one enrichment task without a vendor resolution.
    #[cfg(test)]
    pub(crate) fn enqueue_enrichment_for_test(
        &self,
        canonical_figi: Figi,
        isin: Option<Isin>,
        lei: Option<Lei>,
    ) {
        self.enrichment.push(EnrichmentTask {
            canonical_figi,
            isin,
            lei,
        });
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
        if let Some(neg_ns) = negative_cache_namespace(lookup) {
            let not_before = negative_not_before(self.clock.now());
            if self
                .negative_hit(&[(neg_ns, lookup.symbol.as_str())], not_before)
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
            Err(err) => {
                log_openfigi_batch_failure(&err);
                return IdentityResolution::Unavailable {
                    reason: unavailable_reason(&err),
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

    #[allow(clippy::too_many_lines)]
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

        let mut groups = match outcome {
            OpenFigiJobOutcome::UpstreamError => {
                return IdentityResolution::Unavailable {
                    reason: UnavailableReason::Upstream,
                };
            }
            OpenFigiJobOutcome::NotFound => {
                // A typed asset class became a `marketSecDes` filter on the job, so this miss
                // says nothing about the unfiltered `(namespace, symbol)` key: caching it would
                // hide e.g. `PETR4 B3` for 24 h after a `PETR4 B3 IDX` miss.
                let unfiltered = lookup.asset_class.is_none();
                if let Some(neg_ns) = negative_cache_namespace(lookup).filter(|_| unfiltered) {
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
                return IdentityResolution::NotFound;
            }
            OpenFigiJobOutcome::Matched(groups) => groups,
        };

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

        if let Some((id_type, make_ns)) = identifier_namespace(class) {
            // Group by composite scope (§4.1.3, §4.1.5, §4.3.2): each composite scope with
            // exactly one canonical FIGI yields ExactIdentifier.
            let mut by_scope: BTreeMap<FigiExchCode, Vec<&OpenFigiCandidateGroup>> =
                BTreeMap::new();
            for g in &groups {
                if let Some(ref scope) = g.composite_scope {
                    by_scope.entry(scope.clone()).or_default().push(g);
                } else {
                    record_unscoped_group();
                }
            }

            for (scope, scope_groups) in by_scope {
                let ns = make_ns(scope);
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
                    if unique {
                        push_exchange_figi_aliases(g, now, &openfigi_src, &mut aliases);
                    }
                    let inst = merge_with_current_instrument(
                        &idx,
                        build_instrument_record(
                            g,
                            class,
                            &lookup.symbol,
                            state_for(unique),
                            openfigi_src.clone(),
                            now,
                        ),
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
                // An unscoped ticker (no exchange typed) is recorded under each candidate's own
                // composite exchCode: verified when unique, `Pending` x n when ambiguous.
                let namespaces: Vec<AliasNamespace> = if target_namespaces.is_empty() {
                    candidate_exch_code(g)
                        .map(AliasNamespace::FigiExchCode)
                        .into_iter()
                        .collect()
                } else {
                    target_namespaces.clone()
                };
                let mut aliases: Vec<AliasObservation> = namespaces
                    .into_iter()
                    .map(|ns| AliasObservation {
                        namespace: ns,
                        symbol: lookup.symbol.clone(),
                        canonical_figi: g.canonical_figi.clone(),
                        valid_from: now,
                        valid_to: None,
                        evidence: ev.clone(),
                        confidence: conf,
                        source: openfigi_src.clone(),
                    })
                    .collect();
                if unique {
                    push_exchange_figi_aliases(g, now, &openfigi_src, &mut aliases);
                }
                let inst = merge_with_current_instrument(
                    &idx,
                    build_instrument_record(
                        g,
                        class,
                        &lookup.symbol,
                        state_for(unique),
                        openfigi_src.clone(),
                        now,
                    ),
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
        drop(idx);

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

        // Resolve from the freshly updated index at `now` so all §4.1.5 scoping rules apply.
        let refreshed_lookup = IdentityLookup {
            as_of: lookup.as_of.max(now),
            ..lookup.clone()
        };
        self.index.load().resolve(&refreshed_lookup)
    }

    /// Batched vendor symbol resolution (Rule D1, <= 100 keyed / <= 10 keyless jobs per POST).
    ///
    /// The negative cache is consulted before any job is dispatched, exactly like
    /// [`RosettaService::resolve`].
    #[allow(clippy::too_many_lines)]
    pub async fn resolve_vendor_batch(
        &self,
        provider: &ProviderId,
        symbols: &[String],
    ) -> Vec<IdentityResolution> {
        // Map unique (ticker, exchange, vendor symbol) -> result positions.
        struct PendingItem {
            ticker: String,
            exchange: ExchangeToken,
            vendor_sym: String,
            indices: Vec<usize>,
        }

        let now = self.clock.now();
        let not_before = negative_not_before(now);
        let mut results = vec![IdentityResolution::NotFound; symbols.len()];
        let mut pending: Vec<PendingItem> = Vec::new();
        let mut dedup: HashMap<(String, ExchangeToken, String), usize> = HashMap::new();

        // 1. Local index, vendor rule, already-known exchange alias, negative cache.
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
                continue;
            };
            // The exchange-level alias may already be known (e.g. eodhd:PETR4.SA after
            // BVMF:PETR4 was resolved).
            let exch_q = IdentityLookup {
                symbol: ticker.clone(),
                namespace_hint: LookupHint::User {
                    exchange: Some(exchange.clone()),
                },
                asset_class: None,
                as_of: now,
            };
            if let IdentityResolution::Resolved(resolved) = idx.resolve(&exch_q) {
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

            // Negative cache (24 h): the vendor alias or its exchange ticker was NotFound.
            let mut neg_keys = vec![(
                AliasNamespace::Vendor(provider.clone()),
                norm_vendor.as_str(),
            )];
            if let Some(exch_ns) = ticker_namespace(&exchange) {
                neg_keys.push((exch_ns, ticker.as_str()));
            }
            if self.negative_hit(&neg_keys, not_before).await {
                tracing::debug!(
                    provider = "rosetta",
                    status = "negative_cache_hit",
                    "rosetta vendor symbol answered by negative cache"
                );
                continue;
            }

            let key = (ticker.clone(), exchange.clone(), norm_vendor.clone());
            if let Some(&pos) = dedup.get(&key) {
                pending[pos].indices.push(i);
            } else {
                dedup.insert(key, pending.len());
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
                Err(err) => {
                    // A length mismatch (or any batch error) persists NOTHING (§4.3.2).
                    log_openfigi_batch_failure(&err);
                    let reason = unavailable_reason(&err);
                    for p in chunk {
                        for &pos in &p.indices {
                            results[pos] = IdentityResolution::Unavailable { reason };
                        }
                    }
                    continue;
                }
            };
            // Rule D3: this chunk is stamped after its response arrived, never with the
            // instant the batch started (earlier chunks waited on the rate limiter).
            let now = self.clock.now();

            let mut batch_ops = Vec::new();
            let mut planned_instruments: HashSet<Figi> = HashSet::new();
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
                        let mut negatives = vec![(
                            AliasNamespace::Vendor(provider.clone()),
                            item.vendor_sym.clone(),
                        )];
                        if let Some(exch_ns) = ticker_namespace(&item.exchange) {
                            negatives.push((exch_ns, item.ticker.clone()));
                        }
                        for (namespace, symbol) in negatives {
                            let neg = cur_idx.plan_upsert(
                                ResolutionObservation::Negative {
                                    namespace,
                                    symbol,
                                    reason: NegativeReason::NotFound,
                                },
                                now,
                            );
                            batch_ops.extend(neg.0);
                        }
                    }
                    OpenFigiJobOutcome::Matched(groups) => {
                        let unique = groups.len() == 1;
                        let n = u16::try_from(groups.len()).unwrap_or(u16::MAX);
                        let exch_ns = ticker_namespace(&item.exchange);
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
                                evidence: ev,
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
                            if unique {
                                push_exchange_figi_aliases(g, now, &openfigi_src, &mut aliases);
                            }
                            // One instrument version per canonical FIGI per batch: two
                            // versions of one FIGI at the same instant would roll it back.
                            let inst =
                                planned_instruments
                                    .insert(g.canonical_figi.clone())
                                    .then(|| {
                                        merge_with_current_instrument(
                                            &cur_idx,
                                            build_instrument_record(
                                                g,
                                                SymbolClass::Ticker,
                                                &item.ticker,
                                                state_for(unique),
                                                openfigi_src.clone(),
                                                now,
                                            ),
                                            now,
                                        )
                                    });
                            let planned = cur_idx.plan_upsert(
                                ResolutionObservation::InstrumentAndAliases {
                                    instrument: inst,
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

            let mut applied_ok = true;
            if !batch_ops.is_empty() {
                let n = batch_ops.len();
                let applied = self.apply_and_sync(RosettaWriteBatch(batch_ops)).await;
                log_apply_outcome("vendor_batch", n, &applied);
                applied_ok = applied.is_ok();
            }
            let updated = self.index.load();
            for item in chunk {
                let q = IdentityLookup {
                    symbol: item.vendor_sym.clone(),
                    namespace_hint: LookupHint::Vendor(provider.clone()),
                    asset_class: None,
                    as_of: now,
                };
                // A rejected batch persisted nothing: report it as unavailable, never as a
                // definitive NotFound.
                let resolved = match updated.resolve(&q) {
                    IdentityResolution::NotFound if !applied_ok => {
                        IdentityResolution::Unavailable {
                            reason: UnavailableReason::Upstream,
                        }
                    }
                    other => other,
                };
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
    /// - Identity is never fabricated: with no legal name supplied, returned by GLEIF or
    ///   already stored, no entity profile is written.
    pub async fn link_entity_identifiers(
        &self,
        ids: EntityIdentifiers,
    ) -> Result<(), RosettaError> {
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

        // Rule D3: stamped after the optional GLEIF response arrived.
        let now = self.clock.now();
        let idx = self.index.load();
        let existing = lei
            .as_ref()
            .and_then(|l| idx.entity_profile_at(l, now))
            .cloned();
        let entity_key = match (&existing, &lei, &ids.open_data_id) {
            (Some(e), _, _) => e.entity_key,
            (None, Some(l), _) => EntityKey::from_canonical_id("lei", l.as_str()),
            (None, None, Some(od)) => EntityKey::from_canonical_id("opendata", od.as_str()),
            (None, None, None) => return Ok(()),
        };
        let Some(legal_name) =
            legal_name.or_else(|| existing.as_ref().map(|e| e.legal_name.clone()))
        else {
            tracing::debug!(
                provider = "rosetta",
                status = "legal_name_unknown",
                "entity identifiers not linked: no legal name is known"
            );
            return Ok(());
        };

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
            legal_name,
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
        let mut ops = idx
            .plan_upsert(ResolutionObservation::Entity(profile), now)
            .0;
        drop(idx);
        ops.push(RosettaWriteOp::TouchValidated {
            subject: RevalidationSubject::Entity(entity_key),
            at: now,
        });
        self.apply_and_sync(RosettaWriteBatch(ops)).await?;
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

    /// Drains the bounded enrichment queue (GLEIF L1/L2, optional OpenData, opt-in
    /// OpenSanctions), then re-resolves stale subjects within the remaining budget without
    /// ever demoting on TTL expiry alone (§4.3.5).
    pub async fn maintenance_tick(
        &self,
        budget_jobs: u32,
    ) -> Result<MaintenanceReport, RosettaError> {
        // Rule D3: no tick-wide `now`. Each task stamps its writes with an instant read after
        // its own network responses arrived (see `enrich_one`, `revalidate_*`).
        let mut report = MaintenanceReport::default();
        let mut remaining = budget_jobs;

        // 1. Drain enrichment queue
        while remaining > 0 {
            let Some(task) = self.enrichment.pop() else {
                break;
            };
            remaining -= 1;
            self.enrich_one(task, &mut report).await;
            report.enriched += 1;
        }

        // 2. TTL revalidation of stale subjects (re-resolution, never demotion)
        if remaining > 0 {
            let now = self.clock.now();
            self.revalidate_stale(now, remaining, &mut report).await;
        }

        report.queue_remaining = self.enrichment.len();
        report.dropped_total = self.enrichment.dropped_total();
        tracing::debug!(
            provider = "rosetta",
            enriched = report.enriched,
            revalidated = report.revalidated,
            screened = report.screened,
            opendata_pending_candidates = report.opendata_pending_candidates,
            queue_remaining = report.queue_remaining,
            "rosetta maintenance tick complete"
        );
        Ok(report)
    }

    /// One enrichment task: GLEIF ISIN->LEI -> GLEIF L1 -> GLEIF L2 -> OpenData identifier
    /// link (name route counted as `Pending` only) -> OpenSanctions (opt-in).
    ///
    /// Rule D3: every write is stamped with a `now` read from the clock AFTER the network
    /// responses it depends on arrived (never the tick start), so no `known_at`, `at` or
    /// link `known_at` predates the moment the data was received.
    #[allow(clippy::too_many_lines)]
    async fn enrich_one(&self, task: EnrichmentTask, report: &mut MaintenanceReport) {
        let inst = self
            .index
            .load()
            .instrument_record_at(&task.canonical_figi, self.clock.now())
            .cloned();

        let mut lei = task
            .lei
            .or_else(|| inst.as_ref().and_then(|r| r.issuer_lei.clone()));
        let isin = task
            .isin
            .or_else(|| inst.as_ref().and_then(|r| r.isin.clone()));

        // GLEIF ISIN -> LEI (GleifIsinMapping: exactly one record)
        let mut gleif_rec: Option<GleifL1Record> = None;
        if lei.is_none() {
            if let Some(ref isin_val) = isin {
                if let Ok(Some(rec)) = self.gleif.lookup_by_isin(isin_val).await {
                    lei = Some(rec.lei.clone());
                    gleif_rec = Some(rec);
                }
            }
        }

        // GLEIF L1 (when the LEI is known but its record was not fetched above)
        if gleif_rec.is_none() {
            if let Some(ref l) = lei {
                if let Ok(list) = self.gleif.fetch_l1_batch(std::slice::from_ref(l)).await {
                    gleif_rec = list.into_iter().find(|r| &r.lei == l);
                }
            }
        }

        // Every Level 1 response has arrived: stamp what was learned from it.
        let now = self.clock.now();
        let existing = lei
            .as_ref()
            .and_then(|l| self.index.load().entity_profile_at(l, now).cloned());
        let entity_key = lei.as_ref().map(|l| {
            existing.as_ref().map_or_else(
                || EntityKey::from_canonical_id("lei", l.as_str()),
                |e| e.entity_key,
            )
        });
        // Never a placeholder: the GLEIF name, else the name already stored, else none.
        let legal_name = gleif_rec
            .as_ref()
            .map(|r| r.legal_name.clone())
            .or_else(|| existing.as_ref().map(|e| e.legal_name.clone()));
        let jurisdiction = gleif_rec
            .as_ref()
            .and_then(|r| r.jurisdiction.clone())
            .or_else(|| existing.as_ref().and_then(|e| e.jurisdiction.clone()));

        // OpenData.org (only when an OpenDataSource is attached, §4.3.4)
        let mut open_data_id: Option<OpenDataId> = inst
            .as_ref()
            .and_then(|r| r.issuer_open_data_id.clone())
            .or_else(|| existing.as_ref().and_then(|e| e.open_data_id.clone()));
        if open_data_id.is_none() {
            if let Some(ref od_src) = self.opendata {
                let mut verified: Vec<(IdentifierKind, &str)> = Vec::new();
                if let Some(ref l) = lei {
                    verified.push((IdentifierKind::Lei, l.as_str()));
                }
                if let Some(ref i) = isin {
                    verified.push((IdentifierKind::Isin, i.as_str()));
                }
                if let Some(ref e) = existing {
                    if let Some(ref c) = e.cnpj {
                        verified.push((IdentifierKind::Cnpj, c.as_str()));
                    }
                    if let Some(ref c) = e.sec_cik {
                        verified.push((IdentifierKind::SecCik, c.as_str()));
                    }
                }
                // Identifier route: deterministic only when exactly one record lists an
                // already-verified identifier.
                if let Some(id) = opendata_identifier_link(od_src.as_ref(), &verified) {
                    let held_elsewhere = self
                        .directory
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .open_data_held_elsewhere(&id, entity_key);
                    if !held_elsewhere {
                        open_data_id = Some(id);
                    }
                }
                // Name route: always FuzzyName -> Pending. Counted, never linked.
                if open_data_id.is_none() {
                    if let Some(ref name) = legal_name {
                        let hits = od_src.by_name(name, jurisdiction.as_deref());
                        let n = u32::try_from(hits.len()).unwrap_or(u32::MAX);
                        report.opendata_pending_candidates =
                            report.opendata_pending_candidates.saturating_add(n);
                        self.opendata_pending_total
                            .fetch_add(u64::from(n), Ordering::Relaxed);
                    }
                }
            }
        }

        // New instrument version when issuer_lei or issuer_open_data_id was learned.
        if let Some(rec) = inst {
            let changed = (lei.is_some() && rec.issuer_lei != lei)
                || (open_data_id.is_some() && rec.issuer_open_data_id != open_data_id);
            if changed {
                let mut next = rec;
                if lei.is_some() {
                    next.issuer_lei.clone_from(&lei);
                }
                if open_data_id.is_some() {
                    next.issuer_open_data_id.clone_from(&open_data_id);
                }
                let batch = self.index.load().plan_upsert(
                    ResolutionObservation::InstrumentAndAliases {
                        instrument: Some(next),
                        aliases: Vec::new(),
                    },
                    now,
                );
                let n = batch.len();
                let applied = self.apply_and_sync(batch).await;
                log_apply_outcome("enrichment_instrument", n, &applied);
            }
        }

        // EntityProfile + GLEIF L2 + optional OpenSanctions screening. Nothing is written
        // or screened without a real legal name.
        if let (Some(l), Some(name), Some(key)) = (lei.as_ref(), legal_name, entity_key) {
            let fetched = self.gleif.fetch_l2_parents(l, now).await.ok();
            // Every Level 2 response has arrived: the links, the entity version and its
            // touch share this one instant (links `known_at == at`).
            let now = self.clock.now();
            let links = fetched.map(|mut links| {
                links.direct.known_at = now;
                links.ultimate.known_at = now;
                links
            });
            // The CURRENT stored version, read after the network calls (another write may
            // have landed while they were in flight).
            let current = self.index.load().entity_profile_at(l, now).cloned();
            // One current holder per OpenDataId: never move it off another entity.
            let entity_open_data_id = open_data_id.clone().filter(|od| {
                !self
                    .directory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .open_data_held_elsewhere(od, Some(key))
            });
            let profile = EntityProfile {
                entity_key: current.as_ref().map_or(key, |c| c.entity_key),
                open_data_id: entity_open_data_id,
                lei: Some(l.clone()),
                cnpj: current.as_ref().and_then(|e| e.cnpj.clone()),
                cvm_code: current.as_ref().and_then(|e| e.cvm_code.clone()),
                sec_cik: current.as_ref().and_then(|e| e.sec_cik.clone()),
                legal_name: name,
                jurisdiction,
                registration_status: gleif_rec
                    .as_ref()
                    .map(|r| r.registration_status.clone())
                    .or_else(|| current.as_ref().and_then(|e| e.registration_status.clone())),
                parents: links
                    .clone()
                    .or_else(|| current.as_ref().map(|e| e.parents.clone()))
                    .unwrap_or_default(),
                sanctions: current.as_ref().and_then(|e| e.sanctions.clone()),
                state: current
                    .as_ref()
                    .map_or(ResolutionState::DeterministicVerified, |e| e.state),
                known_at: now,
                superseded_known_at: None,
            };
            let idx = self.index.load();
            let mut ops = plan_entity_with_parents(&idx, profile.clone(), links, now);
            drop(idx);
            ops.push(RosettaWriteOp::TouchValidated {
                subject: RevalidationSubject::Entity(profile.entity_key),
                at: now,
            });
            let n = ops.len();
            let applied = self.apply_and_sync(RosettaWriteBatch(ops)).await;
            log_apply_outcome("enrichment_entity", n, &applied);

            // OpenSanctions (opt-in only: sanctions_enabled && key present). The profile
            // carries the stored CNPJ/CIK so the registrationNumber exact routes apply.
            if self.cfg.sanctions_enabled {
                let _ = self.screen_and_record(&profile, report).await;
            }
        } else if lei.is_some() {
            tracing::debug!(
                provider = "rosetta",
                status = "legal_name_unknown",
                "entity profile skipped: no legal name is known"
            );
        }

        // Operational touch on the instrument
        let now = self.clock.now();
        let touch = self.index.load().plan_upsert(
            ResolutionObservation::TouchValidated(RevalidationSubject::Instrument(
                task.canonical_figi,
            )),
            now,
        );
        let n = touch.len();
        let applied = self.apply_and_sync(touch).await;
        log_apply_outcome("enrichment_touch", n, &applied);
    }

    /// Screens one entity and appends the record plus its revalidation touch. Returns
    /// whether a screening record was written. The record and the touch are stamped with an
    /// instant read after the OpenSanctions response arrived (Rule D3).
    async fn screen_and_record(
        &self,
        profile: &EntityProfile,
        report: &mut MaintenanceReport,
    ) -> bool {
        let Ok(ScreenResult::Screened(mut rec)) = self
            .opensanctions
            .screen_entity(profile, self.clock.now())
            .await
        else {
            return false;
        };
        let now = self.clock.now();
        rec.known_at = now;
        let subject = rec.subject.clone();
        let mut ops = self
            .index
            .load()
            .plan_upsert(ResolutionObservation::Screening(rec), now)
            .0;
        if ops.is_empty() {
            return false;
        }
        ops.push(RosettaWriteOp::TouchValidated {
            subject: RevalidationSubject::Screening(subject),
            at: now,
        });
        if self.apply_and_sync(RosettaWriteBatch(ops)).await.is_ok() {
            report.screened += 1;
            true
        } else {
            false
        }
    }

    fn screening_active(&self) -> bool {
        self.cfg.sanctions_enabled && self.cfg.opensanctions_key.is_some()
    }

    /// TTL revalidation (§4.3.5): re-resolves due subjects within `budget` jobs. An unchanged
    /// answer writes only `TouchValidated`; only a contradicting deterministic answer changes
    /// state, by close-and-open. Upstream errors write nothing and are retried next tick.
    async fn revalidate_stale(&self, now: Timestamp, budget: u32, report: &mut MaintenanceReport) {
        let (due, reschedule) = self.collect_due(now, budget).await;
        if !reschedule.is_empty() {
            // Stale subjects that cannot be re-resolved now (screening disabled, or no
            // re-resolvable key): rescheduled without a network call or a version, so they
            // never occupy the oldest-first scan window of later ticks.
            let ops = reschedule
                .into_iter()
                .map(|subject| RosettaWriteOp::TouchValidated { subject, at: now })
                .collect();
            let _ = self.apply_and_sync(RosettaWriteBatch(ops)).await;
        }
        let mut lineages = Vec::new();
        let mut entities = Vec::new();
        let mut screenings = Vec::new();
        for subject in due {
            match subject {
                RevalidationSubject::AliasLineage(l) => lineages.push(l),
                RevalidationSubject::Entity(k) => entities.push(k),
                RevalidationSubject::Screening(s) => screenings.push(s),
                RevalidationSubject::Instrument(figi) => {
                    // Instrument attributes are re-learned by the enrichment chain.
                    self.enrichment.push(EnrichmentTask {
                        canonical_figi: figi,
                        isin: None,
                        lei: None,
                    });
                    report.revalidated += 1;
                }
            }
        }
        self.revalidate_aliases(lineages, report).await;
        self.revalidate_entities(entities, report).await;
        self.revalidate_screenings(screenings, report).await;
    }

    /// Due subjects, oldest first, at most `budget`, plus the stale subjects that can only be
    /// rescheduled. Each subject is due under its own TTL: ticker lineages
    /// `ticker_revalidate_after`; identifier and FIGI-alias lineages and instruments
    /// `identifier_revalidate_after`; entities `entity_revalidate_after`; screenings
    /// `screening_revalidate_after` (re-screened only while screening is active).
    async fn collect_due(
        &self,
        now: Timestamp,
        budget: u32,
    ) -> (Vec<RevalidationSubject>, Vec<RevalidationSubject>) {
        let screening_on = self.screening_active();
        let mut cutoffs: Vec<Timestamp> = [
            self.cfg.ticker_revalidate_after,
            self.cfg.identifier_revalidate_after,
            self.cfg.entity_revalidate_after,
            self.cfg.screening_revalidate_after,
        ]
        .into_iter()
        .map(|t| cutoff(now, t))
        .collect();
        cutoffs.sort();
        cutoffs.dedup();
        let fetch_limit = budget.saturating_mul(STALE_SCAN_FACTOR).min(STALE_SCAN_MAX);

        let mut seen: BTreeMap<RevalidationSubject, Timestamp> = BTreeMap::new();
        for c in cutoffs {
            match self.store.stale(c, fetch_limit).await {
                Ok(items) => {
                    for item in items {
                        seen.entry(item.subject).or_insert(item.last_validated_at);
                    }
                }
                Err(_) => {
                    tracing::warn!(
                        provider = "rosetta",
                        status = "stale_scan_failed",
                        "rosetta revalidation scan failed"
                    );
                }
            }
        }

        let mut due: Vec<(Timestamp, RevalidationSubject)> = Vec::new();
        let mut reschedule: Vec<RevalidationSubject> = Vec::new();
        {
            let dir = self
                .directory
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for (subject, last) in seen {
                let ttl = match &subject {
                    RevalidationSubject::AliasLineage(l) => match dir.lineages.get(l) {
                        Some(entry) if entry.namespace.is_ticker() => {
                            self.cfg.ticker_revalidate_after
                        }
                        Some(_) => self.cfg.identifier_revalidate_after,
                        None => {
                            reschedule.push(subject);
                            continue;
                        }
                    },
                    RevalidationSubject::Instrument(_) => self.cfg.identifier_revalidate_after,
                    RevalidationSubject::Entity(_) => self.cfg.entity_revalidate_after,
                    RevalidationSubject::Screening(_) => self.cfg.screening_revalidate_after,
                };
                if last >= cutoff(now, ttl) {
                    continue;
                }
                if matches!(subject, RevalidationSubject::Screening(_)) && !screening_on {
                    reschedule.push(subject);
                } else {
                    due.push((last, subject));
                }
            }
        }
        due.sort();
        due.truncate(usize::try_from(budget).unwrap_or(usize::MAX));
        (due.into_iter().map(|(_, s)| s).collect(), reschedule)
    }

    /// Re-runs the OpenFIGI mapping of each due alias lineage and persists the answer via
    /// `plan_upsert`. NotFound / no unique candidate: `TouchValidated` only (the attempt is
    /// recorded so it is retried after the TTL, nothing is demoted). Request errors and
    /// per-job errors: nothing is written.
    #[allow(clippy::too_many_lines)]
    async fn revalidate_aliases(
        &self,
        lineages: Vec<AliasLineage>,
        report: &mut MaintenanceReport,
    ) {
        if lineages.is_empty() {
            return;
        }
        let now = self.clock.now();
        let Ok(openfigi_src) = ProviderId::new("openfigi") else {
            return;
        };
        let entries: Vec<(AliasLineage, LineageEntry)> = {
            let dir = self
                .directory
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            lineages
                .into_iter()
                .filter_map(|l| dir.lineages.get(&l).cloned().map(|e| (l, e)))
                .collect()
        };

        let mut jobs: Vec<(AliasLineage, LineageEntry, OpenFigiJob)> = Vec::new();
        let mut touch_only: Vec<RosettaWriteOp> = Vec::new();
        for (lineage, entry) in entries {
            // A closed or rejected lineage is immutable history: nothing to re-resolve.
            let job = entry
                .open
                .then(|| revalidation_job(&entry))
                .flatten()
                .filter(|_| revalidation_evidence(&entry.namespace).is_some());
            match job {
                Some(job) => jobs.push((lineage, entry, job)),
                None => touch_only.push(RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::AliasLineage(lineage),
                    at: now,
                }),
            }
        }
        if !touch_only.is_empty() {
            let _ = self.apply_and_sync(RosettaWriteBatch(touch_only)).await;
        }

        let chunk_size = self.openfigi.max_jobs_per_request().max(1);
        for chunk in jobs.chunks(chunk_size) {
            let batch: Vec<OpenFigiJob> = chunk.iter().map(|(_, _, j)| j.clone()).collect();
            let outcomes = match self.openfigi.map_batch(&batch).await {
                Ok(o) => o,
                Err(err) => {
                    log_openfigi_batch_failure(&err);
                    continue;
                }
            };
            // Rule D3: stamp this chunk after its response arrived.
            let now = self.clock.now();

            let idx = self.index.load();
            let mut ops = Vec::new();
            let mut planned_instruments: HashSet<Figi> = HashSet::new();
            for ((lineage, entry, _), outcome) in chunk.iter().zip(outcomes) {
                let touch = RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::AliasLineage(*lineage),
                    at: now,
                };
                let groups = match outcome {
                    OpenFigiJobOutcome::UpstreamError => continue,
                    OpenFigiJobOutcome::NotFound => {
                        ops.push(touch);
                        report.revalidated += 1;
                        continue;
                    }
                    OpenFigiJobOutcome::Matched(groups) => groups,
                };
                let relevant: Vec<&OpenFigiCandidateGroup> =
                    match entry.namespace.identifier_scope() {
                        Some((_, scope)) => groups
                            .iter()
                            .filter(|g| g.composite_scope.as_ref() == Some(scope))
                            .collect(),
                        None => groups.iter().collect(),
                    };
                report.revalidated += 1;
                let (Some(evidence), [g]) =
                    (revalidation_evidence(&entry.namespace), relevant.as_slice())
                else {
                    // Zero or several candidates: no deterministic answer, never demote.
                    ops.push(touch);
                    continue;
                };
                let inst = planned_instruments
                    .insert(g.canonical_figi.clone())
                    .then(|| {
                        merge_with_current_instrument(
                            &idx,
                            build_instrument_record(
                                g,
                                symbol_class_for(&entry.namespace),
                                &entry.symbol,
                                ResolutionState::DeterministicVerified,
                                openfigi_src.clone(),
                                now,
                            ),
                            now,
                        )
                    });
                let alias = AliasObservation {
                    namespace: entry.namespace.clone(),
                    symbol: entry.symbol.clone(),
                    canonical_figi: g.canonical_figi.clone(),
                    valid_from: now,
                    valid_to: None,
                    evidence,
                    confidence: None,
                    source: openfigi_src.clone(),
                };
                let planned = idx.plan_upsert(
                    ResolutionObservation::InstrumentAndAliases {
                        instrument: inst,
                        aliases: vec![alias],
                    },
                    now,
                );
                ops.extend(planned.0);
            }
            drop(idx);
            if !ops.is_empty() {
                let _ = self.apply_and_sync(RosettaWriteBatch(ops)).await;
            }
        }
    }

    /// GLEIF L1 refetch of due entities (one batched call per 200 LEIs). A status (or name /
    /// jurisdiction) change writes a new `PutEntityVersion`; an unchanged record writes only
    /// `TouchValidated`. A failed request writes nothing.
    async fn revalidate_entities(&self, keys: Vec<EntityKey>, report: &mut MaintenanceReport) {
        if keys.is_empty() {
            return;
        }
        let now = self.clock.now();
        let (with_lei, without_lei): (Vec<(EntityKey, Option<Lei>)>, Vec<_>) = {
            let dir = self
                .directory
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            keys.into_iter()
                .map(|k| (k, dir.entities.get(&k).and_then(|(lei, _)| lei.clone())))
                .partition(|(_, lei)| lei.is_some())
        };
        if !without_lei.is_empty() {
            // No GLEIF route without an LEI: record the check so it is not re-picked each tick.
            let ops = without_lei
                .into_iter()
                .map(|(k, _)| RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::Entity(k),
                    at: now,
                })
                .collect();
            let _ = self.apply_and_sync(RosettaWriteBatch(ops)).await;
        }
        let pairs: Vec<(EntityKey, Lei)> = with_lei
            .into_iter()
            .filter_map(|(k, lei)| lei.map(|l| (k, l)))
            .collect();
        if pairs.is_empty() {
            return;
        }
        let leis: Vec<Lei> = pairs.iter().map(|(_, l)| l.clone()).collect();
        let Ok(records) = self.gleif.fetch_l1_batch(&leis).await else {
            return;
        };
        // Rule D3: stamp the refetched records after the response arrived.
        let now = self.clock.now();
        let by_lei: HashMap<Lei, GleifL1Record> =
            records.into_iter().map(|r| (r.lei.clone(), r)).collect();

        let idx = self.index.load();
        let mut ops = Vec::new();
        for (key, lei) in pairs {
            let Some(cur) = idx.entity_profile_at(&lei, now) else {
                ops.push(RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::Entity(key),
                    at: now,
                });
                continue;
            };
            report.revalidated += 1;
            let Some(rec) = by_lei.get(&lei) else {
                // GLEIF returned no record: never demote or delete (a LAPSED LEI stays valid).
                ops.push(RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::Entity(key),
                    at: now,
                });
                continue;
            };
            let mut next = cur.clone();
            next.registration_status = Some(rec.registration_status.clone());
            next.legal_name.clone_from(&rec.legal_name);
            if rec.jurisdiction.is_some() {
                next.jurisdiction.clone_from(&rec.jurisdiction);
            }
            ops.extend(idx.plan_upsert(ResolutionObservation::Entity(next), now).0);
        }
        drop(idx);
        if !ops.is_empty() {
            let _ = self.apply_and_sync(RosettaWriteBatch(ops)).await;
        }
    }

    /// Re-screens due screening subjects (only reached while `sanctions_enabled` and a key
    /// are present). An unavailable screening writes nothing.
    async fn revalidate_screenings(
        &self,
        subjects: Vec<ScreeningSubject>,
        report: &mut MaintenanceReport,
    ) {
        for subject in subjects {
            // Fresh per subject: earlier iterations waited on the network.
            let now = self.clock.now();
            let lei = match &subject {
                ScreeningSubject::Lei(l) => Some(l.clone()),
                ScreeningSubject::OpenData(od) => self
                    .directory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .lei_for_open_data(od),
            };
            let profile = lei.and_then(|l| self.index.load().entity_profile_at(&l, now).cloned());
            let Some(profile) = profile else {
                // No stored profile to screen: rescheduled, nothing sent.
                let touch = RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::Screening(subject),
                    at: now,
                };
                let _ = self.apply_and_sync(RosettaWriteBatch(vec![touch])).await;
                continue;
            };
            if self.screen_and_record(&profile, report).await {
                report.revalidated += 1;
            }
        }
    }

    async fn negative_hit(&self, keys: &[(AliasNamespace, &str)], not_before: Timestamp) -> bool {
        for (ns, symbol) in keys {
            if let Ok(Some(_)) = self.store.negative(ns, symbol, not_before).await {
                return true;
            }
        }
        false
    }

    async fn apply_and_sync(&self, batch: RosettaWriteBatch) -> Result<Generation, RosettaError> {
        let batch = with_lineage_touches(batch);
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
            self.directory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .record(&delta);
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

fn cutoff(now: Timestamp, ttl: SignedDuration) -> Timestamp {
    now.checked_sub(ttl).unwrap_or(Timestamp::UNIX_EPOCH)
}

fn negative_not_before(now: Timestamp) -> Timestamp {
    cutoff(now, SignedDuration::from_secs(NEGATIVE_CACHE_TTL_SECS))
}

const fn state_for(unique: bool) -> ResolutionState {
    if unique {
        ResolutionState::DeterministicVerified
    } else {
        ResolutionState::Pending
    }
}

/// Maps a failed OpenFIGI batch to the caller-facing reason.
fn unavailable_reason(err: &RosettaError) -> UnavailableReason {
    match err {
        RosettaError::Provider(ProviderError::Throttled { .. }) => UnavailableReason::RateLimited,
        RosettaError::Provider(e) if e.transport_kind() == Some(TransportKind::Timeout) => {
            UnavailableReason::Timeout
        }
        _ => UnavailableReason::Upstream,
    }
}

fn log_openfigi_batch_failure(err: &RosettaError) {
    if matches!(err, RosettaError::OpenFigiShape { .. }) {
        tracing::warn!(
            provider = "openfigi",
            endpoint = "/v3/mapping",
            status = "shape_mismatch",
            "openfigi batch rejected without persisting"
        );
    }
}

/// Constructor of a composite-scoped identifier namespace (`AliasNamespace::Isin`, ...).
type ScopedNamespace = fn(FigiExchCode) -> AliasNamespace;

/// Identifier-class lookups: `(IdentifierKind, scoped namespace constructor)`.
fn identifier_namespace(class: SymbolClass) -> Option<(IdentifierKind, ScopedNamespace)> {
    match class {
        SymbolClass::Isin => Some((IdentifierKind::Isin, AliasNamespace::Isin)),
        SymbolClass::Cusip => Some((IdentifierKind::Cusip, AliasNamespace::Cusip)),
        SymbolClass::Sedol => Some((IdentifierKind::Sedol, AliasNamespace::Sedol)),
        SymbolClass::Figi | SymbolClass::Ticker => None,
    }
}

/// The exchCode under which an unscoped ticker candidate is recorded: the exchCode of the
/// candidate's own canonical row (the composite row, or the exchange row of a listing with
/// no composite), else its Table A/B composite scope, else the exchCode of its first row
/// (a response may list only a local row of a composite). Always an exchCode the response
/// reports for this ticker and FIGI, never guessed. Ticker namespaces need no Table B scope.
fn candidate_exch_code(group: &OpenFigiCandidateGroup) -> Option<FigiExchCode> {
    group
        .rows
        .iter()
        .find(|r| r.family.exchange_level.as_ref() == Some(&group.canonical_figi))
        .and_then(|r| r.exch_code.clone())
        .or_else(|| group.composite_scope.clone())
        .or_else(|| group.rows.iter().find_map(|r| r.exch_code.clone()))
}

fn ticker_namespace(exchange: &ExchangeToken) -> Option<AliasNamespace> {
    match exchange {
        ExchangeToken::Mic(m) => Some(AliasNamespace::ExchangeTicker(m.clone())),
        ExchangeToken::FigiExch(c) => Some(AliasNamespace::FigiExchCode(c.clone())),
        _ => None,
    }
}

fn negative_cache_namespace(lookup: &IdentityLookup) -> Option<AliasNamespace> {
    match &lookup.namespace_hint {
        LookupHint::Vendor(p) => Some(AliasNamespace::Vendor(p.clone())),
        LookupHint::User { exchange } => {
            let class = lookup.classify_symbol();
            match class {
                SymbolClass::Figi => Some(AliasNamespace::FigiAlias),
                SymbolClass::Ticker => exchange.as_ref().and_then(ticker_namespace),
                SymbolClass::Isin | SymbolClass::Cusip | SymbolClass::Sedol => {
                    let scope = match exchange {
                        Some(ExchangeToken::Mic(m)) => composite_for_mic(m),
                        Some(ExchangeToken::FigiExch(c)) => composite_for_exch_code(c),
                        _ => None,
                    }?;
                    identifier_namespace(class).map(|(_, make)| make(scope))
                }
            }
        }
    }
}

fn target_namespaces_for_lookup(lookup: &IdentityLookup) -> Vec<AliasNamespace> {
    match &lookup.namespace_hint {
        LookupHint::Vendor(p) => vec![AliasNamespace::Vendor(p.clone())],
        LookupHint::User { exchange } => match lookup.classify_symbol() {
            SymbolClass::Figi => vec![AliasNamespace::FigiAlias],
            SymbolClass::Ticker => exchange
                .as_ref()
                .and_then(ticker_namespace)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        },
    }
}

/// OpenFIGI job that re-resolves one alias lineage. Identifier jobs carry no exchange filter
/// (§4.3.2); the composite scope is applied to the answer.
fn revalidation_job(entry: &LineageEntry) -> Option<OpenFigiJob> {
    match &entry.namespace {
        AliasNamespace::Vendor(p) => {
            let (ticker, exchange) = apply_vendor_rule(p, &entry.symbol)?;
            OpenFigiJob::for_ticker(ticker, &exchange)
        }
        AliasNamespace::ExchangeTicker(m) => {
            OpenFigiJob::for_ticker(entry.symbol.clone(), &ExchangeToken::Mic(m.clone()))
        }
        AliasNamespace::FigiExchCode(c) => {
            OpenFigiJob::for_ticker(entry.symbol.clone(), &ExchangeToken::FigiExch(c.clone()))
        }
        AliasNamespace::Isin(_) => Some(OpenFigiJob::for_identifier("ID_ISIN", &entry.symbol)),
        AliasNamespace::Cusip(_) => Some(OpenFigiJob::for_identifier("ID_CUSIP", &entry.symbol)),
        AliasNamespace::Sedol(_) => Some(OpenFigiJob::for_identifier("ID_SEDOL", &entry.symbol)),
        AliasNamespace::FigiAlias => {
            Some(OpenFigiJob::for_identifier("ID_BB_GLOBAL", &entry.symbol))
        }
        _ => None,
    }
}

/// Deterministic evidence of a unique re-resolution answer in `ns`.
fn revalidation_evidence(ns: &AliasNamespace) -> Option<ResolutionEvidence> {
    match ns {
        AliasNamespace::Vendor(p) => Some(ResolutionEvidence::VendorRule {
            provider: p.clone(),
        }),
        AliasNamespace::ExchangeTicker(_) | AliasNamespace::FigiExchCode(_) => {
            Some(ResolutionEvidence::TickerExchangeUnique)
        }
        AliasNamespace::FigiAlias => Some(ResolutionEvidence::ExactIdentifier {
            id_type: IdentifierKind::Figi,
        }),
        other => other
            .identifier_scope()
            .map(|(id_type, _)| ResolutionEvidence::ExactIdentifier { id_type }),
    }
}

fn symbol_class_for(ns: &AliasNamespace) -> SymbolClass {
    match ns {
        AliasNamespace::Isin(_) => SymbolClass::Isin,
        AliasNamespace::Cusip(_) => SymbolClass::Cusip,
        AliasNamespace::Sedol(_) => SymbolClass::Sedol,
        AliasNamespace::FigiAlias => SymbolClass::Figi,
        _ => SymbolClass::Ticker,
    }
}

/// `OpenDataCrossReference` (§4.3.4): the single record that lists one of the `verified`
/// identifiers. Two or more distinct records (from one identifier or across several) give
/// no link.
fn opendata_identifier_link(
    src: &dyn OpenDataSource,
    verified: &[(IdentifierKind, &str)],
) -> Option<OpenDataId> {
    let mut found: Vec<OpenDataId> = Vec::new();
    for (kind, value) in verified {
        for rec in src.by_identifier(*kind, value) {
            if !found.contains(&rec.id) {
                found.push(rec.id);
            }
        }
    }
    match found.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// Plans an entity observation together with freshly fetched GLEIF L2 links.
///
/// Parent links are an append-only history; the `parents` of a stored version are derived by
/// the store from the links known at that version's `known_at`. `profile.parents` carries the
/// fresh links, so core `plan_upsert` (whose `EntityProfile::same_payload` compares parents,
/// ignoring link `known_at`) emits a `PutEntityVersion` at `now` for a parents-only change,
/// against the CURRENT version it reads from `idx` at plan time. The links (`known_at == now`)
/// are appended when they differ from that same current version, and never when `now` would
/// back-date them before it. When the current version is already at `now`, its derived
/// parents include the appended links and no second version is written.
fn plan_entity_with_parents(
    idx: &RosettaIndex,
    profile: EntityProfile,
    links: Option<GleifParentLinks>,
    now: Timestamp,
) -> Vec<RosettaWriteOp> {
    let current = idx.current_entity_for(&profile);
    let append = match (&links, current) {
        (Some(l), Some(cur)) => !cur.parents.same_links(l) && now >= cur.known_at,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let mut ops = Vec::new();
    if let (true, Some(links), Some(lei)) = (append, links, profile.lei.clone()) {
        // Core drops invalid or future-dated links.
        ops.extend(
            idx.plan_upsert(ResolutionObservation::ParentLinks { lei, links }, now)
                .0,
        );
    }
    ops.extend(
        idx.plan_upsert(ResolutionObservation::Entity(profile), now)
            .0,
    );
    ops
}

/// Structured outcome of one best-effort batch apply. Rule S5: only the provider, a fixed
/// stage name, the op count, a status and the generation are logged, never an identifier.
fn log_apply_outcome(stage: &'static str, ops: usize, applied: &Result<Generation, RosettaError>) {
    match applied {
        Ok(generation) => tracing::debug!(
            provider = "rosetta",
            stage,
            ops,
            status = "applied",
            generation = generation.0,
            "rosetta batch applied"
        ),
        Err(_) => tracing::warn!(
            provider = "rosetta",
            stage,
            ops,
            status = "apply_failed",
            "rosetta batch rejected; it is retried on a later tick"
        ),
    }
}

/// Adds `TouchValidated` for every open, non-rejected alias lineage the batch writes, so
/// the lineage becomes eligible for TTL revalidation (operational only; no version).
fn with_lineage_touches(mut batch: RosettaWriteBatch) -> RosettaWriteBatch {
    let touches: Vec<RosettaWriteOp> = batch
        .0
        .iter()
        .filter_map(|op| match op {
            RosettaWriteOp::OpenAlias(a) | RosettaWriteOp::ReviseAlias { next: a, .. }
                if a.valid_to.is_none() && a.state != ResolutionState::Rejected =>
            {
                Some(RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::AliasLineage(a.lineage),
                    at: a.known_at,
                })
            }
            _ => None,
        })
        .collect();
    batch.0.extend(touches);
    batch
}

/// Carries forward attributes the new observation cannot know (identifiers learned by
/// other lookups, issuer links learned by enrichment) from the current version of the same
/// canonical FIGI, so a re-observation never drops them. A verified instrument is never
/// demoted by a non-unique re-observation.
fn merge_with_current_instrument(
    idx: &RosettaIndex,
    mut rec: InstrumentRecord,
    now: Timestamp,
) -> InstrumentRecord {
    let Some(cur) = idx.instrument_record_at(&rec.family.canonical, now) else {
        return rec;
    };
    if cur.family.canonical != rec.family.canonical {
        return rec;
    }
    if rec.isin.is_none() {
        rec.isin.clone_from(&cur.isin);
    }
    if rec.cusip.is_none() {
        rec.cusip.clone_from(&cur.cusip);
    }
    if rec.sedol.is_none() {
        rec.sedol.clone_from(&cur.sedol);
    }
    if rec.exchange.is_none() {
        rec.exchange.clone_from(&cur.exchange);
    }
    if rec.currency.is_none() {
        rec.currency.clone_from(&cur.currency);
    }
    if rec.issuer_lei.is_none() {
        rec.issuer_lei.clone_from(&cur.issuer_lei);
    }
    if rec.issuer_open_data_id.is_none() {
        rec.issuer_open_data_id.clone_from(&cur.issuer_open_data_id);
    }
    if cur.state == ResolutionState::DeterministicVerified {
        rec.state = ResolutionState::DeterministicVerified;
    }
    rec
}

fn push_exchange_figi_aliases(
    group: &OpenFigiCandidateGroup,
    now: Timestamp,
    source: &ProviderId,
    aliases: &mut Vec<AliasObservation>,
) {
    // Only exchange-level FIGIs map 1:1 to a composite canonical FIGI; shareClassFIGI is
    // 1:N across composites and must never collide as a 1:1 verified FigiAlias.
    let mut seen = HashSet::new();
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]
    use std::sync::Arc;

    use jiff::{SignedDuration, Timestamp};
    use sentinel_core::rosetta::{
        classify_exchange_token, AliasNamespace, ExchangeToken, FigiExchCode,
        GleifRegistrationStatus, IdentityLookup, IdentityResolution, LookupHint,
        MemoryRosettaStore, NegativeReason, ResolutionEvidence, RevalidationSubject, RosettaStore,
        ScreeningOutcome, ScreeningSubject, UnavailableReason,
    };
    use sentinel_core::{
        ExchangeMic, Figi, ParentRelationship, ProviderId, ResolutionState, SanctionsStatus, SecCik,
    };

    use super::{EntityIdentifiers, RosettaConfig, RosettaGateways, RosettaService};
    use crate::http::{RawResponse, ScriptedTransport, SecretString};
    use crate::rosetta::opendata::{FixtureOpenDataSource, OpenDataSource};
    use crate::rosetta::openfigi::{parse_mapping_response, OpenFigiJobOutcome};
    use crate::rosetta::test_support::{
        fast_gw, gleif_l1_json, http_404, synth_cnpj, synth_lei, ts, StepClock,
    };

    const PETR4: &str = include_str!("fixtures/openfigi/mapping_petr4_bz.json");
    const TAEE11: &str = include_str!("fixtures/openfigi/mapping_taee11_bz.json");
    const ISIN_AAPL: &str = include_str!("fixtures/openfigi/mapping_isin_us0378331005.json");
    const NOT_FOUND: &str = include_str!("fixtures/openfigi/mapping_not_found.json");
    const ERROR_ELEMENT: &str = include_str!("fixtures/openfigi/mapping_error_element.json");
    const EMPTY_LIST: &str = r#"{"data":[]}"#;

    struct Harness {
        svc: RosettaService<MemoryRosettaStore>,
        of: ScriptedTransport,
        gl: ScriptedTransport,
        os: ScriptedTransport,
        clock: Arc<StepClock>,
    }

    async fn harness(
        cfg: RosettaConfig,
        opendata: Option<Arc<dyn OpenDataSource>>,
        now: Timestamp,
    ) -> Harness {
        let (of, gl, os) = (
            ScriptedTransport::new(),
            ScriptedTransport::new(),
            ScriptedTransport::new(),
        );
        let clock = StepClock::new(now);
        let svc = RosettaService::open(
            MemoryRosettaStore::new(),
            RosettaGateways {
                openfigi: fast_gw(&of),
                gleif: fast_gw(&gl),
                opensanctions: fast_gw(&os),
            },
            opendata,
            cfg,
            Arc::clone(&clock) as Arc<dyn crate::official::clock::Clock>,
        )
        .await
        .unwrap();
        Harness {
            svc,
            of,
            gl,
            os,
            clock,
        }
    }

    fn t0() -> Timestamp {
        ts("2025-03-01T00:00:00Z")
    }

    fn days(n: i64) -> SignedDuration {
        SignedDuration::from_hours(24 * n)
    }

    fn hours_after(t: Timestamp, h: i64) -> Timestamp {
        t.checked_add(SignedDuration::from_hours(h)).unwrap()
    }

    fn exch(code: &str) -> Option<ExchangeToken> {
        Some(ExchangeToken::FigiExch(FigiExchCode::parse(code).unwrap()))
    }

    fn lookup(sym: &str, exchange: Option<ExchangeToken>, as_of: Timestamp) -> IdentityLookup {
        IdentityLookup::new(sym, LookupHint::User { exchange }, None, as_of).unwrap()
    }

    fn body_of(t: &ScriptedTransport, i: usize) -> String {
        String::from_utf8(t.requests()[i].body.as_deref().unwrap().to_vec()).unwrap()
    }

    /// Joins single-job recorded responses into one multi-job response array.
    fn join_responses(parts: &[&str]) -> String {
        let inner: Vec<&str> = parts
            .iter()
            .map(|p| {
                p.trim()
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap()
                    .trim()
            })
            .collect();
        format!("[{}]", inner.join(","))
    }

    fn resolved_figi(r: &IdentityResolution) -> Figi {
        match r {
            IdentityResolution::Resolved(id) => id.family.canonical.clone(),
            other => panic!("expected Resolved: {other:?}"),
        }
    }

    fn first_group_figi(json: &str) -> Figi {
        match parse_mapping_response(json.as_bytes(), 1)
            .unwrap()
            .remove(0)
        {
            OpenFigiJobOutcome::Matched(g) => g[0].canonical_figi.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn any_figi() -> Figi {
        Figi::parse("BBG000BF4R45").unwrap()
    }

    /// Queues one GLEIF L1 record followed by four L2 404s (no parent, no exception).
    fn push_gleif_entity(gl: &ScriptedTransport, lei: &sentinel_core::Lei, name: &str, jur: &str) {
        gl.push(RawResponse::ok(gleif_l1_json(&[(
            lei, name, jur, "ISSUED",
        )])));
        for _ in 0..4 {
            gl.push(http_404());
        }
    }

    async fn last_validated(
        svc: &RosettaService<MemoryRosettaStore>,
        subject: &RevalidationSubject,
    ) -> Option<Timestamp> {
        svc.store
            .stale(ts("2100-01-01T00:00:00Z"), 10_000)
            .await
            .unwrap()
            .into_iter()
            .find(|i| &i.subject == subject)
            .map(|i| i.last_validated_at)
    }

    // ---- Item 1 + 9d: negative cache ----------------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn vendor_batch_consults_the_negative_cache_before_dispatch() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let brapi = ProviderId::new("brapi").unwrap();
        h.of.push(RawResponse::ok(NOT_FOUND));

        let first = h.svc.resolve_vendor_batch(&brapi, &["ZZQX3".into()]).await;
        assert_eq!(first, vec![IdentityResolution::NotFound]);
        assert_eq!(h.of.requests().len(), 1);
        assert_eq!(
            h.svc
                .store
                .negative(&AliasNamespace::Vendor(brapi.clone()), "ZZQX3", t0())
                .await
                .unwrap(),
            Some(NegativeReason::NotFound)
        );
        let bvmf = ExchangeMic::parse("BVMF").unwrap();
        assert_eq!(
            h.svc
                .store
                .negative(&AliasNamespace::ExchangeTicker(bvmf.clone()), "ZZQX3", t0())
                .await
                .unwrap(),
            Some(NegativeReason::NotFound)
        );

        // The second identical batch and a user lookup of the same exchange ticker: zero calls.
        let second = h.svc.resolve_vendor_batch(&brapi, &["ZZQX3".into()]).await;
        assert_eq!(second, vec![IdentityResolution::NotFound]);
        let user = lookup("ZZQX3", Some(ExchangeToken::Mic(bvmf)), t0());
        assert_eq!(h.svc.resolve(&user).await, IdentityResolution::NotFound);
        assert_eq!(
            h.of.requests().len(),
            1,
            "negative cache must answer offline"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn no_identifier_found_writes_put_negative_and_the_repeat_is_offline() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        h.of.push(RawResponse::ok(NOT_FOUND));
        let q = lookup("NOTFOUNDX", exch("US"), t0());

        assert_eq!(h.svc.resolve(&q).await, IdentityResolution::NotFound);
        let ns = AliasNamespace::FigiExchCode(FigiExchCode::parse("US").unwrap());
        assert_eq!(
            h.svc.store.negative(&ns, "NOTFOUNDX", t0()).await.unwrap(),
            Some(NegativeReason::NotFound)
        );
        assert_eq!(h.of.requests().len(), 1);

        assert_eq!(h.svc.resolve(&q).await, IdentityResolution::NotFound);
        assert_eq!(
            h.of.requests().len(),
            1,
            "second identical lookup: zero calls"
        );
    }

    /// A miss filtered by a typed asset class (`marketSecDes`) must not poison the
    /// unfiltered negative-cache key: `PETR4 B3 IDX` misses, `PETR4 B3` still resolves.
    #[tokio::test(start_paused = true)]
    async fn asset_class_filtered_miss_never_caches_the_unfiltered_key() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let b3 = || {
            Some(ExchangeToken::Mic(
                sentinel_core::ExchangeMic::parse("BVMF").unwrap(),
            ))
        };
        let filtered = IdentityLookup::new(
            "PETR4",
            LookupHint::User { exchange: b3() },
            Some(sentinel_core::AssetClass::Idx),
            t0(),
        )
        .unwrap();
        h.of.push(RawResponse::ok(NOT_FOUND));
        assert_eq!(h.svc.resolve(&filtered).await, IdentityResolution::NotFound);
        assert_eq!(h.of.requests().len(), 1);
        assert!(body_of(&h.of, 0).contains("\"marketSecDes\":\"Index\""));
        let bvmf =
            AliasNamespace::ExchangeTicker(sentinel_core::ExchangeMic::parse("BVMF").unwrap());
        assert_eq!(
            h.svc.store.negative(&bvmf, "PETR4", t0()).await.unwrap(),
            None,
            "a filtered miss writes no negative entry"
        );

        h.of.push(RawResponse::ok(PETR4));
        let plain = lookup("PETR4", b3(), t0());
        assert!(matches!(
            h.svc.resolve(&plain).await,
            IdentityResolution::Resolved(_)
        ));
        assert_eq!(h.of.requests().len(), 2, "the plain lookup dispatched");

        // The vendor path shares the key and is not poisoned either.
        let brapi = ProviderId::new("brapi").unwrap();
        let out = h.svc.resolve_vendor_batch(&brapi, &["PETR4".into()]).await;
        assert!(matches!(out[0], IdentityResolution::Resolved(_)));
    }

    // ---- 9c: a length mismatch persists nothing ------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn length_mismatch_at_service_level_persists_nothing() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let brapi = ProviderId::new("brapi").unwrap();
        let before = h.svc.store.snapshot().await.unwrap();
        let index_gen = h.svc.index().load().generation();

        // Two jobs in one POST, one element back.
        h.of.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_length_mismatch.json"
        )));
        let out = h
            .svc
            .resolve_vendor_batch(&brapi, &["PETR4".into(), "TAEE11".into()])
            .await;
        assert_eq!(h.of.requests().len(), 1);
        assert_eq!(
            out,
            vec![
                IdentityResolution::Unavailable {
                    reason: UnavailableReason::Upstream
                };
                2
            ]
        );

        let after = h.svc.store.snapshot().await.unwrap();
        assert_eq!(after, before, "snapshot unchanged");
        assert_eq!(
            after.generation, before.generation,
            "store generation unchanged"
        );
        assert_eq!(h.svc.index().load().generation(), index_gen);
        assert_eq!(h.svc.enrichment_queue_len(), 0);
        assert_eq!(
            h.svc
                .store
                .negative(&AliasNamespace::Vendor(brapi), "PETR4", t0())
                .await
                .unwrap(),
            None
        );
    }

    // ---- 9a: multi-composite ambiguous ticker ------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn multi_composite_ticker_yields_pending_candidates_and_ambiguous() {
        let fixture = include_str!("fixtures/openfigi/mapping_ambiguous.json");
        let groups = match parse_mapping_response(fixture.as_bytes(), 1)
            .unwrap()
            .remove(0)
        {
            OpenFigiJobOutcome::Matched(g) => g,
            other => panic!("{other:?}"),
        };
        let n = u16::try_from(groups.len()).unwrap();
        assert!(n >= 2, "fixture must be multi-composite");
        assert!(
            groups
                .iter()
                .all(|g| super::candidate_exch_code(g).is_some()),
            "every candidate reports its own composite exchCode"
        );

        let h = harness(RosettaConfig::default(), None, t0()).await;
        h.of.push(RawResponse::ok(fixture));
        let q = lookup("AAPL", None, t0());
        assert_eq!(
            h.svc.resolve(&q).await,
            IdentityResolution::Ambiguous { candidates: n }
        );
        assert_eq!(
            h.svc.enrichment_queue_len(),
            0,
            "no enrichment for Ambiguous"
        );

        let snap = h.svc.store.snapshot().await.unwrap();
        let ticker_aliases: Vec<_> = snap
            .aliases
            .iter()
            .filter(|a| a.alias.symbol == "AAPL")
            .collect();
        assert_eq!(ticker_aliases.len(), usize::from(n), "n Pending aliases");
        for a in &ticker_aliases {
            assert_eq!(a.alias.state, ResolutionState::Pending);
            assert_eq!(
                a.alias.evidence,
                ResolutionEvidence::AmbiguousCandidates { n }
            );
            assert_eq!(a.alias.confidence, Some(1.0 / f32::from(n)));
        }
        assert!(
            snap.aliases
                .iter()
                .all(|a| a.alias.state != ResolutionState::DeterministicVerified),
            "an ambiguous answer writes no DeterministicVerified alias"
        );
        assert!(snap
            .instruments
            .iter()
            .all(|i| i.state == ResolutionState::Pending));
        // Answered locally from now on.
        assert_eq!(
            h.svc.resolve(&q).await,
            IdentityResolution::Ambiguous { candidates: n }
        );
        assert_eq!(h.of.requests().len(), 1);
    }

    // ---- 9j: drop-oldest keeps the newest tasks ----------------------------------------

    #[tokio::test(start_paused = true)]
    async fn enrichment_queue_drop_oldest_keeps_the_newest_tasks() {
        let h = harness(
            RosettaConfig {
                enrichment_queue_capacity: 2,
                ..RosettaConfig::default()
            },
            None,
            t0(),
        )
        .await;
        let mut figis = Vec::new();
        for (sym, body) in [
            ("TAEE11", TAEE11),
            (
                "HGLG11",
                include_str!("fixtures/openfigi/mapping_hglg11_bz.json"),
            ),
            (
                "AAPL34",
                include_str!("fixtures/openfigi/mapping_aapl34_bz.json"),
            ),
        ] {
            h.of.push(RawResponse::ok(body));
            figis.push(resolved_figi(
                &h.svc.resolve(&lookup(sym, exch("BZ"), t0())).await,
            ));
        }
        assert_eq!(h.svc.enrichment_dropped_total(), 1);
        assert_eq!(
            h.svc.enrichment.queued_figis(),
            vec![figis[1].clone(), figis[2].clone()],
            "the oldest task (TAEE11) is dropped; HGLG11 then AAPL34 survive"
        );
    }

    // ---- Item 2: TTL revalidation --------------------------------------------------------

    async fn resolved_petr4(h: &Harness) -> (Figi, RevalidationSubject) {
        h.of.push(RawResponse::ok(PETR4));
        let figi = resolved_figi(&h.svc.resolve(&lookup("PETR4", exch("BZ"), t0())).await);
        let snap = h.svc.store.snapshot().await.unwrap();
        let alias = snap
            .aliases
            .iter()
            .find(|a| a.alias.symbol == "PETR4")
            .unwrap();
        (figi, RevalidationSubject::AliasLineage(alias.alias.lineage))
    }

    #[tokio::test(start_paused = true)]
    async fn revalidation_unchanged_answer_writes_only_touch_validated() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let (figi, lineage) = resolved_petr4(&h).await;
        assert_eq!(last_validated(&h.svc, &lineage).await, Some(t0()));
        let before = h.svc.store.snapshot().await.unwrap();

        // Past the 7-day ticker TTL.
        let t1 = t0().checked_add(days(8)).unwrap();
        h.clock.set(t1);
        h.of.push(RawResponse::ok(PETR4));
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert!(report.revalidated >= 1);
        assert_eq!(h.of.requests().len(), 2, "one re-resolution POST");
        assert_eq!(
            body_of(&h.of, 1),
            r#"[{"idType":"TICKER","idValue":"PETR4","exchCode":"BZ","includeUnlistedEquities":false}]"#
        );

        let after = h.svc.store.snapshot().await.unwrap();
        assert_eq!(after.aliases, before.aliases, "no new alias version rows");
        assert_eq!(
            after.instruments, before.instruments,
            "no new instrument rows"
        );
        assert_eq!(after.entities, before.entities);
        assert_eq!(
            last_validated(&h.svc, &lineage).await,
            Some(t1),
            "touched at t1"
        );
        assert!(after
            .aliases
            .iter()
            .all(|a| a.alias.state == ResolutionState::DeterministicVerified));
        assert_eq!(
            resolved_figi(&h.svc.resolve(&lookup("PETR4", exch("BZ"), t1)).await),
            figi
        );
    }

    #[tokio::test(start_paused = true)]
    async fn revalidation_not_found_or_errors_never_demote() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let (figi, lineage) = resolved_petr4(&h).await;
        let before = h.svc.store.snapshot().await.unwrap();

        // Per-job error element: nothing written, not even the touch (retried next tick).
        let t1 = t0().checked_add(days(8)).unwrap();
        h.clock.set(t1);
        h.of.push(RawResponse::ok(ERROR_ELEMENT));
        h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(last_validated(&h.svc, &lineage).await, Some(t0()));

        // Request failure (HTTP 400): nothing written.
        let t2 = hours_after(t1, 1);
        h.clock.set(t2);
        h.of.push(RawResponse {
            status: 400,
            retry_after: None,
            body: Vec::new(),
        });
        h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(last_validated(&h.svc, &lineage).await, Some(t0()));

        // NotFound: no demotion and no version; only the attempt is recorded.
        let t3 = hours_after(t2, 1);
        h.clock.set(t3);
        h.of.push(RawResponse::ok(NOT_FOUND));
        h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(last_validated(&h.svc, &lineage).await, Some(t3));

        let after = h.svc.store.snapshot().await.unwrap();
        assert_eq!(after.aliases, before.aliases, "no alias version written");
        assert_eq!(after.instruments, before.instruments);
        assert_eq!(
            resolved_figi(&h.svc.resolve(&lookup("PETR4", exch("BZ"), t3)).await),
            figi,
            "still DeterministicVerified after NotFound"
        );
        assert_eq!(h.of.requests().len(), 4, "the resolve above made no call");
    }

    #[tokio::test(start_paused = true)]
    async fn revalidation_contradicting_deterministic_ticker_is_close_and_open() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let (petr4_figi, lineage) = resolved_petr4(&h).await;
        let RevalidationSubject::AliasLineage(old_lineage) = lineage else {
            panic!("alias lineage subject expected");
        };

        let t1 = t0().checked_add(days(8)).unwrap();
        h.clock.set(t1);
        // The vendor now maps PETR4 BZ to another listing (the TAEE11 FIGI).
        h.of.push(RawResponse::ok(TAEE11));
        h.svc.maintenance_tick(10).await.unwrap();
        let other = first_group_figi(TAEE11);
        assert_ne!(other, petr4_figi);

        assert_eq!(
            resolved_figi(&h.svc.resolve(&lookup("PETR4", exch("BZ"), t1)).await),
            other
        );
        let before_t1 = t1.checked_sub(SignedDuration::from_hours(1)).unwrap();
        assert_eq!(
            resolved_figi(
                &h.svc
                    .index()
                    .load()
                    .resolve(&lookup("PETR4", exch("BZ"), before_t1))
            ),
            petr4_figi,
            "knowledge before t1 is unchanged (no look-ahead)"
        );

        let snap = h.svc.store.snapshot().await.unwrap();
        let old: Vec<_> = snap
            .aliases
            .iter()
            .filter(|a| a.alias.lineage == old_lineage)
            .collect();
        assert_eq!(old.len(), 2, "the prior version and its closing version");
        assert!(old
            .iter()
            .any(|a| a.alias.superseded_known_at == Some(t1) && a.alias.valid_to.is_none()));
        assert!(old
            .iter()
            .any(|a| a.alias.superseded_known_at.is_none() && a.alias.valid_to == Some(t1)));
        let new_open = snap
            .aliases
            .iter()
            .find(|a| {
                a.alias.symbol == "PETR4"
                    && a.alias.canonical_figi == other
                    && a.alias.superseded_known_at.is_none()
            })
            .unwrap();
        assert_eq!(new_open.alias.state, ResolutionState::DeterministicVerified);
        assert_eq!(new_open.alias.known_at, t1);
        assert_eq!(new_open.alias.valid_from, t1);
    }

    #[tokio::test(start_paused = true)]
    async fn revalidation_uses_each_ttl_class() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let xnas = Some(classify_exchange_token("XNAS"));
        h.of.push(RawResponse::ok(ISIN_AAPL));
        resolved_figi(&h.svc.resolve(&lookup("US0378331005", xnas, t0())).await);
        let calls = h.of.requests().len();

        // 8 days later: not due under the 90-day identifier TTL -> zero OpenFIGI calls.
        h.clock.set(t0().checked_add(days(8)).unwrap());
        h.gl.push(RawResponse::ok(EMPTY_LIST)); // enrichment: no single GLEIF record
        h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(h.of.requests().len(), calls);

        // 91 days later: due -> ID_ISIN re-resolution, sent without an exchange filter.
        h.clock.set(t0().checked_add(days(91)).unwrap());
        h.of.push(RawResponse::ok(ISIN_AAPL));
        h.svc.maintenance_tick(1_000).await.unwrap();
        let posts: Vec<String> = (calls..h.of.requests().len())
            .map(|i| body_of(&h.of, i))
            .collect();
        assert!(
            posts.iter().any(|b| b.contains(r#""idType":"ID_ISIN""#)
                && !b.contains("exchCode")
                && !b.contains("micCode")),
            "{posts:?}"
        );
    }

    // ---- Items 2, 3, 7: entities -------------------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn entity_revalidation_status_change_and_parent_links_are_versions() {
        let cfg = RosettaConfig {
            ticker_revalidate_after: days(3_650),
            identifier_revalidate_after: days(3_650),
            ..RosettaConfig::default()
        };
        let h = harness(cfg, None, t0()).await;
        let lei = synth_lei(11);
        let name = "Fictitious Ironwood Trading Ltd";

        // t0: L1 ISSUED, L2 direct parent present, ultimate 404 + NATURAL_PERSONS.
        h.gl.push(RawResponse::ok(gleif_l1_json(&[(
            &lei, name, "ZZ", "ISSUED",
        )])));
        h.gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/l2_direct_parent_present.json"
        )));
        h.gl.push(http_404());
        h.gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/l2_exception_natural_persons.json"
        )));
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(lei.clone()));
        h.svc.maintenance_tick(10).await.unwrap();
        let v1 = h
            .svc
            .index()
            .load()
            .entity_profile_at(&lei, t0())
            .cloned()
            .unwrap();
        assert!(matches!(
            v1.parents.direct.relationship,
            ParentRelationship::KnownParent { .. }
        ));
        assert_eq!(
            v1.registration_status,
            Some(GleifRegistrationStatus::Issued)
        );

        // t0+1h: the direct parent is no longer reported -> AppendParentLinks + new version.
        let t_l2 = hours_after(t0(), 1);
        h.clock.set(t_l2);
        push_gleif_entity(&h.gl, &lei, name, "ZZ");
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(lei.clone()));
        h.svc.maintenance_tick(10).await.unwrap();
        let idx = h.svc.index().load();
        assert!(
            matches!(
                idx.entity_profile_at(&lei, t0())
                    .unwrap()
                    .parents
                    .direct
                    .relationship,
                ParentRelationship::KnownParent { .. }
            ),
            "the superseded version keeps the parents known when it was written"
        );
        assert_eq!(
            idx.entity_profile_at(&lei, t_l2)
                .unwrap()
                .parents
                .direct
                .relationship,
            ParentRelationship::NoReportedParent
        );
        drop(idx);
        let snap = h.svc.store.snapshot().await.unwrap();
        assert_eq!(
            snap.entities
                .iter()
                .filter(|e| e.lei.as_ref() == Some(&lei))
                .count(),
            2
        );

        // t0+31d: entity TTL (30 d) expired and GLEIF now reports LAPSED -> PutEntityVersion.
        let t1 = t0().checked_add(days(31)).unwrap();
        h.clock.set(t1);
        h.gl.push(RawResponse::ok(gleif_l1_json(&[(
            &lei, name, "ZZ", "LAPSED",
        )])));
        let gl_before = h.gl.requests().len();
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert!(report.revalidated >= 1);
        assert_eq!(
            h.gl.requests().len(),
            gl_before + 1,
            "one batched L1 refetch"
        );
        let idx = h.svc.index().load();
        assert_eq!(
            idx.entity_profile_at(&lei, t_l2)
                .unwrap()
                .registration_status,
            Some(GleifRegistrationStatus::Issued),
            "the earlier version still answers before the change"
        );
        let lapsed = idx.entity_profile_at(&lei, t1).unwrap();
        assert_eq!(
            lapsed.registration_status,
            Some(GleifRegistrationStatus::Lapsed)
        );
        assert_eq!(lapsed.legal_name, name);
        assert_eq!(lapsed.state, ResolutionState::DeterministicVerified);
    }

    #[tokio::test(start_paused = true)]
    async fn enrichment_keeps_learned_identifiers_and_screens_by_registration_number() {
        let cfg = RosettaConfig {
            opensanctions_key: Some(SecretString::new("TEST-KEY-DO-NOT-LOG")),
            sanctions_enabled: true,
            ..RosettaConfig::default()
        };
        let h = harness(cfg, None, t0()).await;
        let lei = synth_lei(21);
        let cnpj = synth_cnpj("999900000001");
        let cik = SecCik::parse("9990001").unwrap();
        let name = "Fictitious Ironwood Trading Ltd";
        h.svc
            .link_entity_identifiers(EntityIdentifiers {
                lei: Some(lei.clone()),
                cnpj: Some(cnpj.clone()),
                sec_cik: Some(cik.clone()),
                legal_name: Some(name.into()),
                ..EntityIdentifiers::default()
            })
            .await
            .unwrap();
        assert!(h.gl.requests().is_empty(), "LEI given: no GLEIF call");

        // Enrichment one hour later rebuilds the profile from GLEIF.
        let t1 = hours_after(t0(), 1);
        h.clock.set(t1);
        push_gleif_entity(&h.gl, &lei, name, "BR");
        // Synthetic /match answer: exact registrationNumber + jurisdiction `br`, no leiCode.
        h.os.push(RawResponse::ok(format!(
            r#"{{"responses":{{"q1":{{"results":[{{"id":"synthetic-co-0101","schema":"Company","datasets":["synthetic_sanctions_list"],"properties":{{"name":["{name}"],"registrationNumber":["{}"],"jurisdiction":["br"],"topics":["sanction"]}}}}]}}}}}}"#,
            cnpj.as_str()
        )));
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(lei.clone()));
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(report.screened, 1);

        let idx = h.svc.index().load();
        let p = idx.entity_profile_at(&lei, t1).unwrap();
        assert_eq!(p.cnpj.as_ref(), Some(&cnpj), "CNPJ never dropped");
        assert_eq!(p.sec_cik.as_ref(), Some(&cik), "CIK never dropped");
        assert_eq!(p.legal_name, name);
        assert_eq!(p.jurisdiction.as_deref(), Some("BR"));
        let flag = idx
            .sanctions_flag_at(&ScreeningSubject::Lei(lei.clone()), t1)
            .unwrap();
        assert_eq!(flag.status, SanctionsStatus::Sanctioned);
        assert_eq!(flag.source, "synthetic_sanctions_list");
    }

    // ---- Item 4: no placeholder legal name ------------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn no_placeholder_legal_name_is_ever_persisted_or_screened() {
        let cfg = RosettaConfig {
            opensanctions_key: Some(SecretString::new("TEST-KEY-DO-NOT-LOG")),
            sanctions_enabled: true,
            ..RosettaConfig::default()
        };
        let h = harness(cfg, None, t0()).await;
        let lei_a = synth_lei(31);
        let lei_b = synth_lei(32);

        // Identifiers with no legal name and no stored profile: nothing is written.
        h.svc
            .link_entity_identifiers(EntityIdentifiers {
                lei: Some(lei_a.clone()),
                ..EntityIdentifiers::default()
            })
            .await
            .unwrap();
        // Enrichment where GLEIF returns no record: no name -> no entity, no screening.
        h.gl.push(RawResponse::ok(EMPTY_LIST));
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(lei_b.clone()));
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(report.screened, 0);
        assert!(
            h.os.requests().is_empty(),
            "nothing screened without a name"
        );
        assert_eq!(
            h.gl.requests().len(),
            1,
            "no L2 calls for an unnamed entity"
        );

        let snap = h.svc.store.snapshot().await.unwrap();
        assert!(snap.entities.is_empty(), "{:?}", snap.entities);
        assert!(!format!("{snap:?}").contains("Unknown Legal Entity"));
        assert!(h
            .svc
            .index()
            .load()
            .entity_profile_at(&lei_a, t0())
            .is_none());
    }

    // ---- Item 6: OpenData ----------------------------------------------------------------

    fn opendata_json(records: &[(&str, &str, &str)]) -> String {
        let rows: Vec<String> = records
            .iter()
            .map(|(id, name, lei)| {
                format!(
                    r#"{{"id":"{id}","name":"{name}","jurisdiction":"ZZ","identifiers":[["lei","{lei}"]]}}"#
                )
            })
            .collect();
        format!(
            r#"{{"_synthetic":"SYNTHETIC TEST DATA - invented ids, datasets and companies; not recorded from any API; no real entity.","records":[{}]}}"#,
            rows.join(",")
        )
    }

    #[tokio::test(start_paused = true)]
    async fn opendata_identifier_route_links_only_on_exactly_one_record() {
        let one = synth_lei(41);
        let two = synth_lei(42);
        let src = FixtureOpenDataSource::from_json_str(&opendata_json(&[
            (
                "synthetic-od-0101",
                "Fictitious Solo Holdings",
                one.as_str(),
            ),
            (
                "synthetic-od-0102",
                "Fictitious Twin Holdings A",
                two.as_str(),
            ),
            (
                "synthetic-od-0103",
                "Fictitious Twin Holdings B",
                two.as_str(),
            ),
        ]))
        .unwrap();
        let h = harness(RosettaConfig::default(), Some(Arc::new(src)), t0()).await;

        push_gleif_entity(&h.gl, &one, "Fictitious Solo Holdings", "ZZ");
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(one.clone()));
        let solo = h.svc.maintenance_tick(1).await.unwrap();
        push_gleif_entity(&h.gl, &two, "Fictitious Twin Holdings", "ZZ");
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(two.clone()));
        let twins = h.svc.maintenance_tick(1).await.unwrap();

        let idx = h.svc.index().load();
        assert_eq!(
            idx.entity_profile_at(&one, t0())
                .unwrap()
                .open_data_id
                .as_ref()
                .map(sentinel_core::OpenDataId::as_str),
            Some("synthetic-od-0101"),
            "exactly one record lists the verified LEI -> verified link"
        );
        assert_eq!(solo.opendata_pending_candidates, 0);
        assert_eq!(
            idx.entity_profile_at(&two, t0()).unwrap().open_data_id,
            None,
            "two records list the verified LEI -> no link"
        );
        // The unlinked entity falls to the name route: both records are Pending candidates.
        assert_eq!(twins.opendata_pending_candidates, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn opendata_name_match_is_pending_only() {
        let src = FixtureOpenDataSource::bundled().unwrap();
        let h = harness(RosettaConfig::default(), Some(Arc::new(src)), t0()).await;
        let lei = synth_lei(51);
        push_gleif_entity(&h.gl, &lei, "Fictitious Cedarwood Mining Co", "BR");
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(lei.clone()));
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(
            report.opendata_pending_candidates, 1,
            "name match -> Pending"
        );
        assert_eq!(h.svc.opendata_pending_candidates_total(), 1);
        let snap = h.svc.store.snapshot().await.unwrap();
        assert!(snap.entities.iter().all(|e| e.open_data_id.is_none()));
        assert!(snap
            .instruments
            .iter()
            .all(|i| i.issuer_open_data_id.is_none()));
        assert_eq!(
            h.svc
                .index()
                .load()
                .entity_profile_at(&lei, t0())
                .unwrap()
                .state,
            ResolutionState::DeterministicVerified,
            "the GLEIF entity itself is unaffected by the fuzzy name hit"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn opendata_none_keeps_every_open_data_id_none_after_maintenance() {
        let h = harness(RosettaConfig::default(), None, t0()).await;
        let xnas = Some(classify_exchange_token("XNAS"));
        h.of.push(RawResponse::ok(ISIN_AAPL));
        resolved_figi(&h.svc.resolve(&lookup("US0378331005", xnas, t0())).await);
        h.gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/filter_isin_aapl.json"
        )));
        for _ in 0..4 {
            h.gl.push(http_404());
        }
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(report.enriched, 1);
        assert_eq!(report.opendata_pending_candidates, 0);
        let snap = h.svc.store.snapshot().await.unwrap();
        assert!(!snap.entities.is_empty(), "the GLEIF entity was written");
        assert!(snap.entities.iter().all(|e| e.open_data_id.is_none()));
        assert!(snap
            .instruments
            .iter()
            .all(|i| i.issuer_open_data_id.is_none()));
    }

    // ---- 9h: golden request bodies ------------------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn golden_openfigi_request_bodies() {
        // ID_ISIN job: sent WITHOUT exchCode/micCode although the lookup named XNAS.
        let h = harness(RosettaConfig::default(), None, t0()).await;
        h.of.push(RawResponse::ok(ISIN_AAPL));
        let xnas = Some(classify_exchange_token("XNAS"));
        resolved_figi(&h.svc.resolve(&lookup("US0378331005", xnas, t0())).await);
        assert_eq!(
            body_of(&h.of, 0),
            r#"[{"idType":"ID_ISIN","idValue":"US0378331005","includeUnlistedEquities":false}]"#
        );

        // micCode job from the brapi vendor rule (BVMF).
        let brapi = ProviderId::new("brapi").unwrap();
        h.of.push(RawResponse::ok(PETR4));
        let out = h.svc.resolve_vendor_batch(&brapi, &["PETR4".into()]).await;
        resolved_figi(&out[0]);
        assert_eq!(
            body_of(&h.of, 1),
            r#"[{"idType":"TICKER","idValue":"PETR4","micCode":"BVMF","includeUnlistedEquities":false}]"#
        );

        // Multi-job vendor batch: one POST, jobs in input order.
        let h2 = harness(RosettaConfig::default(), None, t0()).await;
        h2.of
            .push(RawResponse::ok(join_responses(&[PETR4, TAEE11])));
        let out = h2
            .svc
            .resolve_vendor_batch(&brapi, &["PETR4".into(), "TAEE11".into()])
            .await;
        assert_eq!(h2.of.requests().len(), 1);
        assert_eq!(h2.of.requests()[0].method, "POST");
        assert_ne!(resolved_figi(&out[0]), resolved_figi(&out[1]));
        assert_eq!(
            body_of(&h2.of, 0),
            r#"[{"idType":"TICKER","idValue":"PETR4","micCode":"BVMF","includeUnlistedEquities":false},{"idType":"TICKER","idValue":"TAEE11","micCode":"BVMF","includeUnlistedEquities":false}]"#
        );
    }

    #[tokio::test(start_paused = true)]
    async fn screening_revalidation_rescreens_when_enabled() {
        let cfg = RosettaConfig {
            opensanctions_key: Some(SecretString::new("TEST-KEY-DO-NOT-LOG")),
            sanctions_enabled: true,
            ticker_revalidate_after: days(3_650),
            identifier_revalidate_after: days(3_650),
            entity_revalidate_after: days(3_650),
            ..RosettaConfig::default()
        };
        let h = harness(cfg, None, t0()).await;
        let lei = synth_lei(61);
        push_gleif_entity(&h.gl, &lei, "Fictitious Birchwood Ventures Corp", "ZZ");
        let empty = include_str!("fixtures/opensanctions/match_empty.json");
        h.os.push(RawResponse::ok(empty));
        h.svc
            .enqueue_enrichment_for_test(any_figi(), None, Some(lei.clone()));
        assert_eq!(h.svc.maintenance_tick(10).await.unwrap().screened, 1);

        // 25 h later the 24 h screening TTL has expired: exactly one re-screen.
        h.clock.set(hours_after(t0(), 25));
        h.os.push(RawResponse::ok(empty));
        let report = h.svc.maintenance_tick(10).await.unwrap();
        assert_eq!(report.screened, 1);
        assert_eq!(h.os.requests().len(), 2);
        let snap = h.svc.store.snapshot().await.unwrap();
        assert_eq!(snap.screenings.len(), 2);
        assert!(snap.screenings.iter().all(|s| matches!(
            s.outcome,
            ScreeningOutcome::NoDeterministicHit {
                fuzzy_candidates: 0
            }
        )));
    }

    // ---- Rule D3: every write is stamped after the response it depends on -----------------

    /// Clock that advances one second on EVERY `now()` call, so an instant read before a
    /// network call is always earlier than one read after its response arrived.
    #[derive(Debug)]
    struct TickClock(std::sync::Mutex<Timestamp>);

    impl crate::official::clock::Clock for TickClock {
        fn now(&self) -> Timestamp {
            let mut t = self.0.lock().unwrap();
            *t = t.checked_add(SignedDuration::from_secs(1)).unwrap();
            *t
        }
    }

    type Received = Arc<std::sync::Mutex<Vec<(String, Timestamp)>>>;

    /// Scripted transport that records, per request path, the clock instant at which the
    /// response was received (reading the shared clock advances it).
    #[derive(Clone)]
    struct ClockedTransport {
        inner: ScriptedTransport,
        clock: Arc<TickClock>,
        received: Received,
    }

    impl crate::http::HttpTransport for ClockedTransport {
        fn execute<'a>(
            &'a self,
            req: &'a crate::http::GatewayRequest,
        ) -> crate::http::BoxFuture<'a, Result<RawResponse, crate::error::ProviderError>> {
            let call = self.inner.execute(req);
            let path = req.resolved_url().path().to_owned();
            Box::pin(async move {
                let resp = call.await;
                let at = crate::official::clock::Clock::now(self.clock.as_ref());
                self.received.lock().unwrap().push((path, at));
                resp
            })
        }
    }

    fn received_where(received: &Received, pred: impl Fn(&str) -> bool) -> Vec<Timestamp> {
        received
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| pred(path))
            .map(|(_, at)| *at)
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn every_persisted_instant_is_stamped_after_its_response_arrived() {
        let clock = Arc::new(TickClock(std::sync::Mutex::new(t0())));
        let received: Received = Arc::default();
        let (of, gl, os) = (
            ScriptedTransport::new(),
            ScriptedTransport::new(),
            ScriptedTransport::new(),
        );
        let gw = |t: &ScriptedTransport| {
            crate::http::HttpGateway::with_transport(
                Arc::new(ClockedTransport {
                    inner: t.clone(),
                    clock: Arc::clone(&clock),
                    received: Arc::clone(&received),
                }),
                crate::rate_limit::RateLimiter::token_bucket(500, 500.0).unwrap(),
            )
        };
        let cfg = RosettaConfig {
            opensanctions_key: Some(SecretString::new("TEST-KEY-DO-NOT-LOG")),
            sanctions_enabled: true,
            ticker_revalidate_after: days(3_650),
            identifier_revalidate_after: days(3_650),
            screening_revalidate_after: days(3_650),
            // Every entity is due on the next tick that has budget left for revalidation.
            entity_revalidate_after: SignedDuration::ZERO,
            ..RosettaConfig::default()
        };
        let svc = RosettaService::open(
            MemoryRosettaStore::new(),
            RosettaGateways {
                openfigi: gw(&of),
                gleif: gw(&gl),
                opensanctions: gw(&os),
            },
            None,
            cfg,
            Arc::clone(&clock) as Arc<dyn crate::official::clock::Clock>,
        )
        .await
        .unwrap();
        let is_openfigi = |p: &str| p.contains("/mapping");
        let is_l1 = |p: &str| p.ends_with("/lei-records");
        let is_l2 = |p: &str| p.contains("parent");
        let is_match = |p: &str| p.contains("/match");

        // A. Vendor batch: one OpenFIGI POST. Every alias and instrument version is stamped
        // after the response arrived (never with the instant the batch started).
        of.push(RawResponse::ok(PETR4));
        let brapi = ProviderId::new("brapi").unwrap();
        let out = svc.resolve_vendor_batch(&brapi, &["PETR4".into()]).await;
        let figi = resolved_figi(&out[0]);
        let [of_at] = received_where(&received, is_openfigi)[..] else {
            panic!("expected one OpenFIGI response");
        };
        let snap = svc.store.snapshot().await.unwrap();
        assert!(!snap.aliases.is_empty() && !snap.instruments.is_empty());
        for a in &snap.aliases {
            assert!(
                a.alias.known_at >= of_at,
                "alias stamped before the response"
            );
        }
        for i in &snap.instruments {
            assert!(
                i.known_at >= of_at,
                "instrument stamped before the response"
            );
        }

        // B. Enrichment (exactly the two queued tasks, no revalidation in this tick):
        // GLEIF L1 -> instrument version with the issuer LEI; GLEIF L2 -> parent links and
        // a new entity version at one instant; OpenSanctions -> screening.
        let lei = synth_lei(71);
        let name = "Fictitious Alderwood Holdings SA";
        gl.push(RawResponse::ok(gleif_l1_json(&[(
            &lei, name, "BR", "ISSUED",
        )])));
        gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/l2_direct_parent_present.json"
        )));
        gl.push(http_404());
        gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/l2_exception_natural_persons.json"
        )));
        os.push(RawResponse::ok(include_str!(
            "fixtures/opensanctions/match_empty.json"
        )));
        svc.enqueue_enrichment_for_test(figi.clone(), None, Some(lei.clone()));
        assert_eq!(svc.enrichment_queue_len(), 2);
        let report = svc.maintenance_tick(2).await.unwrap();
        assert_eq!(report.enriched, 2);
        assert_eq!(report.screened, 1);
        let [l1_at] = received_where(&received, is_l1)[..] else {
            panic!("expected one GLEIF L1 response");
        };
        let l2 = received_where(&received, is_l2);
        assert_eq!(
            l2.len(),
            3,
            "direct parent + ultimate 404 + ultimate exception"
        );
        let l2_at = l2.iter().copied().max().unwrap();
        let [os_at] = received_where(&received, is_match)[..] else {
            panic!("expected one OpenSanctions response");
        };

        let snap = svc.store.snapshot().await.unwrap();
        let with_issuer: Vec<_> = snap
            .instruments
            .iter()
            .filter(|i| i.issuer_lei.as_ref() == Some(&lei))
            .collect();
        assert_eq!(with_issuer.len(), 1);
        assert!(
            with_issuer[0].known_at >= l1_at,
            "issuer LEI stamped before L1"
        );
        let entities: Vec<_> = snap
            .entities
            .iter()
            .filter(|e| e.lei.as_ref() == Some(&lei))
            .collect();
        assert_eq!(entities.len(), 1);
        let v1 = entities[0];
        assert!(
            v1.known_at >= l2_at,
            "entity version stamped before GLEIF L2"
        );
        assert!(matches!(
            v1.parents.direct.relationship,
            ParentRelationship::KnownParent { .. }
        ));
        assert_eq!(
            v1.parents.direct.known_at, v1.known_at,
            "links.known_at == at"
        );
        assert_eq!(
            v1.parents.ultimate.known_at, v1.known_at,
            "links.known_at == at"
        );
        assert_eq!(snap.screenings.len(), 1);
        assert!(
            snap.screenings[0].known_at >= os_at,
            "screening stamped before response"
        );
        let entity_touch = last_validated(&svc, &RevalidationSubject::Entity(v1.entity_key))
            .await
            .unwrap();
        assert!(entity_touch >= l2_at);
        let screening_touch = last_validated(
            &svc,
            &RevalidationSubject::Screening(ScreeningSubject::Lei(lei.clone())),
        )
        .await
        .unwrap();
        assert!(screening_touch >= os_at);
        let instrument_touch = last_validated(&svc, &RevalidationSubject::Instrument(figi))
            .await
            .unwrap();
        assert!(instrument_touch >= os_at);

        // C. Entity revalidation (TTL 0): one GLEIF L1 refetch reporting LAPSED. The new
        // version is stamped after that response, not at the tick start.
        gl.push(RawResponse::ok(gleif_l1_json(&[(
            &lei, name, "BR", "LAPSED",
        )])));
        let report = svc.maintenance_tick(10).await.unwrap();
        assert!(report.revalidated >= 1);
        let l1_refetch_at = received_where(&received, is_l1).into_iter().max().unwrap();
        assert!(l1_refetch_at > l1_at);
        let snap = svc.store.snapshot().await.unwrap();
        let lapsed: Vec<_> = snap
            .entities
            .iter()
            .filter(|e| {
                e.lei.as_ref() == Some(&lei)
                    && e.registration_status == Some(GleifRegistrationStatus::Lapsed)
            })
            .collect();
        assert_eq!(lapsed.len(), 1);
        assert!(
            lapsed[0].known_at >= l1_refetch_at,
            "revalidation stamped before L1"
        );
        assert_eq!(lapsed[0].parents, v1.parents, "parents carried unchanged");
    }
}
