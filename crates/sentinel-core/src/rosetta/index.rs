//! Pure in-memory point-in-time Rosetta resolver (`RosettaIndex` & `SharedRosettaIndex`,
//! SPEC-0025 §4.1.9).

use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use jiff::SignedDuration;
use jiff::Timestamp;

use crate::datahub::AssetClass;
use crate::entity::{
    EntityNode, EntityResolver, Figi, InstrumentNode, Lei, OpenDataId, ResolutionState,
    VendorTickerMapping,
};
use crate::error::CoreError;
use crate::provider::ProviderId;
use crate::rosetta::alias::{normalize_alias_symbol, AliasLineage, AliasNamespace, TickerAlias};
use crate::rosetta::evidence::{promote, IdentifierKind, ResolutionEvidence};
use crate::rosetta::exchange::{mic_for_exch_code, FigiExchCode};
use crate::rosetta::family::FigiFamily;
use crate::rosetta::lookup::{
    EntityProfile, IdentityLookup, IdentityResolution, InstrumentRecord, LookupHint,
    ResolvedIdentity, SymbolClass,
};
use crate::rosetta::sanctions::{effective_flag_as_of, ScreeningRecord, ScreeningSubject};
use crate::rosetta::store::{
    Generation, ResolutionObservation, RevalidationSubject, RosettaDelta, RosettaSnapshot,
    RosettaWriteBatch, RosettaWriteOp, StoredAlias,
};

const LOCK_POISONED_MSG: &str = "rosetta index lock poisoned";

/// Pure in-memory bitemporal entity master index implementing [`EntityResolver`] with no I/O.
#[derive(Debug)]
pub struct RosettaIndex {
    aliases: HashMap<(AliasNamespace, String), Vec<StoredAlias>>,
    identifier_scopes: HashMap<(IdentifierKind, String), Vec<FigiExchCode>>,
    ticker_namespaces: HashMap<String, Vec<AliasNamespace>>,
    instruments: HashMap<Figi, Vec<InstrumentRecord>>,
    entities: HashMap<Lei, Vec<EntityProfile>>,
    entities_by_open_data: HashMap<OpenDataId, Vec<EntityProfile>>,
    open_data_to_lei: HashMap<OpenDataId, Lei>,
    screenings: HashMap<ScreeningSubject, Vec<ScreeningRecord>>,
    generation: Generation,
    conflicts_total: AtomicU64,
}

impl Clone for RosettaIndex {
    fn clone(&self) -> Self {
        Self {
            aliases: self.aliases.clone(),
            identifier_scopes: self.identifier_scopes.clone(),
            ticker_namespaces: self.ticker_namespaces.clone(),
            instruments: self.instruments.clone(),
            entities: self.entities.clone(),
            entities_by_open_data: self.entities_by_open_data.clone(),
            open_data_to_lei: self.open_data_to_lei.clone(),
            screenings: self.screenings.clone(),
            generation: self.generation,
            conflicts_total: AtomicU64::new(self.conflicts_total.load(Ordering::Relaxed)),
        }
    }
}

impl Default for RosettaIndex {
    fn default() -> Self {
        Self::empty()
    }
}

impl RosettaIndex {
    /// Constructs an empty index at generation 0.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            aliases: HashMap::new(),
            identifier_scopes: HashMap::new(),
            ticker_namespaces: HashMap::new(),
            instruments: HashMap::new(),
            entities: HashMap::new(),
            entities_by_open_data: HashMap::new(),
            open_data_to_lei: HashMap::new(),
            screenings: HashMap::new(),
            generation: Generation(0),
            conflicts_total: AtomicU64::new(0),
        }
    }

    /// Builds an index from a full snapshot, validating every CFR, alias, entity and
    /// screening invariant.
    pub fn from_snapshot(s: RosettaSnapshot) -> Result<Self, CoreError> {
        let mut idx = Self {
            aliases: HashMap::with_capacity(s.aliases.len()),
            identifier_scopes: HashMap::new(),
            ticker_namespaces: HashMap::new(),
            instruments: HashMap::with_capacity(s.instruments.len()),
            entities: HashMap::with_capacity(s.entities.len()),
            entities_by_open_data: HashMap::new(),
            open_data_to_lei: HashMap::new(),
            screenings: HashMap::new(),
            generation: s.generation,
            conflicts_total: AtomicU64::new(0),
        };
        idx.merge_rows(s.instruments, s.aliases, s.entities, s.screenings)?;
        Ok(idx)
    }

    /// Applies an incremental delta with monotonic generation (`d.generation >= self.generation`).
    pub fn apply_delta(&mut self, d: RosettaDelta) -> Result<(), CoreError> {
        if d.generation < self.generation {
            return Err(CoreError::InvalidAdjustment(
                "rosetta delta generation must be monotonic".into(),
            ));
        }
        self.merge_rows(d.instruments, d.aliases, d.entities, d.screenings)?;
        self.generation = d.generation;
        Ok(())
    }

    fn merge_rows(
        &mut self,
        instruments: Vec<InstrumentRecord>,
        aliases: Vec<StoredAlias>,
        entities: Vec<EntityProfile>,
        screenings: Vec<ScreeningRecord>,
    ) -> Result<(), CoreError> {
        for rec in instruments {
            rec.validate()?;
            let figi = rec.family.canonical.clone();
            let versions = self
                .instruments
                .entry(figi)
                .or_insert_with(|| Vec::with_capacity(1));
            upsert_instrument_version(versions, rec);
        }

        for stored in aliases {
            stored.alias.validate()?;
            let ns = stored.alias.namespace.clone();
            let sym = stored.alias.symbol.clone();

            if let Some((kind, scope)) = ns.identifier_scope() {
                let scopes = self
                    .identifier_scopes
                    .entry((kind, sym.clone()))
                    .or_insert_with(|| Vec::with_capacity(1));
                if !scopes.contains(scope) {
                    scopes.push(scope.clone());
                }
            } else if matches!(
                ns,
                AliasNamespace::ExchangeTicker(_) | AliasNamespace::FigiExchCode(_)
            ) {
                let nss = self
                    .ticker_namespaces
                    .entry(sym.clone())
                    .or_insert_with(|| Vec::with_capacity(1));
                if !nss.contains(&ns) {
                    nss.push(ns.clone());
                }
            }

            let versions = self
                .aliases
                .entry((ns, sym))
                .or_insert_with(|| Vec::with_capacity(1));
            upsert_alias_version(versions, stored);
        }

        for profile in entities {
            profile.validate()?;
            if let (Some(od), Some(lei)) = (&profile.open_data_id, &profile.lei) {
                if profile.superseded_known_at.is_none() {
                    self.open_data_to_lei.insert(od.clone(), lei.clone());
                }
            }
            if let Some(lei) = profile.lei.clone() {
                let versions = self
                    .entities
                    .entry(lei)
                    .or_insert_with(|| Vec::with_capacity(1));
                upsert_entity_version(versions, profile.clone());
            }
            if let Some(od) = profile.open_data_id.clone() {
                let versions = self
                    .entities_by_open_data
                    .entry(od)
                    .or_insert_with(|| Vec::with_capacity(1));
                upsert_entity_version(versions, profile);
            }
        }

        for rec in screenings {
            rec.validate()?;
            let subject = rec.subject.clone();
            let list = self
                .screenings
                .entry(subject)
                .or_insert_with(|| Vec::with_capacity(1));
            if !list.contains(&rec) {
                list.push(rec);
                list.sort_by_key(|r| r.known_at);
            }
        }

        Ok(())
    }

    /// Current persistence generation loaded in this index.
    #[must_use]
    pub const fn generation(&self) -> Generation {
        self.generation
    }

    /// Count of immutable identifier conflicts observed by [`RosettaIndex::plan_upsert`].
    #[must_use]
    pub fn conflicts_total(&self) -> u64 {
        self.conflicts_total.load(Ordering::Relaxed)
    }

    /// Point-in-time instrument record for `figi` (canonicalizing any `FigiAlias` first).
    #[must_use]
    pub fn instrument_record_at(&self, figi: &Figi, as_of: Timestamp) -> Option<&InstrumentRecord> {
        let canonical = self.canonicalize_figi_at(figi, as_of);
        let versions = self.instruments.get(&canonical)?;
        versions
            .iter()
            .rev()
            .find(|rec| rec.is_visible_as_of(as_of))
    }

    /// Canonicalizes a FIGI through any visible verified `FigiAlias` at `as_of`.
    #[must_use]
    pub fn canonicalize_figi_at(&self, figi: &Figi, as_of: Timestamp) -> Figi {
        if let Some(versions) = self
            .aliases
            .get(&(AliasNamespace::FigiAlias, figi.as_str().to_owned()))
        {
            if let Some(hit) = versions.iter().rev().find(|s| {
                s.alias.state == ResolutionState::DeterministicVerified
                    && s.alias.is_visible_as_of(as_of)
            }) {
                return hit.alias.canonical_figi.clone();
            }
        }
        figi.clone()
    }

    /// Point-in-time entity profile for `lei`.
    #[must_use]
    pub fn entity_profile_at(&self, lei: &Lei, as_of: Timestamp) -> Option<&EntityProfile> {
        let versions = self.entities.get(lei)?;
        versions.iter().rev().find(|p| p.is_visible_as_of(as_of))
    }

    /// Effective sanctions flag for `subject` at `as_of`.
    #[must_use]
    pub fn sanctions_flag_at(
        &self,
        subject: &ScreeningSubject,
        as_of: Timestamp,
    ) -> Option<crate::entity::SanctionsFlag> {
        let history = self.screenings.get(subject)?;
        effective_flag_as_of(history, as_of)
    }

    /// Point-in-time vendor ticker resolution (trusted `DeterministicVerified` only).
    #[must_use]
    pub fn resolve_vendor_ticker_at(
        &self,
        provider: &ProviderId,
        sym: &str,
        at: Timestamp,
    ) -> Option<VendorTickerMapping> {
        let norm = normalize_alias_symbol(sym).ok()?;
        let versions = self
            .aliases
            .get(&(AliasNamespace::Vendor(provider.clone()), norm))?;
        let hit = versions.iter().rev().find(|s| {
            s.alias.state == ResolutionState::DeterministicVerified && s.alias.is_visible_as_of(at)
        })?;
        hit.alias.to_vendor_mapping()
    }

    /// Point-in-time resolution of `q` (trusted `DeterministicVerified` only; never invents a FIGI).
    #[must_use]
    pub fn resolve(&self, q: &IdentityLookup) -> IdentityResolution {
        if q.has_unknown_exchange() {
            return IdentityResolution::NotFound;
        }
        let class = q.classify_symbol();
        if class == SymbolClass::Figi {
            return self.resolve_figi_lookup(q);
        }

        // Gather candidate namespaces to consult.
        let namespaces: Vec<AliasNamespace> = match (&q.namespace_hint, class) {
            (LookupHint::User { exchange: None }, SymbolClass::Isin) => self
                .identifier_scopes
                .get(&(IdentifierKind::Isin, q.symbol.clone()))
                .map(|scopes| scopes.iter().cloned().map(AliasNamespace::Isin).collect())
                .unwrap_or_default(),
            (LookupHint::User { exchange: None }, SymbolClass::Cusip) => self
                .identifier_scopes
                .get(&(IdentifierKind::Cusip, q.symbol.clone()))
                .map(|scopes| scopes.iter().cloned().map(AliasNamespace::Cusip).collect())
                .unwrap_or_default(),
            (LookupHint::User { exchange: None }, SymbolClass::Sedol) => self
                .identifier_scopes
                .get(&(IdentifierKind::Sedol, q.symbol.clone()))
                .map(|scopes| scopes.iter().cloned().map(AliasNamespace::Sedol).collect())
                .unwrap_or_default(),
            (LookupHint::User { exchange: None }, SymbolClass::Ticker) => self
                .ticker_namespaces
                .get(&q.symbol)
                .cloned()
                .unwrap_or_default(),
            _ => q.candidate_namespaces(),
        };

        if namespaces.is_empty() {
            return IdentityResolution::NotFound;
        }

        let mut verified_by_figi: HashMap<&Figi, &TickerAlias> = HashMap::new();
        let mut pending_figis: HashSet<&Figi> = HashSet::new();

        for ns in &namespaces {
            let Some(versions) = self.aliases.get(&(ns.clone(), q.symbol.clone())) else {
                continue;
            };
            for stored in versions {
                let alias = &stored.alias;
                if !alias.is_visible_as_of(q.as_of) {
                    continue;
                }
                if !self.matches_asset_class(&alias.canonical_figi, q.asset_class, q.as_of) {
                    continue;
                }
                match alias.state {
                    ResolutionState::DeterministicVerified => {
                        verified_by_figi
                            .entry(&alias.canonical_figi)
                            .or_insert(alias);
                    }
                    ResolutionState::Pending => {
                        pending_figis.insert(&alias.canonical_figi);
                    }
                    ResolutionState::Rejected => {}
                }
            }
        }

        match verified_by_figi.len() {
            1 => {
                if let Some((canonical_figi, &alias)) = verified_by_figi.iter().next() {
                    self.build_resolved_from_alias(canonical_figi, alias, q)
                } else {
                    IdentityResolution::NotFound
                }
            }
            n if n >= 2 => IdentityResolution::Ambiguous {
                candidates: u16::try_from(n).unwrap_or(u16::MAX),
            },
            _ => {
                if pending_figis.is_empty() {
                    IdentityResolution::NotFound
                } else {
                    IdentityResolution::Ambiguous {
                        candidates: u16::try_from(pending_figis.len()).unwrap_or(u16::MAX),
                    }
                }
            }
        }
    }

    fn resolve_figi_lookup(&self, q: &IdentityLookup) -> IdentityResolution {
        let Ok(input_figi) = Figi::parse(&q.symbol) else {
            return IdentityResolution::NotFound;
        };

        // Check FigiAlias first so exchange-level/share-class FIGIs canonicalize.
        if let Some(versions) = self
            .aliases
            .get(&(AliasNamespace::FigiAlias, q.symbol.clone()))
        {
            if let Some(stored) = versions.iter().rev().find(|s| {
                s.alias.state == ResolutionState::DeterministicVerified
                    && s.alias.is_visible_as_of(q.as_of)
            }) {
                let canonical = &stored.alias.canonical_figi;
                if !self.matches_asset_class(canonical, q.asset_class, q.as_of) {
                    return IdentityResolution::NotFound;
                }
                return self.build_resolved_figi(
                    canonical,
                    ResolutionEvidence::ExactIdentifier {
                        id_type: IdentifierKind::Figi,
                    },
                    stored.alias.known_at,
                    q,
                );
            }
        }

        // Check canonical instrument directly.
        if let Some(inst) = self.instrument_record_at(&input_figi, q.as_of) {
            if let Some(want) = q.asset_class {
                if inst.asset_class != Some(want) {
                    return IdentityResolution::NotFound;
                }
            }
            return self.build_resolved_figi(
                &inst.family.canonical,
                ResolutionEvidence::ExactIdentifier {
                    id_type: IdentifierKind::Figi,
                },
                inst.known_at,
                q,
            );
        }

        // Unknown valid FIGI -> CanonicalInput with asset_class = None (never guessed).
        match ResolvedIdentity::new(
            FigiFamily::canonical_only(input_figi),
            q.symbol.clone(),
            None,
            None,
            None,
            None,
            ResolutionEvidence::CanonicalInput,
            q.as_of,
        ) {
            Ok(id) => IdentityResolution::Resolved(id),
            Err(_) => IdentityResolution::NotFound,
        }
    }

    fn matches_asset_class(
        &self,
        canonical_figi: &Figi,
        want: Option<AssetClass>,
        as_of: Timestamp,
    ) -> bool {
        let Some(want) = want else {
            return true;
        };
        self.instrument_record_at(canonical_figi, as_of)
            .and_then(|r| r.asset_class)
            == Some(want)
    }

    fn build_resolved_from_alias(
        &self,
        canonical_figi: &Figi,
        alias: &TickerAlias,
        q: &IdentityLookup,
    ) -> IdentityResolution {
        let inst = self.instrument_record_at(canonical_figi, q.as_of);
        let family = inst.map_or_else(
            || FigiFamily::canonical_only(canonical_figi.clone()),
            |r| r.family.clone(),
        );
        let exchange = inst
            .and_then(|r| r.exchange.clone())
            .or_else(|| match &alias.namespace {
                AliasNamespace::ExchangeTicker(m) => Some(m.clone()),
                AliasNamespace::FigiExchCode(c) => mic_for_exch_code(c),
                _ => None,
            });
        let asset_class = inst.and_then(|r| r.asset_class);
        let issuer_lei = inst.and_then(|r| r.issuer_lei.clone());
        let issuer_open_data_id = inst
            .and_then(|r| r.issuer_open_data_id.clone())
            .or_else(|| {
                issuer_lei
                    .as_ref()
                    .and_then(|lei| self.entity_profile_at(lei, q.as_of))
                    .and_then(|e| e.open_data_id.clone())
            });
        let known_at = inst.map_or(alias.known_at, |r| alias.known_at.max(r.known_at));
        let symbol_display = match &alias.namespace {
            AliasNamespace::FigiExchCode(c) => format!("{} {}", alias.symbol, c.as_str()),
            AliasNamespace::ExchangeTicker(m) => format!("{} {}", alias.symbol, m.as_str()),
            _ => q.symbol.clone(),
        };
        match ResolvedIdentity::new(
            family,
            symbol_display,
            exchange,
            asset_class,
            issuer_lei,
            issuer_open_data_id,
            alias.evidence.clone(),
            known_at,
        ) {
            Ok(id) => IdentityResolution::Resolved(id),
            Err(_) => IdentityResolution::NotFound,
        }
    }

    fn build_resolved_figi(
        &self,
        canonical_figi: &Figi,
        evidence: ResolutionEvidence,
        fallback_known_at: Timestamp,
        q: &IdentityLookup,
    ) -> IdentityResolution {
        let inst = self.instrument_record_at(canonical_figi, q.as_of);
        let family = inst.map_or_else(
            || FigiFamily::canonical_only(canonical_figi.clone()),
            |r| r.family.clone(),
        );
        let exchange = inst.and_then(|r| r.exchange.clone());
        let asset_class = inst.and_then(|r| r.asset_class);
        let issuer_lei = inst.and_then(|r| r.issuer_lei.clone());
        let issuer_open_data_id = inst
            .and_then(|r| r.issuer_open_data_id.clone())
            .or_else(|| {
                issuer_lei
                    .as_ref()
                    .and_then(|lei| self.entity_profile_at(lei, q.as_of))
                    .and_then(|e| e.open_data_id.clone())
            });
        let known_at = inst.map_or(fallback_known_at, |r| fallback_known_at.max(r.known_at));
        match ResolvedIdentity::new(
            family,
            canonical_figi.as_str().to_owned(),
            exchange,
            asset_class,
            issuer_lei,
            issuer_open_data_id,
            evidence,
            known_at,
        ) {
            Ok(id) => IdentityResolution::Resolved(id),
            Err(_) => IdentityResolution::NotFound,
        }
    }

    /// Translates a domain observation into pure D3 close-and-open / append-only write ops.
    ///
    /// Never emits an in-place rewrite. Every `ReviseAlias` sets `next.known_at == now`.
    /// Contradictions in immutable identifier namespaces within one composite scope never
    /// supersede: they emit a `Pending` alias with `ConflictDetected` and increment
    /// `rosetta_conflicts_total`.
    #[must_use]
    pub fn plan_upsert(&self, obs: ResolutionObservation, now: Timestamp) -> RosettaWriteBatch {
        let mut ops = Vec::new();
        match obs {
            ResolutionObservation::InstrumentAndAliases {
                instrument,
                aliases,
            } => {
                if let Some(mut rec) = instrument {
                    rec.known_at = now;
                    rec.superseded_known_at = None;
                    if rec.validate().is_ok() {
                        let current = self.instruments.get(&rec.family.canonical).and_then(|vs| {
                            vs.iter().rev().find(|v| v.superseded_known_at.is_none())
                        });
                        if let Some(cur) = current {
                            if cur.same_payload(&rec) {
                                ops.push(RosettaWriteOp::TouchValidated {
                                    subject: RevalidationSubject::Instrument(
                                        rec.family.canonical.clone(),
                                    ),
                                    at: now,
                                });
                            } else if now > cur.known_at {
                                ops.push(RosettaWriteOp::PutInstrumentVersion {
                                    at: now,
                                    record: rec,
                                });
                            }
                        } else {
                            ops.push(RosettaWriteOp::PutInstrumentVersion {
                                at: now,
                                record: rec,
                            });
                        }
                    }
                }

                // Track aliases already planned within this single call so batch inputs do not
                // emit duplicate open verified aliases for the same (ns, symbol).
                let mut planned_open_verified: HashSet<(AliasNamespace, String)> = HashSet::new();
                let mut planned_lineages: HashSet<AliasLineage> = HashSet::new();

                for item in aliases {
                    let Ok(sym) = normalize_alias_symbol(&item.symbol) else {
                        continue;
                    };
                    if item.namespace.validate().is_err() {
                        continue;
                    }
                    let promoted_state = promote(ResolutionState::Pending, &item.evidence);
                    let confidence = if promoted_state == ResolutionState::DeterministicVerified {
                        None
                    } else {
                        item.confidence.map(|c| c.clamp(0.0, 1.0))
                    };

                    let existing = self.aliases.get(&(item.namespace.clone(), sym.clone()));
                    let current_verified_open = existing.and_then(|vs| {
                        vs.iter().rev().find(|s| {
                            s.alias.is_current()
                                && s.alias.valid_to.is_none()
                                && s.alias.state == ResolutionState::DeterministicVerified
                        })
                    });
                    let current_same_figi = existing.and_then(|vs| {
                        vs.iter().rev().find(|s| {
                            s.alias.is_current() && s.alias.canonical_figi == item.canonical_figi
                        })
                    });

                    if promoted_state == ResolutionState::DeterministicVerified {
                        // Case 1: already open & verified for the exact same canonical FIGI.
                        if let Some(cur) = current_verified_open {
                            if cur.alias.canonical_figi == item.canonical_figi
                                && cur.alias.valid_to == item.valid_to
                            {
                                ops.push(RosettaWriteOp::TouchValidated {
                                    subject: RevalidationSubject::AliasLineage(cur.alias.lineage),
                                    at: now,
                                });
                                continue;
                            }
                        }

                        // Case 2: conflicting open verified alias pointing to a DIFFERENT FIGI.
                        if let Some(cur) = current_verified_open {
                            if cur.alias.canonical_figi != item.canonical_figi {
                                if item.namespace.is_identifier() {
                                    // Immutable identifier namespace: NEVER supersede.
                                    self.conflicts_total.fetch_add(1, Ordering::Relaxed);
                                    let lineage = AliasLineage::compute(
                                        &item.namespace,
                                        &sym,
                                        &item.canonical_figi,
                                        item.valid_from,
                                    );
                                    if planned_lineages.insert(lineage) {
                                        let conflict = TickerAlias {
                                            lineage,
                                            namespace: item.namespace,
                                            symbol: sym,
                                            canonical_figi: item.canonical_figi,
                                            valid_from: item.valid_from,
                                            valid_to: item.valid_to,
                                            known_at: now,
                                            superseded_known_at: None,
                                            state: ResolutionState::Pending,
                                            evidence: ResolutionEvidence::ConflictDetected,
                                            confidence: None,
                                            source: item.source,
                                        };
                                        if conflict.validate().is_ok() {
                                            ops.push(RosettaWriteOp::OpenAlias(conflict));
                                        }
                                    }
                                    continue;
                                }
                                // Ticker namespace: close the old lineage via close-and-open,
                                // then open/promote the new mapping.
                                if now > cur.alias.known_at {
                                    let close_at = if item.valid_from > cur.alias.valid_from {
                                        item.valid_from
                                    } else {
                                        cur.alias
                                            .valid_from
                                            .checked_add(SignedDuration::from_nanos(1))
                                            .unwrap_or(now)
                                    };
                                    let mut closed = cur.alias.clone();
                                    closed.valid_to = Some(close_at);
                                    closed.known_at = now;
                                    closed.superseded_known_at = None;
                                    if closed.validate().is_ok() {
                                        ops.push(RosettaWriteOp::ReviseAlias {
                                            prior_version_id: cur.version_id,
                                            at: now,
                                            next: closed,
                                        });
                                    }
                                }
                            }
                        }

                        // Case 3: existing Pending lineage for the same FIGI -> promote via ReviseAlias.
                        if let Some(cur) = current_same_figi {
                            if cur.alias.state == ResolutionState::Pending
                                && now > cur.alias.known_at
                            {
                                let mut promoted = cur.alias.clone();
                                promoted.state = ResolutionState::DeterministicVerified;
                                promoted.evidence = item.evidence;
                                promoted.confidence = None;
                                promoted.known_at = now;
                                promoted.superseded_known_at = None;
                                if promoted.validate().is_ok() {
                                    ops.push(RosettaWriteOp::ReviseAlias {
                                        prior_version_id: cur.version_id,
                                        at: now,
                                        next: promoted,
                                    });
                                }
                                continue;
                            }
                            if cur.alias.state == ResolutionState::DeterministicVerified
                                && cur.alias.valid_to == item.valid_to
                            {
                                ops.push(RosettaWriteOp::TouchValidated {
                                    subject: RevalidationSubject::AliasLineage(cur.alias.lineage),
                                    at: now,
                                });
                                continue;
                            }
                        }

                        // Case 4: open a fresh verified lineage.
                        if item.valid_to.is_none()
                            && !planned_open_verified.insert((item.namespace.clone(), sym.clone()))
                        {
                            continue;
                        }
                        let lineage = AliasLineage::compute(
                            &item.namespace,
                            &sym,
                            &item.canonical_figi,
                            item.valid_from,
                        );
                        if !planned_lineages.insert(lineage) {
                            continue;
                        }
                        let alias = TickerAlias {
                            lineage,
                            namespace: item.namespace,
                            symbol: sym,
                            canonical_figi: item.canonical_figi,
                            valid_from: item.valid_from,
                            valid_to: item.valid_to,
                            known_at: now,
                            superseded_known_at: None,
                            state: ResolutionState::DeterministicVerified,
                            evidence: item.evidence,
                            confidence: None,
                            source: item.source,
                        };
                        if alias.validate().is_ok() {
                            ops.push(RosettaWriteOp::OpenAlias(alias));
                        }
                    } else {
                        // Non-deterministic -> always Pending.
                        if let Some(cur) = current_same_figi {
                            if cur.alias.state == ResolutionState::Pending {
                                ops.push(RosettaWriteOp::TouchValidated {
                                    subject: RevalidationSubject::AliasLineage(cur.alias.lineage),
                                    at: now,
                                });
                                continue;
                            }
                        }
                        let lineage = AliasLineage::compute(
                            &item.namespace,
                            &sym,
                            &item.canonical_figi,
                            item.valid_from,
                        );
                        if !planned_lineages.insert(lineage) {
                            continue;
                        }
                        let alias = TickerAlias {
                            lineage,
                            namespace: item.namespace,
                            symbol: sym,
                            canonical_figi: item.canonical_figi,
                            valid_from: item.valid_from,
                            valid_to: item.valid_to,
                            known_at: now,
                            superseded_known_at: None,
                            state: ResolutionState::Pending,
                            evidence: item.evidence,
                            confidence,
                            source: item.source,
                        };
                        if alias.validate().is_ok() {
                            ops.push(RosettaWriteOp::OpenAlias(alias));
                        }
                    }
                }
            }
            ResolutionObservation::Entity(mut profile) => {
                profile.known_at = now;
                profile.superseded_known_at = None;
                if profile.validate().is_ok() {
                    let current = profile
                        .lei
                        .as_ref()
                        .and_then(|lei| self.entities.get(lei))
                        .or_else(|| {
                            profile
                                .open_data_id
                                .as_ref()
                                .and_then(|od| self.entities_by_open_data.get(od))
                        })
                        .and_then(|vs| vs.iter().rev().find(|v| v.superseded_known_at.is_none()));
                    if let Some(cur) = current {
                        if cur.same_payload(&profile) {
                            ops.push(RosettaWriteOp::TouchValidated {
                                subject: RevalidationSubject::Entity(cur.entity_key),
                                at: now,
                            });
                        } else if now > cur.known_at {
                            profile.entity_key = cur.entity_key;
                            ops.push(RosettaWriteOp::PutEntityVersion { at: now, profile });
                        }
                    } else {
                        ops.push(RosettaWriteOp::PutEntityVersion { at: now, profile });
                    }
                }
            }
            ResolutionObservation::ParentLinks { lei, links } => {
                ops.push(RosettaWriteOp::AppendParentLinks { lei, links });
            }
            ResolutionObservation::Screening(rec) => {
                if rec.validate().is_ok() {
                    ops.push(RosettaWriteOp::AppendScreening(rec));
                }
            }
            ResolutionObservation::Negative {
                namespace,
                symbol,
                reason,
            } => {
                if let Ok(sym) = normalize_alias_symbol(&symbol) {
                    if namespace.validate().is_ok() {
                        ops.push(RosettaWriteOp::PutNegative {
                            namespace,
                            symbol: sym,
                            checked_at: now,
                            reason,
                        });
                    }
                }
            }
            ResolutionObservation::TouchValidated(subject) => {
                ops.push(RosettaWriteOp::TouchValidated { subject, at: now });
            }
            ResolutionObservation::HumanDecision { lineage, confirm } => {
                if let Some(cur) = self
                    .aliases
                    .values()
                    .flatten()
                    .find(|s| s.alias.lineage == lineage && s.alias.is_current())
                {
                    if now > cur.alias.known_at {
                        let mut next = cur.alias.clone();
                        next.known_at = now;
                        next.superseded_known_at = None;
                        if confirm {
                            next.state =
                                promote(cur.alias.state, &ResolutionEvidence::HumanConfirmed);
                            next.evidence = ResolutionEvidence::HumanConfirmed;
                            next.confidence = None;
                        } else {
                            next.state = ResolutionState::Rejected;
                        }
                        if next.validate().is_ok() {
                            ops.push(RosettaWriteOp::ReviseAlias {
                                prior_version_id: cur.version_id,
                                at: now,
                                next,
                            });
                        }
                    }
                }
            }
        }
        RosettaWriteBatch(ops)
    }

    /// Approximate heap memory footprint in bytes (RAM gate P3, §5).
    #[must_use]
    pub fn approx_heap_bytes(&self) -> usize {
        let mut total = 0usize;

        total += self.aliases.capacity()
            * (size_of::<(AliasNamespace, String)>() + size_of::<Vec<StoredAlias>>() + 8);
        for ((ns, sym), vs) in &self.aliases {
            total += ns.approx_heap_bytes() + sym.capacity();
            total += vs.capacity() * size_of::<StoredAlias>();
            for s in vs {
                total += s.alias.approx_heap_bytes();
            }
        }

        total += self.identifier_scopes.capacity()
            * (size_of::<(IdentifierKind, String)>() + size_of::<Vec<FigiExchCode>>() + 8);
        for ((_, sym), scopes) in &self.identifier_scopes {
            total += sym.capacity() + scopes.capacity() * size_of::<FigiExchCode>();
            for sc in scopes {
                total += sc.as_str().len();
            }
        }

        total += self.ticker_namespaces.capacity()
            * (size_of::<String>() + size_of::<Vec<AliasNamespace>>() + 8);
        for (sym, nss) in &self.ticker_namespaces {
            total += sym.capacity() + nss.capacity() * size_of::<AliasNamespace>();
            for ns in nss {
                total += ns.approx_heap_bytes();
            }
        }

        total += self.instruments.capacity()
            * (size_of::<Figi>() + size_of::<Vec<InstrumentRecord>>() + 8);
        for (figi, vs) in &self.instruments {
            total += figi.as_str().len() + vs.capacity() * size_of::<InstrumentRecord>();
            for rec in vs {
                total += rec.approx_heap_bytes();
            }
        }

        total +=
            self.entities.capacity() * (size_of::<Lei>() + size_of::<Vec<EntityProfile>>() + 8);
        for (lei, vs) in &self.entities {
            total += lei.as_str().len() + vs.capacity() * size_of::<EntityProfile>();
            for p in vs {
                total += p.approx_heap_bytes();
            }
        }

        total += self.entities_by_open_data.capacity()
            * (size_of::<OpenDataId>() + size_of::<Vec<EntityProfile>>() + 8);
        for (od, vs) in &self.entities_by_open_data {
            total += od.as_str().len() + vs.capacity() * size_of::<EntityProfile>();
            for p in vs {
                total += p.approx_heap_bytes();
            }
        }

        total +=
            self.open_data_to_lei.capacity() * (size_of::<OpenDataId>() + size_of::<Lei>() + 8);
        for (od, lei) in &self.open_data_to_lei {
            total += od.as_str().len() + lei.as_str().len();
        }

        total += self.screenings.capacity()
            * (size_of::<ScreeningSubject>() + size_of::<Vec<ScreeningRecord>>() + 8);
        for (subj, vs) in &self.screenings {
            total += subj.approx_heap_bytes() + vs.capacity() * size_of::<ScreeningRecord>();
            for r in vs {
                total += r.approx_heap_bytes();
            }
        }

        total
    }
}

fn upsert_instrument_version(versions: &mut Vec<InstrumentRecord>, rec: InstrumentRecord) {
    if let Some(existing) = versions.iter_mut().find(|v| v.known_at == rec.known_at) {
        *existing = rec;
    } else {
        versions.push(rec);
        if versions.len() > 1 {
            versions.sort_by_key(|v| v.known_at);
        }
    }
}

fn upsert_alias_version(versions: &mut Vec<StoredAlias>, stored: StoredAlias) {
    if let Some(existing) = versions
        .iter_mut()
        .find(|v| v.version_id == stored.version_id && stored.version_id != 0)
    {
        *existing = stored;
    } else if let Some(existing) = versions.iter_mut().find(|v| {
        v.alias.lineage == stored.alias.lineage && v.alias.known_at == stored.alias.known_at
    }) {
        *existing = stored;
    } else {
        versions.push(stored);
        if versions.len() > 1 {
            versions.sort_by_key(|v| (v.alias.valid_from, v.alias.known_at));
        }
    }
}

fn upsert_entity_version(versions: &mut Vec<EntityProfile>, profile: EntityProfile) {
    if let Some(existing) = versions
        .iter_mut()
        .find(|v| v.entity_key == profile.entity_key && v.known_at == profile.known_at)
    {
        *existing = profile;
    } else {
        versions.push(profile);
        if versions.len() > 1 {
            versions.sort_by_key(|v| v.known_at);
        }
    }
}

impl EntityResolver for RosettaIndex {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        Ok(self.resolve_vendor_ticker_at(provider, vendor_symbol, Timestamp::now()))
    }

    fn instrument(&self, figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(self
            .instrument_record_at(figi, Timestamp::now())
            .and_then(InstrumentRecord::to_node))
    }

    fn entity_by_lei(&self, lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        let now = Timestamp::now();
        let Some(profile) = self.entity_profile_at(lei, now) else {
            return Ok(None);
        };
        let mut node = match profile.to_node() {
            Some(n) => n,
            None => return Ok(None),
        };
        if node.sanctions.is_none() {
            node.sanctions = self.sanctions_flag_at(&ScreeningSubject::Lei(lei.clone()), now);
        }
        Ok(Some(node))
    }
}

/// Copy-on-write shared handle to a [`RosettaIndex`].
///
/// Short read/write critical sections only (never held across `.await`). A poisoned lock
/// returns `CoreError::Provider("rosetta index lock poisoned")` and never panics (Rule S2).
#[derive(Debug)]
pub struct SharedRosettaIndex(RwLock<Arc<RosettaIndex>>);

impl Default for SharedRosettaIndex {
    fn default() -> Self {
        Self::empty()
    }
}

impl SharedRosettaIndex {
    /// Empty shared index.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(RosettaIndex::empty())
    }

    /// Wraps an initial [`RosettaIndex`].
    #[must_use]
    pub fn new(index: RosettaIndex) -> Self {
        Self(RwLock::new(Arc::new(index)))
    }

    /// Loads the current snapshot handle, returning an error if the lock was poisoned.
    pub fn try_load(&self) -> Result<Arc<RosettaIndex>, CoreError> {
        self.0
            .read()
            .map(|guard| Arc::clone(&*guard))
            .map_err(|_| CoreError::Provider(LOCK_POISONED_MSG.into()))
    }

    /// Loads the current snapshot handle (short read lock, never panics).
    /// Returns an empty index if the lock was poisoned; prefer [`SharedRosettaIndex::try_load`]
    /// on fallible paths.
    #[must_use]
    pub fn load(&self) -> Arc<RosettaIndex> {
        self.0
            .read()
            .map_or_else(|_| Arc::new(RosettaIndex::empty()), |g| Arc::clone(&*g))
    }

    /// Replaces the current index atomically (ignores poison to avoid panicking; see
    /// [`SharedRosettaIndex::try_replace`] for error propagation).
    pub fn replace(&self, next: RosettaIndex) {
        if let Ok(mut guard) = self.0.write() {
            *guard = Arc::new(next);
        }
    }

    /// Replaces the current index, returning an error if the lock is poisoned.
    pub fn try_replace(&self, next: RosettaIndex) -> Result<(), CoreError> {
        let mut guard = self
            .0
            .write()
            .map_err(|_| CoreError::Provider(LOCK_POISONED_MSG.into()))?;
        *guard = Arc::new(next);
        Ok(())
    }

    /// Applies an incremental delta via copy-on-write on the `Arc<RosettaIndex>`.
    pub fn apply_delta(&self, d: RosettaDelta) -> Result<(), CoreError> {
        let mut next = (*self.try_load()?).clone();
        next.apply_delta(d)?;
        self.try_replace(next)
    }

    /// Overlays a remote [`ResolvedIdentity`] and its verified aliases into the in-memory
    /// index via copy-on-write (used by the desktop chain on a remote hit; writes no storage).
    pub fn insert_resolved(
        &self,
        r: &ResolvedIdentity,
        aliases: &[TickerAlias],
    ) -> Result<(), CoreError> {
        let mut next = (*self.try_load()?).clone();
        let rec = InstrumentRecord {
            family: r.family.clone(),
            name: None,
            security_type: None,
            security_type2: None,
            isin: None,
            cusip: None,
            sedol: None,
            exchange: r.exchange.clone(),
            currency: None,
            asset_class: r.asset_class,
            issuer_lei: r.issuer_lei.clone(),
            issuer_open_data_id: r.issuer_open_data_id.clone(),
            state: ResolutionState::DeterministicVerified,
            source: ProviderId::new("rosetta_remote")?,
            known_at: r.known_at,
            superseded_known_at: None,
        };
        let mut stored_aliases: Vec<StoredAlias> = aliases
            .iter()
            .cloned()
            .map(|alias| StoredAlias {
                version_id: 0,
                alias,
            })
            .collect();
        // Also overlay FigiAlias entries for non-canonical family FIGIs.
        let src = ProviderId::new("rosetta_remote")?;
        for alt in r.family.alias_figis() {
            let lineage = AliasLineage::compute(
                &AliasNamespace::FigiAlias,
                alt.as_str(),
                &r.family.canonical,
                r.known_at,
            );
            stored_aliases.push(StoredAlias {
                version_id: 0,
                alias: TickerAlias {
                    lineage,
                    namespace: AliasNamespace::FigiAlias,
                    symbol: alt.as_str().to_owned(),
                    canonical_figi: r.family.canonical.clone(),
                    valid_from: r.known_at,
                    valid_to: None,
                    known_at: r.known_at,
                    superseded_known_at: None,
                    state: ResolutionState::DeterministicVerified,
                    evidence: ResolutionEvidence::ExactIdentifier {
                        id_type: IdentifierKind::Figi,
                    },
                    confidence: None,
                    source: src.clone(),
                },
            });
        }
        next.merge_rows(vec![rec], stored_aliases, Vec::new(), Vec::new())?;
        self.try_replace(next)
    }

    #[cfg(test)]
    fn poison_for_test(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = self.0.write().unwrap_or_else(|e| e.into_inner());
            panic!("intentional poison for test");
        }));
    }
}

impl EntityResolver for SharedRosettaIndex {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        self.try_load()?
            .resolve_vendor_ticker(provider, vendor_symbol)
    }

    fn instrument(&self, figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        self.try_load()?.instrument(figi)
    }

    fn entity_by_lei(&self, lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        self.try_load()?.entity_by_lei(lei)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::entity::ExchangeMic;
    use crate::rosetta::exchange::{classify_exchange_token, ExchangeToken};
    use crate::rosetta::gleif::{GleifParentLinks, GleifRegistrationStatus};
    use crate::rosetta::store::{AliasObservation, EntityKey};

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn figi(s: &str) -> Figi {
        Figi::parse(s).unwrap()
    }

    fn prov(s: &str) -> ProviderId {
        ProviderId::new(s).unwrap()
    }

    #[test]
    fn fb_to_meta_and_ticker_reuse_resolve_point_in_time() {
        let t_open = ts("2012-05-18T00:00:00Z");
        let t_change = ts("2022-06-09T00:00:00Z");
        let t_learned = ts("2022-06-15T00:00:00Z");
        let us = FigiExchCode::parse("US").unwrap();
        let ns = AliasNamespace::FigiExchCode(us.clone());
        let meta_figi = figi("BBG000MM2P62");
        let other_figi = figi("BBG000B9XRY4");

        let fb_lineage = AliasLineage::compute(&ns, "FB", &meta_figi, t_open);
        let meta_lineage = AliasLineage::compute(&ns, "META", &meta_figi, t_change);
        let reuse_a = AliasLineage::compute(&ns, "REUS", &meta_figi, t_open);
        let reuse_b = AliasLineage::compute(&ns, "REUS", &other_figi, t_change);

        let snap = RosettaSnapshot {
            generation: Generation(1),
            instruments: vec![
                InstrumentRecord {
                    family: FigiFamily::canonical_only(meta_figi.clone()),
                    name: Some("Meta Platforms".into()),
                    security_type: Some("Common Stock".into()),
                    security_type2: Some("Common Stock".into()),
                    isin: None,
                    cusip: None,
                    sedol: None,
                    exchange: Some(ExchangeMic::parse("XNAS").unwrap()),
                    currency: None,
                    asset_class: Some(AssetClass::Eq),
                    issuer_lei: None,
                    issuer_open_data_id: None,
                    state: ResolutionState::DeterministicVerified,
                    source: prov("openfigi"),
                    known_at: t_open,
                    superseded_known_at: None,
                },
                InstrumentRecord {
                    family: FigiFamily::canonical_only(other_figi.clone()),
                    name: Some("Other Corp".into()),
                    security_type: Some("Common Stock".into()),
                    security_type2: Some("Common Stock".into()),
                    isin: None,
                    cusip: None,
                    sedol: None,
                    exchange: Some(ExchangeMic::parse("XNAS").unwrap()),
                    currency: None,
                    asset_class: Some(AssetClass::Eq),
                    issuer_lei: None,
                    issuer_open_data_id: None,
                    state: ResolutionState::DeterministicVerified,
                    source: prov("openfigi"),
                    known_at: t_change,
                    superseded_known_at: None,
                },
            ],
            aliases: vec![
                // FB open version, superseded when close was learned at t_learned (late-learned close!)
                StoredAlias {
                    version_id: 1,
                    alias: TickerAlias {
                        lineage: fb_lineage,
                        namespace: ns.clone(),
                        symbol: "FB".into(),
                        canonical_figi: meta_figi.clone(),
                        valid_from: t_open,
                        valid_to: None,
                        known_at: t_open,
                        superseded_known_at: Some(t_learned),
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::TickerExchangeUnique,
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
                // FB closing version learned late at t_learned with valid_to = t_change < t_learned
                StoredAlias {
                    version_id: 2,
                    alias: TickerAlias {
                        lineage: fb_lineage,
                        namespace: ns.clone(),
                        symbol: "FB".into(),
                        canonical_figi: meta_figi.clone(),
                        valid_from: t_open,
                        valid_to: Some(t_change),
                        known_at: t_learned,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::TickerExchangeUnique,
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
                // META from t_change onwards
                StoredAlias {
                    version_id: 3,
                    alias: TickerAlias {
                        lineage: meta_lineage,
                        namespace: ns.clone(),
                        symbol: "META".into(),
                        canonical_figi: meta_figi.clone(),
                        valid_from: t_change,
                        valid_to: None,
                        known_at: t_change,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::TickerExchangeUnique,
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
                // Ticker reuse: REUS -> meta_figi [t_open, t_change), REUS -> other_figi [t_change, ∞)
                StoredAlias {
                    version_id: 4,
                    alias: TickerAlias {
                        lineage: reuse_a,
                        namespace: ns.clone(),
                        symbol: "REUS".into(),
                        canonical_figi: meta_figi.clone(),
                        valid_from: t_open,
                        valid_to: Some(t_change),
                        known_at: t_open,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::TickerExchangeUnique,
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
                StoredAlias {
                    version_id: 5,
                    alias: TickerAlias {
                        lineage: reuse_b,
                        namespace: ns,
                        symbol: "REUS".into(),
                        canonical_figi: other_figi.clone(),
                        valid_from: t_change,
                        valid_to: None,
                        known_at: t_change,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::TickerExchangeUnique,
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
            ],
            entities: vec![],
            screenings: vec![],
        };
        let idx = RosettaIndex::from_snapshot(snap).unwrap();

        let lookup = |sym: &str, at: Timestamp| {
            idx.resolve(
                &IdentityLookup::new(
                    sym,
                    LookupHint::User {
                        exchange: Some(ExchangeToken::FigiExch(us.clone())),
                    },
                    None,
                    at,
                )
                .unwrap(),
            )
        };

        // Before change: FB -> meta_figi, META -> NotFound
        match lookup("FB", ts("2022-06-08T12:00:00Z")) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, meta_figi),
            other => panic!("expected Resolved, got {other:?}"),
        }
        assert_eq!(
            lookup("META", ts("2022-06-08T12:00:00Z")),
            IdentityResolution::NotFound
        );

        // Late-learned close look-ahead guard: at t = 2022-06-10 (between t_change and t_learned),
        // FB's closing version is NOT yet known, so the prior open version still resolves!
        match lookup("FB", ts("2022-06-10T00:00:00Z")) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, meta_figi),
            other => panic!("late-learned close leaked look-ahead: {other:?}"),
        }
        // Once t_learned arrives, FB is closed for as_of >= t_learned
        assert_eq!(lookup("FB", t_learned), IdentityResolution::NotFound);
        match lookup("META", t_learned) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, meta_figi),
            other => panic!("expected META resolved: {other:?}"),
        }

        // Ticker reuse before and after t_change
        match lookup("REUS", ts("2022-01-01T00:00:00Z")) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, meta_figi),
            other => panic!("expected old REUS: {other:?}"),
        }
        match lookup("REUS", ts("2023-01-01T00:00:00Z")) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, other_figi),
            other => panic!("expected new REUS: {other:?}"),
        }
    }

    #[test]
    fn promotion_and_attribute_lookahead_with_fixed_clock() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let t2 = ts("2025-02-01T00:00:00Z");
        let t3 = ts("2025-03-01T00:00:00Z");
        let t4 = ts("2025-04-01T00:00:00Z");

        let f = figi("BBG000B9XRY4");
        let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
        let ns_vendor = AliasNamespace::Vendor(prov("brapi"));
        let lineage = AliasLineage::compute(&ns_vendor, "PETR4", &f, t1);

        let snap = RosettaSnapshot {
            generation: Generation(2),
            instruments: vec![
                InstrumentRecord {
                    family: FigiFamily::canonical_only(f.clone()),
                    name: Some("Petrobras".into()),
                    security_type: None,
                    security_type2: None,
                    isin: None,
                    cusip: None,
                    sedol: None,
                    exchange: None,
                    currency: None,
                    asset_class: Some(AssetClass::Eq),
                    issuer_lei: None,
                    issuer_open_data_id: None,
                    state: ResolutionState::DeterministicVerified,
                    source: prov("openfigi"),
                    known_at: t1,
                    superseded_known_at: Some(t3),
                },
                InstrumentRecord {
                    family: FigiFamily::canonical_only(f.clone()),
                    name: Some("Petrobras".into()),
                    security_type: None,
                    security_type2: None,
                    isin: None,
                    cusip: None,
                    sedol: None,
                    exchange: None,
                    currency: None,
                    asset_class: Some(AssetClass::Eq),
                    issuer_lei: Some(lei.clone()),
                    issuer_open_data_id: None,
                    state: ResolutionState::DeterministicVerified,
                    source: prov("gleif"),
                    known_at: t3,
                    superseded_known_at: None,
                },
            ],
            aliases: vec![
                StoredAlias {
                    version_id: 1,
                    alias: TickerAlias {
                        lineage,
                        namespace: ns_vendor.clone(),
                        symbol: "PETR4".into(),
                        canonical_figi: f.clone(),
                        valid_from: t1,
                        valid_to: None,
                        known_at: t1,
                        superseded_known_at: Some(t3),
                        state: ResolutionState::Pending,
                        evidence: ResolutionEvidence::AmbiguousCandidates { n: 2 },
                        confidence: Some(0.5),
                        source: prov("openfigi"),
                    },
                },
                StoredAlias {
                    version_id: 2,
                    alias: TickerAlias {
                        lineage,
                        namespace: ns_vendor,
                        symbol: "PETR4".into(),
                        canonical_figi: f.clone(),
                        valid_from: t1,
                        valid_to: None,
                        known_at: t3,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::TickerExchangeUnique,
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
            ],
            entities: vec![
                EntityProfile {
                    entity_key: EntityKey(10),
                    open_data_id: None,
                    lei: Some(lei.clone()),
                    cnpj: None,
                    cvm_code: None,
                    sec_cik: None,
                    legal_name: "Example Issuer".into(),
                    jurisdiction: Some("BR".into()),
                    registration_status: Some(GleifRegistrationStatus::Issued),
                    parents: GleifParentLinks::default(),
                    sanctions: None,
                    state: ResolutionState::DeterministicVerified,
                    known_at: t1,
                    superseded_known_at: Some(t3),
                },
                EntityProfile {
                    entity_key: EntityKey(10),
                    open_data_id: None,
                    lei: Some(lei.clone()),
                    cnpj: None,
                    cvm_code: None,
                    sec_cik: None,
                    legal_name: "Example Issuer".into(),
                    jurisdiction: Some("BR".into()),
                    registration_status: Some(GleifRegistrationStatus::Lapsed),
                    parents: GleifParentLinks::default(),
                    sanctions: None,
                    state: ResolutionState::DeterministicVerified,
                    known_at: t3,
                    superseded_known_at: None,
                },
            ],
            screenings: vec![],
        };

        let idx = RosettaIndex::from_snapshot(snap).unwrap();
        let q_t2 =
            IdentityLookup::new("PETR4", LookupHint::Vendor(prov("brapi")), None, t2).unwrap();
        let q_t4 =
            IdentityLookup::new("PETR4", LookupHint::Vendor(prov("brapi")), None, t4).unwrap();

        assert_eq!(
            idx.resolve(&q_t2),
            IdentityResolution::Ambiguous { candidates: 1 }
        );
        assert!(idx
            .resolve_vendor_ticker_at(&prov("brapi"), "PETR4", t2)
            .is_none());

        match idx.resolve(&q_t4) {
            IdentityResolution::Resolved(r) => {
                assert_eq!(r.family.canonical, f);
                assert_eq!(r.issuer_lei, Some(lei.clone()));
            }
            other => panic!("expected resolved at t4: {other:?}"),
        }

        // Instrument issuer_lei learned at t3 is absent at t2
        assert_eq!(idx.instrument_record_at(&f, t2).unwrap().issuer_lei, None);
        assert_eq!(
            idx.instrument_record_at(&f, t4).unwrap().issuer_lei,
            Some(lei.clone())
        );

        // Registration status ISSUED -> LAPSED at t3 is invisible at t2
        assert_eq!(
            idx.entity_profile_at(&lei, t2).unwrap().registration_status,
            Some(GleifRegistrationStatus::Issued)
        );
        assert_eq!(
            idx.entity_profile_at(&lei, t4).unwrap().registration_status,
            Some(GleifRegistrationStatus::Lapsed)
        );
    }

    #[test]
    fn identifier_conflict_never_supersedes_and_increments_counter() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let t2 = ts("2025-02-01T00:00:00Z");
        let us = FigiExchCode::parse("US").unwrap();
        let ns = AliasNamespace::Isin(us);
        let f1 = figi("BBG000B9XRY4");
        let f2 = figi("BBG000BLNNH6");
        let lineage = AliasLineage::compute(&ns, "US0378331005", &f1, t1);
        let idx = RosettaIndex::from_snapshot(RosettaSnapshot {
            generation: Generation(1),
            instruments: vec![],
            aliases: vec![StoredAlias {
                version_id: 1,
                alias: TickerAlias {
                    lineage,
                    namespace: ns.clone(),
                    symbol: "US0378331005".into(),
                    canonical_figi: f1,
                    valid_from: t1,
                    valid_to: None,
                    known_at: t1,
                    superseded_known_at: None,
                    state: ResolutionState::DeterministicVerified,
                    evidence: ResolutionEvidence::ExactIdentifier {
                        id_type: IdentifierKind::Isin,
                    },
                    confidence: None,
                    source: prov("openfigi"),
                },
            }],
            entities: vec![],
            screenings: vec![],
        })
        .unwrap();

        assert_eq!(idx.conflicts_total(), 0);
        let batch = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![AliasObservation {
                    namespace: ns,
                    symbol: "US0378331005".into(),
                    canonical_figi: f2,
                    valid_from: t2,
                    valid_to: None,
                    evidence: ResolutionEvidence::ExactIdentifier {
                        id_type: IdentifierKind::Isin,
                    },
                    confidence: None,
                    source: prov("openfigi"),
                }],
            },
            t2,
        );
        assert_eq!(idx.conflicts_total(), 1);
        assert_eq!(batch.len(), 1);
        match &batch.0[0] {
            RosettaWriteOp::OpenAlias(a) => {
                assert_eq!(a.state, ResolutionState::Pending);
                assert_eq!(a.evidence, ResolutionEvidence::ConflictDetected);
            }
            other => panic!("expected ConflictDetected OpenAlias, got {other:?}"),
        }
    }

    #[test]
    fn multi_composite_isin_scoping_and_exchange_canonicalization() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let us = FigiExchCode::parse("US").unwrap();
        let gr = FigiExchCode::parse("GR").unwrap();
        let f_us = figi("BBG000B9XRY4");
        let f_us_exch = figi("BBG000B9Y5X2");
        let f_gr = figi("BBG000DGZJ27");

        let idx = RosettaIndex::from_snapshot(RosettaSnapshot {
            generation: Generation(1),
            instruments: vec![],
            aliases: vec![
                StoredAlias {
                    version_id: 1,
                    alias: TickerAlias {
                        lineage: AliasLineage::compute(
                            &AliasNamespace::Isin(us.clone()),
                            "US0378331005",
                            &f_us,
                            t1,
                        ),
                        namespace: AliasNamespace::Isin(us),
                        symbol: "US0378331005".into(),
                        canonical_figi: f_us.clone(),
                        valid_from: t1,
                        valid_to: None,
                        known_at: t1,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::ExactIdentifier {
                            id_type: IdentifierKind::Isin,
                        },
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
                StoredAlias {
                    version_id: 2,
                    alias: TickerAlias {
                        lineage: AliasLineage::compute(
                            &AliasNamespace::Isin(gr.clone()),
                            "US0378331005",
                            &f_gr,
                            t1,
                        ),
                        namespace: AliasNamespace::Isin(gr),
                        symbol: "US0378331005".into(),
                        canonical_figi: f_gr.clone(),
                        valid_from: t1,
                        valid_to: None,
                        known_at: t1,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::ExactIdentifier {
                            id_type: IdentifierKind::Isin,
                        },
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
                StoredAlias {
                    version_id: 3,
                    alias: TickerAlias {
                        lineage: AliasLineage::compute(
                            &AliasNamespace::FigiAlias,
                            f_us_exch.as_str(),
                            &f_us,
                            t1,
                        ),
                        namespace: AliasNamespace::FigiAlias,
                        symbol: f_us_exch.as_str().to_owned(),
                        canonical_figi: f_us.clone(),
                        valid_from: t1,
                        valid_to: None,
                        known_at: t1,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::ExactIdentifier {
                            id_type: IdentifierKind::Figi,
                        },
                        confidence: None,
                        source: prov("openfigi"),
                    },
                },
            ],
            entities: vec![],
            screenings: vec![],
        })
        .unwrap();

        // Unscoped ISIN -> Ambiguous { candidates: 2 }
        assert_eq!(
            idx.resolve(
                &IdentityLookup::new(
                    "US0378331005",
                    LookupHint::User { exchange: None },
                    None,
                    t1,
                )
                .unwrap()
            ),
            IdentityResolution::Ambiguous { candidates: 2 }
        );

        // US / XNAS -> US composite
        for tok in ["US", "XNAS"] {
            let q = IdentityLookup::new(
                "US0378331005",
                LookupHint::User {
                    exchange: Some(classify_exchange_token(tok)),
                },
                None,
                t1,
            )
            .unwrap();
            match idx.resolve(&q) {
                IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, f_us, "{tok}"),
                other => panic!("{tok}: {other:?}"),
            }
        }

        // XETR / GY / GR -> German composite
        for tok in ["XETR", "GY", "GR"] {
            let q = IdentityLookup::new(
                "US0378331005",
                LookupHint::User {
                    exchange: Some(classify_exchange_token(tok)),
                },
                None,
                t1,
            )
            .unwrap();
            match idx.resolve(&q) {
                IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, f_gr, "{tok}"),
                other => panic!("{tok}: {other:?}"),
            }
        }

        // Known exchange-level FIGI canonicalizes to composite
        let q_figi = IdentityLookup::new(
            f_us_exch.as_str(),
            LookupHint::User { exchange: None },
            None,
            t1,
        )
        .unwrap();
        match idx.resolve(&q_figi) {
            IdentityResolution::Resolved(r) => {
                assert_eq!(r.family.canonical, f_us);
                assert_eq!(
                    r.evidence,
                    ResolutionEvidence::ExactIdentifier {
                        id_type: IdentifierKind::Figi
                    }
                );
            }
            other => panic!("expected canonicalized FIGI, got {other:?}"),
        }

        // Unknown valid FIGI -> CanonicalInput with asset_class: None
        let unknown_figi = figi("BBG000BLNNH6");
        let q_unk = IdentityLookup::new(
            unknown_figi.as_str(),
            LookupHint::User { exchange: None },
            None,
            t1,
        )
        .unwrap();
        match idx.resolve(&q_unk) {
            IdentityResolution::Resolved(r) => {
                assert_eq!(r.family.canonical, unknown_figi);
                assert_eq!(r.evidence, ResolutionEvidence::CanonicalInput);
                assert_eq!(r.asset_class, None);
            }
            other => panic!("expected CanonicalInput, got {other:?}"),
        }
    }

    #[test]
    fn plan_upsert_property_only_emits_d3_ops_and_exact_revise_known_at() {
        let mut seed = 0x5EED_CAFE_1234_5678u64;
        let mut next_u64 = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        let figis = [
            figi("BBG000B9XRY4"),
            figi("BBG000BLNNH6"),
            figi("BBG000MM2P62"),
        ];
        let us = FigiExchCode::parse("US").unwrap();
        let ns_list = [
            AliasNamespace::FigiExchCode(us.clone()),
            AliasNamespace::Vendor(prov("brapi")),
            AliasNamespace::Isin(us),
        ];

        let mut idx = RosettaIndex::empty();
        let mut next_vid = 1i64;
        for step in 0..80u64 {
            let now = Timestamp::from_second(1_700_000_000 + (step as i64) * 3_600).unwrap();
            let ns = &ns_list[(next_u64() as usize) % ns_list.len()];
            let sym = if matches!(ns, AliasNamespace::Isin(_)) {
                "US0378331005".to_owned()
            } else {
                format!("SYM{}", next_u64() % 4)
            };
            let target = figis[(next_u64() as usize) % figis.len()].clone();
            let ev = match next_u64() % 4 {
                0 => ResolutionEvidence::TickerExchangeUnique,
                1 => ResolutionEvidence::ExactIdentifier {
                    id_type: IdentifierKind::Isin,
                },
                2 => ResolutionEvidence::AmbiguousCandidates { n: 2 },
                _ => ResolutionEvidence::FuzzyName { score_milli: 800 },
            };
            let batch = idx.plan_upsert(
                ResolutionObservation::InstrumentAndAliases {
                    instrument: None,
                    aliases: vec![AliasObservation {
                        namespace: ns.clone(),
                        symbol: sym,
                        canonical_figi: target,
                        valid_from: now,
                        valid_to: None,
                        evidence: ev,
                        confidence: Some(0.5),
                        source: prov("openfigi"),
                    }],
                },
                now,
            );
            let mut delta_aliases = Vec::new();
            for op in &batch.0 {
                match op {
                    RosettaWriteOp::ReviseAlias { at, next, .. } => {
                        assert_eq!(next.known_at, *at);
                        assert_eq!(*at, now);
                        assert!(next.superseded_known_at.is_none());
                        delta_aliases.push(StoredAlias {
                            version_id: next_vid,
                            alias: next.clone(),
                        });
                        next_vid += 1;
                    }
                    RosettaWriteOp::OpenAlias(a) => {
                        assert_eq!(a.known_at, now);
                        assert!(a.superseded_known_at.is_none());
                        delta_aliases.push(StoredAlias {
                            version_id: next_vid,
                            alias: a.clone(),
                        });
                        next_vid += 1;
                    }
                    RosettaWriteOp::PutInstrumentVersion { at, record } => {
                        assert_eq!(record.known_at, *at);
                    }
                    RosettaWriteOp::PutEntityVersion { at, profile } => {
                        assert_eq!(profile.known_at, *at);
                    }
                    RosettaWriteOp::AppendParentLinks { .. }
                    | RosettaWriteOp::AppendScreening(_)
                    | RosettaWriteOp::PutNegative { .. }
                    | RosettaWriteOp::TouchValidated { .. } => {}
                }
            }
            if !delta_aliases.is_empty() {
                idx.apply_delta(RosettaDelta {
                    generation: Generation(step + 1),
                    instruments: vec![],
                    aliases: delta_aliases,
                    entities: vec![],
                    screenings: vec![],
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn shared_rosetta_index_handles_poisoned_lock_without_panicking() {
        let shared = SharedRosettaIndex::empty();
        shared.poison_for_test();
        let err = shared.try_load().unwrap_err();
        assert_eq!(err, CoreError::Provider(LOCK_POISONED_MSG.into()));
        let err = shared
            .resolve_vendor_ticker(&prov("brapi"), "PETR4")
            .unwrap_err();
        assert_eq!(err, CoreError::Provider(LOCK_POISONED_MSG.into()));
        let err = shared.apply_delta(RosettaDelta::default()).unwrap_err();
        assert_eq!(err, CoreError::Provider(LOCK_POISONED_MSG.into()));
        // Non-fallible load falls back safely without panicking
        let _ = shared.load();
    }
}
