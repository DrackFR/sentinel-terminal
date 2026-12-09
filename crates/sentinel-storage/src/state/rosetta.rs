//! SQLite Entity Master persistence (`StateStore: RosettaStore`) and read-only SA-4 reader
//! (`RosettaReader`, SPEC-0025 §4.4).
//!
//! Contains zero domain decisions: executes core-planned close-and-open [`RosettaWriteOp`]s
//! verbatim inside `BEGIN IMMEDIATE` transactions and enforces bitemporal visibility in SQL.

use std::collections::{BTreeMap, HashMap};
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

    /// Full point-in-time snapshot of all Entity Master versions.
    pub async fn snapshot(&self) -> Result<RosettaSnapshot, StorageError> {
        self.connection.run(|db| load_snapshot(db, None)).await
    }

    /// Incremental delta of every version inserted or superseded after `g`.
    pub async fn delta_since(&self, g: Generation) -> Result<RosettaDelta, StorageError> {
        self.connection
            .run(move |db| load_snapshot(db, Some(g)))
            .await
    }

    /// Point-in-time identifier lookup applying both knowledge and valid axes in SQL (§4.4.4).
    pub async fn lookup_identifier(
        &self,
        q: &IdentifierQuery,
    ) -> Result<Vec<IdentifierCandidate>, StorageError> {
        let q = q.clone();
        self.connection
            .run(move |db| lookup_identifier_sync(db, &q))
            .await
    }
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
        self.connection.run(|db| load_snapshot(db, None)).await
    }

    async fn delta_since(&self, g: Generation) -> Result<RosettaDelta, Self::Error> {
        self.connection
            .run(move |db| load_snapshot(db, Some(g)))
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
        let nb = not_before.to_string();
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
        let cutoff = older_than.to_string();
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
                let known_str = alias.known_at.to_string();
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
                let at_str = at.to_string();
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
                let at_str = at.to_string();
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
                let at_str = at.to_string();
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
                let mut ins = tx.prepare_cached(
                    "INSERT OR IGNORE INTO rosetta_parent_links
                     (child_lei, level, parent_lei, reporting_exception, known_at, generation)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for (level, link) in [("direct", &links.direct), ("ultimate", &links.ultimate)] {
                    let parent_lei = link.relationship.parent_lei().map(Lei::as_str);
                    let exc = link
                        .reporting_exception
                        .as_ref()
                        .map(ParentReportingException::as_str);
                    ins.execute(params![
                        lei.as_str(),
                        level,
                        parent_lei,
                        exc,
                        link.known_at.to_string(),
                        new_gen
                    ])?;
                }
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
                            Some(source_timestamp.to_string()),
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
                    rec.known_at.to_string(),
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
                    checked_at.to_string(),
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
                .execute(params![kind, key, at.to_string()])?;
            }
        }
    }

    tx.commit()?;
    Ok(Generation(i64_to_u64(new_gen)?))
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
    let vf = alias.valid_from.to_string();
    let vt = alias.valid_to.map(|t| t.to_string());
    let ka = alias.known_at.to_string();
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
        rec.known_at.to_string(),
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
        p.known_at.to_string(),
        new_gen
    ])?;
    Ok(())
}

fn load_snapshot(
    db: &mut rusqlite::Connection,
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

    // 3. Parent links (latest per child_lei + level, attached to entity profiles)
    let mut parent_map: HashMap<String, GleifParentLinks> = HashMap::new();
    {
        let mut stmt = db.prepare_cached(
            "SELECT child_lei, level, parent_lei, reporting_exception, known_at
             FROM rosetta_parent_links
             ORDER BY known_at ASC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let child_lei: String = r.get(0)?;
            let level: String = r.get(1)?;
            let parent_lei: Option<String> = r.get(2)?;
            let exc: Option<String> = r.get(3)?;
            let known_at: Timestamp = r.get::<_, String>(4)?.parse()?;
            let rel_type = match level.as_str() {
                "direct" => ParentRelationType::DirectConsolidation,
                "ultimate" => ParentRelationType::UltimateConsolidation,
                _ => {
                    return Err(StorageError::InvalidData(
                        "unknown rosetta parent_links level",
                    ));
                }
            };
            let relationship = match parent_lei {
                Some(p) => ParentRelationship::KnownParent {
                    parent_lei: Lei::parse(&p)?,
                    relationship_type: rel_type,
                },
                None => ParentRelationship::NoReportedParent,
            };
            let link = GleifParentLink {
                relationship,
                reporting_exception: exc.map(|e| ParentReportingException::parse(&e)),
                known_at,
            };
            let entry = parent_map.entry(child_lei).or_default();
            if level == "direct" {
                entry.direct = link;
            } else {
                entry.ultimate = link;
            }
        }
    }

    // 4. Entities
    let entities = {
        let sql = if since_i64.is_some() {
            "SELECT entity_key, open_data_id, lei, cnpj, cvm_code, sec_cik, legal_name, jurisdiction,
                    registration_status, state, known_at, superseded_known_at
             FROM rosetta_entity_versions
             WHERE generation > ?1 OR superseded_generation > ?1"
        } else {
            "SELECT entity_key, open_data_id, lei, cnpj, cvm_code, sec_cik, legal_name, jurisdiction,
                    registration_status, state, known_at, superseded_known_at
             FROM rosetta_entity_versions"
        };
        let mut stmt = db.prepare_cached(sql)?;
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
            let parents = lei
                .as_ref()
                .and_then(|l| parent_map.get(l.as_str()).cloned())
                .unwrap_or_default();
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

    // 5. Screenings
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

fn lookup_identifier_sync(
    db: &mut rusqlite::Connection,
    q: &IdentifierQuery,
) -> Result<Vec<IdentifierCandidate>, StorageError> {
    let limit = usize::from(q.limit.clamp(1, 25));
    let as_of_str = q.as_of.to_string();
    let kind = q.id_type.unwrap_or_else(|| infer_kind(&q.value));

    let mut candidates: Vec<IdentifierCandidate> = Vec::new();

    match kind {
        IdentifierKind::Lei
        | IdentifierKind::Cnpj
        | IdentifierKind::CvmCode
        | IdentifierKind::SecCik
        | IdentifierKind::OpenDataId => {
            let (col, val) = match kind {
                IdentifierKind::Lei => ("lei", Lei::parse(q.value.trim())?.as_str().to_owned()),
                IdentifierKind::Cnpj => ("cnpj", Cnpj::parse(q.value.trim())?.as_str().to_owned()),
                IdentifierKind::CvmCode => (
                    "cvm_code",
                    CvmCode::parse(q.value.trim())?.as_str().to_owned(),
                ),
                IdentifierKind::SecCik => (
                    "sec_cik",
                    SecCik::parse(q.value.trim())?.as_str().to_owned(),
                ),
                IdentifierKind::OpenDataId => (
                    "open_data_id",
                    OpenDataId::parse(q.value.trim())?.as_str().to_owned(),
                ),
                _ => unreachable!(),
            };
            let sql = format!(
                "SELECT open_data_id, lei, cnpj, legal_name, state
                 FROM rosetta_entity_versions
                 WHERE {col} = ?1
                   AND known_at <= ?2
                   AND (superseded_known_at IS NULL OR superseded_known_at > ?2)
                   AND state <> 'rejected'"
            );
            let mut stmt = db.prepare(&sql)?;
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
                let screened =
                    has_screening_as_of(db, lei.as_ref(), open_data_id.as_ref(), &as_of_str)?;
                candidates.push(IdentifierCandidate {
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
        }
        IdentifierKind::Figi
        | IdentifierKind::Isin
        | IdentifierKind::Cusip
        | IdentifierKind::Sedol
        | IdentifierKind::Ticker => {
            let sym = normalize_alias_symbol(&q.value)?;
            let mut alias_rows: Vec<(String, ResolutionState, Timestamp, Option<Timestamp>)> =
                Vec::new();

            if kind == IdentifierKind::Figi {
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
                let mut rows = stmt.query(params![figi.as_str(), as_of_str])?;
                while let Some(r) = rows.next()? {
                    alias_rows.push((
                        r.get(0)?,
                        state_from_sql(&r.get::<_, String>(1)?)?,
                        r.get::<_, String>(2)?.parse()?,
                        r.get::<_, Option<String>>(3)?
                            .map(|s| s.parse())
                            .transpose()?,
                    ));
                }
                if alias_rows.is_empty() {
                    // Direct canonical instrument check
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
                        alias_rows.push((cf, state_from_sql(&st)?, q.as_of, None));
                    }
                }
            } else if matches!(
                kind,
                IdentifierKind::Isin | IdentifierKind::Cusip | IdentifierKind::Sedol
            ) {
                let prefix = match kind {
                    IdentifierKind::Isin => "isin",
                    IdentifierKind::Cusip => "cusip",
                    IdentifierKind::Sedol => "sedol",
                    _ => unreachable!(),
                };
                if let Some(ref mic) = q.mic {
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
                        let mut rows = stmt.query(params![ns, sym, as_of_str])?;
                        while let Some(r) = rows.next()? {
                            alias_rows.push((
                                r.get(0)?,
                                state_from_sql(&r.get::<_, String>(1)?)?,
                                r.get::<_, String>(2)?.parse()?,
                                r.get::<_, Option<String>>(3)?
                                    .map(|s| s.parse())
                                    .transpose()?,
                            ));
                        }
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
                    let mut rows = stmt.query(params![sym, pattern, as_of_str])?;
                    while let Some(r) = rows.next()? {
                        alias_rows.push((
                            r.get(0)?,
                            state_from_sql(&r.get::<_, String>(1)?)?,
                            r.get::<_, String>(2)?.parse()?,
                            r.get::<_, Option<String>>(3)?
                                .map(|s| s.parse())
                                .transpose()?,
                        ));
                    }
                }
            } else {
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
                    let mut rows = stmt.query(params![sym, mic_ns, comp_ns, as_of_str])?;
                    while let Some(r) = rows.next()? {
                        alias_rows.push((
                            r.get(0)?,
                            state_from_sql(&r.get::<_, String>(1)?)?,
                            r.get::<_, String>(2)?.parse()?,
                            r.get::<_, Option<String>>(3)?
                                .map(|s| s.parse())
                                .transpose()?,
                        ));
                    }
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
                    let mut rows = stmt.query(params![sym, as_of_str])?;
                    while let Some(r) = rows.next()? {
                        alias_rows.push((
                            r.get(0)?,
                            state_from_sql(&r.get::<_, String>(1)?)?,
                            r.get::<_, String>(2)?.parse()?,
                            r.get::<_, Option<String>>(3)?
                                .map(|s| s.parse())
                                .transpose()?,
                        ));
                    }
                }
            }

            // Deduplicate per canonical_figi, preferring DeterministicVerified over Pending.
            let mut by_figi: BTreeMap<String, (ResolutionState, Timestamp, Option<Timestamp>)> =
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
                let figi = Figi::parse(&cf)?;
                // Enrich with PIT instrument version if present
                struct InstMetaRow {
                    name: Option<String>,
                    isin: Option<String>,
                    exchange_mic: Option<String>,
                    asset_class: Option<String>,
                    issuer_lei: Option<String>,
                    issuer_open_data_id: Option<String>,
                }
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
                    &as_of_str,
                )?;
                candidates.push(IdentifierCandidate {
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
                    valid_from: Some(vf),
                    valid_to: vt,
                    redistributable: !screened,
                    attribution: screened.then_some(OPENSANCTIONS_ATTRIBUTION),
                });
            }
        }
        _ => {}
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
