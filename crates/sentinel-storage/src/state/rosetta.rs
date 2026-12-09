//! SQLite Entity Master persistence (`StateStore: RosettaStore`) and read-only SA-4 reader
//! (`RosettaReader`, SPEC-0025 §4.4).
//!
//! Contains zero domain decisions: executes core-planned close-and-open [`RosettaWriteOp`]s
//! verbatim inside `BEGIN IMMEDIATE` transactions and enforces bitemporal visibility in SQL.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{params, OpenFlags, OptionalExtension, TransactionBehavior};
use sentinel_core::rosetta::{
    composite_for_mic, normalize_alias_symbol, AliasLineage, AliasNamespace, EntityKey,
    EntityProfile, FigiFamily, Generation, GleifParentLink, GleifParentLinks,
    GleifRegistrationStatus, IdentifierKind, InstrumentRecord, NegativeReason,
    ParentReportingException, ResolutionEvidence, RevalidationSubject, RosettaDelta,
    RosettaSnapshot, RosettaStore, RosettaWriteBatch, RosettaWriteOp, ScreeningOutcome,
    ScreeningRecord, ScreeningSubject, StaleItem, StoredAlias, TickerAlias, MAX_APPLY_BATCH_OPS,
    OPENSANCTIONS_ATTRIBUTION,
};
use sentinel_core::{
    AssetClass, Cnpj, CurrencyCode, Cusip, CvmCode, ExchangeMic, Figi, Isin, Lei, OpenDataId,
    ParentRelationType, ParentRelationship, ProviderId, ResolutionState, SanctionsStatus, SecCik,
    Sedol,
};

use crate::blocking::Connection;
use crate::state::StateStore;
use crate::StorageError;

/// Read-only identifier query fulfilling SPEC-0014 SA-4 (§4.4.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifierQuery {
    pub value: String,
    pub id_type: Option<IdentifierKind>,
    pub mic: Option<ExchangeMic>,
    pub as_of: Timestamp,
    /// Clamped to `1..=25`.
    pub limit: u16,
}

/// One candidate returned by [`RosettaReader::lookup_identifier`] (§4.4.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifierCandidate {
    pub canonical_figi: Option<Figi>,
    pub lei: Option<Lei>,
    pub open_data_id: Option<OpenDataId>,
    pub isin: Option<Isin>,
    pub cnpj: Option<Cnpj>,
    pub name: Option<String>,
    pub exchange_mic: Option<ExchangeMic>,
    pub asset_class: Option<AssetClass>,
    pub state: ResolutionState,
    pub fuzzy: bool,
    pub valid_from: Option<Timestamp>,
    pub valid_to: Option<Timestamp>,
    pub redistributable: bool,
    pub attribution: Option<&'static str>,
}

/// Read-only SQLite handle to the Entity Master (`SQLITE_OPEN_READ_ONLY | NO_MUTEX`,
/// busy timeout 2,000 ms). Never creates or migrates the database.
#[derive(Clone)]
pub struct RosettaReader {
    connection: Connection<rusqlite::Connection>,
}

impl RosettaReader {
    /// Opens an existing SQLite Entity Master strictly read-only.
    pub async fn open_read_only(sqlite_path: &Path) -> Result<Self, StorageError> {
        let path = sqlite_path.to_path_buf();
        let connection = Connection::open(move || {
            let db = rusqlite::Connection::open_with_flags(
                &path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            db.busy_timeout(Duration::from_millis(2_000))?;
            Ok(db)
        })
        .await?;
        Ok(Self { connection })
    }

    /// Full point-in-time snapshot of all Entity Master versions (one read transaction).
    pub async fn snapshot(&self) -> Result<RosettaSnapshot, StorageError> {
        self.connection.run(|db| read_snapshot(db, None)).await
    }

    /// Incremental delta of every version inserted or superseded after `g` (one read
    /// transaction).
    pub async fn delta_since(&self, g: Generation) -> Result<RosettaDelta, StorageError> {
        self.connection
            .run(move |db| read_snapshot(db, Some(g)))
            .await
    }

    /// Point-in-time identifier lookup applying both knowledge and valid axes in SQL (§4.4.4),
    /// inside one read transaction.
    pub async fn lookup_identifier(
        &self,
        q: &IdentifierQuery,
    ) -> Result<Vec<IdentifierCandidate>, StorageError> {
        let q = q.clone();
        self.connection
            .run(move |db| read_lookup_identifier(db, &q))
            .await
    }
}

/// Fixed-width SQL text of a [`Timestamp`]: RFC 3339 UTC with exactly nine fractional digits
/// and a trailing `Z` (e.g. `2025-01-01T00:00:00.500000000Z`).
///
/// Every bound written to or compared against a Rosetta timestamp column goes through this
/// helper, so lexical `TEXT` comparison in point-in-time predicates and schema `CHECK`s orders
/// exactly like the instants themselves (a variable-precision `…00.5Z` would sort before
/// `…00Z` and leak a later version). `Timestamp::from_str` parses it back losslessly.
fn ts_sql(t: Timestamp) -> String {
    format!("{t:.9}")
}

/// Runs [`load_snapshot`] inside one deferred read transaction so a concurrent writer can never
/// produce a torn snapshot or delta.
fn read_snapshot(
    db: &mut rusqlite::Connection,
    since: Option<Generation>,
) -> Result<RosettaSnapshot, StorageError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let out = load_snapshot(&tx, since)?;
    tx.commit()?;
    Ok(out)
}

/// Runs [`lookup_identifier_sync`] inside one deferred read transaction.
fn read_lookup_identifier(
    db: &mut rusqlite::Connection,
    q: &IdentifierQuery,
) -> Result<Vec<IdentifierCandidate>, StorageError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let out = lookup_identifier_sync(&tx, q)?;
    tx.commit()?;
    Ok(out)
}

impl StateStore {
    /// Current Rosetta Entity Master generation counter.
    pub async fn rosetta_generation(&self) -> Result<Generation, StorageError> {
        self.connection
            .run(|db| {
                let g: i64 = db.query_row(
                    "SELECT generation FROM rosetta_meta WHERE id = 1",
                    [],
                    |r| r.get(0),
                )?;
                Ok(Generation(i64_to_u64(g)?))
            })
            .await
    }
}

impl RosettaStore for StateStore {
    type Error = StorageError;

    async fn apply(&self, batch: RosettaWriteBatch) -> Result<Generation, Self::Error> {
        if batch.len() > MAX_APPLY_BATCH_OPS {
            return Err(StorageError::InvalidInput(
                "rosetta apply batch exceeds 5,000-op cap",
            ));
        }
        self.connection
            .run(move |db| apply_batch_sync(db, batch))
            .await
    }

    async fn snapshot(&self) -> Result<RosettaSnapshot, Self::Error> {
        self.connection.run(|db| read_snapshot(db, None)).await
    }

    async fn delta_since(&self, g: Generation) -> Result<RosettaDelta, Self::Error> {
        self.connection
            .run(move |db| read_snapshot(db, Some(g)))
            .await
    }

    async fn negative(
        &self,
        ns: &AliasNamespace,
        symbol: &str,
        not_before: Timestamp,
    ) -> Result<Option<NegativeReason>, Self::Error> {
        ns.validate()?;
        let ns_wire = ns.to_wire_str();
        let sym = normalize_alias_symbol(symbol)?;
        let nb = ts_sql(not_before);
        self.connection
            .run(move |db| {
                let row: Option<String> = db
                    .query_row(
                        "SELECT reason FROM rosetta_negative_cache
                         WHERE namespace = ?1 AND symbol = ?2 AND checked_at >= ?3",
                        params![ns_wire, sym, nb],
                        |r| r.get(0),
                    )
                    .optional()?;
                row.map(|s| Ok(NegativeReason::from_wire_str(&s)?))
                    .transpose()
            })
            .await
    }

    async fn stale(
        &self,
        older_than: Timestamp,
        limit: u32,
    ) -> Result<Vec<StaleItem>, Self::Error> {
        let cutoff = ts_sql(older_than);
        self.connection
            .run(move |db| {
                let mut stmt = db.prepare_cached(
                    "SELECT subject_kind, subject_key, last_validated_at
                     FROM rosetta_revalidation
                     WHERE last_validated_at < ?1
                     ORDER BY last_validated_at ASC
                     LIMIT ?2",
                )?;
                let mut rows = stmt.query(params![cutoff, i64::from(limit)])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let kind: String = row.get(0)?;
                    let key: String = row.get(1)?;
                    let at_s: String = row.get(2)?;
                    out.push(StaleItem {
                        subject: RevalidationSubject::from_wire_pair(&kind, &key)?,
                        last_validated_at: at_s.parse()?,
                    });
                }
                Ok(out)
            })
            .await
    }
}

fn state_to_sql(s: ResolutionState) -> &'static str {
    match s {
        ResolutionState::DeterministicVerified => "verified",
        ResolutionState::Pending => "pending",
        ResolutionState::Rejected => "rejected",
    }
}

fn state_from_sql(s: &str) -> Result<ResolutionState, StorageError> {
    match s {
        "verified" => Ok(ResolutionState::DeterministicVerified),
        "pending" => Ok(ResolutionState::Pending),
        "rejected" => Ok(ResolutionState::Rejected),
        _ => Err(StorageError::InvalidData(
            "unknown rosetta resolution state",
        )),
    }
}

fn asset_class_from_sql(s: &str) -> Result<AssetClass, StorageError> {
    match s {
        "EQ" => Ok(AssetClass::Eq),
        "ETF" => Ok(AssetClass::Etf),
        "IDX" => Ok(AssetClass::Idx),
        "CUR" => Ok(AssetClass::Cur),
        "CMD" => Ok(AssetClass::Cmd),
        "FUT" => Ok(AssetClass::Fut),
        "BND" => Ok(AssetClass::Bnd),
        "OPT" => Ok(AssetClass::Opt),
        _ => Err(StorageError::InvalidData("unknown rosetta asset_class")),
    }
}

fn i64_to_u64(v: i64) -> Result<u64, StorageError> {
    u64::try_from(v).map_err(|_| StorageError::InvalidData("negative unsigned integer in sqlite"))
}

fn u64_to_i64(v: u64) -> Result<i64, StorageError> {
    i64::try_from(v).map_err(|_| StorageError::InvalidInput("u64 exceeds sqlite i64 range"))
}

fn apply_batch_sync(
    db: &mut rusqlite::Connection,
    batch: RosettaWriteBatch,
) -> Result<Generation, StorageError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current_gen: i64 = tx.query_row(
        "SELECT generation FROM rosetta_meta WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    let new_gen = current_gen
        .checked_add(1)
        .ok_or(StorageError::InvalidData("rosetta generation overflow"))?;
    tx.execute(
        "UPDATE rosetta_meta SET generation = ?1 WHERE id = 1",
        [new_gen],
    )?;

    for op in batch.0 {
        match op {
            RosettaWriteOp::OpenAlias(alias) => {
                alias.validate()?;
                if alias.superseded_known_at.is_some() {
                    return Err(StorageError::InvalidInput(
                        "OpenAlias must have superseded_known_at == None",
                    ));
                }
                let known_str = ts_sql(alias.known_at);
                let mut ins_key = tx.prepare_cached(
                    "INSERT OR IGNORE INTO rosetta_instrument_keys (canonical_figi, first_known_at, generation)
                     VALUES (?1, ?2, ?3)",
                )?;
                ins_key.execute(params![alias.canonical_figi.as_str(), known_str, new_gen])?;
                insert_alias_row(&tx, &alias, new_gen)?;
            }
            RosettaWriteOp::ReviseAlias {
                prior_version_id,
                at,
                next,
            } => {
                next.validate()?;
                if next.known_at != at || next.superseded_known_at.is_some() {
                    return Err(StorageError::InvalidInput(
                        "ReviseAlias next must have known_at == at and superseded_known_at == None",
                    ));
                }
                // The prior version must belong to the same lineage as `next` (close-and-open
                // never moves a version into another lineage).
                let prior_lineage: Option<i64> = tx
                    .prepare_cached("SELECT lineage FROM rosetta_aliases WHERE version_id = ?1")?
                    .query_row([prior_version_id], |r| r.get(0))
                    .optional()?;
                match prior_lineage {
                    None => {
                        return Err(StorageError::InvalidData(
                            "ReviseAlias prior version missing or already superseded",
                        ));
                    }
                    Some(lineage) if lineage != u64_to_i64(next.lineage.0)? => {
                        return Err(StorageError::InvalidData(
                            "ReviseAlias next lineage differs from the prior version lineage",
                        ));
                    }
                    Some(_) => {}
                }
                let at_str = ts_sql(at);
                let mut sup = tx.prepare_cached(
                    "UPDATE rosetta_aliases SET superseded_known_at = ?1, superseded_generation = ?2
                     WHERE version_id = ?3 AND superseded_known_at IS NULL",
                )?;
                let affected = sup.execute(params![at_str, new_gen, prior_version_id])?;
                if affected != 1 {
                    return Err(StorageError::InvalidData(
                        "ReviseAlias prior version missing or already superseded",
                    ));
                }
                insert_alias_row(&tx, &next, new_gen)?;
            }
            RosettaWriteOp::PutInstrumentVersion { at, record } => {
                record.validate()?;
                if record.known_at != at || record.superseded_known_at.is_some() {
                    return Err(StorageError::InvalidInput(
                        "PutInstrumentVersion must have known_at == at and superseded_known_at == None",
                    ));
                }
                let at_str = ts_sql(at);
                let mut ins_key = tx.prepare_cached(
                    "INSERT OR IGNORE INTO rosetta_instrument_keys (canonical_figi, first_known_at, generation)
                     VALUES (?1, ?2, ?3)",
                )?;
                ins_key.execute(params![record.family.canonical.as_str(), at_str, new_gen])?;

                let current_vid: Option<i64> = tx
                    .prepare_cached(
                        "SELECT version_id FROM rosetta_instrument_versions
                         WHERE canonical_figi = ?1 AND superseded_known_at IS NULL",
                    )?
                    .query_row([record.family.canonical.as_str()], |r| r.get(0))
                    .optional()?;
                if let Some(vid) = current_vid {
                    let affected = tx
                        .prepare_cached(
                            "UPDATE rosetta_instrument_versions SET superseded_known_at = ?1, superseded_generation = ?2
                             WHERE version_id = ?3 AND superseded_known_at IS NULL",
                        )?
                        .execute(params![at_str, new_gen, vid])?;
                    if affected != 1 {
                        return Err(StorageError::InvalidData(
                            "instrument version supersede matched zero rows",
                        ));
                    }
                }
                insert_instrument_row(&tx, &record, new_gen)?;
            }
            RosettaWriteOp::PutEntityVersion { at, profile } => {
                profile.validate()?;
                if profile.known_at != at || profile.superseded_known_at.is_some() {
                    return Err(StorageError::InvalidInput(
                        "PutEntityVersion must have known_at == at and superseded_known_at == None",
                    ));
                }
                let at_str = ts_sql(at);
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO rosetta_entity_keys (entity_key, first_known_at, generation)
                     VALUES (?1, ?2, ?3)",
                )?
                .execute(params![profile.entity_key.0, at_str, new_gen])?;

                let current_vid: Option<i64> = tx
                    .prepare_cached(
                        "SELECT version_id FROM rosetta_entity_versions
                         WHERE entity_key = ?1 AND superseded_known_at IS NULL",
                    )?
                    .query_row([profile.entity_key.0], |r| r.get(0))
                    .optional()?;
                if let Some(vid) = current_vid {
                    let affected = tx
                        .prepare_cached(
                            "UPDATE rosetta_entity_versions SET superseded_known_at = ?1, superseded_generation = ?2
                             WHERE version_id = ?3 AND superseded_known_at IS NULL",
                        )?
                        .execute(params![at_str, new_gen, vid])?;
                    if affected != 1 {
                        return Err(StorageError::InvalidData(
                            "entity version supersede matched zero rows",
                        ));
                    }
                }
                insert_entity_row(&tx, &profile, new_gen)?;
            }
            RosettaWriteOp::AppendParentLinks { lei, links } => {
                append_parent_links(&tx, &lei, &links, new_gen)?;
            }
            RosettaWriteOp::AppendScreening(rec) => {
                rec.validate()?;
                let (subject_kind, subject_id) = match &rec.subject {
                    ScreeningSubject::Lei(l) => ("lei", l.as_str()),
                    ScreeningSubject::OpenData(od) => ("opendata", od.as_str()),
                };
                let (outcome, dataset, source_ts, fuzzy) = match &rec.outcome {
                    ScreeningOutcome::DeterministicHit {
                        status,
                        dataset,
                        source_timestamp,
                    } => {
                        let out = match status {
                            SanctionsStatus::Sanctioned => "sanctioned",
                            SanctionsStatus::PoliticallyExposed => "pep",
                            _ => {
                                return Err(StorageError::InvalidInput(
                                    "unsupported sanctions status in screening hit",
                                ));
                            }
                        };
                        (
                            out,
                            Some(dataset.as_str()),
                            Some(ts_sql(*source_timestamp)),
                            0i64,
                        )
                    }
                    ScreeningOutcome::NoDeterministicHit { fuzzy_candidates } => (
                        "no_deterministic_hit",
                        None,
                        None,
                        i64::from(*fuzzy_candidates),
                    ),
                };
                tx.prepare_cached(
                    "INSERT INTO rosetta_screenings
                     (subject_kind, subject_id, outcome, dataset, source_timestamp, dataset_version, fuzzy_candidates, known_at, generation)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?
                .execute(params![
                    subject_kind,
                    subject_id,
                    outcome,
                    dataset,
                    source_ts,
                    rec.dataset_version,
                    fuzzy,
                    ts_sql(rec.known_at),
                    new_gen
                ])?;
            }
            RosettaWriteOp::PutNegative {
                namespace,
                symbol,
                checked_at,
                reason,
            } => {
                namespace.validate()?;
                let sym = normalize_alias_symbol(&symbol)?;
                tx.prepare_cached(
                    "INSERT INTO rosetta_negative_cache (namespace, symbol, checked_at, reason)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (namespace, symbol) DO UPDATE SET
                       checked_at = excluded.checked_at,
                       reason = excluded.reason",
                )?
                .execute(params![
                    namespace.to_wire_str(),
                    sym,
                    ts_sql(checked_at),
                    reason.as_str()
                ])?;
            }
            RosettaWriteOp::TouchValidated { subject, at } => {
                let (kind, key) = subject.to_wire_pair();
                tx.prepare_cached(
                    "INSERT INTO rosetta_revalidation (subject_kind, subject_key, last_validated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT (subject_kind, subject_key) DO UPDATE SET
                       last_validated_at = excluded.last_validated_at",
                )?
                .execute(params![kind, key, ts_sql(at)])?;
            }
        }
    }

    tx.commit()?;
    Ok(Generation(i64_to_u64(new_gen)?))
}

/// Appends one `AppendParentLinks` op to the append-only `rosetta_parent_links` history,
/// fail-closed with the same rules as core `MemoryRosettaStore` (any error rolls back the
/// whole batch). No entity version is touched (Rule D3). Per level:
/// - a known parent must carry the relationship type of its level (`StorageError::InvalidInput`;
///   the type is not stored, it is derived from `level` on read, so any other pairing could
///   not round-trip);
/// - a row with the same `(child_lei, level, known_at)` and a DIFFERENT parent or reporting
///   exception is a conflict (`StorageError::InvalidData`); an identical one is a silent no-op
///   (idempotent replay, checked before the back-date rule because it stores nothing);
/// - a link earlier than the latest stored link of that `(child_lei, level)`, or earlier than
///   the `known_at` of the child's current entity version, is back-dated
///   (`StorageError::InvalidInput`); an equal instant is allowed.
///
/// A parent LEI together with a reporting exception is left to the table `CHECK`
/// (`StorageError::Sqlite`), never skipped.
fn append_parent_links(
    tx: &rusqlite::Transaction<'_>,
    lei: &Lei,
    links: &GleifParentLinks,
    new_gen: i64,
) -> Result<(), StorageError> {
    let levels = [
        (
            "direct",
            &links.direct,
            ParentRelationType::DirectConsolidation,
        ),
        (
            "ultimate",
            &links.ultimate,
            ParentRelationType::UltimateConsolidation,
        ),
    ];
    for (_, link, expected) in &levels {
        if let ParentRelationship::KnownParent {
            relationship_type, ..
        } = &link.relationship
        {
            if relationship_type != expected {
                return Err(StorageError::InvalidInput(
                    "parent link relationship type does not match its level",
                ));
            }
        }
    }
    let current_version_at: Option<Timestamp> = tx
        .prepare_cached(
            "SELECT MAX(known_at) FROM rosetta_entity_versions
             WHERE lei = ?1 AND superseded_known_at IS NULL",
        )?
        .query_row([lei.as_str()], |r| r.get::<_, Option<String>>(0))?
        .map(|s| s.parse())
        .transpose()?;
    for (level, link, _) in levels {
        let parent_lei = link.relationship.parent_lei().map(Lei::as_str);
        let exc = link
            .reporting_exception
            .as_ref()
            .map(ParentReportingException::as_str);
        let known_at = ts_sql(link.known_at);
        let stored: Option<(Option<String>, Option<String>)> = tx
            .prepare_cached(
                "SELECT parent_lei, reporting_exception FROM rosetta_parent_links
                 WHERE child_lei = ?1 AND level = ?2 AND known_at = ?3",
            )?
            .query_row(params![lei.as_str(), level, known_at], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((stored_parent, stored_exc)) = stored {
            if stored_parent.as_deref() == parent_lei && stored_exc.as_deref() == exc {
                continue;
            }
            return Err(StorageError::InvalidData(
                "conflicting parent link for the same child, level and known_at",
            ));
        }
        let latest: Option<Timestamp> = tx
            .prepare_cached(
                "SELECT MAX(known_at) FROM rosetta_parent_links
                 WHERE child_lei = ?1 AND level = ?2",
            )?
            .query_row(params![lei.as_str(), level], |r| {
                r.get::<_, Option<String>>(0)
            })?
            .map(|s| s.parse())
            .transpose()?;
        if latest.is_some_and(|l| link.known_at < l) {
            return Err(StorageError::InvalidInput(
                "parent link is back-dated before the latest stored link of its level",
            ));
        }
        if current_version_at.is_some_and(|v| link.known_at < v) {
            return Err(StorageError::InvalidInput(
                "parent link is back-dated before the current entity version",
            ));
        }
        tx.prepare_cached(
            "INSERT INTO rosetta_parent_links
             (child_lei, level, parent_lei, reporting_exception, known_at, generation)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            lei.as_str(),
            level,
            parent_lei,
            exc,
            known_at,
            new_gen
        ])?;
    }
    Ok(())
}

fn insert_alias_row(
    tx: &rusqlite::Transaction<'_>,
    alias: &TickerAlias,
    new_gen: i64,
) -> Result<(), StorageError> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO rosetta_aliases
         (lineage, namespace, symbol, canonical_figi, valid_from, valid_to, known_at, superseded_known_at,
          state, evidence, confidence, source_provider, generation, superseded_generation)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12, NULL)",
    )?;
    let lineage = u64_to_i64(alias.lineage.0)?;
    let ns = alias.namespace.to_wire_str();
    let vf = ts_sql(alias.valid_from);
    let vt = alias.valid_to.map(ts_sql);
    let ka = ts_sql(alias.known_at);
    let ev = alias.evidence.to_wire_str();
    let conf = alias.confidence.map(f64::from);
    stmt.execute(params![
        lineage,
        ns,
        alias.symbol,
        alias.canonical_figi.as_str(),
        vf,
        vt,
        ka,
        state_to_sql(alias.state),
        ev,
        conf,
        alias.source.as_str(),
        new_gen
    ])?;
    Ok(())
}

fn insert_instrument_row(
    tx: &rusqlite::Transaction<'_>,
    rec: &InstrumentRecord,
    new_gen: i64,
) -> Result<(), StorageError> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO rosetta_instrument_versions
         (canonical_figi, exchange_figi, composite_figi, share_class_figi, name, security_type, security_type2,
          isin, cusip, sedol, exchange_mic, currency, asset_class, issuer_lei, issuer_open_data_id,
          state, source_provider, known_at, superseded_known_at, generation, superseded_generation)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, NULL, ?19, NULL)",
    )?;
    stmt.execute(params![
        rec.family.canonical.as_str(),
        rec.family.exchange_level.as_ref().map(Figi::as_str),
        rec.family.composite.as_ref().map(Figi::as_str),
        rec.family.share_class.as_ref().map(Figi::as_str),
        rec.name.as_deref(),
        rec.security_type.as_deref(),
        rec.security_type2.as_deref(),
        rec.isin.as_ref().map(Isin::as_str),
        rec.cusip.as_ref().map(Cusip::as_str),
        rec.sedol.as_ref().map(Sedol::as_str),
        rec.exchange.as_ref().map(ExchangeMic::as_str),
        rec.currency.as_ref().map(CurrencyCode::as_str),
        rec.asset_class.map(AssetClass::code),
        rec.issuer_lei.as_ref().map(Lei::as_str),
        rec.issuer_open_data_id.as_ref().map(OpenDataId::as_str),
        state_to_sql(rec.state),
        rec.source.as_str(),
        ts_sql(rec.known_at),
        new_gen
    ])?;
    Ok(())
}

fn insert_entity_row(
    tx: &rusqlite::Transaction<'_>,
    p: &EntityProfile,
    new_gen: i64,
) -> Result<(), StorageError> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO rosetta_entity_versions
         (entity_key, open_data_id, lei, cnpj, cvm_code, sec_cik, legal_name, jurisdiction,
          registration_status, state, known_at, superseded_known_at, generation, superseded_generation)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12, NULL)",
    )?;
    stmt.execute(params![
        p.entity_key.0,
        p.open_data_id.as_ref().map(OpenDataId::as_str),
        p.lei.as_ref().map(Lei::as_str),
        p.cnpj.as_ref().map(Cnpj::as_str),
        p.cvm_code.as_ref().map(CvmCode::as_str),
        p.sec_cik.as_ref().map(SecCik::as_str),
        p.legal_name,
        p.jurisdiction.as_deref(),
        p.registration_status
            .as_ref()
            .map(GleifRegistrationStatus::as_str),
        state_to_sql(p.state),
        ts_sql(p.known_at),
        new_gen
    ])?;
    Ok(())
}

/// Entity-version projection with its parents derived per VERSION (shared parent-link rule):
/// for each level, the latest `rosetta_parent_links` row of that child LEI with
/// `link.known_at <= version.known_at`; none leaves the `d.*` / `u.*` columns NULL, which maps
/// to the `GleifParentLink` default. A superseded version therefore keeps the parents that were
/// known when it was written (no look-ahead). `(child_lei, level, known_at)` is the primary key,
/// so each join matches at most one row.
const ENTITY_SELECT: &str =
    "SELECT e.entity_key, e.open_data_id, e.lei, e.cnpj, e.cvm_code, e.sec_cik,
        e.legal_name, e.jurisdiction, e.registration_status, e.state, e.known_at,
        e.superseded_known_at,
        d.parent_lei, d.reporting_exception, d.known_at,
        u.parent_lei, u.reporting_exception, u.known_at
 FROM rosetta_entity_versions e
 LEFT JOIN rosetta_parent_links d
   ON d.child_lei = e.lei AND d.level = 'direct'
  AND d.known_at = (SELECT MAX(p.known_at) FROM rosetta_parent_links p
                    WHERE p.child_lei = e.lei AND p.level = 'direct'
                      AND p.known_at <= e.known_at)
 LEFT JOIN rosetta_parent_links u
   ON u.child_lei = e.lei AND u.level = 'ultimate'
  AND u.known_at = (SELECT MAX(p.known_at) FROM rosetta_parent_links p
                    WHERE p.child_lei = e.lei AND p.level = 'ultimate'
                      AND p.known_at <= e.known_at)";

/// Builds one derived parent link from the `parent_lei, reporting_exception, known_at` columns
/// of a joined `rosetta_parent_links` row (all NULL → default `NoReportedParent`).
fn derived_parent_link(
    rel_type: ParentRelationType,
    parent_lei: Option<String>,
    exception: Option<String>,
    known_at: Option<String>,
) -> Result<GleifParentLink, StorageError> {
    let Some(known_at) = known_at else {
        return Ok(GleifParentLink::default());
    };
    let relationship = match parent_lei {
        Some(p) => ParentRelationship::KnownParent {
            parent_lei: Lei::parse(&p)?,
            relationship_type: rel_type,
        },
        None => ParentRelationship::NoReportedParent,
    };
    Ok(GleifParentLink {
        relationship,
        reporting_exception: exception.map(|e| ParentReportingException::parse(&e)),
        known_at: known_at.parse()?,
    })
}

fn load_snapshot(
    db: &rusqlite::Connection,
    since: Option<Generation>,
) -> Result<RosettaSnapshot, StorageError> {
    let generation: i64 = db.query_row(
        "SELECT generation FROM rosetta_meta WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    let generation = Generation(i64_to_u64(generation)?);
    let since_i64 = since.map(|g| u64_to_i64(g.0)).transpose()?;

    // 1. Instruments
    let instruments = {
        let sql = if since_i64.is_some() {
            "SELECT canonical_figi, exchange_figi, composite_figi, share_class_figi, name, security_type,
                    security_type2, isin, cusip, sedol, exchange_mic, currency, asset_class, issuer_lei,
                    issuer_open_data_id, state, source_provider, known_at, superseded_known_at
             FROM rosetta_instrument_versions
             WHERE generation > ?1 OR superseded_generation > ?1"
        } else {
            "SELECT canonical_figi, exchange_figi, composite_figi, share_class_figi, name, security_type,
                    security_type2, isin, cusip, sedol, exchange_mic, currency, asset_class, issuer_lei,
                    issuer_open_data_id, state, source_provider, known_at, superseded_known_at
             FROM rosetta_instrument_versions"
        };
        let mut stmt = db.prepare_cached(sql)?;
        let mut rows = if let Some(g) = since_i64 {
            stmt.query([g])?
        } else {
            stmt.query([])?
        };
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let canonical = Figi::parse(&r.get::<_, String>(0)?)?;
            let exchange_level = r
                .get::<_, Option<String>>(1)?
                .map(|s| Figi::parse(&s))
                .transpose()?;
            let composite = r
                .get::<_, Option<String>>(2)?
                .map(|s| Figi::parse(&s))
                .transpose()?;
            let share_class = r
                .get::<_, Option<String>>(3)?
                .map(|s| Figi::parse(&s))
                .transpose()?;
            let family = FigiFamily::from_parts(canonical, exchange_level, composite, share_class)?;
            out.push(InstrumentRecord {
                family,
                name: r.get(4)?,
                security_type: r.get(5)?,
                security_type2: r.get(6)?,
                isin: r
                    .get::<_, Option<String>>(7)?
                    .map(|s| Isin::parse(&s))
                    .transpose()?,
                cusip: r
                    .get::<_, Option<String>>(8)?
                    .map(|s| Cusip::parse(&s))
                    .transpose()?,
                sedol: r
                    .get::<_, Option<String>>(9)?
                    .map(|s| Sedol::parse(&s))
                    .transpose()?,
                exchange: r
                    .get::<_, Option<String>>(10)?
                    .map(|s| ExchangeMic::parse(&s))
                    .transpose()?,
                currency: r
                    .get::<_, Option<String>>(11)?
                    .map(|s| CurrencyCode::parse(&s))
                    .transpose()?,
                asset_class: r
                    .get::<_, Option<String>>(12)?
                    .map(|s| asset_class_from_sql(&s))
                    .transpose()?,
                issuer_lei: r
                    .get::<_, Option<String>>(13)?
                    .map(|s| Lei::parse(&s))
                    .transpose()?,
                issuer_open_data_id: r
                    .get::<_, Option<String>>(14)?
                    .map(|s| OpenDataId::parse(&s))
                    .transpose()?,
                state: state_from_sql(&r.get::<_, String>(15)?)?,
                source: ProviderId::new(r.get::<_, String>(16)?)?,
                known_at: r.get::<_, String>(17)?.parse()?,
                superseded_known_at: r
                    .get::<_, Option<String>>(18)?
                    .map(|s| s.parse())
                    .transpose()?,
            });
        }
        out
    };

    // 2. Aliases
    let aliases = {
        let sql = if since_i64.is_some() {
            "SELECT version_id, lineage, namespace, symbol, canonical_figi, valid_from, valid_to,
                    known_at, superseded_known_at, state, evidence, confidence, source_provider
             FROM rosetta_aliases
             WHERE generation > ?1 OR superseded_generation > ?1"
        } else {
            "SELECT version_id, lineage, namespace, symbol, canonical_figi, valid_from, valid_to,
                    known_at, superseded_known_at, state, evidence, confidence, source_provider
             FROM rosetta_aliases"
        };
        let mut stmt = db.prepare_cached(sql)?;
        let mut rows = if let Some(g) = since_i64 {
            stmt.query([g])?
        } else {
            stmt.query([])?
        };
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let version_id: i64 = r.get(0)?;
            let lineage = AliasLineage(i64_to_u64(r.get::<_, i64>(1)?)?);
            let namespace = AliasNamespace::from_wire_str(&r.get::<_, String>(2)?)?;
            let symbol: String = r.get(3)?;
            let canonical_figi = Figi::parse(&r.get::<_, String>(4)?)?;
            let valid_from: Timestamp = r.get::<_, String>(5)?.parse()?;
            let valid_to: Option<Timestamp> = r
                .get::<_, Option<String>>(6)?
                .map(|s| s.parse())
                .transpose()?;
            let known_at: Timestamp = r.get::<_, String>(7)?.parse()?;
            let superseded_known_at: Option<Timestamp> = r
                .get::<_, Option<String>>(8)?
                .map(|s| s.parse())
                .transpose()?;
            let state = state_from_sql(&r.get::<_, String>(9)?)?;
            let evidence = ResolutionEvidence::from_wire_str(&r.get::<_, String>(10)?)?;
            #[allow(clippy::cast_possible_truncation)]
            let confidence = r.get::<_, Option<f64>>(11)?.map(|v| v as f32);
            let source = ProviderId::new(r.get::<_, String>(12)?)?;
            out.push(StoredAlias {
                version_id,
                alias: TickerAlias {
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
                },
            });
        }
        out
    };

    // 3. Entities, each version with its parents derived from the parent-link history known
    // at that version's `known_at`. A delta also re-sends the current version of every child
    // LEI whose parent links were appended after `g`, so an `AppendParentLinks`-only batch
    // still reaches a remote index.
    let entities = {
        let sql = if since_i64.is_some() {
            format!(
                "{ENTITY_SELECT}
                 WHERE e.generation > ?1 OR e.superseded_generation > ?1
                    OR (e.superseded_known_at IS NULL AND e.lei IN
                          (SELECT child_lei FROM rosetta_parent_links WHERE generation > ?1))"
            )
        } else {
            ENTITY_SELECT.to_owned()
        };
        let mut stmt = db.prepare_cached(&sql)?;
        let mut rows = if let Some(g) = since_i64 {
            stmt.query([g])?
        } else {
            stmt.query([])?
        };
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let entity_key = EntityKey(r.get(0)?);
            let open_data_id = r
                .get::<_, Option<String>>(1)?
                .map(|s| OpenDataId::parse(&s))
                .transpose()?;
            let lei = r
                .get::<_, Option<String>>(2)?
                .map(|s| Lei::parse(&s))
                .transpose()?;
            let parents = GleifParentLinks {
                direct: derived_parent_link(
                    ParentRelationType::DirectConsolidation,
                    r.get(12)?,
                    r.get(13)?,
                    r.get(14)?,
                )?,
                ultimate: derived_parent_link(
                    ParentRelationType::UltimateConsolidation,
                    r.get(15)?,
                    r.get(16)?,
                    r.get(17)?,
                )?,
            };
            out.push(EntityProfile {
                entity_key,
                open_data_id,
                lei,
                cnpj: r
                    .get::<_, Option<String>>(3)?
                    .map(|s| Cnpj::parse(&s))
                    .transpose()?,
                cvm_code: r
                    .get::<_, Option<String>>(4)?
                    .map(|s| CvmCode::parse(&s))
                    .transpose()?,
                sec_cik: r
                    .get::<_, Option<String>>(5)?
                    .map(|s| SecCik::parse(&s))
                    .transpose()?,
                legal_name: r.get(6)?,
                jurisdiction: r.get(7)?,
                registration_status: r
                    .get::<_, Option<String>>(8)?
                    .map(|s| GleifRegistrationStatus::parse(&s)),
                parents,
                sanctions: None,
                state: state_from_sql(&r.get::<_, String>(9)?)?,
                known_at: r.get::<_, String>(10)?.parse()?,
                superseded_known_at: r
                    .get::<_, Option<String>>(11)?
                    .map(|s| s.parse())
                    .transpose()?,
            });
        }
        out
    };

    // 4. Screenings
    let screenings = {
        let sql = if since_i64.is_some() {
            "SELECT subject_kind, subject_id, outcome, dataset, source_timestamp, dataset_version,
                    fuzzy_candidates, known_at
             FROM rosetta_screenings
             WHERE generation > ?1"
        } else {
            "SELECT subject_kind, subject_id, outcome, dataset, source_timestamp, dataset_version,
                    fuzzy_candidates, known_at
             FROM rosetta_screenings"
        };
        let mut stmt = db.prepare_cached(sql)?;
        let mut rows = if let Some(g) = since_i64 {
            stmt.query([g])?
        } else {
            stmt.query([])?
        };
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let kind: String = r.get(0)?;
            let id: String = r.get(1)?;
            let subject = match kind.as_str() {
                "lei" => ScreeningSubject::Lei(Lei::parse(&id)?),
                "opendata" => ScreeningSubject::OpenData(OpenDataId::parse(&id)?),
                _ => {
                    return Err(StorageError::InvalidData(
                        "unknown rosetta screening subject_kind",
                    ));
                }
            };
            let outcome_s: String = r.get(2)?;
            let dataset: Option<String> = r.get(3)?;
            let source_ts: Option<String> = r.get(4)?;
            let dataset_version: String = r.get(5)?;
            let fuzzy_i64: i64 = r.get(6)?;
            let known_at: Timestamp = r.get::<_, String>(7)?.parse()?;
            let outcome = match outcome_s.as_str() {
                "sanctioned" => ScreeningOutcome::deterministic_hit(
                    SanctionsStatus::Sanctioned,
                    dataset.ok_or(StorageError::InvalidData("missing screening dataset"))?,
                    source_ts
                        .ok_or(StorageError::InvalidData(
                            "missing screening source_timestamp",
                        ))?
                        .parse()?,
                )?,
                "pep" => ScreeningOutcome::deterministic_hit(
                    SanctionsStatus::PoliticallyExposed,
                    dataset.ok_or(StorageError::InvalidData("missing screening dataset"))?,
                    source_ts
                        .ok_or(StorageError::InvalidData(
                            "missing screening source_timestamp",
                        ))?
                        .parse()?,
                )?,
                "no_deterministic_hit" => ScreeningOutcome::NoDeterministicHit {
                    fuzzy_candidates: u16::try_from(fuzzy_i64).unwrap_or(u16::MAX),
                },
                _ => {
                    return Err(StorageError::InvalidData(
                        "unknown rosetta screening outcome",
                    ));
                }
            };
            out.push(ScreeningRecord {
                subject,
                outcome,
                dataset_version,
                known_at,
            });
        }
        out
    };

    Ok(RosettaSnapshot {
        generation,
        instruments,
        aliases,
        entities,
        screenings,
    })
}

fn has_screening_as_of(
    db: &rusqlite::Connection,
    lei: Option<&Lei>,
    open_data_id: Option<&OpenDataId>,
    as_of_str: &str,
) -> Result<bool, StorageError> {
    if let Some(l) = lei {
        let hit: Option<i64> = db
            .prepare_cached(
                "SELECT 1 FROM rosetta_screenings
                 WHERE subject_kind = 'lei' AND subject_id = ?1 AND known_at <= ?2
                 LIMIT 1",
            )?
            .query_row(params![l.as_str(), as_of_str], |r| r.get(0))
            .optional()?;
        if hit.is_some() {
            return Ok(true);
        }
    }
    if let Some(od) = open_data_id {
        let hit: Option<i64> = db
            .prepare_cached(
                "SELECT 1 FROM rosetta_screenings
                 WHERE subject_kind = 'opendata' AND subject_id = ?1 AND known_at <= ?2
                 LIMIT 1",
            )?
            .query_row(params![od.as_str(), as_of_str], |r| r.get(0))
            .optional()?;
        if hit.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn infer_kind(raw: &str) -> IdentifierKind {
    let trimmed = raw.trim().to_ascii_uppercase();
    if Figi::parse(&trimmed).is_ok() {
        IdentifierKind::Figi
    } else if Lei::parse(&trimmed).is_ok() {
        IdentifierKind::Lei
    } else if Isin::parse(&trimmed).is_ok() {
        IdentifierKind::Isin
    } else if Cusip::parse(&trimmed).is_ok() {
        IdentifierKind::Cusip
    } else if Sedol::parse(&trimmed).is_ok() {
        IdentifierKind::Sedol
    } else if Cnpj::parse(raw.trim()).is_ok() {
        IdentifierKind::Cnpj
    } else {
        IdentifierKind::Ticker
    }
}

/// One alias hit: `(canonical_figi, state, valid_from, valid_to)`. `valid_from` is `None` for a
/// direct canonical-FIGI match without a `FigiAlias` row: no valid-time interval is known, and
/// the query instant is never reported as one.
type AliasHit = (
    String,
    ResolutionState,
    Option<Timestamp>,
    Option<Timestamp>,
);

/// Collects the `canonical_figi, state, valid_from, valid_to` rows of an alias query.
fn collect_alias_hits(
    mut rows: rusqlite::Rows<'_>,
    out: &mut Vec<AliasHit>,
) -> Result<(), StorageError> {
    while let Some(r) = rows.next()? {
        out.push((
            r.get(0)?,
            state_from_sql(&r.get::<_, String>(1)?)?,
            Some(r.get::<_, String>(2)?.parse()?),
            r.get::<_, Option<String>>(3)?
                .map(|s| s.parse())
                .transpose()?,
        ));
    }
    Ok(())
}

/// Entity column and normalized value of an entity-identifier lookup; `None` for every
/// instrument-identifier kind.
fn entity_lookup_key(
    kind: IdentifierKind,
    raw: &str,
) -> Result<Option<(&'static str, String)>, StorageError> {
    let v = raw.trim();
    Ok(match kind {
        IdentifierKind::Lei => Some(("lei", Lei::parse(v)?.as_str().to_owned())),
        IdentifierKind::Cnpj => Some(("cnpj", Cnpj::parse(v)?.as_str().to_owned())),
        IdentifierKind::CvmCode => Some(("cvm_code", CvmCode::parse(v)?.as_str().to_owned())),
        IdentifierKind::SecCik => Some(("sec_cik", SecCik::parse(v)?.as_str().to_owned())),
        IdentifierKind::OpenDataId => {
            Some(("open_data_id", OpenDataId::parse(v)?.as_str().to_owned()))
        }
        _ => None,
    })
}

fn lookup_identifier_sync(
    db: &rusqlite::Connection,
    q: &IdentifierQuery,
) -> Result<Vec<IdentifierCandidate>, StorageError> {
    let limit = usize::from(q.limit.clamp(1, 25));
    let as_of_str = ts_sql(q.as_of);
    let kind = q.id_type.unwrap_or_else(|| infer_kind(&q.value));

    let mut candidates: Vec<IdentifierCandidate> = Vec::new();
    if let Some((col, val)) = entity_lookup_key(kind, &q.value)? {
        entity_candidates(db, col, &val, &as_of_str, &mut candidates)?;
    } else if matches!(
        kind,
        IdentifierKind::Figi
            | IdentifierKind::Isin
            | IdentifierKind::Cusip
            | IdentifierKind::Sedol
            | IdentifierKind::Ticker
    ) {
        instrument_candidates(db, kind, q, &as_of_str, &mut candidates)?;
    }

    // Verified first, then Pending (fuzzy), ordered by (state_rank, canonical_figi)
    candidates.sort_by(|a, b| {
        let rank = |s: ResolutionState| match s {
            ResolutionState::DeterministicVerified => 0u8,
            ResolutionState::Pending => 1u8,
            ResolutionState::Rejected => 2u8,
        };
        rank(a.state)
            .cmp(&rank(b.state))
            .then_with(|| a.canonical_figi.cmp(&b.canonical_figi))
    });
    candidates.truncate(limit);
    Ok(candidates)
}

/// Entity-identifier path (LEI, CNPJ, CVM code, SEC CIK, OpenDataId): PIT entity versions on
/// the knowledge axis, flagged non-redistributable when screening data is visible at `as_of`.
fn entity_candidates(
    db: &rusqlite::Connection,
    col: &'static str,
    val: &str,
    as_of_str: &str,
    out: &mut Vec<IdentifierCandidate>,
) -> Result<(), StorageError> {
    let sql = format!(
        "SELECT open_data_id, lei, cnpj, legal_name, state
         FROM rosetta_entity_versions
         WHERE {col} = ?1
           AND known_at <= ?2
           AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
           AND state <> 'rejected'"
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let mut rows = stmt.query(params![val, as_of_str])?;
    while let Some(r) = rows.next()? {
        let open_data_id = r
            .get::<_, Option<String>>(0)?
            .map(|s| OpenDataId::parse(&s))
            .transpose()?;
        let lei = r
            .get::<_, Option<String>>(1)?
            .map(|s| Lei::parse(&s))
            .transpose()?;
        let cnpj = r
            .get::<_, Option<String>>(2)?
            .map(|s| Cnpj::parse(&s))
            .transpose()?;
        let legal_name: String = r.get(3)?;
        let state = state_from_sql(&r.get::<_, String>(4)?)?;
        let screened = has_screening_as_of(db, lei.as_ref(), open_data_id.as_ref(), as_of_str)?;
        out.push(IdentifierCandidate {
            canonical_figi: None,
            lei,
            open_data_id,
            isin: None,
            cnpj,
            name: Some(legal_name),
            exchange_mic: None,
            asset_class: None,
            state,
            fuzzy: state != ResolutionState::DeterministicVerified,
            valid_from: None,
            valid_to: None,
            redistributable: !screened,
            attribution: screened.then_some(OPENSANCTIONS_ATTRIBUTION),
        });
    }
    Ok(())
}

/// Instrument-identifier path (FIGI, ISIN/CUSIP/SEDOL with the §4.1.5 scope rule, ticker):
/// alias versions filtered on both axes in SQL, one candidate per distinct canonical FIGI.
fn instrument_candidates(
    db: &rusqlite::Connection,
    kind: IdentifierKind,
    q: &IdentifierQuery,
    as_of_str: &str,
    out: &mut Vec<IdentifierCandidate>,
) -> Result<(), StorageError> {
    let sym = normalize_alias_symbol(&q.value)?;
    let mut alias_rows: Vec<AliasHit> = Vec::new();

    match kind {
        IdentifierKind::Figi => {
            let figi = Figi::parse(&sym)?;
            // Resolve FigiAlias first in SQL with two-axis PIT predicate
            let mut stmt = db.prepare_cached(
                "SELECT canonical_figi, state, valid_from, valid_to
                 FROM rosetta_aliases
                 WHERE namespace = 'figi' AND symbol = ?1
                   AND known_at <= ?2 AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
                   AND valid_from <= ?2 AND (valid_to IS NULL OR valid_to > ?2)
                   AND state <> 'rejected'",
            )?;
            collect_alias_hits(
                stmt.query(params![figi.as_str(), as_of_str])?,
                &mut alias_rows,
            )?;
            if alias_rows.is_empty() {
                // Direct canonical instrument check: no alias row, so no valid-time interval.
                let direct: Option<(String, String)> = db
                    .prepare_cached(
                        "SELECT canonical_figi, state FROM rosetta_instrument_versions
                         WHERE canonical_figi = ?1
                           AND known_at <= ?2 AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
                           AND state <> 'rejected'",
                    )?
                    .query_row(params![figi.as_str(), as_of_str], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })
                    .optional()?;
                if let Some((cf, st)) = direct {
                    alias_rows.push((cf, state_from_sql(&st)?, None, None));
                }
            }
        }
        IdentifierKind::Isin | IdentifierKind::Cusip | IdentifierKind::Sedol => {
            let prefix = match kind {
                IdentifierKind::Isin => "isin",
                IdentifierKind::Cusip => "cusip",
                _ => "sedol",
            };
            if let Some(ref mic) = q.mic {
                // Only the composite scope of that MIC; an unknown MIC searches nothing.
                if let Some(comp) = composite_for_mic(mic) {
                    let ns = format!("{prefix}:{}", comp.as_str());
                    let mut stmt = db.prepare_cached(
                        "SELECT canonical_figi, state, valid_from, valid_to
                         FROM rosetta_aliases
                         WHERE namespace = ?1 AND symbol = ?2
                           AND known_at <= ?3 AND (superseded_known_at IS NULL OR superseded_known_at > ?3)
                           AND valid_from <= ?3 AND (valid_to IS NULL OR valid_to > ?3)
                           AND state <> 'rejected'",
                    )?;
                    collect_alias_hits(stmt.query(params![ns, sym, as_of_str])?, &mut alias_rows)?;
                }
            } else {
                let pattern = format!("{prefix}:*");
                let mut stmt = db.prepare_cached(
                    "SELECT canonical_figi, state, valid_from, valid_to
                     FROM rosetta_aliases
                     WHERE symbol = ?1 AND namespace GLOB ?2
                       AND known_at <= ?3 AND (superseded_known_at IS NULL OR superseded_known_at > ?3)
                       AND valid_from <= ?3 AND (valid_to IS NULL OR valid_to > ?3)
                       AND state <> 'rejected'",
                )?;
                collect_alias_hits(
                    stmt.query(params![sym, pattern, as_of_str])?,
                    &mut alias_rows,
                )?;
            }
        }
        _ => {
            // Ticker lookup (scoped by MIC if provided, else all ticker namespaces)
            if let Some(ref mic) = q.mic {
                let mic_ns = format!("mic:{}", mic.as_str());
                let comp_ns = composite_for_mic(mic).map(|c| format!("exch:{}", c.as_str()));
                let mut stmt = db.prepare_cached(
                    "SELECT canonical_figi, state, valid_from, valid_to
                     FROM rosetta_aliases
                     WHERE symbol = ?1 AND (namespace = ?2 OR (?3 IS NOT NULL AND namespace = ?3))
                       AND known_at <= ?4 AND (superseded_known_at IS NULL OR superseded_known_at > ?4)
                       AND valid_from <= ?4 AND (valid_to IS NULL OR valid_to > ?4)
                       AND state <> 'rejected'",
                )?;
                collect_alias_hits(
                    stmt.query(params![sym, mic_ns, comp_ns, as_of_str])?,
                    &mut alias_rows,
                )?;
            } else {
                let mut stmt = db.prepare_cached(
                    "SELECT canonical_figi, state, valid_from, valid_to
                     FROM rosetta_aliases
                     WHERE symbol = ?1
                       AND (namespace GLOB 'mic:*' OR namespace GLOB 'exch:*' OR namespace GLOB 'vendor:*')
                       AND known_at <= ?2 AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
                       AND valid_from <= ?2 AND (valid_to IS NULL OR valid_to > ?2)
                       AND state <> 'rejected'",
                )?;
                collect_alias_hits(stmt.query(params![sym, as_of_str])?, &mut alias_rows)?;
            }
        }
    }

    // Deduplicate per canonical_figi, preferring DeterministicVerified over Pending.
    let mut by_figi: BTreeMap<String, (ResolutionState, Option<Timestamp>, Option<Timestamp>)> =
        BTreeMap::new();
    for (cf, st, vf, vt) in alias_rows {
        match by_figi.get(&cf) {
            Some((prev_st, _, _))
                if *prev_st == ResolutionState::DeterministicVerified
                    && st != ResolutionState::DeterministicVerified => {}
            _ => {
                by_figi.insert(cf, (st, vf, vt));
            }
        }
    }

    for (cf, (st, vf, vt)) in by_figi {
        out.push(instrument_candidate(db, &cf, st, vf, vt, as_of_str)?);
    }
    Ok(())
}

/// Enriches one canonical-FIGI hit with its PIT instrument version, issuer entity and
/// screening visibility at `as_of`.
fn instrument_candidate(
    db: &rusqlite::Connection,
    cf: &str,
    st: ResolutionState,
    vf: Option<Timestamp>,
    vt: Option<Timestamp>,
    as_of_str: &str,
) -> Result<IdentifierCandidate, StorageError> {
    struct InstMetaRow {
        name: Option<String>,
        isin: Option<String>,
        exchange_mic: Option<String>,
        asset_class: Option<String>,
        issuer_lei: Option<String>,
        issuer_open_data_id: Option<String>,
    }
    let figi = Figi::parse(cf)?;
    let inst_row: Option<InstMetaRow> = db
        .prepare_cached(
            "SELECT name, isin, exchange_mic, asset_class, issuer_lei, issuer_open_data_id
             FROM rosetta_instrument_versions
             WHERE canonical_figi = ?1
               AND known_at <= ?2 AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
             LIMIT 1",
        )?
        .query_row(params![cf, as_of_str], |r| {
            Ok(InstMetaRow {
                name: r.get(0)?,
                isin: r.get(1)?,
                exchange_mic: r.get(2)?,
                asset_class: r.get(3)?,
                issuer_lei: r.get(4)?,
                issuer_open_data_id: r.get(5)?,
            })
        })
        .optional()?;

    let (name, isin, exchange_mic, asset_class, issuer_lei, mut issuer_open_data_id) =
        if let Some(m) = inst_row {
            (
                m.name,
                m.isin.map(|s| Isin::parse(&s)).transpose()?,
                m.exchange_mic.map(|s| ExchangeMic::parse(&s)).transpose()?,
                m.asset_class
                    .map(|s| asset_class_from_sql(&s))
                    .transpose()?,
                m.issuer_lei.map(|s| Lei::parse(&s)).transpose()?,
                m.issuer_open_data_id
                    .map(|s| OpenDataId::parse(&s))
                    .transpose()?,
            )
        } else {
            (None, None, None, None, None, None)
        };

    // Look up PIT entity CNPJ / OpenDataId if issuer_lei is known
    let mut cnpj = None;
    if let Some(ref l) = issuer_lei {
        let ent: Option<(Option<String>, Option<String>)> = db
            .prepare_cached(
                "SELECT open_data_id, cnpj FROM rosetta_entity_versions
                 WHERE lei = ?1
                   AND known_at <= ?2 AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
                 LIMIT 1",
            )?
            .query_row(params![l.as_str(), as_of_str], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((od, c)) = ent {
            if issuer_open_data_id.is_none() {
                issuer_open_data_id = od.map(|s| OpenDataId::parse(&s)).transpose()?;
            }
            cnpj = c.map(|s| Cnpj::parse(&s)).transpose()?;
        }
    }

    let screened = has_screening_as_of(
        db,
        issuer_lei.as_ref(),
        issuer_open_data_id.as_ref(),
        as_of_str,
    )?;
    Ok(IdentifierCandidate {
        canonical_figi: Some(figi),
        lei: issuer_lei,
        open_data_id: issuer_open_data_id,
        isin,
        cnpj,
        name,
        exchange_mic,
        asset_class,
        state: st,
        fuzzy: st != ResolutionState::DeterministicVerified,
        valid_from: vf,
        valid_to: vt,
        redistributable: !screened,
        attribution: screened.then_some(OPENSANCTIONS_ATTRIBUTION),
    })
}
