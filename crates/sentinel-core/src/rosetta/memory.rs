//! Pure `std` in-memory [`RosettaStore`] enforcing the exact SQLite Entity Master invariants
//! (SPEC-0025 §4.1.11). Used by `sentinel-providers` and desktop tests without adding a
//! storage dependency.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use jiff::Timestamp;

use crate::entity::{Figi, Lei, OpenDataId, ResolutionState};
use crate::error::CoreError;
use crate::rosetta::alias::{normalize_alias_symbol, AliasNamespace};
use crate::rosetta::gleif::{GleifParentLink, GleifParentLinks};
use crate::rosetta::lookup::{EntityProfile, InstrumentRecord};
use crate::rosetta::sanctions::ScreeningRecord;
use crate::rosetta::store::{
    EntityKey, Generation, NegativeReason, RevalidationSubject, RosettaDelta, RosettaSnapshot,
    RosettaStore, RosettaWriteBatch, RosettaWriteOp, StaleItem, StoredAlias, MAX_APPLY_BATCH_OPS,
};

#[derive(Debug, Clone)]
struct Versioned<T> {
    row: T,
    generation: u64,
    superseded_generation: Option<u64>,
}

/// GLEIF Level 2 level of one parent-link row (`rosetta_parent_links.level`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParentLevel {
    Direct,
    Ultimate,
}

/// One append-only parent-link history row, one per `(child_lei, level, known_at)` exactly like
/// the SQLite `rosetta_parent_links` primary key.
#[derive(Debug, Clone)]
struct ParentLinkRow {
    lei: Lei,
    level: ParentLevel,
    link: GleifParentLink,
    generation: u64,
}

#[derive(Debug, Clone, Default)]
struct MemoryState {
    generation: u64,
    next_version_id: i64,
    instrument_keys: HashMap<Figi, Timestamp>,
    instruments: Vec<Versioned<InstrumentRecord>>,
    aliases: Vec<Versioned<StoredAlias>>,
    entity_keys: HashMap<EntityKey, Timestamp>,
    entities: Vec<Versioned<EntityProfile>>,
    /// Append-only GLEIF Level 2 history. Never mutates an entity version: the `parents` of
    /// a version are derived on read (`derived_parents`).
    parent_links: Vec<ParentLinkRow>,
    screenings: Vec<(ScreeningRecord, u64)>,
    negative_cache: HashMap<(AliasNamespace, String), (Timestamp, NegativeReason)>,
    revalidation: BTreeMap<RevalidationSubject, Timestamp>,
}

/// Pure `std` transactional in-memory [`RosettaStore`].
#[derive(Debug, Default)]
pub struct MemoryRosettaStore {
    state: Mutex<MemoryState>,
}

impl MemoryRosettaStore {
    /// Creates an empty in-memory Rosetta store at generation 0.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MemoryState {
                next_version_id: 1,
                ..MemoryState::default()
            }),
        }
    }

    fn apply_sync(&self, batch: RosettaWriteBatch) -> Result<Generation, CoreError> {
        if batch.len() > MAX_APPLY_BATCH_OPS {
            return Err(CoreError::InvalidAdjustment(format!(
                "rosetta apply batch exceeds cap of {MAX_APPLY_BATCH_OPS} ops"
            )));
        }
        let mut guard = self
            .state
            .lock()
            .map_err(|_| CoreError::Provider("memory rosetta store lock poisoned".into()))?;
        // Work on a clone so any constraint violation rolls back the entire batch atomically.
        let mut tx = guard.clone();
        tx.generation += 1;
        let new_gen = tx.generation;

        for op in batch.0 {
            apply_op(&mut tx, op, new_gen)?;
        }
        validate_constraints(&tx)?;
        *guard = tx;
        Ok(Generation(new_gen))
    }

    fn snapshot_sync(&self) -> Result<RosettaSnapshot, CoreError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| CoreError::Provider("memory rosetta store lock poisoned".into()))?;
        let history = parent_history(&guard.parent_links);
        Ok(RosettaSnapshot {
            generation: Generation(guard.generation),
            instruments: guard.instruments.iter().map(|v| v.row.clone()).collect(),
            aliases: guard.aliases.iter().map(|v| v.row.clone()).collect(),
            entities: guard
                .entities
                .iter()
                .map(|v| with_derived_parents(&v.row, &history))
                .collect(),
            screenings: guard.screenings.iter().map(|(r, _)| r.clone()).collect(),
        })
    }

    fn delta_since_sync(&self, since: Generation) -> Result<RosettaDelta, CoreError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| CoreError::Provider("memory rosetta store lock poisoned".into()))?;
        let g = since.0;
        let matches = |ins: u64, sup: Option<u64>| ins > g || sup.is_some_and(|s| s > g);
        let history = parent_history(&guard.parent_links);
        // Child LEIs whose parent-link history grew after `g`: their current entity version
        // is re-sent so an `AppendParentLinks`-only batch still reaches a remote index.
        let relinked: HashSet<&Lei> = guard
            .parent_links
            .iter()
            .filter(|r| r.generation > g)
            .map(|r| &r.lei)
            .collect();
        Ok(RosettaDelta {
            generation: Generation(guard.generation),
            instruments: guard
                .instruments
                .iter()
                .filter(|v| matches(v.generation, v.superseded_generation))
                .map(|v| v.row.clone())
                .collect(),
            aliases: guard
                .aliases
                .iter()
                .filter(|v| matches(v.generation, v.superseded_generation))
                .map(|v| v.row.clone())
                .collect(),
            entities: guard
                .entities
                .iter()
                .filter(|v| {
                    matches(v.generation, v.superseded_generation)
                        || (v.row.superseded_known_at.is_none()
                            && v.row.lei.as_ref().is_some_and(|l| relinked.contains(l)))
                })
                .map(|v| with_derived_parents(&v.row, &history))
                .collect(),
            screenings: guard
                .screenings
                .iter()
                .filter(|(_, gen)| *gen > g)
                .map(|(r, _)| r.clone())
                .collect(),
        })
    }

    fn negative_sync(
        &self,
        ns: &AliasNamespace,
        symbol: &str,
        not_before: Timestamp,
    ) -> Result<Option<NegativeReason>, CoreError> {
        let norm = normalize_alias_symbol(symbol)?;
        let guard = self
            .state
            .lock()
            .map_err(|_| CoreError::Provider("memory rosetta store lock poisoned".into()))?;
        Ok(guard
            .negative_cache
            .get(&(ns.clone(), norm))
            .filter(|(at, _)| *at >= not_before)
            .map(|(_, reason)| *reason))
    }

    fn stale_sync(&self, older_than: Timestamp, limit: u32) -> Result<Vec<StaleItem>, CoreError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| CoreError::Provider("memory rosetta store lock poisoned".into()))?;
        let mut items: Vec<StaleItem> = guard
            .revalidation
            .iter()
            .filter(|(_, &at)| at < older_than)
            .map(|(subject, &last_validated_at)| StaleItem {
                subject: subject.clone(),
                last_validated_at,
            })
            .collect();
        items.sort_by_key(|i| i.last_validated_at);
        items.truncate(limit as usize);
        Ok(items)
    }
}

fn apply_op(tx: &mut MemoryState, op: RosettaWriteOp, new_gen: u64) -> Result<(), CoreError> {
    match op {
        RosettaWriteOp::OpenAlias(alias) => {
            alias.validate()?;
            if alias.superseded_known_at.is_some() {
                return Err(CoreError::InvalidAdjustment(
                    "OpenAlias must have superseded_known_at == None".into(),
                ));
            }
            if !tx.instrument_keys.contains_key(&alias.canonical_figi) {
                tx.instrument_keys
                    .insert(alias.canonical_figi.clone(), alias.known_at);
            }
            if tx
                .aliases
                .iter()
                .any(|v| v.row.alias.lineage == alias.lineage && v.row.alias.is_current())
            {
                return Err(CoreError::InvalidAdjustment(
                    "OpenAlias lineage already has a current version".into(),
                ));
            }
            let version_id = tx.next_version_id;
            tx.next_version_id += 1;
            tx.aliases.push(Versioned {
                row: StoredAlias { version_id, alias },
                generation: new_gen,
                superseded_generation: None,
            });
        }
        RosettaWriteOp::ReviseAlias {
            prior_version_id,
            at,
            next,
        } => {
            next.validate()?;
            if next.known_at != at || next.superseded_known_at.is_some() {
                return Err(CoreError::InvalidAdjustment(
                    "ReviseAlias next must have known_at == at and superseded_known_at == None"
                        .into(),
                ));
            }
            let prior = tx
                .aliases
                .iter_mut()
                .find(|v| {
                    v.row.version_id == prior_version_id
                        && v.row.alias.superseded_known_at.is_none()
                })
                .ok_or_else(|| {
                    CoreError::InvalidAdjustment(
                        "ReviseAlias prior_version_id missing or already superseded".into(),
                    )
                })?;
            if prior.row.alias.lineage != next.lineage {
                return Err(CoreError::InvalidAdjustment(
                    "ReviseAlias next lineage must match prior lineage".into(),
                ));
            }
            if at <= prior.row.alias.known_at {
                return Err(CoreError::InvalidAdjustment(
                    "ReviseAlias at must be strictly greater than prior.known_at".into(),
                ));
            }
            prior.row.alias.superseded_known_at = Some(at);
            prior.superseded_generation = Some(new_gen);
            let version_id = tx.next_version_id;
            tx.next_version_id += 1;
            tx.aliases.push(Versioned {
                row: StoredAlias {
                    version_id,
                    alias: next,
                },
                generation: new_gen,
                superseded_generation: None,
            });
        }
        RosettaWriteOp::PutInstrumentVersion { at, record } => {
            record.validate()?;
            if record.known_at != at || record.superseded_known_at.is_some() {
                return Err(CoreError::InvalidAdjustment(
                    "PutInstrumentVersion must have known_at == at and superseded_known_at == None"
                        .into(),
                ));
            }
            tx.instrument_keys
                .entry(record.family.canonical.clone())
                .or_insert(at);
            if let Some(cur) = tx.instruments.iter_mut().find(|v| {
                v.row.family.canonical == record.family.canonical
                    && v.row.superseded_known_at.is_none()
            }) {
                if at <= cur.row.known_at {
                    return Err(CoreError::InvalidAdjustment(
                        "PutInstrumentVersion at must be strictly greater than prior.known_at"
                            .into(),
                    ));
                }
                cur.row.superseded_known_at = Some(at);
                cur.superseded_generation = Some(new_gen);
            }
            tx.instruments.push(Versioned {
                row: record,
                generation: new_gen,
                superseded_generation: None,
            });
        }
        RosettaWriteOp::PutEntityVersion { at, profile } => {
            profile.validate()?;
            if profile.known_at != at || profile.superseded_known_at.is_some() {
                return Err(CoreError::InvalidAdjustment(
                    "PutEntityVersion must have known_at == at and superseded_known_at == None"
                        .into(),
                ));
            }
            tx.entity_keys.entry(profile.entity_key).or_insert(at);
            if let Some(cur) = tx.entities.iter_mut().find(|v| {
                v.row.entity_key == profile.entity_key && v.row.superseded_known_at.is_none()
            }) {
                if at <= cur.row.known_at {
                    return Err(CoreError::InvalidAdjustment(
                        "PutEntityVersion at must be strictly greater than prior.known_at".into(),
                    ));
                }
                cur.row.superseded_known_at = Some(at);
                cur.superseded_generation = Some(new_gen);
            }
            tx.entities.push(Versioned {
                row: profile,
                generation: new_gen,
                superseded_generation: None,
            });
        }
        RosettaWriteOp::AppendParentLinks { lei, links } => {
            append_parent_links(tx, lei, links, new_gen)?;
        }
        RosettaWriteOp::AppendScreening(rec) => {
            rec.validate()?;
            tx.screenings.push((rec, new_gen));
        }
        RosettaWriteOp::PutNegative {
            namespace,
            symbol,
            checked_at,
            reason,
        } => {
            namespace.validate()?;
            let norm = normalize_alias_symbol(&symbol)?;
            tx.negative_cache
                .insert((namespace, norm), (checked_at, reason));
        }
        RosettaWriteOp::TouchValidated { subject, at } => {
            tx.revalidation.insert(subject, at);
        }
    }
    Ok(())
}

/// Appends one `AppendParentLinks` op, fail-closed (identical rules in the SQLite store):
/// - the links must pass [`GleifParentLinks::validate`];
/// - per level, a row with the same `(child_lei, level, known_at)` and a DIFFERENT payload is
///   a conflict and rolls back the batch; an identical one is a silent no-op (an idempotent
///   replay, checked before the back-date rule because it stores nothing);
/// - per level, a link back-dated before the latest stored link of that `(child_lei, level)`,
///   or before the `known_at` of the child's current entity version, rolls back the batch
///   (equal is allowed: the service writes links at the same instant as `PutEntityVersion`).
///
/// Append-only history: no entity version is touched (Rule D3).
fn append_parent_links(
    tx: &mut MemoryState,
    lei: Lei,
    links: GleifParentLinks,
    new_gen: u64,
) -> Result<(), CoreError> {
    links.validate()?;
    let current_version_at = tx
        .entities
        .iter()
        .filter(|v| v.row.superseded_known_at.is_none() && v.row.lei.as_ref() == Some(&lei))
        .map(|v| v.row.known_at)
        .max();
    let mut fresh = Vec::with_capacity(2);
    for (level, link) in [
        (ParentLevel::Direct, links.direct),
        (ParentLevel::Ultimate, links.ultimate),
    ] {
        let same_level = || {
            tx.parent_links
                .iter()
                .filter(|r| r.lei == lei && r.level == level)
        };
        if let Some(stored) = same_level().find(|r| r.link.known_at == link.known_at) {
            if stored.link.same_link(&link) {
                // Identical duplicate: an idempotent replay stores nothing.
                continue;
            }
            return Err(CoreError::InvalidAdjustment(
                "conflicting parent link for the same child, level and known_at".into(),
            ));
        }
        if same_level().any(|r| link.known_at < r.link.known_at) {
            return Err(CoreError::InvalidAdjustment(
                "parent link is back-dated before the latest stored link of its level".into(),
            ));
        }
        if current_version_at.is_some_and(|v| link.known_at < v) {
            return Err(CoreError::InvalidAdjustment(
                "parent link is back-dated before the current entity version".into(),
            ));
        }
        fresh.push(ParentLinkRow {
            lei: lei.clone(),
            level,
            link,
            generation: new_gen,
        });
    }
    tx.parent_links.extend(fresh);
    Ok(())
}

/// Groups the append-only parent-link history by child LEI, keeping append order.
fn parent_history(rows: &[ParentLinkRow]) -> HashMap<&Lei, Vec<&ParentLinkRow>> {
    let mut out: HashMap<&Lei, Vec<&ParentLinkRow>> = HashMap::new();
    for row in rows {
        out.entry(&row.lei).or_default().push(row);
    }
    out
}

/// Latest link of one level with `link.known_at <= at`; none gives the default
/// `NoReportedParent` link with no exception. `(child_lei, level, known_at)` is unique (a
/// conflicting duplicate is rejected, an identical one is never stored twice), so there is no
/// tie to break.
fn latest_link_at(
    history: &[&ParentLinkRow],
    level: ParentLevel,
    at: Timestamp,
) -> GleifParentLink {
    history
        .iter()
        .filter(|r| r.level == level && r.link.known_at <= at)
        .max_by_key(|r| r.link.known_at)
        .map(|r| r.link.clone())
        .unwrap_or_default()
}

/// Derives the parents of one entity VERSION from the history known at `version.known_at`
/// (no look-ahead: a superseded version keeps the parents known when it was written).
fn derived_parents(history: &[&ParentLinkRow], at: Timestamp) -> GleifParentLinks {
    GleifParentLinks {
        direct: latest_link_at(history, ParentLevel::Direct, at),
        ultimate: latest_link_at(history, ParentLevel::Ultimate, at),
    }
}

fn with_derived_parents(
    row: &EntityProfile,
    history: &HashMap<&Lei, Vec<&ParentLinkRow>>,
) -> EntityProfile {
    let mut out = row.clone();
    out.parents = row
        .lei
        .as_ref()
        .and_then(|lei| history.get(lei))
        .map_or_else(GleifParentLinks::default, |h| {
            derived_parents(h, row.known_at)
        });
    out
}

fn validate_constraints(tx: &MemoryState) -> Result<(), CoreError> {
    // Unique current open verified alias per (namespace, symbol)
    let mut open_verified: std::collections::HashSet<(&AliasNamespace, &str)> =
        std::collections::HashSet::new();
    for v in &tx.aliases {
        let a = &v.row.alias;
        if a.is_current()
            && a.valid_to.is_none()
            && a.state == ResolutionState::DeterministicVerified
            && !open_verified.insert((&a.namespace, a.symbol.as_str()))
        {
            return Err(CoreError::InvalidAdjustment(
                "duplicate current open verified alias for (namespace, symbol)".into(),
            ));
        }
    }

    // Unique current LEI and current OpenDataId across entities
    let mut current_leis: std::collections::HashSet<&Lei> = std::collections::HashSet::new();
    let mut current_ods: std::collections::HashSet<&OpenDataId> = std::collections::HashSet::new();
    for v in &tx.entities {
        let e = &v.row;
        if e.superseded_known_at.is_none() {
            if let Some(ref lei) = e.lei {
                if !current_leis.insert(lei) {
                    return Err(CoreError::InvalidAdjustment(
                        "duplicate current entity LEI".into(),
                    ));
                }
            }
            if let Some(ref od) = e.open_data_id {
                if !current_ods.insert(od) {
                    return Err(CoreError::InvalidAdjustment(
                        "duplicate current entity OpenDataId".into(),
                    ));
                }
            }
        }
    }

    Ok(())
}

impl RosettaStore for MemoryRosettaStore {
    type Error = CoreError;

    async fn apply(&self, batch: RosettaWriteBatch) -> Result<Generation, Self::Error> {
        self.apply_sync(batch)
    }

    async fn snapshot(&self) -> Result<RosettaSnapshot, Self::Error> {
        self.snapshot_sync()
    }

    async fn delta_since(&self, g: Generation) -> Result<RosettaDelta, Self::Error> {
        self.delta_since_sync(g)
    }

    async fn negative(
        &self,
        ns: &AliasNamespace,
        symbol: &str,
        not_before: Timestamp,
    ) -> Result<Option<NegativeReason>, Self::Error> {
        self.negative_sync(ns, symbol, not_before)
    }

    async fn stale(
        &self,
        older_than: Timestamp,
        limit: u32,
    ) -> Result<Vec<StaleItem>, Self::Error> {
        self.stale_sync(older_than, limit)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::entity::{ParentRelationType, ParentRelationship};
    use crate::provider::ProviderId;
    use crate::rosetta::alias::{AliasLineage, TickerAlias};
    use crate::rosetta::evidence::ResolutionEvidence;
    use crate::rosetta::exchange::FigiExchCode;

    fn block_on<F: Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    #[test]
    fn memory_store_rolls_back_on_constraint_violation_and_tracks_deltas() {
        let store = MemoryRosettaStore::new();
        let t1: Timestamp = "2025-01-01T00:00:00Z".parse().unwrap();
        let t2: Timestamp = "2025-02-01T00:00:00Z".parse().unwrap();
        let us = FigiExchCode::parse("US").unwrap();
        let ns = AliasNamespace::FigiExchCode(us);
        let f1 = Figi::parse("BBG000B9XRY4").unwrap();
        let f2 = Figi::parse("BBG000BLNNH6").unwrap();
        let l1 = AliasLineage::compute(&ns, "AAPL", &f1, t1);
        let l2 = AliasLineage::compute(&ns, "AAPL", &f2, t1);

        let a1 = TickerAlias {
            lineage: l1,
            namespace: ns.clone(),
            symbol: "AAPL".into(),
            canonical_figi: f1,
            valid_from: t1,
            valid_to: None,
            known_at: t1,
            superseded_known_at: None,
            state: ResolutionState::Pending,
            evidence: ResolutionEvidence::AmbiguousCandidates { n: 2 },
            confidence: Some(0.5),
            source: ProviderId::new("openfigi").unwrap(),
        };

        let g1 = block_on(
            store.apply(RosettaWriteBatch(vec![RosettaWriteOp::OpenAlias(
                a1.clone(),
            )])),
        )
        .unwrap();
        assert_eq!(g1, Generation(1));

        // Promote a1 via ReviseAlias
        let mut promoted = a1.clone();
        promoted.state = ResolutionState::DeterministicVerified;
        promoted.evidence = ResolutionEvidence::TickerExchangeUnique;
        promoted.confidence = None;
        promoted.known_at = t2;

        let g2 = block_on(
            store.apply(RosettaWriteBatch(vec![RosettaWriteOp::ReviseAlias {
                prior_version_id: 1,
                at: t2,
                next: promoted,
            }])),
        )
        .unwrap();
        assert_eq!(g2, Generation(2));

        // Delta since g1 includes BOTH superseded version 1 and inserted version 2!
        let delta = block_on(store.delta_since(g1)).unwrap();
        assert_eq!(delta.aliases.len(), 2);
        assert_eq!(delta.aliases[0].alias.superseded_known_at, Some(t2));
        assert_eq!(delta.aliases[1].alias.superseded_known_at, None);

        // Second open verified alias for same (ns, symbol) fails and rolls back
        let dup = TickerAlias {
            lineage: l2,
            namespace: ns,
            symbol: "AAPL".into(),
            canonical_figi: f2,
            valid_from: t2,
            valid_to: None,
            known_at: t2,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: ProviderId::new("openfigi").unwrap(),
        };
        assert!(
            block_on(store.apply(RosettaWriteBatch(vec![RosettaWriteOp::OpenAlias(dup)]))).is_err()
        );
        assert_eq!(
            block_on(store.snapshot()).unwrap().generation,
            Generation(2)
        );
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn lei(s: &str) -> Lei {
        Lei::parse(s).unwrap()
    }

    fn profile(child: &Lei, name: &str, at: Timestamp) -> EntityProfile {
        EntityProfile {
            entity_key: EntityKey::from_canonical_id("lei", child.as_str()),
            open_data_id: None,
            lei: Some(child.clone()),
            cnpj: None,
            cvm_code: None,
            sec_cik: None,
            legal_name: name.into(),
            jurisdiction: Some("BR".into()),
            registration_status: None,
            parents: GleifParentLinks::default(),
            sanctions: None,
            state: ResolutionState::DeterministicVerified,
            known_at: at,
            superseded_known_at: None,
        }
    }

    fn known_parent(parent: &Lei, at: Timestamp) -> GleifParentLinks {
        let link = |relationship_type| GleifParentLink {
            relationship: ParentRelationship::KnownParent {
                parent_lei: parent.clone(),
                relationship_type,
            },
            reporting_exception: None,
            known_at: at,
        };
        GleifParentLinks {
            direct: link(ParentRelationType::DirectConsolidation),
            ultimate: link(ParentRelationType::UltimateConsolidation),
        }
    }

    fn entity_at(snap: &RosettaSnapshot, known_at: Timestamp) -> &EntityProfile {
        snap.entities
            .iter()
            .find(|e| e.known_at == known_at)
            .unwrap()
    }

    #[test]
    fn append_parent_links_is_history_only_and_parents_are_derived_per_version() {
        let child = lei("HWUPKR0MPOU8FGXBT394");
        let parent = lei("5493001KJTIIGC8Y1R12");
        let (t1, t2, t3) = (
            ts("2025-01-01T00:00:00Z"),
            ts("2025-02-01T00:00:00Z"),
            ts("2025-03-01T00:00:00Z"),
        );
        let store = MemoryRosettaStore::new();
        let g1 = block_on(
            store.apply(RosettaWriteBatch(vec![RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: profile(&child, "Child SA", t1),
            }])),
        )
        .unwrap();

        // Links learned at t2 without a new version: no version is mutated, and the t1
        // version does not see links that became known after it (no look-ahead).
        let g2 =
            block_on(
                store.apply(RosettaWriteBatch(vec![RosettaWriteOp::AppendParentLinks {
                    lei: child.clone(),
                    links: known_parent(&parent, t2),
                }])),
            )
            .unwrap();
        let snap = block_on(store.snapshot()).unwrap();
        assert_eq!(snap.entities.len(), 1);
        assert_eq!(entity_at(&snap, t1).parents, GleifParentLinks::default());
        assert!(entity_at(&snap, t1).superseded_known_at.is_none());

        // An AppendParentLinks-only batch still reaches a remote index: delta_since(g1)
        // re-sends the child's current entity version.
        let delta = block_on(store.delta_since(g1)).unwrap();
        assert_eq!(delta.generation, g2);
        assert_eq!(delta.entities.len(), 1);
        assert_eq!(delta.entities[0].known_at, t1);
        assert!(block_on(store.delta_since(g2)).unwrap().entities.is_empty());

        // The provider pattern: links + a new version at the same instant.
        block_on(store.apply(RosettaWriteBatch(vec![
            RosettaWriteOp::AppendParentLinks {
                lei: child.clone(),
                links: known_parent(&parent, t3),
            },
            RosettaWriteOp::PutEntityVersion {
                at: t3,
                profile: profile(&child, "Child S.A.", t3),
            },
        ])))
        .unwrap();
        let snap = block_on(store.snapshot()).unwrap();
        let v1 = entity_at(&snap, t1);
        let v3 = entity_at(&snap, t3);
        assert_eq!(v1.superseded_known_at, Some(t3));
        assert_eq!(
            v1.parents,
            GleifParentLinks::default(),
            "superseded version gained parents learned later"
        );
        assert_eq!(v3.parents, known_parent(&parent, t3));
        assert!(v3.superseded_known_at.is_none());

        // Point-in-time view through the index.
        let idx = crate::rosetta::RosettaIndex::from_snapshot(snap).unwrap();
        assert_eq!(
            idx.entity_profile_at(&child, t2).unwrap().parents,
            GleifParentLinks::default()
        );
        assert_eq!(
            idx.entity_profile_at(&child, t3)
                .unwrap()
                .parents
                .direct
                .relationship,
            ParentRelationship::KnownParent {
                parent_lei: parent,
                relationship_type: crate::entity::ParentRelationType::DirectConsolidation,
            }
        );
    }

    #[test]
    fn parent_link_with_parent_and_exception_rolls_back_the_batch() {
        let child = lei("HWUPKR0MPOU8FGXBT394");
        let parent = lei("5493001KJTIIGC8Y1R12");
        let t1 = ts("2025-01-01T00:00:00Z");
        let store = MemoryRosettaStore::new();
        let mut bad = known_parent(&parent, t1);
        bad.direct.reporting_exception =
            Some(crate::rosetta::gleif::ParentReportingException::NaturalPersons);
        let res = block_on(store.apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: profile(&child, "Child SA", t1),
            },
            RosettaWriteOp::AppendParentLinks {
                lei: child,
                links: bad,
            },
        ])));
        assert!(res.is_err());
        let snap = block_on(store.snapshot()).unwrap();
        assert_eq!(snap.generation, Generation(0));
        assert!(snap.entities.is_empty());
    }

    fn apply_ops(
        store: &MemoryRosettaStore,
        ops: Vec<RosettaWriteOp>,
    ) -> Result<Generation, CoreError> {
        block_on(store.apply(RosettaWriteBatch(ops)))
    }

    fn links_op(child: &Lei, links: GleifParentLinks) -> RosettaWriteOp {
        RosettaWriteOp::AppendParentLinks {
            lei: child.clone(),
            links,
        }
    }

    /// Rule (a): a known parent whose relationship type does not match its level rolls the
    /// whole batch back, at either level.
    #[test]
    fn parent_link_with_relationship_type_of_the_other_level_rolls_back_the_batch() {
        let child = lei("HWUPKR0MPOU8FGXBT394");
        let parent = lei("5493001KJTIIGC8Y1R12");
        let t1 = ts("2025-01-01T00:00:00Z");
        let store = MemoryRosettaStore::new();
        let good = known_parent(&parent, t1);
        for bad in [
            GleifParentLinks {
                direct: good.ultimate.clone(),
                ..good.clone()
            },
            GleifParentLinks {
                ultimate: good.direct.clone(),
                ..good.clone()
            },
        ] {
            let res = apply_ops(
                &store,
                vec![
                    RosettaWriteOp::PutEntityVersion {
                        at: t1,
                        profile: profile(&child, "Child SA", t1),
                    },
                    links_op(&child, bad),
                ],
            );
            assert!(res.is_err(), "mismatched relationship type was accepted");
            let snap = block_on(store.snapshot()).unwrap();
            assert_eq!(snap.generation, Generation(0));
            assert!(snap.entities.is_empty());
        }
        // The matching pairing is accepted and round-trips exactly.
        apply_ops(
            &store,
            vec![
                RosettaWriteOp::PutEntityVersion {
                    at: t1,
                    profile: profile(&child, "Child SA", t1),
                },
                links_op(&child, good.clone()),
            ],
        )
        .unwrap();
        assert_eq!(
            block_on(store.snapshot()).unwrap().entities[0].parents,
            good
        );
    }

    /// Rule (b): an identical duplicate `(child, level, known_at)` is a silent no-op; a
    /// different payload under the same key rolls the whole batch back.
    #[test]
    fn conflicting_duplicate_parent_link_rolls_back_and_identical_is_a_no_op() {
        let child = lei("HWUPKR0MPOU8FGXBT394");
        let parent = lei("5493001KJTIIGC8Y1R12");
        let t1 = ts("2025-01-01T00:00:00Z");
        let store = MemoryRosettaStore::new();
        let g1 = apply_ops(
            &store,
            vec![
                RosettaWriteOp::PutEntityVersion {
                    at: t1,
                    profile: profile(&child, "Child SA", t1),
                },
                links_op(&child, known_parent(&parent, t1)),
            ],
        )
        .unwrap();

        // Identical duplicate: accepted, stores nothing new, re-sends nothing.
        let g2 = apply_ops(&store, vec![links_op(&child, known_parent(&parent, t1))]).unwrap();
        assert!(g2 > g1);
        assert!(block_on(store.delta_since(g1)).unwrap().entities.is_empty());
        assert_eq!(store.state.lock().unwrap().parent_links.len(), 2);

        // Conflicting duplicate at either level: the whole batch (including the valid
        // entity version before it) rolls back.
        let t2 = ts("2025-02-01T00:00:00Z");
        let mut conflict_direct = known_parent(&parent, t1);
        conflict_direct.direct = GleifParentLink {
            relationship: ParentRelationship::NoReportedParent,
            reporting_exception: Some(
                crate::rosetta::gleif::ParentReportingException::NaturalPersons,
            ),
            known_at: t1,
        };
        let mut conflict_ultimate = known_parent(&parent, t1);
        conflict_ultimate.ultimate.relationship = ParentRelationship::NoReportedParent;
        for bad in [conflict_direct, conflict_ultimate] {
            let res = apply_ops(
                &store,
                vec![
                    RosettaWriteOp::PutEntityVersion {
                        at: t2,
                        profile: profile(&child, "Child S.A.", t2),
                    },
                    links_op(&child, bad),
                ],
            );
            assert!(
                res.is_err(),
                "conflicting duplicate parent link was accepted"
            );
            let snap = block_on(store.snapshot()).unwrap();
            assert_eq!(snap.generation, g2);
            assert_eq!(snap.entities.len(), 1);
            assert_eq!(snap.entities[0].parents, known_parent(&parent, t1));
        }
    }

    /// Rule (c): a link back-dated before the latest stored link of its level, or before the
    /// current entity version of the child, rolls the batch back; equal instants are accepted.
    #[test]
    fn back_dated_parent_link_rolls_back_the_batch() {
        let child = lei("HWUPKR0MPOU8FGXBT394");
        let parent = lei("5493001KJTIIGC8Y1R12");
        let other = lei("529900T8BM49AURSDO55");
        let (t1, t2, t3) = (
            ts("2025-01-01T00:00:00Z"),
            ts("2025-02-01T00:00:00Z"),
            ts("2025-03-01T00:00:00Z"),
        );
        let store = MemoryRosettaStore::new();
        // Equal to the version instant: accepted (the service pattern), in either op order.
        apply_ops(
            &store,
            vec![
                links_op(&child, known_parent(&parent, t2)),
                RosettaWriteOp::PutEntityVersion {
                    at: t2,
                    profile: profile(&child, "Child SA", t2),
                },
                RosettaWriteOp::PutEntityVersion {
                    at: t2,
                    profile: profile(&other, "Other SA", t2),
                },
                links_op(&other, GleifParentLinks::default()),
            ],
        )
        .unwrap_err();
        // (default links are known at the epoch, so the batch above is back-dated for
        // `other`; nothing of it was stored.)
        assert_eq!(
            block_on(store.snapshot()).unwrap().generation,
            Generation(0)
        );
        let g1 = apply_ops(
            &store,
            vec![
                links_op(&child, known_parent(&parent, t2)),
                RosettaWriteOp::PutEntityVersion {
                    at: t2,
                    profile: profile(&child, "Child SA", t2),
                },
                RosettaWriteOp::PutEntityVersion {
                    at: t2,
                    profile: profile(&other, "Other SA", t2),
                },
            ],
        )
        .unwrap();

        // Earlier than the current entity version of the child (no stored link yet).
        assert!(apply_ops(&store, vec![links_op(&other, known_parent(&parent, t1))]).is_err());
        // Earlier than the latest stored link of the level.
        assert!(apply_ops(&store, vec![links_op(&child, known_parent(&parent, t1))]).is_err());
        // Only one level back-dated still rejects the whole op and the whole batch.
        let mut mixed = known_parent(&parent, t3);
        mixed.ultimate.known_at = t1;
        assert!(apply_ops(
            &store,
            vec![
                RosettaWriteOp::PutEntityVersion {
                    at: t3,
                    profile: profile(&other, "Other S.A.", t3),
                },
                links_op(&child, mixed),
            ],
        )
        .is_err());
        let snap = block_on(store.snapshot()).unwrap();
        assert_eq!(snap.generation, g1);
        assert_eq!(snap.entities.len(), 2);

        // A later link at the same instant as a new version is accepted.
        apply_ops(
            &store,
            vec![
                RosettaWriteOp::PutEntityVersion {
                    at: t3,
                    profile: profile(&child, "Child S.A.", t3),
                },
                links_op(&child, known_parent(&other, t3)),
            ],
        )
        .unwrap();
        let snap = block_on(store.snapshot()).unwrap();
        assert_eq!(entity_at(&snap, t3).parents, known_parent(&other, t3));
    }
}
