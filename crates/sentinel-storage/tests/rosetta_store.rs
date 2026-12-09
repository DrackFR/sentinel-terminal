//! SPEC-0025 §4.4 / §5 / §7 storage integration and performance tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::time::Instant;

use jiff::Timestamp;
use rusqlite::params;
use sentinel_core::rosetta::{
    AliasLineage, AliasNamespace, EntityKey, EntityProfile, FigiFamily, Generation,
    GleifParentLinks, GleifRegistrationStatus, IdentifierKind, IdentityLookup, IdentityResolution,
    InstrumentRecord, LookupHint, NegativeReason, ResolutionEvidence, RevalidationSubject,
    RosettaIndex, RosettaStore, RosettaWriteBatch, RosettaWriteOp, ScreeningOutcome,
    ScreeningRecord, ScreeningSubject, TickerAlias, MAX_APPLY_BATCH_OPS, OPENSANCTIONS_ATTRIBUTION,
};
use sentinel_core::{
    AssetClass, ExchangeMic, Figi, Isin, Lei, ProviderId, ResolutionState, SanctionsStatus,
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
    // 1. Fresh DB -> user_version == 2
    let dir_fresh = tempfile::tempdir().unwrap();
    let cfg_fresh = StorageConfig::new(dir_fresh.path());
    let store = StateStore::open(&cfg_fresh).await.unwrap();
    assert_eq!(store.rosetta_generation().await.unwrap(), Generation(0));
    drop(store);
    let ver: u32 = rusqlite::Connection::open(&cfg_fresh.sqlite_path)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(ver, 2);

    // 2. Existing v1 DB with rows -> upgrades cleanly to v2 preserving existing rows
    let dir_v1 = tempfile::tempdir().unwrap();
    let cfg_v1 = StorageConfig::new(dir_v1.path());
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
    assert_eq!(ver_v1, 2);
}

#[tokio::test]
async fn schema_checks_and_unique_indexes_roll_back_entire_batch() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::new(dir.path());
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
    let cfg = StorageConfig::new(dir.path());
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

    let cfg = StorageConfig::new(dir.path());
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
    let cfg = StorageConfig::new(dir.path());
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

#[tokio::test]
#[ignore = "SPEC-0025 §5 P4 release-mode perf gate"]
async fn perf_p4_apply_1000_mappings_under_80ms() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = StorageConfig::new(dir.path());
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
    let cfg = StorageConfig::new(dir.path());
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
    let cfg = StorageConfig::new(dir.path());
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
