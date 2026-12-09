//! Pure `std` in-memory [`RosettaStore`] enforcing the exact SQLite Entity Master invariants
//! (SPEC-0025 §4.1.11). Used by `sentinel-providers` and desktop tests without adding a
//! storage dependency.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use jiff::Timestamp;

use crate::entity::{Figi, Lei, OpenDataId, ParentRelationship, ResolutionState};
use crate::error::CoreError;
use crate::rosetta::alias::{normalize_alias_symbol, AliasNamespace};
use crate::rosetta::gleif::GleifParentLinks;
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

#[derive(Debug, Clone, Default)]
struct MemoryState {
    generation: u64,
    next_version_id: i64,
    instrument_keys: HashMap<Figi, Timestamp>,
    instruments: Vec<Versioned<InstrumentRecord>>,
    aliases: Vec<Versioned<StoredAlias>>,
    entity_keys: HashMap<EntityKey, Timestamp>,
    entities: Vec<Versioned<EntityProfile>>,
    parent_links: BTreeMap<(Lei, Timestamp), (GleifParentLinks, u64)>,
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
        Ok(RosettaSnapshot {
            generation: Generation(guard.generation),
            instruments: guard.instruments.iter().map(|v| v.row.clone()).collect(),
            aliases: guard.aliases.iter().map(|v| v.row.clone()).collect(),
            entities: guard.entities.iter().map(|v| v.row.clone()).collect(),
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
                .filter(|v| matches(v.generation, v.superseded_generation))
                .map(|v| v.row.clone())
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
            for link in [&links.direct, &links.ultimate] {
                if matches!(link.relationship, ParentRelationship::KnownParent { .. })
                    && link.reporting_exception.is_some()
                {
                    return Err(CoreError::InvalidAdjustment(
                        "parent link cannot have both parent_lei and reporting_exception".into(),
                    ));
                }
            }
            let ts = links.direct.known_at.max(links.ultimate.known_at);
            tx.parent_links
                .insert((lei.clone(), ts), (links.clone(), new_gen));
            // Also attach latest parent links to current entity profile in memory view if present.
            if let Some(cur) = tx
                .entities
                .iter_mut()
                .find(|v| v.row.lei.as_ref() == Some(&lei) && v.row.superseded_known_at.is_none())
            {
                cur.row.parents = links;
            }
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
}
