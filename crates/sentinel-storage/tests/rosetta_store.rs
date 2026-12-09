//! SPEC-0025 §4.4 / §5 / §7 storage integration and performance tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::time::Instant;

use jiff::Timestamp;
use rusqlite::params;
use sentinel_core::rosetta::{
    AliasLineage, AliasNamespace, EntityKey, EntityProfile, FigiExchCode, FigiFamily, Generation,
    GleifParentLink, GleifParentLinks, GleifRegistrationStatus, IdentifierKind, IdentityLookup,
    IdentityResolution, InstrumentRecord, LookupHint, NegativeReason, ParentReportingException,
    ResolutionEvidence, RevalidationSubject, RosettaIndex, RosettaStore, RosettaWriteBatch,
    RosettaWriteOp, ScreeningOutcome, ScreeningRecord, ScreeningSubject, TickerAlias,
    MAX_APPLY_BATCH_OPS, OPENSANCTIONS_ATTRIBUTION,
};
use sentinel_core::{
    AssetClass, ExchangeMic, Figi, Isin, Lei, ParentRelationType, ParentRelationship, ProviderId,
    ResolutionState, SanctionsStatus,
};
use sentinel_storage::state::{IdentifierQuery, RosettaReader};
use sentinel_storage::{StateStore, StorageConfig, StorageError};

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn figi(s: &str) -> Figi {
    Figi::parse(s).unwrap()
}

fn prov(s: &str) -> ProviderId {
    ProviderId::new(s).unwrap()
}

fn synth_figi(n: u64) -> Figi {
    const CONSONANTS: &[u8] = b"BCDFGHJKLMNPQRSTVWXYZ0123456789";
    const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut bytes = [0u8; 12];
    bytes[0] = CONSONANTS[((n / 1_000_000) as usize) % CONSONANTS.len()];
    bytes[1] = CONSONANTS[((n / 50_000) as usize) % CONSONANTS.len()];
    bytes[2] = b'G';
    let mut rem = n;
    for b in bytes[3..11].iter_mut().rev() {
        *b = ALNUM[(rem % 36) as usize];
        rem /= 36;
    }
    let mut sum = 0u32;
    for (i, &b) in bytes[..11].iter().enumerate() {
        let v = if b.is_ascii_digit() {
            u32::from(b - b'0')
        } else {
            u32::from(b - b'A') + 10
        };
        let mut x = if i % 2 == 1 { v * 2 } else { v };
        while x > 0 {
            sum += x % 10;
            x /= 10;
        }
    }
    let check = (10 - sum % 10) % 10;
    bytes[11] = b'0' + (check as u8);
    Figi::parse(std::str::from_utf8(&bytes).unwrap()).unwrap()
}

fn synth_lei(n: u64) -> Lei {
    let prefix = format!("999900{n:012}");
    let mut rem: u32 = 0;
    for b in prefix.bytes().chain(*b"00") {
        let v = if b.is_ascii_digit() {
            u32::from(b - b'0')
        } else {
            u32::from(b - b'A') + 10
        };
        rem = if v >= 10 {
            (rem * 100 + v) % 97
        } else {
            (rem * 10 + v) % 97
        };
    }
    let check = 98 - rem;
    Lei::parse(&format!("{prefix}{check:02}")).unwrap()
}

#[tokio::test]
async fn migration_applies_to_fresh_and_v1_databases() {
    // 1. Fresh DB -> user_version == 3 (0003_rosetta_entity_master.sql)
    let dir_fresh = tempfile::tempdir().unwrap();
    let cfg_fresh = StorageConfig::for_test(dir_fresh.path());
    let store = StateStore::open(&cfg_fresh).await.unwrap();
    assert_eq!(store.rosetta_generation().await.unwrap(), Generation(0));
    drop(store);
    let ver: u32 = rusqlite::Connection::open(&cfg_fresh.sqlite_path)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(ver, 3);

    // 2. Existing v1 DB with rows -> upgrades cleanly to v3 preserving existing rows
    let dir_v1 = tempfile::tempdir().unwrap();
    let cfg_v1 = StorageConfig::for_test(dir_v1.path());
    std::fs::create_dir_all(cfg_v1.sqlite_path.parent().unwrap()).unwrap();
    {
        let db = rusqlite::Connection::open(&cfg_v1.sqlite_path).unwrap();
        let v1_sql = include_str!("../migrations/0001_init.sql");
        db.execute_batch(v1_sql).unwrap();
        db.pragma_update(None, "user_version", 1u32).unwrap();
        db.execute("INSERT INTO watchlists (name) VALUES ('Core')", [])
            .unwrap();
    }
    let upgraded = StateStore::open(&cfg_v1).await.unwrap();
    assert_eq!(upgraded.rosetta_generation().await.unwrap(), Generation(0));
    let wl = upgraded.create_watchlist("Core").await.unwrap();
    assert_eq!(wl, 1);
    drop(upgraded);
    let ver_v1: u32 = rusqlite::Connection::open(&cfg_v1.sqlite_path)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(ver_v1, 3);
}

#[tokio::test]
async fn schema_checks_and_unique_indexes_roll_back_entire_batch() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();

    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let t3 = ts("2025-03-01T00:00:00Z");
    let f1 = figi("BBG000B9XRY4");
    let f2 = figi("BBG000BLNNH6");
    let us = sentinel_core::rosetta::FigiExchCode::parse("US").unwrap();
    let ns = AliasNamespace::FigiExchCode(us);

    let a1 = TickerAlias {
        lineage: AliasLineage::compute(&ns, "AAPL", &f1, t1),
        namespace: ns.clone(),
        symbol: "AAPL".into(),
        canonical_figi: f1.clone(),
        valid_from: t1,
        valid_to: None,
        known_at: t1,
        superseded_known_at: None,
        state: ResolutionState::DeterministicVerified,
        evidence: ResolutionEvidence::TickerExchangeUnique,
        confidence: None,
        source: prov("openfigi"),
    };
    let g1 = store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::OpenAlias(
            a1.clone(),
        )]))
        .await
        .unwrap();
    assert_eq!(g1, Generation(1));

    // Attempt a batch with a valid negative entry + a conflicting second open verified alias:
    // entire batch must roll back (generation stays 1, negative cache stays empty).
    let a2 = TickerAlias {
        lineage: AliasLineage::compute(&ns, "AAPL", &f2, t2),
        namespace: ns.clone(),
        symbol: "AAPL".into(),
        canonical_figi: f2.clone(),
        valid_from: t2,
        valid_to: None,
        known_at: t2,
        superseded_known_at: None,
        state: ResolutionState::DeterministicVerified,
        evidence: ResolutionEvidence::TickerExchangeUnique,
        confidence: None,
        source: prov("openfigi"),
    };
    let err = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutNegative {
                namespace: ns.clone(),
                symbol: "ROLLBACK".into(),
                checked_at: t2,
                reason: NegativeReason::NotFound,
            },
            RosettaWriteOp::OpenAlias(a2),
        ]))
        .await
        .unwrap_err();
    assert!(matches!(err, StorageError::Sqlite(_)), "{err:?}");
    assert_eq!(store.rosetta_generation().await.unwrap(), Generation(1));
    assert!(store.negative(&ns, "ROLLBACK", t1).await.unwrap().is_none());

    // ReviseAlias once succeeds, second ReviseAlias on the already-superseded version_id fails.
    let snap = store.snapshot().await.unwrap();
    let v1_id = snap.aliases[0].version_id;
    let mut closed = a1.clone();
    closed.valid_to = Some(t2);
    closed.known_at = t2;
    let g2 = store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::ReviseAlias {
            prior_version_id: v1_id,
            at: t2,
            next: closed.clone(),
        }]))
        .await
        .unwrap();
    assert_eq!(g2, Generation(2));

    let mut bad_next = closed;
    bad_next.known_at = t3;
    let err = store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::ReviseAlias {
            prior_version_id: v1_id,
            at: t3,
            next: bad_next,
        }]))
        .await
        .unwrap_err();
    assert!(matches!(err, StorageError::InvalidData(_)), "{err:?}");
    assert_eq!(store.rosetta_generation().await.unwrap(), Generation(2));

    // Direct SQLite CHECK verification:
    // (a) instrument with composite_figi IS NULL AND exchange_figi IS NULL -> StorageError::Sqlite
    // (b) alias with local scope isin:UW fails CHECK; isin:US succeeds
    drop(store);
    let db = rusqlite::Connection::open(&cfg.sqlite_path).unwrap();
    let null_both_err: Result<_, StorageError> = db
        .execute(
            "INSERT INTO rosetta_instrument_versions
             (canonical_figi, exchange_figi, composite_figi, state, source_provider, known_at, generation)
             VALUES (?1, NULL, NULL, 'verified', 'openfigi', ?2, 3)",
            params![f1.as_str(), t3.to_string()],
        )
        .map_err(StorageError::from);
    assert!(
        matches!(null_both_err, Err(StorageError::Sqlite(_))),
        "{null_both_err:?}"
    );

    let local_scope_err = db.execute(
        "INSERT INTO rosetta_aliases
         (lineage, namespace, symbol, canonical_figi, valid_from, known_at, state, evidence, source_provider, generation)
         VALUES (9991, 'isin:UW', 'US0378331005', ?1, ?2, ?2, 'verified', 'exact_identifier:isin', 'openfigi', 3)",
        params![f1.as_str(), t3.to_string()],
    );
    assert!(local_scope_err.is_err(), "isin:UW must fail Table B CHECK");

    let comp_scope_ok = db.execute(
        "INSERT INTO rosetta_aliases
         (lineage, namespace, symbol, canonical_figi, valid_from, known_at, state, evidence, source_provider, generation)
         VALUES (9992, 'isin:US', 'US0378331005', ?1, ?2, ?2, 'verified', 'exact_identifier:isin', 'openfigi', 3)",
        params![f1.as_str(), t3.to_string()],
    );
    assert!(comp_scope_ok.is_ok(), "isin:US must pass Table B CHECK");
}

#[tokio::test]
async fn promotion_lookahead_and_delta_round_trip_through_sqlite_and_reader() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();

    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let t3 = ts("2025-03-01T00:00:00Z");
    let t4 = ts("2025-04-01T00:00:00Z");

    let f = figi("BBG000BF4R45");
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let ns = AliasNamespace::Vendor(prov("brapi"));
    let lineage = AliasLineage::compute(&ns, "PETR4", &f, t1);

    let pending_alias = TickerAlias {
        lineage,
        namespace: ns.clone(),
        symbol: "PETR4".into(),
        canonical_figi: f.clone(),
        valid_from: t1,
        valid_to: None,
        known_at: t1,
        superseded_known_at: None,
        state: ResolutionState::Pending,
        evidence: ResolutionEvidence::AmbiguousCandidates { n: 2 },
        confidence: Some(0.5),
        source: prov("openfigi"),
    };
    let inst_v1 = InstrumentRecord {
        family: FigiFamily::canonical_only(f.clone()),
        name: Some("Petrobras".into()),
        security_type: Some("Preference".into()),
        security_type2: Some("Preference".into()),
        isin: Some(Isin::parse("BRPETRACNPR6").unwrap()),
        cusip: None,
        sedol: None,
        exchange: Some(ExchangeMic::parse("BVMF").unwrap()),
        currency: None,
        asset_class: Some(AssetClass::Eq),
        issuer_lei: None,
        issuer_open_data_id: None,
        state: ResolutionState::DeterministicVerified,
        source: prov("openfigi"),
        known_at: t1,
        superseded_known_at: None,
    };
    let ent_v1 = EntityProfile {
        entity_key: EntityKey(42),
        open_data_id: None,
        lei: Some(lei.clone()),
        cnpj: None,
        cvm_code: None,
        sec_cik: None,
        legal_name: "Fictitious Issuer SA".into(),
        jurisdiction: Some("BR".into()),
        registration_status: Some(GleifRegistrationStatus::Issued),
        parents: GleifParentLinks::default(),
        sanctions: None,
        state: ResolutionState::DeterministicVerified,
        known_at: t1,
        superseded_known_at: None,
    };

    let g1 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: inst_v1.clone(),
            },
            RosettaWriteOp::OpenAlias(pending_alias.clone()),
            RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: ent_v1.clone(),
            },
        ]))
        .await
        .unwrap();
    assert_eq!(g1, Generation(1));

    let v1_id = store.snapshot().await.unwrap().aliases[0].version_id;

    // Promote alias, learn issuer_lei, transition ISSUED -> LAPSED at t3
    let mut promoted_alias = pending_alias;
    promoted_alias.state = ResolutionState::DeterministicVerified;
    promoted_alias.evidence = ResolutionEvidence::TickerExchangeUnique;
    promoted_alias.confidence = None;
    promoted_alias.known_at = t3;

    let mut inst_v2 = inst_v1;
    inst_v2.issuer_lei = Some(lei.clone());
    inst_v2.known_at = t3;

    let mut ent_v2 = ent_v1;
    ent_v2.registration_status = Some(GleifRegistrationStatus::Lapsed);
    ent_v2.known_at = t3;

    let g2 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::ReviseAlias {
                prior_version_id: v1_id,
                at: t3,
                next: promoted_alias,
            },
            RosettaWriteOp::PutInstrumentVersion {
                at: t3,
                record: inst_v2,
            },
            RosettaWriteOp::PutEntityVersion {
                at: t3,
                profile: ent_v2,
            },
            RosettaWriteOp::AppendScreening(ScreeningRecord {
                subject: ScreeningSubject::Lei(lei.clone()),
                outcome: ScreeningOutcome::deterministic_hit(
                    SanctionsStatus::Sanctioned,
                    "synthetic_list",
                    t3,
                )
                .unwrap(),
                dataset_version: "synthetic_2025".into(),
                known_at: t3,
            }),
        ]))
        .await
        .unwrap();
    assert_eq!(g2, Generation(2));

    // delta_since(g1) contains BOTH superseded and inserted rows!
    let delta = store.delta_since(g1).await.unwrap();
    assert_eq!(delta.generation, g2);
    assert_eq!(delta.aliases.len(), 2);
    assert!(delta
        .aliases
        .iter()
        .any(|a| a.version_id == v1_id && a.alias.superseded_known_at == Some(t3)));
    assert!(delta
        .aliases
        .iter()
        .any(|a| a.version_id != v1_id && a.alias.superseded_known_at.is_none()));
    assert_eq!(delta.instruments.len(), 2);
    assert_eq!(delta.entities.len(), 2);

    // SQLite snapshot -> RosettaIndex preserves full D3 look-ahead invariants
    let snap = store.snapshot().await.unwrap();
    let idx = RosettaIndex::from_snapshot(snap).unwrap();
    let q_t2 = IdentityLookup::new("PETR4", LookupHint::Vendor(prov("brapi")), None, t2).unwrap();
    let q_t4 = IdentityLookup::new("PETR4", LookupHint::Vendor(prov("brapi")), None, t4).unwrap();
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
    assert_eq!(
        idx.entity_profile_at(&lei, t2).unwrap().registration_status,
        Some(GleifRegistrationStatus::Issued)
    );
    assert_eq!(
        idx.entity_profile_at(&lei, t4).unwrap().registration_status,
        Some(GleifRegistrationStatus::Lapsed)
    );

    // RosettaReader::open_read_only + SQL PIT lookup_identifier
    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();
    let at_t2 = reader
        .lookup_identifier(&IdentifierQuery {
            value: "PETR4".into(),
            id_type: Some(IdentifierKind::Ticker),
            mic: None,
            as_of: t2,
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(at_t2.len(), 1);
    assert_eq!(at_t2[0].state, ResolutionState::Pending);
    assert!(at_t2[0].fuzzy);
    assert_eq!(at_t2[0].lei, None);
    assert!(at_t2[0].redistributable);
    assert_eq!(at_t2[0].attribution, None);

    let at_t4 = reader
        .lookup_identifier(&IdentifierQuery {
            value: "PETR4".into(),
            id_type: Some(IdentifierKind::Ticker),
            mic: None,
            as_of: t4,
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(at_t4.len(), 1);
    assert_eq!(at_t4[0].state, ResolutionState::DeterministicVerified);
    assert!(!at_t4[0].fuzzy);
    assert_eq!(at_t4[0].lei, Some(lei));
    assert!(!at_t4[0].redistributable);
    assert_eq!(at_t4[0].attribution, Some(OPENSANCTIONS_ATTRIBUTION));
}

#[tokio::test]
async fn reader_is_strictly_read_only_and_enforces_scoping_and_limit() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does_not_exist.sqlite3");
    assert!(RosettaReader::open_read_only(&missing).await.is_err());
    assert!(!missing.exists(), "open_read_only must never create a DB");

    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");

    // Seed multi-composite ISIN + 30 verified tickers to verify limit <= 25
    let us = sentinel_core::rosetta::FigiExchCode::parse("US").unwrap();
    let gr = sentinel_core::rosetta::FigiExchCode::parse("GR").unwrap();
    let f_us = figi("BBG000B9XRY4");
    let f_gr = figi("BBG000DGZJ27");
    let mut ops = vec![
        RosettaWriteOp::OpenAlias(TickerAlias {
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
        }),
        RosettaWriteOp::OpenAlias(TickerAlias {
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
        }),
    ];
    for i in 0..30u64 {
        let f = synth_figi(10_000 + i);
        let ns = AliasNamespace::Vendor(ProviderId::new(format!("p{i}")).unwrap());
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage: AliasLineage::compute(&ns, "MANY", &f, t1),
            namespace: ns,
            symbol: "MANY".into(),
            canonical_figi: f,
            valid_from: t1,
            valid_to: None,
            known_at: t1,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: prov("openfigi"),
        }));
    }
    store.apply(RosettaWriteBatch(ops)).await.unwrap();

    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();
    // Unscoped ISIN returns both composites
    let all = reader
        .lookup_identifier(&IdentifierQuery {
            value: "US0378331005".into(),
            id_type: Some(IdentifierKind::Isin),
            mic: None,
            as_of: t1,
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    // Scoped to XETR returns only GR composite
    let de = reader
        .lookup_identifier(&IdentifierQuery {
            value: "US0378331005".into(),
            id_type: Some(IdentifierKind::Isin),
            mic: Some(ExchangeMic::parse("XETR").unwrap()),
            as_of: t1,
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(de.len(), 1);
    assert_eq!(de[0].canonical_figi, Some(f_gr));

    // Limit capped at 25 even when caller passes 100
    let many = reader
        .lookup_identifier(&IdentifierQuery {
            value: "MANY".into(),
            id_type: Some(IdentifierKind::Ticker),
            mic: None,
            as_of: t1,
            limit: 100,
        })
        .await
        .unwrap();
    assert_eq!(many.len(), 25);

    // Confirm raw SQLITE_OPEN_READ_ONLY refuses writes
    let ro = rusqlite::Connection::open_with_flags(
        &cfg.sqlite_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    let err = ro
        .execute("UPDATE rosetta_meta SET generation = 99 WHERE id = 1", [])
        .unwrap_err();
    assert!(
        matches!(
            err,
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ReadOnly,
                    ..
                },
                _
            )
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn apply_enforces_5000_op_cap_and_stale_revalidation() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-01-10T00:00:00Z");

    // 5,001 ops rejected
    let too_many: Vec<RosettaWriteOp> = (0..=MAX_APPLY_BATCH_OPS)
        .map(|i| RosettaWriteOp::TouchValidated {
            subject: RevalidationSubject::Entity(EntityKey(i as i64 + 1)),
            at: t1,
        })
        .collect();
    assert!(matches!(
        store.apply(RosettaWriteBatch(too_many)).await,
        Err(StorageError::InvalidInput(_))
    ));

    // TouchValidated + stale()
    let subj = RevalidationSubject::Instrument(figi("BBG000B9XRY4"));
    store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::TouchValidated {
            subject: subj.clone(),
            at: t1,
        }]))
        .await
        .unwrap();
    let stale = store.stale(t2, 10).await.unwrap();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].subject, subj);
    assert!(store.stale(t1, 10).await.unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Shared fixtures for the D3 / parent-link / SA-4 regression tests below.

fn alias_at(
    ns: &AliasNamespace,
    sym: &str,
    f: &Figi,
    valid_from: Timestamp,
    known_at: Timestamp,
    state: ResolutionState,
) -> TickerAlias {
    let (evidence, confidence) = if state == ResolutionState::DeterministicVerified {
        let ev = match ns {
            AliasNamespace::Isin(_) => ResolutionEvidence::ExactIdentifier {
                id_type: IdentifierKind::Isin,
            },
            _ => ResolutionEvidence::TickerExchangeUnique,
        };
        (ev, None)
    } else {
        (ResolutionEvidence::AmbiguousCandidates { n: 2 }, Some(0.5))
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

fn instrument_at(f: &Figi, known_at: Timestamp, issuer_lei: Option<Lei>) -> InstrumentRecord {
    InstrumentRecord {
        family: FigiFamily::canonical_only(f.clone()),
        name: None,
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
        known_at,
        superseded_known_at: None,
    }
}

fn entity_at(key: i64, lei: &Lei, known_at: Timestamp) -> EntityProfile {
    EntityProfile {
        entity_key: EntityKey(key),
        open_data_id: None,
        lei: Some(lei.clone()),
        cnpj: None,
        cvm_code: None,
        sec_cik: None,
        legal_name: "Fictitious Holding SA".into(),
        jurisdiction: Some("BR".into()),
        registration_status: Some(GleifRegistrationStatus::Issued),
        parents: GleifParentLinks::default(),
        sanctions: None,
        state: ResolutionState::DeterministicVerified,
        known_at,
        superseded_known_at: None,
    }
}

fn sanction_at(lei: &Lei, known_at: Timestamp) -> ScreeningRecord {
    ScreeningRecord {
        subject: ScreeningSubject::Lei(lei.clone()),
        outcome: ScreeningOutcome::deterministic_hit(
            SanctionsStatus::Sanctioned,
            "synthetic_list",
            known_at,
        )
        .unwrap(),
        dataset_version: "synthetic_2025".into(),
        known_at,
    }
}

fn negative_op(ns: &AliasNamespace, sym: &str, at: Timestamp) -> RosettaWriteOp {
    RosettaWriteOp::PutNegative {
        namespace: ns.clone(),
        symbol: sym.into(),
        checked_at: at,
        reason: NegativeReason::NotFound,
    }
}

fn query(
    value: &str,
    id_type: IdentifierKind,
    mic: Option<&str>,
    as_of: Timestamp,
) -> IdentifierQuery {
    IdentifierQuery {
        value: value.into(),
        id_type: Some(id_type),
        mic: mic.map(|m| ExchangeMic::parse(m).unwrap()),
        as_of,
        limit: 25,
    }
}

fn version_id_of(snap: &sentinel_core::rosetta::RosettaSnapshot, symbol: &str) -> i64 {
    snap.aliases
        .iter()
        .find(|a| a.alias.symbol == symbol && a.alias.superseded_known_at.is_none())
        .unwrap()
        .version_id
}

fn assert_check_violation(err: &StorageError) {
    assert!(matches!(err, StorageError::Sqlite(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("CHECK"),
        "expected a CHECK violation, got: {msg}"
    );
}

/// Item 1: every Rosetta instant is written fixed-width (9 fractional digits + `Z`), so lexical
/// TEXT comparison in PIT predicates, CHECKs, the negative cache and revalidation orders like
/// the instants themselves. With variable precision `…00.5Z` sorted before `…00Z`.
#[tokio::test]
async fn sub_second_instants_are_fixed_width_and_never_leak_through_sql() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();

    let t = ts("2025-01-01T00:00:00Z");
    let t_half = ts("2025-01-01T00:00:00.5Z");
    let t_06 = ts("2025-01-01T00:00:00.6Z");
    let f = figi("BBG000BF4R45");
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let ns = AliasNamespace::Vendor(prov("brapi"));
    let pending = alias_at(&ns, "SUBS", &f, t, t, ResolutionState::Pending);

    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t,
                record: instrument_at(&f, t, None),
            },
            RosettaWriteOp::OpenAlias(pending.clone()),
            negative_op(&ns, "MISSING", t_half),
            RosettaWriteOp::TouchValidated {
                subject: RevalidationSubject::Instrument(f.clone()),
                at: t_half,
            },
        ]))
        .await
        .unwrap();
    let prior_id = version_id_of(&store.snapshot().await.unwrap(), "SUBS");

    // A supersede at prior.known_at + 0.5 s passes CHECK (superseded_known_at > known_at).
    let mut promoted = pending;
    promoted.state = ResolutionState::DeterministicVerified;
    promoted.evidence = ResolutionEvidence::TickerExchangeUnique;
    promoted.confidence = None;
    promoted.known_at = t_half;
    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::ReviseAlias {
                prior_version_id: prior_id,
                at: t_half,
                next: promoted,
            },
            RosettaWriteOp::PutInstrumentVersion {
                at: t_half,
                record: instrument_at(&f, t_half, Some(lei.clone())),
            },
        ]))
        .await
        .unwrap();

    // Stored text is fixed-width.
    {
        let db = rusqlite::Connection::open(&cfg.sqlite_path).unwrap();
        let (known, sup, vf): (String, Option<String>, String) = db
            .query_row(
                "SELECT known_at, superseded_known_at, valid_from FROM rosetta_aliases
                 WHERE version_id = ?1",
                [prior_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(known, "2025-01-01T00:00:00.000000000Z");
        assert_eq!(vf, "2025-01-01T00:00:00.000000000Z");
        assert_eq!(sup.as_deref(), Some("2025-01-01T00:00:00.500000000Z"));
    }

    // snapshot -> RosettaIndex: the t+0.5 s version is invisible at t, visible at t+0.6 s.
    let idx = RosettaIndex::from_snapshot(store.snapshot().await.unwrap()).unwrap();
    let lookup = |at: Timestamp| {
        IdentityLookup::new("SUBS", LookupHint::Vendor(prov("brapi")), None, at).unwrap()
    };
    assert_eq!(
        idx.resolve(&lookup(t)),
        IdentityResolution::Ambiguous { candidates: 1 }
    );
    match idx.resolve(&lookup(t_06)) {
        IdentityResolution::Resolved(r) => {
            assert_eq!(r.family.canonical, f);
            assert_eq!(r.issuer_lei, Some(lei.clone()));
        }
        other => panic!("expected resolved at t+0.6 s: {other:?}"),
    }

    // RosettaReader::lookup_identifier: same answer from the SQL predicates.
    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();
    let at_t = reader
        .lookup_identifier(&query("SUBS", IdentifierKind::Ticker, None, t))
        .await
        .unwrap();
    assert_eq!(at_t.len(), 1);
    assert_eq!(at_t[0].state, ResolutionState::Pending);
    assert!(at_t[0].fuzzy);
    assert_eq!(at_t[0].lei, None);
    assert_eq!(at_t[0].valid_from, Some(t));
    let at_06 = reader
        .lookup_identifier(&query("SUBS", IdentifierKind::Ticker, None, t_06))
        .await
        .unwrap();
    assert_eq!(at_06.len(), 1);
    assert_eq!(at_06[0].state, ResolutionState::DeterministicVerified);
    assert_eq!(at_06[0].lei, Some(lei));

    // Negative cache (`checked_at >= not_before`) and revalidation (`last_validated_at < cutoff`).
    assert_eq!(
        store.negative(&ns, "MISSING", t).await.unwrap(),
        Some(NegativeReason::NotFound)
    );
    assert_eq!(store.negative(&ns, "MISSING", t_06).await.unwrap(), None);
    assert_eq!(store.stale(t_06, 10).await.unwrap().len(), 1);
    assert!(store.stale(t, 10).await.unwrap().is_empty());
}

/// Item 2: parents are derived per entity VERSION from the append-only link history
/// (`link.known_at <= version.known_at`), and an `AppendParentLinks`-only batch reaches
/// `delta_since` through the child LEI's current entity version.
#[tokio::test]
async fn parent_links_are_derived_per_version_and_link_only_batches_reach_delta() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();

    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let t3 = ts("2025-03-01T00:00:00Z");
    let t4 = ts("2025-04-01T00:00:00Z");
    let t5 = ts("2025-05-01T00:00:00Z");
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let parent_a = synth_lei(7);
    let parent_b = synth_lei(8);

    store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::PutEntityVersion {
            at: t1,
            profile: entity_at(42, &lei, t1),
        }]))
        .await
        .unwrap();

    let links_t3 = GleifParentLinks {
        direct: GleifParentLink {
            relationship: ParentRelationship::KnownParent {
                parent_lei: parent_a.clone(),
                relationship_type: ParentRelationType::DirectConsolidation,
            },
            reporting_exception: None,
            known_at: t3,
        },
        ultimate: GleifParentLink {
            relationship: ParentRelationship::NoReportedParent,
            reporting_exception: Some(ParentReportingException::NaturalPersons),
            known_at: t3,
        },
    };
    // The providers service writes the links and a new entity version at the same instant.
    let g2 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::AppendParentLinks {
                lei: lei.clone(),
                links: links_t3.clone(),
            },
            RosettaWriteOp::PutEntityVersion {
                at: t3,
                profile: entity_at(42, &lei, t3),
            },
        ]))
        .await
        .unwrap();

    let snap = store.snapshot().await.unwrap();
    assert_eq!(snap.entities.len(), 2);
    let v1 = snap.entities.iter().find(|e| e.known_at == t1).unwrap();
    assert_eq!(v1.superseded_known_at, Some(t3));
    assert_eq!(v1.parents, GleifParentLinks::default(), "no look-ahead");
    let v2 = snap.entities.iter().find(|e| e.known_at == t3).unwrap();
    assert_eq!(v2.parents, links_t3);

    let mut idx = RosettaIndex::from_snapshot(snap).unwrap();
    assert_eq!(
        idx.entity_profile_at(&lei, t2).unwrap().parents,
        GleifParentLinks::default(),
        "a link learned at t3 must be invisible at t2"
    );
    assert_eq!(idx.entity_profile_at(&lei, t4).unwrap().parents, links_t3);

    // AppendParentLinks-only batch: no entity version is written or touched.
    let links_t4 = GleifParentLinks {
        direct: GleifParentLink {
            relationship: ParentRelationship::KnownParent {
                parent_lei: parent_b.clone(),
                relationship_type: ParentRelationType::DirectConsolidation,
            },
            reporting_exception: None,
            known_at: t4,
        },
        ultimate: GleifParentLink {
            relationship: ParentRelationship::KnownParent {
                parent_lei: parent_b,
                relationship_type: ParentRelationType::UltimateConsolidation,
            },
            reporting_exception: None,
            known_at: t4,
        },
    };
    let g3 = store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::AppendParentLinks {
            lei: lei.clone(),
            links: links_t4.clone(),
        }]))
        .await
        .unwrap();
    let delta = store.delta_since(g2).await.unwrap();
    assert_eq!(delta.generation, g3);
    assert!(delta.instruments.is_empty());
    assert!(delta.aliases.is_empty());
    assert!(delta.screenings.is_empty());
    assert_eq!(
        delta.entities.len(),
        1,
        "current version of the relinked LEI"
    );
    let current = &delta.entities[0];
    assert_eq!(current.known_at, t3);
    assert_eq!(current.superseded_known_at, None);
    // The version keeps the parents known when it was written (t4 > t3: no look-ahead).
    assert_eq!(current.parents, links_t3);
    idx.apply_delta(delta).unwrap();
    assert_eq!(idx.generation(), g3);
    assert_eq!(idx.entity_profile_at(&lei, t5).unwrap().parents, links_t3);
    {
        let db = rusqlite::Connection::open(&cfg.sqlite_path).unwrap();
        let versions: i64 = db
            .query_row("SELECT COUNT(*) FROM rosetta_entity_versions", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            versions, 2,
            "AppendParentLinks never writes an entity version"
        );
    }

    // The next entity version picks the t4 links up; the superseded one keeps the t3 links.
    let g4 = store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::PutEntityVersion {
            at: t4,
            profile: entity_at(42, &lei, t4),
        }]))
        .await
        .unwrap();
    let delta = store.delta_since(g3).await.unwrap();
    assert_eq!(delta.generation, g4);
    assert_eq!(delta.entities.len(), 2);
    let old = delta.entities.iter().find(|e| e.known_at == t3).unwrap();
    assert_eq!(old.superseded_known_at, Some(t4));
    assert_eq!(old.parents, links_t3);
    let new = delta.entities.iter().find(|e| e.known_at == t4).unwrap();
    assert_eq!(new.parents, links_t4);
    idx.apply_delta(delta).unwrap();
    assert_eq!(idx.entity_profile_at(&lei, t3).unwrap().parents, links_t3);
    assert_eq!(idx.entity_profile_at(&lei, t5).unwrap().parents, links_t4);
}

/// Item 3: a parent link carrying both a parent LEI and a reporting exception violates the
/// table CHECK and rolls back the whole batch (no `INSERT OR IGNORE` swallowing); an exact
/// duplicate key is still skipped.
#[tokio::test]
async fn parent_link_check_violation_rolls_back_the_whole_batch() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let ns = AliasNamespace::Vendor(prov("brapi"));

    let bad = GleifParentLinks {
        direct: GleifParentLink {
            relationship: ParentRelationship::KnownParent {
                parent_lei: synth_lei(7),
                relationship_type: ParentRelationType::DirectConsolidation,
            },
            reporting_exception: Some(ParentReportingException::NonPublic),
            known_at: t1,
        },
        ultimate: GleifParentLink {
            known_at: t1,
            ..GleifParentLink::default()
        },
    };
    let err = store
        .apply(RosettaWriteBatch(vec![
            negative_op(&ns, "SIBLING", t1),
            RosettaWriteOp::AppendParentLinks {
                lei: lei.clone(),
                links: bad,
            },
        ]))
        .await
        .unwrap_err();
    assert_check_violation(&err);
    assert_eq!(store.rosetta_generation().await.unwrap(), Generation(0));
    assert!(store.negative(&ns, "SIBLING", t1).await.unwrap().is_none());
    let count_links = || {
        rusqlite::Connection::open(&cfg.sqlite_path)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM rosetta_parent_links", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(count_links(), 0);

    // An exact duplicate (child_lei, level, known_at) is skipped, not an error.
    let good = GleifParentLinks {
        direct: GleifParentLink {
            known_at: t1,
            ..GleifParentLink::default()
        },
        ultimate: GleifParentLink {
            known_at: t1,
            ..GleifParentLink::default()
        },
    };
    for _ in 0..2 {
        store
            .apply(RosettaWriteBatch(vec![RosettaWriteOp::AppendParentLinks {
                lei: lei.clone(),
                links: good.clone(),
            }]))
            .await
            .unwrap();
    }
    assert_eq!(count_links(), 2);
    assert_eq!(store.rosetta_generation().await.unwrap(), Generation(2));
}

/// Item 4: `ReviseAlias` must stay inside the prior version's lineage.
#[tokio::test]
async fn revise_alias_rejects_a_prior_version_of_another_lineage() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let ns = AliasNamespace::Vendor(prov("brapi"));
    let f1 = figi("BBG000B9XRY4");
    let f2 = figi("BBG000BLNNH6");
    let a = alias_at(
        &ns,
        "AAA",
        &f1,
        t1,
        t1,
        ResolutionState::DeterministicVerified,
    );
    let b = alias_at(
        &ns,
        "BBB",
        &f2,
        t1,
        t1,
        ResolutionState::DeterministicVerified,
    );
    assert_ne!(a.lineage, b.lineage);
    let g1 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::OpenAlias(a),
            RosettaWriteOp::OpenAlias(b.clone()),
        ]))
        .await
        .unwrap();
    let a_id = version_id_of(&store.snapshot().await.unwrap(), "AAA");

    let mut next = b;
    next.valid_to = Some(t2);
    next.known_at = t2;
    let err = store
        .apply(RosettaWriteBatch(vec![
            negative_op(&ns, "SIBLING", t2),
            RosettaWriteOp::ReviseAlias {
                prior_version_id: a_id,
                at: t2,
                next,
            },
        ]))
        .await
        .unwrap_err();
    assert!(matches!(err, StorageError::InvalidData(_)), "{err:?}");
    assert_eq!(store.rosetta_generation().await.unwrap(), g1);
    assert!(store.negative(&ns, "SIBLING", t1).await.unwrap().is_none());
    let snap = store.snapshot().await.unwrap();
    assert_eq!(snap.aliases.len(), 2);
    assert!(snap
        .aliases
        .iter()
        .all(|s| s.alias.superseded_known_at.is_none()));
}

/// Item 5: a direct canonical-FIGI match without a `FigiAlias` row has no valid-time interval.
#[tokio::test]
async fn direct_canonical_figi_match_reports_no_valid_from() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let f = figi("BBG000B9XRY4");
    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: instrument_at(&f, t1, None),
            },
        ]))
        .await
        .unwrap();
    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();
    let hit = reader
        .lookup_identifier(&query(f.as_str(), IdentifierKind::Figi, None, t2))
        .await
        .unwrap();
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].canonical_figi, Some(f.clone()));
    assert_eq!(hit[0].state, ResolutionState::DeterministicVerified);
    assert_eq!(hit[0].valid_from, None, "never the query instant");
    assert_eq!(hit[0].valid_to, None);
    let before = reader
        .lookup_identifier(&query(
            f.as_str(),
            IdentifierKind::Figi,
            None,
            ts("2024-12-31T00:00:00Z"),
        ))
        .await
        .unwrap();
    assert!(before.is_empty());
}

/// Item 7a: a schema CHECK violation reached THROUGH `apply` (a supersede at or before the
/// prior version's `known_at`) rolls back a sibling op and leaves the generation unchanged.
#[tokio::test]
async fn check_violation_through_apply_rolls_back_sibling_ops() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let t3 = ts("2025-03-01T00:00:00Z");
    let ns = AliasNamespace::FigiExchCode(FigiExchCode::parse("US").unwrap());
    let f = figi("BBG000B9XRY4");
    let alias = alias_at(
        &ns,
        "CHK",
        &f,
        t1,
        t2,
        ResolutionState::DeterministicVerified,
    );
    let g1 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t2,
                record: instrument_at(&f, t2, None),
            },
            RosettaWriteOp::OpenAlias(alias.clone()),
        ]))
        .await
        .unwrap();
    let prior_id = version_id_of(&store.snapshot().await.unwrap(), "CHK");

    // ReviseAlias before (t1) and at (t2) the prior known_at.
    for at in [t1, t2] {
        let mut next = alias.clone();
        next.valid_to = Some(t3);
        next.known_at = at;
        let err = store
            .apply(RosettaWriteBatch(vec![
                negative_op(&ns, "SIBLING", at),
                RosettaWriteOp::ReviseAlias {
                    prior_version_id: prior_id,
                    at,
                    next,
                },
            ]))
            .await
            .unwrap_err();
        assert_check_violation(&err);
        assert_eq!(store.rosetta_generation().await.unwrap(), g1);
        assert!(store.negative(&ns, "SIBLING", t1).await.unwrap().is_none());
    }

    // PutInstrumentVersion whose `at` precedes the current version's known_at.
    let err = store
        .apply(RosettaWriteBatch(vec![
            negative_op(&ns, "SIBLING", t1),
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: instrument_at(&f, t1, None),
            },
        ]))
        .await
        .unwrap_err();
    assert_check_violation(&err);
    assert_eq!(store.rosetta_generation().await.unwrap(), g1);
    assert!(store.negative(&ns, "SIBLING", t1).await.unwrap().is_none());

    let snap = store.snapshot().await.unwrap();
    assert_eq!(snap.aliases.len(), 1);
    assert_eq!(snap.aliases[0].alias.superseded_known_at, None);
    assert_eq!(snap.instruments.len(), 1);
    assert_eq!(snap.instruments[0].superseded_known_at, None);
}

/// Item 7b: exactly an instrument version with `composite_figi IS NULL AND exchange_figi IS
/// NULL` is rejected by `CHECK (COALESCE(composite_figi, exchange_figi) IS NOT NULL)`.
#[tokio::test]
async fn instrument_version_without_composite_or_exchange_figi_is_rejected_by_check() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    drop(StateStore::open(&cfg).await.unwrap());
    let f = figi("BBG000B9XRY4");
    let at = "2025-01-01T00:00:00.000000000Z";
    let db = rusqlite::Connection::open(&cfg.sqlite_path).unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    db.execute(
        "INSERT INTO rosetta_instrument_keys (canonical_figi, first_known_at, generation)
         VALUES (?1, ?2, 1)",
        params![f.as_str(), at],
    )
    .unwrap();
    let err = db
        .execute(
            "INSERT INTO rosetta_instrument_versions
             (canonical_figi, exchange_figi, composite_figi, state, source_provider, known_at, generation)
             VALUES (?1, NULL, NULL, 'verified', 'openfigi', ?2, 1)",
            params![f.as_str(), at],
        )
        .map_err(StorageError::from)
        .unwrap_err();
    assert_check_violation(&err);
    let rows: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM rosetta_instrument_versions",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
}

/// Item 7c: `delta_since(g)` excludes rows untouched since `g` and includes screenings
/// appended after `g`.
#[tokio::test]
async fn delta_since_excludes_untouched_rows_and_includes_later_screenings() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let ns = AliasNamespace::Vendor(prov("brapi"));
    let fa = figi("BBG000B9XRY4");
    let fb = figi("BBG000BLNNH6");
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let a = alias_at(
        &ns,
        "AAA",
        &fa,
        t1,
        t1,
        ResolutionState::DeterministicVerified,
    );
    let g1 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: instrument_at(&fa, t1, None),
            },
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: instrument_at(&fb, t1, None),
            },
            RosettaWriteOp::OpenAlias(a.clone()),
            // Extra lineage seeded at g1 and never touched again.
            RosettaWriteOp::OpenAlias(alias_at(
                &ns,
                "BBB",
                &fb,
                t1,
                t1,
                ResolutionState::DeterministicVerified,
            )),
            RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: entity_at(42, &lei, t1),
            },
            RosettaWriteOp::AppendScreening(sanction_at(&lei, t1)),
        ]))
        .await
        .unwrap();
    let a_id = version_id_of(&store.snapshot().await.unwrap(), "AAA");
    let mut closed = a;
    closed.valid_to = Some(t2);
    closed.known_at = t2;
    let g2 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::ReviseAlias {
                prior_version_id: a_id,
                at: t2,
                next: closed,
            },
            RosettaWriteOp::AppendScreening(sanction_at(&lei, t2)),
        ]))
        .await
        .unwrap();

    let delta = store.delta_since(g1).await.unwrap();
    assert_eq!(delta.generation, g2);
    assert_eq!(delta.aliases.len(), 2);
    assert!(delta.aliases.iter().all(|s| s.alias.symbol == "AAA"));
    assert!(!delta.aliases.iter().any(|s| s.alias.symbol == "BBB"));
    assert!(delta.instruments.is_empty());
    assert!(delta.entities.is_empty());
    assert_eq!(delta.screenings.len(), 1);
    assert_eq!(delta.screenings[0].known_at, t2);

    let empty = store.delta_since(g2).await.unwrap();
    assert_eq!(empty.generation, g2);
    assert!(empty.instruments.is_empty());
    assert!(empty.aliases.is_empty());
    assert!(empty.entities.is_empty());
    assert!(empty.screenings.is_empty());
}

/// Item 7d: a late-learned close (`valid_to = t_v`, `known_at = t_k > t_v`) through the
/// reader: an `as_of` in `[t_v, t_k)` still returns the prior open version; from `t_k` on the
/// symbol resolves to nothing.
#[tokio::test]
async fn reader_late_learned_close_is_invisible_before_it_is_known() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t_v = ts("2025-02-01T00:00:00Z");
    let t_mid = ts("2025-03-01T00:00:00Z");
    let t_k = ts("2025-04-01T00:00:00Z");
    let t_after = ts("2025-05-01T00:00:00Z");
    let ns = AliasNamespace::FigiExchCode(FigiExchCode::parse("US").unwrap());
    let f = figi("BBG000B9XRY4");
    let open = alias_at(
        &ns,
        "LATE",
        &f,
        t1,
        t1,
        ResolutionState::DeterministicVerified,
    );
    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: instrument_at(&f, t1, None),
            },
            RosettaWriteOp::OpenAlias(open.clone()),
        ]))
        .await
        .unwrap();
    let prior_id = version_id_of(&store.snapshot().await.unwrap(), "LATE");
    let mut closing = open;
    closing.valid_to = Some(t_v);
    closing.known_at = t_k;
    store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::ReviseAlias {
            prior_version_id: prior_id,
            at: t_k,
            next: closing,
        }]))
        .await
        .unwrap();

    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();
    for as_of in [t_v, t_mid] {
        let hit = reader
            .lookup_identifier(&query("LATE", IdentifierKind::Ticker, None, as_of))
            .await
            .unwrap();
        assert_eq!(hit.len(), 1, "prior open version at {as_of}");
        assert_eq!(hit[0].canonical_figi, Some(f.clone()));
        assert_eq!(hit[0].valid_from, Some(t1));
        assert_eq!(hit[0].valid_to, None, "the close is not known yet");
        assert_eq!(hit[0].state, ResolutionState::DeterministicVerified);
    }
    for as_of in [t_k, t_after] {
        let hit = reader
            .lookup_identifier(&query("LATE", IdentifierKind::Ticker, None, as_of))
            .await
            .unwrap();
        assert!(
            hit.is_empty(),
            "closed at t_v once known: {as_of} -> {hit:?}"
        );
    }
}

fn schema_fingerprint(path: &std::path::Path) -> (u32, Vec<(String, String, Option<String>)>) {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let uv: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let mut stmt = db
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    (uv, rows)
}

/// Item 7e: `open_read_only` on an existing database never creates or migrates anything:
/// `user_version` and `sqlite_master` are unchanged afterwards. The reader exposes no write
/// method; the SQLITE_READONLY refusal of its open flags is asserted in
/// `reader_is_strictly_read_only_and_enforces_scoping_and_limit`.
#[tokio::test]
async fn open_read_only_never_migrates_an_existing_database() {
    let dir = tempfile::tempdir().unwrap();

    // 1. An existing, non-Rosetta database (user_version 7, one table).
    let plain = dir.path().join("plain.sqlite3");
    {
        let db = rusqlite::Connection::open(&plain).unwrap();
        db.execute_batch(
            "CREATE TABLE user_notes (id INTEGER PRIMARY KEY, body TEXT);
             INSERT INTO user_notes (body) VALUES ('x');",
        )
        .unwrap();
        db.pragma_update(None, "user_version", 7u32).unwrap();
    }
    let before = schema_fingerprint(&plain);
    let reader = RosettaReader::open_read_only(&plain).await.unwrap();
    assert!(
        reader.snapshot().await.is_err(),
        "no Rosetta tables are created"
    );
    assert!(reader
        .lookup_identifier(&query(
            "AAPL",
            IdentifierKind::Ticker,
            None,
            ts("2025-01-01T00:00:00Z")
        ))
        .await
        .is_err());
    drop(reader);
    assert_eq!(schema_fingerprint(&plain), before);
    assert_eq!(before.0, 7);

    // 2. A migrated Entity Master.
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let f = figi("BBG000B9XRY4");
    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutInstrumentVersion {
                at: t1,
                record: instrument_at(&f, t1, None),
            },
        ]))
        .await
        .unwrap();
    drop(store);
    let before = schema_fingerprint(&cfg.sqlite_path);
    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();
    assert_eq!(reader.snapshot().await.unwrap().instruments.len(), 1);
    assert_eq!(
        reader
            .lookup_identifier(&query(f.as_str(), IdentifierKind::Figi, None, t1))
            .await
            .unwrap()
            .len(),
        1
    );
    drop(reader);
    assert_eq!(schema_fingerprint(&cfg.sqlite_path), before);
    assert_eq!(before.0, 3);
}

/// Item 7f (SA-4): exact multi-composite candidates, Verified before Pending, unknown MIC →
/// empty, and the entity path's redistribution/attribution flags follow screening visibility.
#[tokio::test]
async fn sa4_candidates_scoping_ordering_and_entity_attribution() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let t3 = ts("2025-03-01T00:00:00Z");
    let t4 = ts("2025-04-01T00:00:00Z");
    let isin = "US0378331005";
    let ns_us = AliasNamespace::Isin(FigiExchCode::parse("US").unwrap());
    let ns_gr = AliasNamespace::Isin(FigiExchCode::parse("GR").unwrap());
    let ns_ln = AliasNamespace::Isin(FigiExchCode::parse("LN").unwrap());
    let f_us = figi("BBG000B9XRY4");
    let f_gr = figi("BBG000DGZJ27");
    let f_ln = synth_figi(1);
    assert!(
        f_ln < f_us && f_ln < f_gr,
        "the Pending FIGI sorts first lexically"
    );
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();

    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::OpenAlias(alias_at(
                &ns_us,
                isin,
                &f_us,
                t1,
                t1,
                ResolutionState::DeterministicVerified,
            )),
            RosettaWriteOp::OpenAlias(alias_at(
                &ns_gr,
                isin,
                &f_gr,
                t1,
                t1,
                ResolutionState::DeterministicVerified,
            )),
            RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: entity_at(42, &lei, t1),
            },
        ]))
        .await
        .unwrap();
    let reader = RosettaReader::open_read_only(&cfg.sqlite_path)
        .await
        .unwrap();

    // mic: None → exactly the distinct canonicals {US, GR}, one candidate each.
    let all = reader
        .lookup_identifier(&query(isin, IdentifierKind::Isin, None, t1))
        .await
        .unwrap();
    let mut got: Vec<Figi> = all
        .iter()
        .map(|c| c.canonical_figi.clone().unwrap())
        .collect();
    got.sort();
    let mut want = vec![f_us.clone(), f_gr.clone()];
    want.sort();
    assert_eq!(got, want);
    assert!(all
        .iter()
        .all(|c| c.state == ResolutionState::DeterministicVerified && !c.fuzzy));

    // A Pending candidate sorts after every Verified one even though its FIGI sorts first.
    store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::OpenAlias(
            alias_at(&ns_ln, isin, &f_ln, t1, t2, ResolutionState::Pending),
        )]))
        .await
        .unwrap();
    let ordered = reader
        .lookup_identifier(&query(isin, IdentifierKind::Isin, None, t2))
        .await
        .unwrap();
    assert_eq!(ordered.len(), 3);
    let figis: Vec<Figi> = ordered
        .iter()
        .map(|c| c.canonical_figi.clone().unwrap())
        .collect();
    assert_eq!(figis, vec![want[0].clone(), want[1].clone(), f_ln.clone()]);
    assert_eq!(ordered[0].state, ResolutionState::DeterministicVerified);
    assert_eq!(ordered[1].state, ResolutionState::DeterministicVerified);
    assert_eq!(ordered[2].state, ResolutionState::Pending);
    assert!(ordered[2].fuzzy);

    // An unknown MIC searches no scope.
    assert!(reader
        .lookup_identifier(&query(isin, IdentifierKind::Isin, Some("ZZZZ"), t2))
        .await
        .unwrap()
        .is_empty());
    assert!(reader
        .lookup_identifier(&query("AAPL", IdentifierKind::Ticker, Some("ZZZZ"), t2))
        .await
        .unwrap()
        .is_empty());

    // Entity path: redistributable/attribution follow screening visibility at as_of.
    store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::AppendScreening(
            sanction_at(&lei, t3),
        )]))
        .await
        .unwrap();
    let before = reader
        .lookup_identifier(&query(lei.as_str(), IdentifierKind::Lei, None, t2))
        .await
        .unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].lei, Some(lei.clone()));
    assert!(before[0].redistributable);
    assert_eq!(before[0].attribution, None);
    let after = reader
        .lookup_identifier(&query(lei.as_str(), IdentifierKind::Lei, None, t4))
        .await
        .unwrap();
    assert_eq!(after.len(), 1);
    assert!(!after[0].redistributable);
    assert_eq!(after[0].attribution, Some(OPENSANCTIONS_ATTRIBUTION));
}

#[tokio::test]
#[ignore = "SPEC-0025 §5 P4 release-mode perf gate"]
async fn perf_p4_apply_1000_mappings_under_80ms() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t0 = ts("2025-01-01T00:00:00Z");
    let src = prov("openfigi");
    let us = sentinel_core::rosetta::FigiExchCode::parse("US").unwrap();
    let ns_exch = AliasNamespace::FigiExchCode(us);
    let ns_vendor = AliasNamespace::Vendor(prov("eodhd"));

    let mut timings_ms = Vec::with_capacity(20);
    for run in 0..20u64 {
        let mut ops = Vec::with_capacity(3_000);
        for i in 0..1_000u64 {
            let id = run * 1_000 + i + 1;
            let f = synth_figi(id);
            let sym = format!("R{run:02}T{i:04}");
            ops.push(RosettaWriteOp::PutInstrumentVersion {
                at: t0,
                record: InstrumentRecord {
                    family: FigiFamily::canonical_only(f.clone()),
                    name: None,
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
                    source: src.clone(),
                    known_at: t0,
                    superseded_known_at: None,
                },
            });
            for ns in [&ns_exch, &ns_vendor] {
                ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
                    lineage: AliasLineage::compute(ns, &sym, &f, t0),
                    namespace: ns.clone(),
                    symbol: sym.clone(),
                    canonical_figi: f.clone(),
                    valid_from: t0,
                    valid_to: None,
                    known_at: t0,
                    superseded_known_at: None,
                    state: ResolutionState::DeterministicVerified,
                    evidence: ResolutionEvidence::TickerExchangeUnique,
                    confidence: None,
                    source: src.clone(),
                }));
            }
        }
        let start = Instant::now();
        store.apply(RosettaWriteBatch(ops)).await.unwrap();
        timings_ms.push(start.elapsed().as_secs_f64() * 1e3);
    }
    timings_ms.sort_by(|a, b| a.total_cmp(b));
    let p95_ms = timings_ms[(timings_ms.len() * 95) / 100];
    println!("PERF_STORAGE P4_apply_3000ops_p95_ms={p95_ms:.2} (gate <80.0)");
    assert!(
        p95_ms < 80.0 * 1.2,
        "P4 exceeded budget+20%: {p95_ms:.2} ms"
    );
}

#[tokio::test]
#[ignore = "SPEC-0025 §4.4.3 W5 5,000-op cap release-mode perf gate"]
async fn perf_apply_cap_batch_commits_within_two_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t0 = ts("2025-01-01T00:00:00Z");
    let src = prov("openfigi");
    let us = sentinel_core::rosetta::FigiExchCode::parse("US").unwrap();
    let ns_exch = AliasNamespace::FigiExchCode(us);

    let mut ops = Vec::with_capacity(MAX_APPLY_BATCH_OPS);
    for i in 0..(MAX_APPLY_BATCH_OPS / 2) {
        let f = synth_figi(i as u64 + 1);
        let sym = format!("C{i:04}");
        ops.push(RosettaWriteOp::PutInstrumentVersion {
            at: t0,
            record: InstrumentRecord {
                family: FigiFamily::canonical_only(f.clone()),
                name: None,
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
                source: src.clone(),
                known_at: t0,
                superseded_known_at: None,
            },
        });
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage: AliasLineage::compute(&ns_exch, &sym, &f, t0),
            namespace: ns_exch.clone(),
            symbol: sym,
            canonical_figi: f,
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: src.clone(),
        }));
    }
    assert_eq!(ops.len(), 5_000);
    let start = Instant::now();
    store.apply(RosettaWriteBatch(ops)).await.unwrap();
    let elapsed_ms = start.elapsed().as_secs_f64() * 1e3;
    println!("PERF_STORAGE apply_cap_5000ops_ms={elapsed_ms:.2} (gate <2000.0)");
    assert!(
        elapsed_ms < 2_000.0,
        "5,000-op cap exceeded 2 s: {elapsed_ms:.2} ms"
    );
}

#[tokio::test]
#[ignore = "SPEC-0025 §5 P5 & P6 release-mode perf gates"]
async fn perf_p5_snapshot_and_p6_delta_since() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t0 = ts("2025-01-01T00:00:00Z");
    let src = prov("openfigi");
    let us = sentinel_core::rosetta::FigiExchCode::parse("US").unwrap();
    let ns_exch = AliasNamespace::FigiExchCode(us);
    let ns_vendor = AliasNamespace::Vendor(prov("eodhd"));

    // Seed 50k instruments, 120k aliases, 20k entities in <=5,000-op batches
    let mut ops = Vec::with_capacity(5_000);
    for i in 0..20_000u64 {
        ops.push(RosettaWriteOp::PutEntityVersion {
            at: t0,
            profile: EntityProfile {
                entity_key: EntityKey(i as i64 + 1),
                open_data_id: None,
                lei: Some(synth_lei(i + 1)),
                cnpj: None,
                cvm_code: None,
                sec_cik: None,
                legal_name: format!("E{i}"),
                jurisdiction: Some("US".into()),
                registration_status: Some(GleifRegistrationStatus::Issued),
                parents: GleifParentLinks::default(),
                sanctions: None,
                state: ResolutionState::DeterministicVerified,
                known_at: t0,
                superseded_known_at: None,
            },
        });
        if ops.len() == 5_000 {
            store
                .apply(RosettaWriteBatch(std::mem::take(&mut ops)))
                .await
                .unwrap();
        }
    }
    for i in 0..50_000u64 {
        let f = synth_figi(i + 1);
        let sym = format!("S{i:05}");
        ops.push(RosettaWriteOp::PutInstrumentVersion {
            at: t0,
            record: InstrumentRecord {
                family: FigiFamily::canonical_only(f.clone()),
                name: None,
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
                source: src.clone(),
                known_at: t0,
                superseded_known_at: None,
            },
        });
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage: AliasLineage::compute(&ns_exch, &sym, &f, t0),
            namespace: ns_exch.clone(),
            symbol: sym.clone(),
            canonical_figi: f.clone(),
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: src.clone(),
        }));
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage: AliasLineage::compute(&ns_vendor, &sym, &f, t0),
            namespace: ns_vendor.clone(),
            symbol: sym,
            canonical_figi: f,
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: src.clone(),
        }));
        if ops.len() >= 4_998 {
            store
                .apply(RosettaWriteBatch(std::mem::take(&mut ops)))
                .await
                .unwrap();
        }
    }
    if !ops.is_empty() {
        store
            .apply(RosettaWriteBatch(std::mem::take(&mut ops)))
            .await
            .unwrap();
    }
    // 19,000 more aliases + final 1,000-row delta batch -> 120,000 aliases total
    for i in 0..19_000u64 {
        let f = synth_figi((i % 50_000) + 1);
        let sym = format!("H{i:05}");
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage: AliasLineage::compute(&ns_exch, &sym, &f, t0),
            namespace: ns_exch.clone(),
            symbol: sym,
            canonical_figi: f,
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: src.clone(),
        }));
        if ops.len() == 5_000 {
            store
                .apply(RosettaWriteBatch(std::mem::take(&mut ops)))
                .await
                .unwrap();
        }
    }
    if !ops.is_empty() {
        store
            .apply(RosettaWriteBatch(std::mem::take(&mut ops)))
            .await
            .unwrap();
    }

    let before_delta = store.rosetta_generation().await.unwrap();
    let mut delta_ops = Vec::with_capacity(1_000);
    for i in 19_000..20_000u64 {
        let f = synth_figi((i % 50_000) + 1);
        let sym = format!("H{i:05}");
        delta_ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage: AliasLineage::compute(&ns_exch, &sym, &f, t0),
            namespace: ns_exch.clone(),
            symbol: sym,
            canonical_figi: f,
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: src.clone(),
        }));
    }
    store.apply(RosettaWriteBatch(delta_ops)).await.unwrap();

    // P5: snapshot < 600 ms
    let t_snap = Instant::now();
    let snap = store.snapshot().await.unwrap();
    let p5_ms = t_snap.elapsed().as_secs_f64() * 1e3;
    assert_eq!(snap.instruments.len(), 50_000);
    assert_eq!(snap.aliases.len(), 120_000);
    assert_eq!(snap.entities.len(), 20_000);

    // P6: delta_since returning 1,000 rows < 15 ms
    let t_delta = Instant::now();
    let delta = store.delta_since(before_delta).await.unwrap();
    let p6_ms = t_delta.elapsed().as_secs_f64() * 1e3;
    assert_eq!(delta.aliases.len(), 1_000);

    println!(
        "PERF_STORAGE P5_snapshot_ms={p5_ms:.2} (gate <600.0) | P6_delta_1000_ms={p6_ms:.2} (gate <15.0)"
    );
    assert!(p5_ms < 600.0 * 1.2, "P5 exceeded budget+20%: {p5_ms:.2} ms");
    assert!(p6_ms < 15.0 * 1.2, "P6 exceeded budget+20%: {p6_ms:.2} ms");
}

fn known_links(parent: &Lei, at: Timestamp) -> GleifParentLinks {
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

fn links_op(child: &Lei, links: GleifParentLinks) -> RosettaWriteOp {
    RosettaWriteOp::AppendParentLinks {
        lei: child.clone(),
        links,
    }
}

fn count_parent_links(path: &std::path::Path) -> i64 {
    rusqlite::Connection::open(path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM rosetta_parent_links", [], |r| {
            r.get(0)
        })
        .unwrap()
}

/// Parent-link rule (a): a known parent whose relationship type does not match its level is
/// rejected (`InvalidInput`) and rolls back the whole batch; the matching pairing round-trips
/// relationship types exactly.
#[tokio::test]
async fn parent_link_relationship_type_must_match_its_level() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let child = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let good = known_links(&synth_lei(7), t1);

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
        let err = store
            .apply(RosettaWriteBatch(vec![
                RosettaWriteOp::PutEntityVersion {
                    at: t1,
                    profile: entity_at(42, &child, t1),
                },
                links_op(&child, bad),
            ]))
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::InvalidInput(_)), "{err:?}");
        assert_eq!(store.rosetta_generation().await.unwrap(), Generation(0));
        assert!(store.snapshot().await.unwrap().entities.is_empty());
        assert_eq!(count_parent_links(&cfg.sqlite_path), 0);
    }

    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: entity_at(42, &child, t1),
            },
            links_op(&child, good.clone()),
        ]))
        .await
        .unwrap();
    let snap = store.snapshot().await.unwrap();
    assert_eq!(snap.entities.len(), 1);
    assert_eq!(
        snap.entities[0].parents, good,
        "relationship types round-trip exactly"
    );
}

/// Parent-link rule (b): the same `(child_lei, level, known_at)` with a different parent or
/// reporting exception is rejected (`InvalidData`) and rolls back the whole batch; an
/// identical duplicate stays a silent no-op.
#[tokio::test]
async fn conflicting_duplicate_parent_link_rolls_back_and_identical_is_a_no_op() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let child = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let parent = synth_lei(7);
    let ns = AliasNamespace::Vendor(prov("brapi"));

    let g1 = store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutEntityVersion {
                at: t1,
                profile: entity_at(42, &child, t1),
            },
            links_op(&child, known_links(&parent, t1)),
        ]))
        .await
        .unwrap();
    assert_eq!(count_parent_links(&cfg.sqlite_path), 2);

    // Identical duplicate: accepted, nothing stored, nothing re-sent.
    let g2 = store
        .apply(RosettaWriteBatch(vec![links_op(
            &child,
            known_links(&parent, t1),
        )]))
        .await
        .unwrap();
    assert!(g2 > g1);
    assert_eq!(count_parent_links(&cfg.sqlite_path), 2);
    assert!(store.delta_since(g1).await.unwrap().entities.is_empty());

    let mut other_parent = known_links(&parent, t1);
    other_parent.direct.relationship = ParentRelationship::KnownParent {
        parent_lei: synth_lei(8),
        relationship_type: ParentRelationType::DirectConsolidation,
    };
    let mut exception_instead = known_links(&parent, t1);
    exception_instead.ultimate = GleifParentLink {
        relationship: ParentRelationship::NoReportedParent,
        reporting_exception: Some(ParentReportingException::NaturalPersons),
        known_at: t1,
    };
    for bad in [other_parent, exception_instead] {
        let err = store
            .apply(RosettaWriteBatch(vec![
                negative_op(&ns, "SIBLING", t2),
                RosettaWriteOp::PutEntityVersion {
                    at: t2,
                    profile: entity_at(42, &child, t2),
                },
                links_op(&child, bad),
            ]))
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::InvalidData(_)), "{err:?}");
        assert_eq!(store.rosetta_generation().await.unwrap(), g2);
        assert!(store.negative(&ns, "SIBLING", t1).await.unwrap().is_none());
        let snap = store.snapshot().await.unwrap();
        assert_eq!(snap.entities.len(), 1);
        assert_eq!(snap.entities[0].parents, known_links(&parent, t1));
        assert_eq!(count_parent_links(&cfg.sqlite_path), 2);
    }
}

/// Parent-link rule (c): a link earlier than the latest stored link of its level, or earlier
/// than the child's current entity version, is rejected (`InvalidInput`) and rolls back the
/// whole batch; an equal instant is accepted (the service writes links at the same instant
/// as `PutEntityVersion`).
#[tokio::test]
async fn back_dated_parent_link_rolls_back_the_whole_batch() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::for_test(dir.path());
    let store = StateStore::open(&cfg).await.unwrap();
    let t1 = ts("2025-01-01T00:00:00Z");
    let t2 = ts("2025-02-01T00:00:00Z");
    let t3 = ts("2025-03-01T00:00:00Z");
    let child = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
    let other = synth_lei(9);
    let parent = synth_lei(7);

    // Equal instants, links before and after the version op: accepted.
    let g1 = store
        .apply(RosettaWriteBatch(vec![
            links_op(&child, known_links(&parent, t2)),
            RosettaWriteOp::PutEntityVersion {
                at: t2,
                profile: entity_at(42, &child, t2),
            },
            RosettaWriteOp::PutEntityVersion {
                at: t2,
                profile: entity_at(43, &other, t2),
            },
            links_op(&other, known_links(&parent, t2)),
        ]))
        .await
        .unwrap();
    assert_eq!(count_parent_links(&cfg.sqlite_path), 4);

    let third = synth_lei(10);
    store
        .apply(RosettaWriteBatch(vec![RosettaWriteOp::PutEntityVersion {
            at: t3,
            profile: entity_at(44, &third, t3),
        }]))
        .await
        .unwrap();
    let g_before = store.rosetta_generation().await.unwrap();
    assert!(g_before > g1);

    let rejected = [
        // Earlier than the current entity version (no stored link for this child yet).
        vec![links_op(&third, known_links(&parent, t2))],
        // Earlier than the latest stored link of the level.
        vec![links_op(&child, known_links(&parent, t1))],
        // Only the ultimate level back-dated, behind a valid version op: whole batch.
        vec![
            RosettaWriteOp::PutEntityVersion {
                at: t3,
                profile: entity_at(43, &other, t3),
            },
            links_op(&child, {
                let mut mixed = known_links(&parent, t3);
                mixed.ultimate.known_at = t1;
                mixed
            }),
        ],
        // A new version at t3 earlier in the same batch, then links after the latest stored
        // link (t2) but before that new current version: back-dated.
        vec![
            RosettaWriteOp::PutEntityVersion {
                at: t3,
                profile: entity_at(43, &other, t3),
            },
            links_op(
                &other,
                known_links(&synth_lei(8), ts("2025-02-15T00:00:00Z")),
            ),
        ],
    ];
    for ops in rejected {
        let err = store.apply(RosettaWriteBatch(ops)).await.unwrap_err();
        assert!(matches!(err, StorageError::InvalidInput(_)), "{err:?}");
        assert_eq!(store.rosetta_generation().await.unwrap(), g_before);
        assert_eq!(store.snapshot().await.unwrap().entities.len(), 3);
        assert_eq!(count_parent_links(&cfg.sqlite_path), 4);
    }

    // A later link at the same instant as a new version is accepted and derived.
    store
        .apply(RosettaWriteBatch(vec![
            RosettaWriteOp::PutEntityVersion {
                at: t3,
                profile: entity_at(42, &child, t3),
            },
            links_op(&child, known_links(&synth_lei(8), t3)),
        ]))
        .await
        .unwrap();
    let snap = store.snapshot().await.unwrap();
    let v3 = snap
        .entities
        .iter()
        .find(|e| e.lei.as_ref() == Some(&child) && e.known_at == t3)
        .unwrap();
    assert_eq!(v3.parents, known_links(&synth_lei(8), t3));
}
