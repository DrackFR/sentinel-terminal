//! Pure in-memory point-in-time Rosetta resolver (`RosettaIndex` & `SharedRosettaIndex`,
//! SPEC-0025 §4.1.9).
//!
//! RAM layout (gate P3, §5): alias versions are grouped in one bucket per normalized symbol,
//! so the symbol string is stored once and the bucket doubles as the secondary index for
//! unscoped ticker and identifier lookups. Namespaces, sources and evidence values are
//! interned once per index. Instrument and entity versions live in sorted `Vec`s (no
//! hash-map slack, no duplicated key strings) searched through a contiguous fixed-width
//! prefix-key column (cache-friendly binary search, gate P1).

use std::cmp::Ordering as CmpOrdering;
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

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
use crate::rosetta::exchange::mic_for_exch_code;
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
const INTERNER_FULL_MSG: &str = "rosetta index interner capacity exceeded";

/// Compact in-memory alias version. The namespace, source and evidence are interned ids and
/// the symbol is the key of the owning bucket, so no string is duplicated per version.
#[derive(Debug, Clone)]
struct AliasVersion {
    version_id: i64,
    lineage: AliasLineage,
    canonical_figi: Figi,
    valid_from: Timestamp,
    valid_to: Option<Timestamp>,
    known_at: Timestamp,
    superseded_known_at: Option<Timestamp>,
    confidence: Option<f32>,
    ns: u32,
    source: u16,
    evidence: u16,
    state: ResolutionState,
}

impl AliasVersion {
    const fn is_current(&self) -> bool {
        self.superseded_known_at.is_none()
    }

    fn is_verified(&self) -> bool {
        self.state == ResolutionState::DeterministicVerified
    }

    /// Same two-axis predicate as [`TickerAlias::is_visible_as_of`].
    fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of
            && self.superseded_known_at.is_none_or(|s| s > as_of)
            && self.valid_from <= as_of
            && self.valid_to.is_none_or(|v| v > as_of)
    }
}

/// Prefix width of the instrument search column (a FIGI is exactly 12 bytes).
const FIGI_KEY: usize = 12;
/// Prefix width of the entity search column (an LEI is exactly 20 bytes).
const LEI_KEY: usize = 20;

/// Zero-padded first `N` bytes of `s`. For strings sorted by full value the prefix keys are
/// non-decreasing, so a binary search over them finds the candidate range, which is then
/// confirmed by a full comparison.
fn prefix_key<const N: usize>(s: &str) -> [u8; N] {
    let mut key = [0u8; N];
    for (dst, src) in key.iter_mut().zip(s.bytes()) {
        *dst = src;
    }
    key
}

/// Pure in-memory bitemporal entity master index implementing [`EntityResolver`] with no I/O.
#[derive(Debug)]
pub struct RosettaIndex {
    /// One bucket per normalized symbol: every version across namespaces, sorted by
    /// `(ns, valid_from, known_at)`.
    aliases: HashMap<Box<str>, Vec<AliasVersion>>,
    namespaces: Vec<AliasNamespace>,
    namespace_ids: HashMap<AliasNamespace, u32>,
    sources: Vec<ProviderId>,
    evidences: Vec<ResolutionEvidence>,
    /// Sorted by `(canonical FIGI, known_at)`.
    instruments: Vec<InstrumentRecord>,
    /// `prefix_key` of each `instruments[i].family.canonical` (same order).
    instrument_keys: Vec<[u8; FIGI_KEY]>,
    /// Versions carrying an LEI, sorted by `(lei, known_at, entity_key)`.
    entities: Vec<EntityProfile>,
    /// `prefix_key` of each `entities[i].lei` (same order).
    entity_keys: Vec<[u8; LEI_KEY]>,
    /// OpenData-only versions (no LEI), sorted by `(open_data_id, known_at, entity_key)`.
    entities_without_lei: Vec<EntityProfile>,
    screenings: HashMap<ScreeningSubject, Vec<ScreeningRecord>>,
    generation: Generation,
    conflicts_total: AtomicU64,
}

impl Clone for RosettaIndex {
    fn clone(&self) -> Self {
        Self {
            aliases: self.aliases.clone(),
            namespaces: self.namespaces.clone(),
            namespace_ids: self.namespace_ids.clone(),
            sources: self.sources.clone(),
            evidences: self.evidences.clone(),
            instruments: self.instruments.clone(),
            instrument_keys: self.instrument_keys.clone(),
            entities: self.entities.clone(),
            entity_keys: self.entity_keys.clone(),
            entities_without_lei: self.entities_without_lei.clone(),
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

/// `a` starts before the exclusive end `end` (`None` = open).
fn starts_before(a: Timestamp, end: Option<Timestamp>) -> bool {
    end.is_none_or(|e| a < e)
}

/// Heap estimate of a hashbrown table: buckets × (slot + 1 control byte) + one group of
/// trailing control bytes.
fn map_table_bytes(capacity: usize, slot: usize) -> usize {
    if capacity == 0 {
        return 0;
    }
    let buckets = if capacity < 8 {
        (capacity + 1).next_power_of_two()
    } else {
        (capacity.div_ceil(7) * 8).next_power_of_two()
    };
    buckets * (slot + 1) + 16
}

fn cmp_instrument(a: &InstrumentRecord, b: &InstrumentRecord) -> CmpOrdering {
    a.family
        .canonical
        .as_str()
        .cmp(b.family.canonical.as_str())
        .then(a.known_at.cmp(&b.known_at))
}

fn lei_key(p: &EntityProfile) -> &str {
    p.lei.as_ref().map_or("", Lei::as_str)
}

fn od_key(p: &EntityProfile) -> &str {
    p.open_data_id.as_ref().map_or("", OpenDataId::as_str)
}

/// Appends `fresh` rows, stable-sorts and keeps the LAST row of every equal key (a newer
/// row replaces the one already loaded with the same version key).
fn merge_sorted<T>(
    rows: &mut Vec<T>,
    fresh: Vec<T>,
    cmp: impl Fn(&T, &T) -> CmpOrdering,
    same: impl Fn(&T, &T) -> bool,
) {
    if fresh.is_empty() {
        return;
    }
    rows.extend(fresh);
    rows.sort_by(&cmp);
    rows.dedup_by(|later, kept| {
        if same(later, kept) {
            std::mem::swap(later, kept);
            true
        } else {
            false
        }
    });
    rows.shrink_to_fit();
}

impl RosettaIndex {
    /// Constructs an empty index at generation 0.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            aliases: HashMap::new(),
            namespaces: Vec::new(),
            namespace_ids: HashMap::new(),
            sources: Vec::new(),
            evidences: Vec::new(),
            instruments: Vec::new(),
            instrument_keys: Vec::new(),
            entities: Vec::new(),
            entity_keys: Vec::new(),
            entities_without_lei: Vec::new(),
            screenings: HashMap::new(),
            generation: Generation(0),
            conflicts_total: AtomicU64::new(0),
        }
    }

    /// Builds an index from a full snapshot, validating every CFR, alias, entity and
    /// screening invariant.
    pub fn from_snapshot(s: RosettaSnapshot) -> Result<Self, CoreError> {
        let mut idx = Self {
            generation: s.generation,
            ..Self::empty()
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
        // Validate every row first so a rejected delta leaves `self` untouched.
        for rec in &instruments {
            rec.validate()?;
        }
        for stored in &aliases {
            stored.alias.validate()?;
        }
        for profile in &entities {
            profile.validate()?;
        }
        for rec in &screenings {
            rec.validate()?;
        }

        if !instruments.is_empty() {
            merge_sorted(
                &mut self.instruments,
                instruments,
                cmp_instrument,
                |a, b| cmp_instrument(a, b) == CmpOrdering::Equal,
            );
            self.instrument_keys = self
                .instruments
                .iter()
                .map(|r| prefix_key(r.family.canonical.as_str()))
                .collect();
        }

        if !aliases.is_empty() {
            self.merge_aliases(aliases)?;
        }

        let (with_lei, without_lei): (Vec<EntityProfile>, Vec<EntityProfile>) =
            entities.into_iter().partition(|p| p.lei.is_some());
        let cmp_lei = |a: &EntityProfile, b: &EntityProfile| {
            lei_key(a)
                .cmp(lei_key(b))
                .then(a.known_at.cmp(&b.known_at))
                .then(a.entity_key.cmp(&b.entity_key))
        };
        if !with_lei.is_empty() {
            merge_sorted(&mut self.entities, with_lei, cmp_lei, |a, b| {
                cmp_lei(a, b) == CmpOrdering::Equal
            });
            self.entity_keys = self
                .entities
                .iter()
                .map(|p| prefix_key(lei_key(p)))
                .collect();
        }
        let cmp_od = |a: &EntityProfile, b: &EntityProfile| {
            od_key(a)
                .cmp(od_key(b))
                .then(a.known_at.cmp(&b.known_at))
                .then(a.entity_key.cmp(&b.entity_key))
        };
        merge_sorted(
            &mut self.entities_without_lei,
            without_lei,
            cmp_od,
            |a, b| cmp_od(a, b) == CmpOrdering::Equal,
        );

        for rec in screenings {
            let list = self
                .screenings
                .entry(rec.subject.clone())
                .or_insert_with(|| Vec::with_capacity(1));
            if !list.contains(&rec) {
                list.push(rec);
                list.sort_by_key(|r| r.known_at);
            }
        }

        Ok(())
    }

    fn merge_aliases(&mut self, aliases: Vec<StoredAlias>) -> Result<(), CoreError> {
        self.aliases.reserve(aliases.len());
        for StoredAlias { version_id, alias } in aliases {
            let TickerAlias {
                lineage,
                namespace,
                symbol,
                canonical_figi,
                valid_from,
                valid_to,
                known_at,
                superseded_known_at,
                state,
                evidence,
                confidence,
                source,
            } = alias;
            let version = AliasVersion {
                version_id,
                lineage,
                canonical_figi,
                valid_from,
                valid_to,
                known_at,
                superseded_known_at,
                confidence,
                ns: self.intern_namespace(namespace)?,
                source: self.intern_source(source)?,
                evidence: self.intern_evidence(evidence)?,
                state,
            };
            match self.aliases.get_mut(symbol.as_str()) {
                Some(versions) => upsert_alias_version(versions, version),
                None => {
                    self.aliases.insert(symbol.into_boxed_str(), vec![version]);
                }
            }
        }
        for versions in self.aliases.values_mut() {
            versions.shrink_to_fit();
        }
        self.aliases.shrink_to_fit();
        self.namespaces.shrink_to_fit();
        self.namespace_ids.shrink_to_fit();
        self.sources.shrink_to_fit();
        self.evidences.shrink_to_fit();
        Ok(())
    }

    fn intern_namespace(&mut self, ns: AliasNamespace) -> Result<u32, CoreError> {
        if let Some(&id) = self.namespace_ids.get(&ns) {
            return Ok(id);
        }
        let id = u32::try_from(self.namespaces.len())
            .map_err(|_| CoreError::InvalidAdjustment(INTERNER_FULL_MSG.into()))?;
        self.namespaces.push(ns.clone());
        self.namespace_ids.insert(ns, id);
        Ok(id)
    }

    fn intern_source(&mut self, source: ProviderId) -> Result<u16, CoreError> {
        if let Some(pos) = self.sources.iter().position(|s| *s == source) {
            return u16::try_from(pos)
                .map_err(|_| CoreError::InvalidAdjustment(INTERNER_FULL_MSG.into()));
        }
        let id = u16::try_from(self.sources.len())
            .map_err(|_| CoreError::InvalidAdjustment(INTERNER_FULL_MSG.into()))?;
        self.sources.push(source);
        Ok(id)
    }

    fn intern_evidence(&mut self, evidence: ResolutionEvidence) -> Result<u16, CoreError> {
        if let Some(pos) = self.evidences.iter().position(|e| *e == evidence) {
            return u16::try_from(pos)
                .map_err(|_| CoreError::InvalidAdjustment(INTERNER_FULL_MSG.into()));
        }
        let id = u16::try_from(self.evidences.len())
            .map_err(|_| CoreError::InvalidAdjustment(INTERNER_FULL_MSG.into()))?;
        self.evidences.push(evidence);
        Ok(id)
    }

    fn bucket(&self, sym: &str) -> &[AliasVersion] {
        self.aliases.get(sym).map_or(&[], Vec::as_slice)
    }

    /// Versions of `(ns, sym)` in `(valid_from, known_at)` order.
    fn ns_versions<'a>(
        &'a self,
        ns: &AliasNamespace,
        sym: &str,
    ) -> impl DoubleEndedIterator<Item = &'a AliasVersion> + 'a {
        let id = self.namespace_ids.get(ns).copied();
        let bucket = if id.is_some() { self.bucket(sym) } else { &[] };
        bucket.iter().filter(move |v| Some(v.ns) == id)
    }

    /// Rebuilds the public [`StoredAlias`] form of one compact version.
    fn materialize(&self, sym: &str, v: &AliasVersion) -> Option<StoredAlias> {
        Some(StoredAlias {
            version_id: v.version_id,
            alias: TickerAlias {
                lineage: v.lineage,
                namespace: self.namespaces.get(v.ns as usize)?.clone(),
                symbol: sym.to_owned(),
                canonical_figi: v.canonical_figi.clone(),
                valid_from: v.valid_from,
                valid_to: v.valid_to,
                known_at: v.known_at,
                superseded_known_at: v.superseded_known_at,
                state: v.state,
                evidence: self.evidences.get(usize::from(v.evidence))?.clone(),
                confidence: v.confidence,
                source: self.sources.get(usize::from(v.source))?.clone(),
            },
        })
    }

    /// Every stored version of `(ns, sym)`, in `(valid_from, known_at)` order.
    fn stored_versions(&self, ns: &AliasNamespace, sym: &str) -> Vec<StoredAlias> {
        self.ns_versions(ns, sym)
            .filter_map(|v| self.materialize(sym, v))
            .collect()
    }

    fn instrument_versions(&self, figi: &Figi) -> &[InstrumentRecord] {
        let full = figi.as_str();
        let key = prefix_key::<FIGI_KEY>(full);
        let lo = self.instrument_keys.partition_point(|k| *k < key);
        let rows = self.instruments.get(lo..).unwrap_or(&[]);
        let skip = rows
            .iter()
            .take_while(|r| r.family.canonical.as_str() < full)
            .count();
        let rows = rows.get(skip..).unwrap_or(&[]);
        let len = rows
            .iter()
            .take_while(|r| r.family.canonical.as_str() == full)
            .count();
        rows.get(..len).unwrap_or(&[])
    }

    fn entity_versions(&self, lei: &Lei) -> &[EntityProfile] {
        let full = lei.as_str();
        let key = prefix_key::<LEI_KEY>(full);
        let lo = self.entity_keys.partition_point(|k| *k < key);
        let rows = self.entities.get(lo..).unwrap_or(&[]);
        let skip = rows.iter().take_while(|p| lei_key(p) < full).count();
        let rows = rows.get(skip..).unwrap_or(&[]);
        let len = rows.iter().take_while(|p| lei_key(p) == full).count();
        rows.get(..len).unwrap_or(&[])
    }

    fn current_entity_by_open_data(&self, od: &OpenDataId) -> Option<&EntityProfile> {
        let key = od.as_str();
        let lo = self
            .entities_without_lei
            .partition_point(|p| od_key(p) < key);
        let rows = self.entities_without_lei.get(lo..).unwrap_or(&[]);
        let len = rows.partition_point(|p| od_key(p) == key);
        rows.get(..len)
            .unwrap_or(&[])
            .iter()
            .rev()
            .find(|p| p.superseded_known_at.is_none())
            .or_else(|| {
                self.entities.iter().find(|p| {
                    p.superseded_known_at.is_none() && p.open_data_id.as_ref() == Some(od)
                })
            })
    }

    /// The CURRENT (not superseded) stored version of the entity `profile` describes: by LEI
    /// first, else by OpenDataId. This is the version [`RosettaIndex::plan_upsert`] compares
    /// an `Entity` observation against, so callers that need the same comparison (for example
    /// whether freshly fetched parent links differ) read exactly the same row.
    #[must_use]
    pub fn current_entity_for(&self, profile: &EntityProfile) -> Option<&EntityProfile> {
        profile
            .lei
            .as_ref()
            .and_then(|lei| {
                self.entity_versions(lei)
                    .iter()
                    .rev()
                    .find(|v| v.superseded_known_at.is_none())
            })
            .or_else(|| {
                profile
                    .open_data_id
                    .as_ref()
                    .and_then(|od| self.current_entity_by_open_data(od))
            })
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
        self.instrument_versions(&canonical)
            .iter()
            .rev()
            .find(|rec| rec.is_visible_as_of(as_of))
    }

    /// Canonicalizes a FIGI through any visible verified `FigiAlias` at `as_of`.
    #[must_use]
    pub fn canonicalize_figi_at(&self, figi: &Figi, as_of: Timestamp) -> Figi {
        self.ns_versions(&AliasNamespace::FigiAlias, figi.as_str())
            .rev()
            .find(|v| v.is_verified() && v.is_visible_as_of(as_of))
            .map_or_else(|| figi.clone(), |hit| hit.canonical_figi.clone())
    }

    /// Point-in-time entity profile for `lei`.
    #[must_use]
    pub fn entity_profile_at(&self, lei: &Lei, as_of: Timestamp) -> Option<&EntityProfile> {
        self.entity_versions(lei)
            .iter()
            .rev()
            .find(|p| p.is_visible_as_of(as_of))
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
        let hit = self
            .ns_versions(&AliasNamespace::Vendor(provider.clone()), &norm)
            .rev()
            .find(|v| v.is_verified() && v.is_visible_as_of(at))?;
        Some(VendorTickerMapping {
            provider: provider.clone(),
            figi: hit.canonical_figi.clone(),
            confidence: hit.confidence,
            state: hit.state,
            vendor_symbol: norm,
        })
    }

    /// Namespace ids to consult for `q`, in priority order.
    fn lookup_namespace_ids(
        &self,
        q: &IdentityLookup,
        class: SymbolClass,
        bucket: &[AliasVersion],
    ) -> Vec<u32> {
        let unscoped = |keep: &dyn Fn(&AliasNamespace) -> bool| {
            let mut ids: Vec<u32> = Vec::new();
            for v in bucket {
                if ids.last() != Some(&v.ns) && self.namespaces.get(v.ns as usize).is_some_and(keep)
                {
                    ids.push(v.ns);
                }
            }
            ids
        };
        let identifier = |kind: IdentifierKind| {
            unscoped(&|ns: &AliasNamespace| ns.identifier_scope().is_some_and(|(k, _)| k == kind))
        };
        match (&q.namespace_hint, class) {
            (LookupHint::User { exchange: None }, SymbolClass::Isin) => {
                identifier(IdentifierKind::Isin)
            }
            (LookupHint::User { exchange: None }, SymbolClass::Cusip) => {
                identifier(IdentifierKind::Cusip)
            }
            (LookupHint::User { exchange: None }, SymbolClass::Sedol) => {
                identifier(IdentifierKind::Sedol)
            }
            (LookupHint::User { exchange: None }, SymbolClass::Ticker) => {
                unscoped(&|ns: &AliasNamespace| {
                    matches!(
                        ns,
                        AliasNamespace::ExchangeTicker(_) | AliasNamespace::FigiExchCode(_)
                    )
                })
            }
            _ => q
                .candidate_namespaces()
                .iter()
                .filter_map(|ns| self.namespace_ids.get(ns).copied())
                .collect(),
        }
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

        let bucket = self.bucket(&q.symbol);
        if bucket.is_empty() {
            return IdentityResolution::NotFound;
        }
        let ns_ids = self.lookup_namespace_ids(q, class, bucket);
        if ns_ids.is_empty() {
            return IdentityResolution::NotFound;
        }

        // Distinct canonical FIGIs (first visible verified version per FIGI wins).
        let mut verified: Vec<&AliasVersion> = Vec::new();
        let mut pending: Vec<&Figi> = Vec::new();
        for id in &ns_ids {
            for v in bucket.iter().filter(|v| v.ns == *id) {
                if !v.is_visible_as_of(q.as_of)
                    || !self.matches_asset_class(&v.canonical_figi, q.asset_class, q.as_of)
                {
                    continue;
                }
                match v.state {
                    ResolutionState::DeterministicVerified => {
                        if !verified
                            .iter()
                            .any(|w| w.canonical_figi == v.canonical_figi)
                        {
                            verified.push(v);
                        }
                    }
                    ResolutionState::Pending => {
                        if !pending.contains(&&v.canonical_figi) {
                            pending.push(&v.canonical_figi);
                        }
                    }
                    ResolutionState::Rejected => {}
                }
            }
        }

        match verified.as_slice() {
            [only] => self.build_resolved_from_alias(only, q),
            [] => {
                if pending.is_empty() {
                    IdentityResolution::NotFound
                } else {
                    IdentityResolution::Ambiguous {
                        candidates: u16::try_from(pending.len()).unwrap_or(u16::MAX),
                    }
                }
            }
            many => IdentityResolution::Ambiguous {
                candidates: u16::try_from(many.len()).unwrap_or(u16::MAX),
            },
        }
    }

    fn resolve_figi_lookup(&self, q: &IdentityLookup) -> IdentityResolution {
        let Ok(input_figi) = Figi::parse(&q.symbol) else {
            return IdentityResolution::NotFound;
        };

        // Check FigiAlias first so exchange-level/share-class FIGIs canonicalize.
        if let Some(hit) = self
            .ns_versions(&AliasNamespace::FigiAlias, &q.symbol)
            .rev()
            .find(|v| v.is_verified() && v.is_visible_as_of(q.as_of))
        {
            let canonical = &hit.canonical_figi;
            if !self.matches_asset_class(canonical, q.asset_class, q.as_of) {
                return IdentityResolution::NotFound;
            }
            return self.build_resolved_figi(
                canonical,
                ResolutionEvidence::ExactIdentifier {
                    id_type: IdentifierKind::Figi,
                },
                hit.known_at,
                q,
            );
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

    fn issuer_open_data_id(
        &self,
        inst: Option<&InstrumentRecord>,
        issuer_lei: Option<&Lei>,
        as_of: Timestamp,
    ) -> Option<OpenDataId> {
        inst.and_then(|r| r.issuer_open_data_id.clone())
            .or_else(|| {
                issuer_lei
                    .and_then(|lei| self.entity_profile_at(lei, as_of))
                    .and_then(|e| e.open_data_id.clone())
            })
    }

    fn build_resolved_from_alias(
        &self,
        v: &AliasVersion,
        q: &IdentityLookup,
    ) -> IdentityResolution {
        let (Some(namespace), Some(evidence)) = (
            self.namespaces.get(v.ns as usize),
            self.evidences.get(usize::from(v.evidence)),
        ) else {
            return IdentityResolution::NotFound;
        };
        let inst = self.instrument_record_at(&v.canonical_figi, q.as_of);
        let family = inst.map_or_else(
            || FigiFamily::canonical_only(v.canonical_figi.clone()),
            |r| r.family.clone(),
        );
        let exchange = inst
            .and_then(|r| r.exchange.clone())
            .or_else(|| match namespace {
                AliasNamespace::ExchangeTicker(m) => Some(m.clone()),
                AliasNamespace::FigiExchCode(c) => mic_for_exch_code(c),
                _ => None,
            });
        let asset_class = inst.and_then(|r| r.asset_class);
        let issuer_lei = inst.and_then(|r| r.issuer_lei.clone());
        let issuer_open_data_id = self.issuer_open_data_id(inst, issuer_lei.as_ref(), q.as_of);
        let known_at = inst.map_or(v.known_at, |r| v.known_at.max(r.known_at));
        let symbol_display = match namespace {
            AliasNamespace::FigiExchCode(c) => format!("{} {}", q.symbol, c.as_str()),
            AliasNamespace::ExchangeTicker(m) => format!("{} {}", q.symbol, m.as_str()),
            _ => q.symbol.clone(),
        };
        match ResolvedIdentity::new(
            family,
            symbol_display,
            exchange,
            asset_class,
            issuer_lei,
            issuer_open_data_id,
            evidence.clone(),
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
        let issuer_open_data_id = self.issuer_open_data_id(inst, issuer_lei.as_ref(), q.as_of);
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
    /// Never emits an in-place rewrite. Every `ReviseAlias` sets `next.known_at == now` and
    /// keeps the prior version's lineage. Contradictions in immutable identifier namespaces
    /// within one composite scope never supersede: they emit one `Pending` alias with
    /// `ConflictDetected` and increment `rosetta_conflicts_total` (once; a contradiction that
    /// is already recorded as a current conflict version emits nothing and counts nothing).
    ///
    /// A plan never breaks the alias invariants: at most one current open verified version
    /// per `(namespace, symbol)`, and no two current verified versions of different FIGIs with
    /// overlapping valid intervals. An item that cannot be written without breaking them (for
    /// example `now` not after the version it would close) emits nothing and is retried later.
    #[must_use]
    pub fn plan_upsert(&self, obs: ResolutionObservation, now: Timestamp) -> RosettaWriteBatch {
        let mut ops = Vec::new();
        match obs {
            ResolutionObservation::InstrumentAndAliases {
                instrument,
                aliases,
            } => {
                if let Some(rec) = instrument {
                    self.plan_instrument(rec, now, &mut ops);
                }
                let mut plan = AliasPlan::default();
                for item in aliases {
                    self.plan_alias(item, now, &mut plan, &mut ops);
                }
            }
            ResolutionObservation::Entity(mut profile) => {
                profile.known_at = now;
                profile.superseded_known_at = None;
                if profile.validate().is_ok() {
                    if let Some(cur) = self.current_entity_for(&profile) {
                        // `same_payload` includes the parents (ignoring link `known_at`), so
                        // a parents-only change is a new version, never a touch.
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
                // Dropped (never emitted) when invalid, or when a link claims to be known
                // after `now` (look-ahead, Rule D3).
                if links.validate().is_ok()
                    && links.direct.known_at <= now
                    && links.ultimate.known_at <= now
                {
                    ops.push(RosettaWriteOp::AppendParentLinks { lei, links });
                }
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
                self.plan_human_decision(lineage, confirm, now, &mut ops);
            }
        }
        RosettaWriteBatch(ops)
    }

    fn plan_instrument(
        &self,
        mut rec: InstrumentRecord,
        now: Timestamp,
        ops: &mut Vec<RosettaWriteOp>,
    ) {
        rec.known_at = now;
        rec.superseded_known_at = None;
        if rec.validate().is_err() {
            return;
        }
        let current = self
            .instrument_versions(&rec.family.canonical)
            .iter()
            .rev()
            .find(|v| v.superseded_known_at.is_none());
        match current {
            Some(cur) if cur.same_payload(&rec) => ops.push(RosettaWriteOp::TouchValidated {
                subject: RevalidationSubject::Instrument(rec.family.canonical.clone()),
                at: now,
            }),
            Some(cur) if now <= cur.known_at => {}
            _ => ops.push(RosettaWriteOp::PutInstrumentVersion {
                at: now,
                record: rec,
            }),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn plan_alias(
        &self,
        item: crate::rosetta::store::AliasObservation,
        now: Timestamp,
        plan: &mut AliasPlan,
        ops: &mut Vec<RosettaWriteOp>,
    ) {
        let Ok(sym) = normalize_alias_symbol(&item.symbol) else {
            return;
        };
        if item.namespace.validate().is_err() {
            return;
        }
        let promoted_state = promote(ResolutionState::Pending, &item.evidence);
        let existing = self.stored_versions(&item.namespace, &sym);
        let lineage_taken = |lineage: AliasLineage, plan: &AliasPlan| {
            plan.lineages.contains(&lineage)
                || existing
                    .iter()
                    .any(|s| s.alias.lineage == lineage && s.alias.is_current())
        };
        let current_verified_open = existing.iter().rev().find(|s| {
            s.alias.is_current()
                && s.alias.valid_to.is_none()
                && s.alias.state == ResolutionState::DeterministicVerified
        });
        let current_same_figi = existing
            .iter()
            .rev()
            .find(|s| s.alias.is_current() && s.alias.canonical_figi == item.canonical_figi);

        if promoted_state != ResolutionState::DeterministicVerified {
            // Non-deterministic -> always Pending.
            if let Some(cur) = current_same_figi {
                if cur.alias.state == ResolutionState::Pending {
                    ops.push(RosettaWriteOp::TouchValidated {
                        subject: RevalidationSubject::AliasLineage(cur.alias.lineage),
                        at: now,
                    });
                    return;
                }
            }
            let lineage =
                AliasLineage::compute(&item.namespace, &sym, &item.canonical_figi, item.valid_from);
            if lineage_taken(lineage, plan) {
                return;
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
                confidence: item.confidence.map(|c| c.clamp(0.0, 1.0)),
                source: item.source,
            };
            if alias.validate().is_ok() {
                plan.lineages.insert(lineage);
                ops.push(RosettaWriteOp::OpenAlias(alias));
            }
            return;
        }

        // Case 1: already open & verified for the exact same canonical FIGI.
        if let Some(cur) = current_verified_open {
            if cur.alias.canonical_figi == item.canonical_figi
                && cur.alias.valid_to == item.valid_to
            {
                ops.push(RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::AliasLineage(cur.alias.lineage),
                    at: now,
                });
                return;
            }
        }

        // Case 2: an open verified alias points to a DIFFERENT canonical FIGI.
        let mut close: Option<(i64, TickerAlias)> = None;
        if let Some(cur) =
            current_verified_open.filter(|c| c.alias.canonical_figi != item.canonical_figi)
        {
            if item.namespace.is_identifier() {
                // Immutable identifier namespace: NEVER supersede. Record the contradiction
                // once; an existing current conflict version for this FIGI is enough.
                let already_recorded = existing.iter().any(|s| {
                    s.alias.is_current()
                        && s.alias.canonical_figi == item.canonical_figi
                        && s.alias.state == ResolutionState::Pending
                        && s.alias.evidence == ResolutionEvidence::ConflictDetected
                });
                if already_recorded {
                    return;
                }
                let lineage = AliasLineage::compute(
                    &item.namespace,
                    &sym,
                    &item.canonical_figi,
                    item.valid_from,
                );
                if lineage_taken(lineage, plan) {
                    return;
                }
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
                    plan.lineages.insert(lineage);
                    self.conflicts_total.fetch_add(1, Ordering::Relaxed);
                    ops.push(RosettaWriteOp::OpenAlias(conflict));
                }
                return;
            }
            // Ticker namespace: close the old lineage at the new mapping's valid_from
            // (close-and-open). Skip the whole item when the close cannot be written
            // (`now` not after the prior version, or the newcomer does not start after
            // the old mapping) or when this plan already revised that version.
            if now <= cur.alias.known_at
                || item.valid_from <= cur.alias.valid_from
                || plan.revised.contains(&cur.version_id)
            {
                return;
            }
            let mut closed = cur.alias.clone();
            closed.valid_to = Some(item.valid_from);
            closed.known_at = now;
            closed.superseded_known_at = None;
            if closed.validate().is_err() {
                return;
            }
            close = Some((cur.version_id, closed));
        }
        let closing = close.as_ref().map(|(id, c)| (*id, c.valid_to));

        // Case 3: existing Pending lineage for the same FIGI -> promote via ReviseAlias.
        let mut write: Option<(Option<i64>, TickerAlias)> = None;
        if let Some(cur) = current_same_figi {
            if cur.alias.state == ResolutionState::Pending
                && now > cur.alias.known_at
                && !plan.revised.contains(&cur.version_id)
            {
                let mut promoted = cur.alias.clone();
                promoted.state = ResolutionState::DeterministicVerified;
                promoted.evidence = item.evidence.clone();
                promoted.confidence = None;
                promoted.known_at = now;
                promoted.superseded_known_at = None;
                if promoted.validate().is_ok()
                    && !plan.breaks_verified_invariants(&existing, &promoted, closing)
                {
                    write = Some((Some(cur.version_id), promoted));
                }
            } else if cur.alias.state == ResolutionState::DeterministicVerified
                && cur.alias.valid_to == item.valid_to
            {
                ops.push(RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::AliasLineage(cur.alias.lineage),
                    at: now,
                });
                return;
            }
        }

        // Case 4: open a fresh verified lineage.
        if write.is_none() {
            let lineage =
                AliasLineage::compute(&item.namespace, &sym, &item.canonical_figi, item.valid_from);
            if lineage_taken(lineage, plan) {
                return;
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
            if alias.validate().is_err()
                || plan.breaks_verified_invariants(&existing, &alias, closing)
            {
                return;
            }
            write = Some((None, alias));
        }

        let Some((prior, next)) = write else {
            return;
        };
        if let Some((prior_close, closed)) = close {
            plan.revised.insert(prior_close);
            plan.closes.push((prior_close, closed.valid_to));
            ops.push(RosettaWriteOp::ReviseAlias {
                prior_version_id: prior_close,
                at: now,
                next: closed,
            });
        }
        plan.lineages.insert(next.lineage);
        plan.verified.push(next.clone());
        match prior {
            Some(prior_version_id) => {
                plan.revised.insert(prior_version_id);
                ops.push(RosettaWriteOp::ReviseAlias {
                    prior_version_id,
                    at: now,
                    next,
                });
            }
            None => ops.push(RosettaWriteOp::OpenAlias(next)),
        }
    }

    fn plan_human_decision(
        &self,
        lineage: AliasLineage,
        confirm: bool,
        now: Timestamp,
        ops: &mut Vec<RosettaWriteOp>,
    ) {
        let Some(cur) = self.aliases.iter().find_map(|(sym, versions)| {
            versions
                .iter()
                .find(|v| v.lineage == lineage && v.is_current())
                .and_then(|v| self.materialize(sym, v))
        }) else {
            return;
        };
        if now <= cur.alias.known_at {
            return;
        }
        let mut next = cur.alias.clone();
        next.known_at = now;
        next.superseded_known_at = None;
        if confirm {
            next.state = promote(cur.alias.state, &ResolutionEvidence::HumanConfirmed);
            next.evidence = ResolutionEvidence::HumanConfirmed;
            next.confidence = None;
        } else {
            next.state = ResolutionState::Rejected;
        }
        if next.validate().is_err() {
            return;
        }
        if next.state == ResolutionState::DeterministicVerified {
            let existing = self.stored_versions(&next.namespace, &next.symbol);
            if AliasPlan::default().breaks_verified_invariants(&existing, &next, None) {
                return;
            }
        }
        ops.push(RosettaWriteOp::ReviseAlias {
            prior_version_id: cur.version_id,
            at: now,
            next,
        });
    }

    /// Approximate heap memory footprint in bytes (RAM gate P3, §5).
    ///
    /// Counts every allocation the index owns: vector capacities, hash-table buckets and
    /// control bytes, and the heap bytes of every owned string.
    #[must_use]
    pub fn approx_heap_bytes(&self) -> usize {
        let mut total = 0usize;

        total += map_table_bytes(
            self.aliases.capacity(),
            size_of::<(Box<str>, Vec<AliasVersion>)>(),
        );
        for (sym, versions) in &self.aliases {
            total += sym.len() + versions.capacity() * size_of::<AliasVersion>();
            for v in versions {
                total += v.canonical_figi.as_str().len();
            }
        }

        total += self.namespaces.capacity() * size_of::<AliasNamespace>();
        for ns in &self.namespaces {
            total += ns.approx_heap_bytes();
        }
        total += map_table_bytes(
            self.namespace_ids.capacity(),
            size_of::<(AliasNamespace, u32)>(),
        );
        for ns in self.namespace_ids.keys() {
            total += ns.approx_heap_bytes();
        }
        total += self.sources.capacity() * size_of::<ProviderId>();
        for s in &self.sources {
            total += s.as_str().len();
        }
        total += self.evidences.capacity() * size_of::<ResolutionEvidence>();
        for e in &self.evidences {
            total += e.approx_heap_bytes();
        }

        total += self.instruments.capacity() * size_of::<InstrumentRecord>();
        total += self.instrument_keys.capacity() * size_of::<[u8; FIGI_KEY]>();
        for rec in &self.instruments {
            total += rec.approx_heap_bytes();
        }

        total += self.entities.capacity() * size_of::<EntityProfile>();
        total += self.entity_keys.capacity() * size_of::<[u8; LEI_KEY]>();
        for p in &self.entities {
            total += p.approx_heap_bytes();
        }
        total += self.entities_without_lei.capacity() * size_of::<EntityProfile>();
        for p in &self.entities_without_lei {
            total += p.approx_heap_bytes();
        }

        total += map_table_bytes(
            self.screenings.capacity(),
            size_of::<(ScreeningSubject, Vec<ScreeningRecord>)>(),
        );
        for (subj, vs) in &self.screenings {
            total += subj.approx_heap_bytes() + vs.capacity() * size_of::<ScreeningRecord>();
            for r in vs {
                total += r.approx_heap_bytes();
            }
        }

        total
    }
}

/// Per-call bookkeeping of [`RosettaIndex::plan_upsert`] so one batch never revises a
/// version twice, reuses a lineage, or writes conflicting verified versions.
#[derive(Default)]
struct AliasPlan {
    lineages: HashSet<AliasLineage>,
    revised: HashSet<i64>,
    /// `(version_id, new valid_to)` of every verified version closed by this plan.
    closes: Vec<(i64, Option<Timestamp>)>,
    /// Verified versions written by this plan.
    verified: Vec<TickerAlias>,
}

impl AliasPlan {
    /// Whether writing `cand` would leave two current open verified versions for its
    /// `(namespace, symbol)` or two current verified versions of different FIGIs whose valid
    /// intervals overlap. `closing` is the close the same item emits before `cand`.
    fn breaks_verified_invariants(
        &self,
        existing: &[StoredAlias],
        cand: &TickerAlias,
        closing: Option<(i64, Option<Timestamp>)>,
    ) -> bool {
        let clash = |other: &TickerAlias, other_valid_to: Option<Timestamp>| {
            if other.lineage == cand.lineage {
                return false;
            }
            let both_open = other_valid_to.is_none() && cand.valid_to.is_none();
            let overlap = other.canonical_figi != cand.canonical_figi
                && starts_before(cand.valid_from, other_valid_to)
                && starts_before(other.valid_from, cand.valid_to);
            both_open || overlap
        };
        let existing_clash = existing
            .iter()
            .filter(|s| {
                s.alias.is_current() && s.alias.state == ResolutionState::DeterministicVerified
            })
            .any(|s| {
                let valid_to = closing
                    .iter()
                    .chain(self.closes.iter())
                    .find(|(id, _)| *id == s.version_id)
                    .map_or(s.alias.valid_to, |(_, vt)| *vt);
                clash(&s.alias, valid_to)
            });
        existing_clash
            || self.verified.iter().any(|w| {
                w.namespace == cand.namespace && w.symbol == cand.symbol && clash(w, w.valid_to)
            })
    }
}

fn upsert_alias_version(versions: &mut Vec<AliasVersion>, v: AliasVersion) {
    let slot = versions
        .iter()
        .position(|x| v.version_id != 0 && x.version_id == v.version_id)
        .or_else(|| {
            versions
                .iter()
                .position(|x| x.lineage == v.lineage && x.known_at == v.known_at)
        });
    match slot {
        Some(i) => versions[i] = v,
        None => versions.push(v),
    }
    if versions.len() > 1 {
        versions.sort_by_key(|x| (x.ns, x.valid_from, x.known_at));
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
    use crate::rosetta::exchange::{classify_exchange_token, ExchangeToken, FigiExchCode};
    use crate::rosetta::gleif::{
        GleifParentLink, GleifParentLinks, GleifRegistrationStatus, ParentReportingException,
    };
    use crate::rosetta::sanctions::ScreeningOutcome;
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

    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    fn alias_obs(
        ns: &AliasNamespace,
        sym: &str,
        f: &Figi,
        valid_from: Timestamp,
        valid_to: Option<Timestamp>,
        evidence: ResolutionEvidence,
    ) -> AliasObservation {
        let confidence = if evidence.is_deterministic() {
            None
        } else {
            Some(0.5)
        };
        AliasObservation {
            namespace: ns.clone(),
            symbol: sym.into(),
            canonical_figi: f.clone(),
            valid_from,
            valid_to,
            evidence,
            confidence,
            source: prov("openfigi"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stored_open(
        ns: &AliasNamespace,
        sym: &str,
        f: &Figi,
        valid_from: Timestamp,
        known_at: Timestamp,
        state: ResolutionState,
        evidence: ResolutionEvidence,
    ) -> TickerAlias {
        let confidence = if state == ResolutionState::DeterministicVerified {
            None
        } else {
            Some(0.5)
        };
        TickerAlias {
            lineage: AliasLineage::compute(ns, sym, f, valid_from),
            namespace: ns.clone(),
            symbol: sym.into(),
            canonical_figi: f.clone(),
            valid_from,
            valid_to: None,
            known_at,
            superseded_known_at: None,
            state,
            evidence,
            confidence,
            source: prov("openfigi"),
        }
    }

    fn instrument(f: &Figi, issuer_lei: Option<Lei>) -> InstrumentRecord {
        InstrumentRecord {
            family: FigiFamily::canonical_only(f.clone()),
            name: Some("Synthetic".into()),
            security_type: None,
            security_type2: None,
            isin: None,
            cusip: None,
            sedol: None,
            exchange: None,
            currency: None,
            asset_class: Some(AssetClass::Eq),
            issuer_lei,
            issuer_open_data_id: None,
            state: ResolutionState::DeterministicVerified,
            source: prov("openfigi"),
            known_at: Timestamp::UNIX_EPOCH,
            superseded_known_at: None,
        }
    }

    /// Store seeded with `aliases` (one `OpenAlias` batch) and the index built from it.
    fn seeded(aliases: Vec<TickerAlias>) -> (crate::rosetta::MemoryRosettaStore, RosettaIndex) {
        let store = crate::rosetta::MemoryRosettaStore::new();
        let ops = aliases.into_iter().map(RosettaWriteOp::OpenAlias).collect();
        block_on(crate::rosetta::RosettaStore::apply(
            &store,
            RosettaWriteBatch(ops),
        ))
        .unwrap();
        let idx = rebuild(&store);
        (store, idx)
    }

    fn rebuild(store: &crate::rosetta::MemoryRosettaStore) -> RosettaIndex {
        RosettaIndex::from_snapshot(
            block_on(crate::rosetta::RosettaStore::snapshot(store)).unwrap(),
        )
        .unwrap()
    }

    fn apply(store: &crate::rosetta::MemoryRosettaStore, batch: RosettaWriteBatch) {
        block_on(crate::rosetta::RosettaStore::apply(store, batch)).unwrap();
    }

    fn us_lookup(sym: &str, at: Timestamp) -> IdentityLookup {
        IdentityLookup::new(
            sym,
            LookupHint::User {
                exchange: Some(ExchangeToken::FigiExch(FigiExchCode::parse("US").unwrap())),
            },
            None,
            at,
        )
        .unwrap()
    }

    #[test]
    fn identifier_conflict_is_recorded_once_and_counted_once() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let t2 = ts("2025-02-01T00:00:00Z");
        let t3 = ts("2025-03-01T00:00:00Z");
        let ns = AliasNamespace::Isin(FigiExchCode::parse("US").unwrap());
        let isin_ev = ResolutionEvidence::ExactIdentifier {
            id_type: IdentifierKind::Isin,
        };
        let f1 = figi("BBG000B9XRY4");
        let f2 = figi("BBG000BLNNH6");
        let f3 = figi("BBG000MM2P62");
        let (store, idx) = seeded(vec![stored_open(
            &ns,
            "US0378331005",
            &f1,
            t1,
            t1,
            ResolutionState::DeterministicVerified,
            isin_ev.clone(),
        )]);

        // First contradiction: one ConflictDetected version, counter + 1.
        let first = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![alias_obs(
                    &ns,
                    "US0378331005",
                    &f2,
                    t2,
                    None,
                    isin_ev.clone(),
                )],
            },
            t2,
        );
        assert_eq!(first.len(), 1);
        assert_eq!(idx.conflicts_total(), 1);
        apply(&store, first);

        // The same contradiction again: already recorded -> nothing emitted, nothing counted.
        let idx = rebuild(&store);
        let again = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![alias_obs(
                    &ns,
                    "US0378331005",
                    &f2,
                    t3,
                    None,
                    isin_ev.clone(),
                )],
            },
            t3,
        );
        assert!(again.is_empty(), "duplicate conflict re-emitted: {again:?}");
        assert_eq!(idx.conflicts_total(), 0);

        // Two identical new contradictions in one call: one op, counted once.
        let twice = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![
                    alias_obs(&ns, "US0378331005", &f3, t3, None, isin_ev.clone()),
                    alias_obs(&ns, "US0378331005", &f3, t3, None, isin_ev),
                ],
            },
            t3,
        );
        assert_eq!(twice.len(), 1);
        assert_eq!(idx.conflicts_total(), 1);
        match &twice.0[0] {
            RosettaWriteOp::OpenAlias(a) => {
                assert_eq!(a.evidence, ResolutionEvidence::ConflictDetected);
                assert_eq!(a.state, ResolutionState::Pending);
            }
            other => panic!("expected conflict OpenAlias, got {other:?}"),
        }
        apply(&store, twice);
    }

    #[test]
    fn ticker_supersede_never_emits_a_second_open_verified_alias() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let t2 = ts("2025-02-01T00:00:00Z");
        let t3 = ts("2025-03-01T00:00:00Z");
        let ns = AliasNamespace::FigiExchCode(FigiExchCode::parse("US").unwrap());
        let ev = ResolutionEvidence::TickerExchangeUnique;
        let f1 = figi("BBG000B9XRY4");
        let f2 = figi("BBG000BLNNH6");
        // Open verified AAA -> f1, valid from t1 but only learned at t2.
        let (store, idx) = seeded(vec![stored_open(
            &ns,
            "AAA",
            &f1,
            t1,
            t2,
            ResolutionState::DeterministicVerified,
            ev.clone(),
        )]);

        // now == prior.known_at and now < prior.known_at: the close cannot be written, so
        // the item emits nothing (previously an OpenAlias alone -> invalid batch).
        for now in [t2, ts("2025-01-15T00:00:00Z")] {
            let batch = idx.plan_upsert(
                ResolutionObservation::InstrumentAndAliases {
                    instrument: None,
                    aliases: vec![alias_obs(&ns, "AAA", &f2, now, None, ev.clone())],
                },
                now,
            );
            assert!(
                batch.is_empty(),
                "invalid supersede plan at {now}: {batch:?}"
            );
        }

        // Newcomer not starting after the old mapping would overlap it: nothing emitted.
        let overlap = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![alias_obs(&ns, "AAA", &f2, t1, None, ev.clone())],
            },
            t3,
        );
        assert!(
            overlap.is_empty(),
            "overlapping supersede plan: {overlap:?}"
        );

        // A valid supersede: close at the new valid_from, then open; the store accepts it.
        let batch = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![alias_obs(&ns, "AAA", &f2, t3, None, ev)],
            },
            t3,
        );
        assert_eq!(batch.len(), 2);
        match &batch.0[0] {
            RosettaWriteOp::ReviseAlias { at, next, .. } => {
                assert_eq!(*at, t3);
                assert_eq!(next.valid_to, Some(t3));
                assert_eq!(next.canonical_figi, f1);
            }
            other => panic!("expected closing ReviseAlias, got {other:?}"),
        }
        assert!(matches!(&batch.0[1], RosettaWriteOp::OpenAlias(a) if a.canonical_figi == f2));
        apply(&store, batch);
        let idx = rebuild(&store);
        match idx.resolve(&us_lookup("AAA", t3)) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, f2),
            other => panic!("expected f2 at t3: {other:?}"),
        }
        match idx.resolve(&us_lookup("AAA", ts("2025-02-15T00:00:00Z"))) {
            IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical, f1),
            other => panic!("expected f1 before t3: {other:?}"),
        }
    }

    #[test]
    fn supersede_does_not_promote_a_pending_lineage_into_an_overlap() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let t3 = ts("2025-03-01T00:00:00Z");
        let ns = AliasNamespace::Vendor(prov("brapi"));
        let f1 = figi("BBG000B9XRY4");
        let f2 = figi("BBG000BLNNH6");
        let (store, idx) = seeded(vec![
            stored_open(
                &ns,
                "BBB",
                &f1,
                t1,
                t1,
                ResolutionState::DeterministicVerified,
                ResolutionEvidence::TickerExchangeUnique,
            ),
            stored_open(
                &ns,
                "BBB",
                &f2,
                t1,
                t1,
                ResolutionState::Pending,
                ResolutionEvidence::AmbiguousCandidates { n: 2 },
            ),
        ]);
        let pending_lineage = AliasLineage::compute(&ns, "BBB", &f2, t1);
        let batch = idx.plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: None,
                aliases: vec![alias_obs(
                    &ns,
                    "BBB",
                    &f2,
                    t3,
                    None,
                    ResolutionEvidence::TickerExchangeUnique,
                )],
            },
            t3,
        );
        // Promoting the pending lineage would make f2 verified over [t1, t3) while f1 is
        // verified there too, so a fresh lineage starting at t3 is opened instead.
        assert_eq!(batch.len(), 2, "{batch:?}");
        for op in &batch.0 {
            match op {
                RosettaWriteOp::ReviseAlias { next, .. } => {
                    assert_ne!(next.lineage, pending_lineage);
                    assert_eq!(next.canonical_figi, f1);
                }
                RosettaWriteOp::OpenAlias(a) => {
                    assert_eq!(a.valid_from, t3);
                    assert_eq!(a.state, ResolutionState::DeterministicVerified);
                }
                other => panic!("unexpected op {other:?}"),
            }
        }
        apply(&store, batch);
    }

    #[test]
    fn issuer_lei_learned_at_t3_is_absent_from_resolved_identity_at_t2() {
        let t1 = ts("2025-01-01T00:00:00Z");
        let t2 = ts("2025-02-01T00:00:00Z");
        let t3 = ts("2025-03-01T00:00:00Z");
        let t4 = ts("2025-04-01T00:00:00Z");
        let f = figi("BBG000B9XRY4");
        let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
        let ns = AliasNamespace::Vendor(prov("brapi"));
        let store = crate::rosetta::MemoryRosettaStore::new();

        // t1: alias VERIFIED, instrument without issuer.
        let at_t1 = RosettaIndex::empty().plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: Some(instrument(&f, None)),
                aliases: vec![alias_obs(
                    &ns,
                    "PETR4",
                    &f,
                    t1,
                    None,
                    ResolutionEvidence::TickerExchangeUnique,
                )],
            },
            t1,
        );
        apply(&store, at_t1);

        // t3: the issuer LEI is learned through PutInstrumentVersion.
        let at_t3 = rebuild(&store).plan_upsert(
            ResolutionObservation::InstrumentAndAliases {
                instrument: Some(instrument(&f, Some(lei.clone()))),
                aliases: vec![],
            },
            t3,
        );
        assert!(matches!(
            at_t3.0.as_slice(),
            [RosettaWriteOp::PutInstrumentVersion { at, .. }] if *at == t3
        ));
        apply(&store, at_t3);

        let idx = rebuild(&store);
        let resolve = |at| {
            idx.resolve(
                &IdentityLookup::new("PETR4", LookupHint::Vendor(prov("brapi")), None, at).unwrap(),
            )
        };
        match resolve(t2) {
            IdentityResolution::Resolved(r) => {
                assert_eq!(r.family.canonical, f);
                assert_eq!(r.issuer_lei, None, "issuer LEI leaked before it was known");
            }
            other => panic!("expected Resolved at t2: {other:?}"),
        }
        match resolve(t4) {
            IdentityResolution::Resolved(r) => assert_eq!(r.issuer_lei, Some(lei)),
            other => panic!("expected Resolved at t4: {other:?}"),
        }
    }

    fn l1_profile(child: &Lei, at: Timestamp) -> EntityProfile {
        EntityProfile {
            entity_key: EntityKey::from_canonical_id("lei", child.as_str()),
            open_data_id: None,
            lei: Some(child.clone()),
            cnpj: None,
            cvm_code: None,
            sec_cik: None,
            legal_name: "Alpha SA".into(),
            jurisdiction: Some("BR".into()),
            registration_status: Some(GleifRegistrationStatus::Issued),
            parents: GleifParentLinks::default(),
            sanctions: None,
            state: ResolutionState::DeterministicVerified,
            known_at: at,
            superseded_known_at: None,
        }
    }

    fn known_parent_links(parent: &Lei, at: Timestamp) -> GleifParentLinks {
        let link = |relationship_type| GleifParentLink {
            relationship: crate::entity::ParentRelationship::KnownParent {
                parent_lei: parent.clone(),
                relationship_type,
            },
            reporting_exception: None,
            known_at: at,
        };
        GleifParentLinks {
            direct: link(crate::entity::ParentRelationType::DirectConsolidation),
            ultimate: link(crate::entity::ParentRelationType::UltimateConsolidation),
        }
    }

    /// Item: a parents-only change of an otherwise identical Level 1 profile is a payload
    /// change (new version at `now`); the links' own `known_at` is not payload.
    #[test]
    fn plan_upsert_parents_only_change_emits_a_new_entity_version() {
        let child = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
        let parent = Lei::parse("5493001KJTIIGC8Y1R12").unwrap();
        let (t1, t2) = (ts("2025-01-01T00:00:00Z"), ts("2025-02-01T00:00:00Z"));
        let store = crate::rosetta::MemoryRosettaStore::new();
        apply(
            &store,
            RosettaWriteBatch(vec![RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: l1_profile(&child, t1),
            }]),
        );
        let idx = rebuild(&store);

        // Same L1 profile and same (default) parents learned at a later instant: touch only.
        let mut same = l1_profile(&child, t2);
        same.parents.direct.known_at = t2;
        same.parents.ultimate.known_at = t2;
        let batch = idx.plan_upsert(ResolutionObservation::Entity(same), t2);
        assert!(
            matches!(
                batch.0.as_slice(),
                [RosettaWriteOp::TouchValidated {
                    subject: RevalidationSubject::Entity(_),
                    ..
                }]
            ),
            "{batch:?}"
        );

        // Same L1 profile with only new parents: a new version at `now`.
        let mut next = l1_profile(&child, t2);
        next.parents = known_parent_links(&parent, t2);
        let batch = idx.plan_upsert(ResolutionObservation::Entity(next.clone()), t2);
        match batch.0.as_slice() {
            [RosettaWriteOp::PutEntityVersion { at, profile }] => {
                assert_eq!(*at, t2);
                assert_eq!(profile.known_at, t2);
                assert_eq!(profile.parents, next.parents);
                assert_eq!(profile.entity_key, l1_profile(&child, t1).entity_key);
            }
            other => panic!("expected one PutEntityVersion, got {other:?}"),
        }
        // A parents-only change not after the current version emits nothing.
        assert!(idx
            .plan_upsert(ResolutionObservation::Entity(next), t1)
            .is_empty());
    }

    /// Item: `ParentLinks` observations are dropped when invalid or known after `now`.
    #[test]
    fn plan_upsert_drops_invalid_or_future_parent_links() {
        let child = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
        let parent = Lei::parse("5493001KJTIIGC8Y1R12").unwrap();
        let (t1, t2) = (ts("2025-01-01T00:00:00Z"), ts("2025-02-01T00:00:00Z"));
        let idx = RosettaIndex::empty();
        let plan = |links: GleifParentLinks| {
            idx.plan_upsert(
                ResolutionObservation::ParentLinks {
                    lei: child.clone(),
                    links,
                },
                t1,
            )
        };

        let ok = known_parent_links(&parent, t1);
        assert!(matches!(
            plan(ok.clone()).0.as_slice(),
            [RosettaWriteOp::AppendParentLinks { .. }]
        ));
        let mut earlier = ok.clone();
        earlier.direct.known_at = Timestamp::UNIX_EPOCH;
        assert_eq!(plan(earlier).0.len(), 1, "a link known before now is kept");

        let mut future_direct = ok.clone();
        future_direct.direct.known_at = t2;
        assert!(plan(future_direct).is_empty());
        let mut future_ultimate = ok.clone();
        future_ultimate.ultimate.known_at = t2;
        assert!(plan(future_ultimate).is_empty());

        let mut both = ok.clone();
        both.ultimate.reporting_exception = Some(ParentReportingException::NaturalPersons);
        assert!(plan(both).is_empty());
        let swapped = GleifParentLinks {
            direct: ok.ultimate.clone(),
            ultimate: ok.direct.clone(),
        };
        assert!(plan(swapped).is_empty());
    }

    /// Cheap deterministic generator for the property test.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[(self.next() as usize) % items.len()]
        }
        fn chance(&mut self, pct: u64) -> bool {
            self.next() % 100 < pct
        }
    }

    #[allow(clippy::too_many_lines)]
    fn random_observation(
        rng: &mut Rng,
        snapshot: &RosettaSnapshot,
        now: Timestamp,
    ) -> ResolutionObservation {
        let figis = [
            figi("BBG000B9XRY4"),
            figi("BBG000BLNNH6"),
            figi("BBG000MM2P62"),
        ];
        let leis = [
            Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap(),
            Lei::parse("5493001KJTIIGC8Y1R12").unwrap(),
        ];
        let us = FigiExchCode::parse("US").unwrap();
        let namespaces = [
            AliasNamespace::FigiExchCode(us.clone()),
            AliasNamespace::Vendor(prov("brapi")),
            AliasNamespace::ExchangeTicker(ExchangeMic::parse("XNAS").unwrap()),
            AliasNamespace::Isin(us),
            AliasNamespace::Isin(FigiExchCode::parse("GR").unwrap()),
            AliasNamespace::FigiAlias,
        ];
        let evidences = [
            ResolutionEvidence::TickerExchangeUnique,
            ResolutionEvidence::TickerGlobalUnique,
            ResolutionEvidence::ExactIdentifier {
                id_type: IdentifierKind::Isin,
            },
            ResolutionEvidence::VendorRule {
                provider: prov("brapi"),
            },
            ResolutionEvidence::AmbiguousCandidates { n: 2 },
            ResolutionEvidence::FuzzyName { score_milli: 800 },
        ];
        let hours = |h: u64| jiff::SignedDuration::from_hours(i64::try_from(h).unwrap());
        match rng.next() % 10 {
            0..=3 => {
                let n_items = 1 + rng.next() % 3;
                let mut aliases = Vec::new();
                for _ in 0..n_items {
                    let ns = rng.pick(&namespaces).clone();
                    let sym = match &ns {
                        AliasNamespace::Isin(_) => "US0378331005".to_owned(),
                        AliasNamespace::FigiAlias => "BBG000B9Y5X2".to_owned(),
                        _ => format!("SYM{}", rng.next() % 3),
                    };
                    let valid_from = match rng.next() % 4 {
                        0 => now.checked_sub(hours(1 + rng.next() % 48)).unwrap(),
                        _ => now,
                    };
                    let valid_to = rng
                        .chance(15)
                        .then(|| valid_from.checked_add(hours(1 + rng.next() % 24)).unwrap());
                    aliases.push(alias_obs(
                        &ns,
                        &sym,
                        rng.pick(&figis),
                        valid_from,
                        valid_to,
                        rng.pick(&evidences).clone(),
                    ));
                }
                let instrument = rng.chance(50).then(|| {
                    let issuer = rng.chance(50).then(|| rng.pick(&leis).clone());
                    instrument(rng.pick(&figis), issuer)
                });
                ResolutionObservation::InstrumentAndAliases {
                    instrument,
                    aliases,
                }
            }
            4 => {
                let lei = rng.pick(&leis).clone();
                ResolutionObservation::Entity(EntityProfile {
                    entity_key: EntityKey::from_canonical_id("lei", lei.as_str()),
                    open_data_id: None,
                    lei: Some(lei),
                    cnpj: None,
                    cvm_code: None,
                    sec_cik: None,
                    legal_name: rng.pick(&["Alpha SA", "Alpha S.A."]).to_string(),
                    jurisdiction: Some("BR".into()),
                    registration_status: Some(
                        rng.pick(&[
                            GleifRegistrationStatus::Issued,
                            GleifRegistrationStatus::Lapsed,
                        ])
                        .clone(),
                    ),
                    parents: GleifParentLinks::default(),
                    sanctions: None,
                    state: ResolutionState::DeterministicVerified,
                    known_at: now,
                    superseded_known_at: None,
                })
            }
            5 => {
                let lei = rng.pick(&leis).clone();
                let parent = rng.pick(&leis).clone();
                let direct = if rng.chance(50) {
                    GleifParentLink {
                        relationship: crate::entity::ParentRelationship::KnownParent {
                            parent_lei: parent,
                            relationship_type:
                                crate::entity::ParentRelationType::DirectConsolidation,
                        },
                        reporting_exception: None,
                        known_at: now,
                    }
                } else {
                    GleifParentLink {
                        relationship: crate::entity::ParentRelationship::NoReportedParent,
                        reporting_exception: Some(ParentReportingException::NaturalPersons),
                        known_at: now,
                    }
                };
                ResolutionObservation::ParentLinks {
                    lei,
                    links: GleifParentLinks {
                        direct,
                        ultimate: GleifParentLink {
                            known_at: now,
                            ..GleifParentLink::default()
                        },
                    },
                }
            }
            6 => {
                let outcome = if rng.chance(50) {
                    ScreeningOutcome::deterministic_hit(
                        crate::entity::SanctionsStatus::Sanctioned,
                        "synthetic_dataset",
                        now,
                    )
                    .unwrap()
                } else {
                    ScreeningOutcome::NoDeterministicHit {
                        fuzzy_candidates: 2,
                    }
                };
                ResolutionObservation::Screening(ScreeningRecord {
                    subject: ScreeningSubject::Lei(rng.pick(&leis).clone()),
                    outcome,
                    dataset_version: "synthetic-v1".into(),
                    known_at: now,
                })
            }
            7 => ResolutionObservation::Negative {
                namespace: rng.pick(&namespaces).clone(),
                symbol: "NOPE".into(),
                reason: crate::rosetta::store::NegativeReason::NotFound,
            },
            8 => {
                let current: Vec<AliasLineage> = snapshot
                    .aliases
                    .iter()
                    .filter(|s| s.alias.is_current())
                    .map(|s| s.alias.lineage)
                    .collect();
                match current.as_slice() {
                    [] => ResolutionObservation::TouchValidated(RevalidationSubject::Entity(
                        EntityKey(1),
                    )),
                    some => ResolutionObservation::HumanDecision {
                        lineage: *rng.pick(some),
                        confirm: rng.chance(60),
                    },
                }
            }
            _ => ResolutionObservation::TouchValidated(RevalidationSubject::Instrument(
                rng.pick(&figis).clone(),
            )),
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn plan_upsert_property_only_emits_d3_ops_and_exact_revise_known_at() {
        let lookups = |at: Timestamp| {
            let mut out = Vec::new();
            for sym in ["SYM0", "SYM1", "SYM2", "US0378331005", "BBG000B9Y5X2"] {
                for hint in [
                    LookupHint::User { exchange: None },
                    LookupHint::User {
                        exchange: Some(classify_exchange_token("US")),
                    },
                    LookupHint::User {
                        exchange: Some(classify_exchange_token("XNAS")),
                    },
                    LookupHint::Vendor(prov("brapi")),
                ] {
                    out.push(IdentityLookup::new(sym, hint, None, at).unwrap());
                }
            }
            out
        };
        let leis = [
            Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap(),
            Lei::parse("5493001KJTIIGC8Y1R12").unwrap(),
        ];

        let mut revise_total = 0usize;
        let mut version_total = 0usize;
        let mut append_total = 0usize;
        let mut parent_link_total = 0usize;
        let mut links_only_batches = 0usize;
        for seed in 0..32u64 {
            let mut rng =
                Rng(0x5EED_CAFE_1234_5678 ^ (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1));
            let store = crate::rosetta::MemoryRosettaStore::new();
            let mut incremental = RosettaIndex::empty();
            let base = 1_700_000_000 + i64::try_from(seed).unwrap() * 10_000_000;
            for step in 0..60i64 {
                let now = Timestamp::from_second(base + step * 3_600).unwrap();
                let snapshot = block_on(crate::rosetta::RosettaStore::snapshot(&store)).unwrap();
                // Rebuild from the store every step: the index never drifts from storage.
                let idx = RosettaIndex::from_snapshot(snapshot.clone()).unwrap();
                let obs = random_observation(&mut rng, &snapshot, now);
                let batch = idx.plan_upsert(obs, now);
                for op in &batch.0 {
                    match op {
                        RosettaWriteOp::ReviseAlias {
                            prior_version_id,
                            at,
                            next,
                        } => {
                            revise_total += 1;
                            assert_eq!(*at, now);
                            assert_eq!(next.known_at, *at);
                            assert!(next.superseded_known_at.is_none());
                            let prior = snapshot
                                .aliases
                                .iter()
                                .find(|s| s.version_id == *prior_version_id)
                                .expect("ReviseAlias prior version exists");
                            assert!(prior.alias.is_current());
                            assert_eq!(next.lineage, prior.alias.lineage);
                        }
                        RosettaWriteOp::OpenAlias(a) => {
                            assert_eq!(a.known_at, now);
                            assert!(a.superseded_known_at.is_none());
                        }
                        RosettaWriteOp::PutInstrumentVersion { at, record } => {
                            version_total += 1;
                            assert_eq!(record.known_at, *at);
                            assert!(record.superseded_known_at.is_none());
                        }
                        RosettaWriteOp::PutEntityVersion { at, profile } => {
                            version_total += 1;
                            assert_eq!(profile.known_at, *at);
                            assert!(profile.superseded_known_at.is_none());
                        }
                        RosettaWriteOp::AppendParentLinks { links, .. } => {
                            parent_link_total += 1;
                            assert!(links.validate().is_ok());
                            assert!(links.direct.known_at <= now);
                            assert!(links.ultimate.known_at <= now);
                        }
                        RosettaWriteOp::AppendScreening(_) => append_total += 1,
                        RosettaWriteOp::PutNegative { .. }
                        | RosettaWriteOp::TouchValidated { .. } => {}
                    }
                }
                if !batch.is_empty() {
                    if let Err(e) =
                        block_on(crate::rosetta::RosettaStore::apply(&store, batch.clone()))
                    {
                        panic!("seed {seed} step {step}: planned batch rejected: {e} {batch:?}");
                    }
                }

                // Incremental delta path must agree with a full rebuild.
                let delta = block_on(crate::rosetta::RosettaStore::delta_since(
                    &store,
                    incremental.generation(),
                ))
                .unwrap();
                incremental.apply_delta(delta).unwrap();
                let rebuilt = rebuild(&store);
                assert_eq!(incremental.generation(), rebuilt.generation());
                for q in lookups(now) {
                    assert_eq!(
                        incremental.resolve(&q),
                        rebuilt.resolve(&q),
                        "seed {seed} step {step}: delta drift for {q:?}"
                    );
                }
                for lei in &leis {
                    assert_eq!(
                        incremental.entity_profile_at(lei, now),
                        rebuilt.entity_profile_at(lei, now)
                    );
                }
                // A links-only batch reaches the incremental index too: the parents it
                // derives agree with a full rebuild at an `as_of` after the link stamp.
                let links_only = !batch.is_empty()
                    && batch
                        .0
                        .iter()
                        .all(|op| matches!(op, RosettaWriteOp::AppendParentLinks { .. }));
                if links_only {
                    links_only_batches += 1;
                    let later = now
                        .checked_add(jiff::SignedDuration::from_mins(30))
                        .unwrap();
                    for lei in &leis {
                        assert_eq!(
                            incremental
                                .entity_profile_at(lei, later)
                                .map(|p| p.parents.clone()),
                            rebuilt
                                .entity_profile_at(lei, later)
                                .map(|p| p.parents.clone()),
                            "seed {seed} step {step}: parents drift after a links-only batch"
                        );
                    }
                }
            }
        }
        assert!(revise_total > 0, "no ReviseAlias exercised");
        assert!(version_total > 0, "no Put*Version exercised");
        assert!(append_total > 0, "no AppendScreening exercised");
        assert!(parent_link_total > 0, "no AppendParentLinks exercised");
        assert!(links_only_batches > 0, "no links-only batch exercised");
    }

    fn poison_err() -> CoreError {
        CoreError::Provider(LOCK_POISONED_MSG.into())
    }

    #[test]
    fn shared_rosetta_index_handles_poisoned_lock_without_panicking() {
        let shared = SharedRosettaIndex::empty();
        shared.poison_for_test();
        assert_eq!(shared.try_load().unwrap_err(), poison_err());
        assert_eq!(
            shared
                .resolve_vendor_ticker(&prov("brapi"), "PETR4")
                .unwrap_err(),
            poison_err()
        );
        assert_eq!(
            shared.apply_delta(RosettaDelta::default()).unwrap_err(),
            poison_err()
        );
        assert_eq!(
            shared.try_replace(RosettaIndex::empty()).unwrap_err(),
            poison_err()
        );
        let resolved = ResolvedIdentity::new(
            FigiFamily::canonical_only(figi("BBG000B9XRY4")),
            "AAPL".into(),
            None,
            None,
            None,
            None,
            ResolutionEvidence::TickerGlobalUnique,
            ts("2025-01-01T00:00:00Z"),
        )
        .unwrap();
        assert_eq!(
            shared.insert_resolved(&resolved, &[]).unwrap_err(),
            poison_err()
        );
        assert_eq!(
            EntityResolver::instrument(&shared, &figi("BBG000B9XRY4")).unwrap_err(),
            poison_err()
        );
        assert_eq!(
            EntityResolver::entity_by_lei(&shared, &Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap())
                .unwrap_err(),
            poison_err()
        );
        // Non-fallible load falls back safely without panicking
        let _ = shared.load();
    }
}
