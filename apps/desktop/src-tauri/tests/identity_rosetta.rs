//! Desktop Rosetta identity chain integration, S5 tracing and perf tests
//! (SPEC-0025 §4.5, §5 P8/P9, §7, Amendment A1.5).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use common::app::{open_storage, state_with_storage, Harness};
use common::figi;
use jiff::Timestamp;
use sentinel_core::rosetta::{
    AliasLineage, AliasNamespace, FigiExchCode, FigiFamily, IdentifierKind, IdentityLookup,
    IdentityResolution, IdentityResolutionPort, InstrumentRecord, ResolutionEvidence,
    ResolvedIdentity, RosettaStore, RosettaWriteBatch, RosettaWriteOp, TickerAlias,
};
use sentinel_core::{
    AssetClass, CoreError, EntityNode, EntityResolver, ExchangeMic, Figi, InstrumentNode, Isin,
    Lei, OpenDataId, ProviderId, ResolutionState, VendorTickerMapping,
};
use sentinel_desktop_lib::commands::identity::{
    attach_identity_port, resolve, IdentityQueryDto, IDENTITY_REMOTE_TIMEOUT,
};
use sentinel_desktop_lib::{AppState, IpcError};
use sentinel_storage::state::{LayoutProfile, WatchlistItem};
use sentinel_storage::{StateStore, StorageError};
use serde_json::json;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

// ---------------------------------------------------------------------------
// Shared TRACE capture subscriber (installed once per test binary for S5).
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct TraceCapture(Arc<Mutex<String>>);

struct FieldWriter<'a>(&'a mut String);

impl Visit for FieldWriter<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        let _ = write!(self.0, " {}={value}", field.name());
    }
}

impl Subscriber for TraceCapture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::TRACE)
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let mut out = self.0.lock().unwrap();
        let _ = write!(out, "\nspan {}", span.metadata().name());
        span.record(&mut FieldWriter(&mut out));
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, values: &Record<'_>) {
        values.record(&mut FieldWriter(&mut self.0.lock().unwrap()));
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut out = self.0.lock().unwrap();
        let _ = write!(
            out,
            "\n{} {}",
            event.metadata().level(),
            event.metadata().target()
        );
        event.record(&mut FieldWriter(&mut out));
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

static SHARED_CAPTURE: OnceLock<TraceCapture> = OnceLock::new();

fn ensure_trace_capture() -> &'static TraceCapture {
    SHARED_CAPTURE.get_or_init(|| {
        let cap = TraceCapture::default();
        let _ = tracing::subscriber::set_global_default(cap.clone());
        cap
    })
}

// ---------------------------------------------------------------------------
// Seeding helpers (genuine recorded FIGIs + synthetic LEI/OpenDataId).
// ---------------------------------------------------------------------------

const PETR4_COMPOSITE: &str = "BBG000BF4R45";
const PETR4_SHARE_CLASS: &str = "BBG001S7GRB2";
const TAEE11_COMPOSITE: &str = "BBG000PC6GY6";
const AAPL_US_COMPOSITE: &str = "BBG000B9XRY4";
const AAPL_US_EXCHANGE: &str = "BBG000B9XSK7";
const AAPL_SHARE_CLASS: &str = "BBG001S5N8V8";
const SYNTHETIC_LEI: &str = "99990000000000000378";
const SYNTHETIC_OPENDATA_ID: &str = "synthetic-od-0001";

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

async fn seed_entity_master(store: &StateStore) -> (Figi, Figi) {
    let t0 = ts("2026-01-01T00:00:00Z");
    let src = ProviderId::new("openfigi").unwrap();
    let petr4_figi = Figi::parse(PETR4_COMPOSITE).unwrap();
    let petr4_exch_figi = figi(100);
    let petr4_sc = Figi::parse(PETR4_SHARE_CLASS).unwrap();
    let petr4_lei = Lei::parse(SYNTHETIC_LEI).unwrap();
    let petr4_od = OpenDataId::parse(SYNTHETIC_OPENDATA_ID).unwrap();
    let bvmf = ExchangeMic::parse("BVMF").unwrap();
    let bz = FigiExchCode::parse("BZ").unwrap();

    let aapl_us = Figi::parse(AAPL_US_COMPOSITE).unwrap();
    let aapl_us_exch = Figi::parse(AAPL_US_EXCHANGE).unwrap();
    let aapl_gr = figi(201);
    let aapl_sc = Figi::parse(AAPL_SHARE_CLASS).unwrap();
    let aapl_isin = Isin::parse("US0378331005").unwrap();
    let xnas = ExchangeMic::parse("XNAS").unwrap();
    let xetr = ExchangeMic::parse("XETR").unwrap();
    let us_code = FigiExchCode::parse("US").unwrap();
    let gr_code = FigiExchCode::parse("GR").unwrap();

    let pend_figi = figi(202);

    let mut ops = Vec::new();

    // 1. PETR4 composite + exchange-level alias + BVMF/BZ aliases + synthetic LEI & OpenDataId.
    ops.push(RosettaWriteOp::PutInstrumentVersion {
        at: t0,
        record: InstrumentRecord {
            family: FigiFamily::from_openfigi(
                petr4_exch_figi.clone(),
                Some(petr4_figi.clone()),
                Some(petr4_sc),
            ),
            name: Some("PETROBRAS - PETROLEO BRAS-PR".into()),
            security_type: Some("Preference".into()),
            security_type2: Some("Preference".into()),
            isin: None,
            cusip: None,
            sedol: None,
            exchange: Some(bvmf.clone()),
            currency: None,
            asset_class: Some(AssetClass::Eq),
            issuer_lei: Some(petr4_lei),
            issuer_open_data_id: Some(petr4_od),
            state: ResolutionState::DeterministicVerified,
            source: src.clone(),
            known_at: t0,
            superseded_known_at: None,
        },
    });
    for (ns, sym, evidence) in [
        (
            AliasNamespace::ExchangeTicker(bvmf.clone()),
            "PETR4",
            ResolutionEvidence::TickerExchangeUnique,
        ),
        (
            AliasNamespace::FigiExchCode(bz),
            "PETR4",
            ResolutionEvidence::TickerExchangeUnique,
        ),
        (
            AliasNamespace::FigiAlias,
            petr4_exch_figi.as_str(),
            ResolutionEvidence::ExactIdentifier {
                id_type: IdentifierKind::Figi,
            },
        ),
    ] {
        let lineage = AliasLineage::compute(&ns, sym, &petr4_figi, t0);
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage,
            namespace: ns,
            symbol: sym.to_owned(),
            canonical_figi: petr4_figi.clone(),
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: evidence.clone(),
            confidence: None,
            source: src.clone(),
        }));
    }

    // 2. AAPL multi-composite ISIN US0378331005 (US + GR) + exchange-level FIGI alias.
    ops.push(RosettaWriteOp::PutInstrumentVersion {
        at: t0,
        record: InstrumentRecord {
            family: FigiFamily::from_openfigi(
                aapl_us_exch.clone(),
                Some(aapl_us.clone()),
                Some(aapl_sc.clone()),
            ),
            name: Some("APPLE INC".into()),
            security_type: Some("Common Stock".into()),
            security_type2: Some("Common Stock".into()),
            isin: Some(aapl_isin.clone()),
            cusip: None,
            sedol: None,
            exchange: Some(xnas.clone()),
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
    ops.push(RosettaWriteOp::PutInstrumentVersion {
        at: t0,
        record: InstrumentRecord {
            family: FigiFamily::from_openfigi(figi(203), Some(aapl_gr.clone()), Some(aapl_sc)),
            name: Some("APPLE INC".into()),
            security_type: Some("Common Stock".into()),
            security_type2: Some("Common Stock".into()),
            isin: Some(aapl_isin),
            cusip: None,
            sedol: None,
            exchange: Some(xetr),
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
    for (ns, sym, target) in [
        (
            AliasNamespace::Isin(us_code.clone()),
            "US0378331005",
            &aapl_us,
        ),
        (
            AliasNamespace::Isin(gr_code.clone()),
            "US0378331005",
            &aapl_gr,
        ),
        (AliasNamespace::ExchangeTicker(xnas), "AAPL", &aapl_us),
        (AliasNamespace::FigiExchCode(us_code), "AAPL", &aapl_us),
        (AliasNamespace::FigiAlias, aapl_us_exch.as_str(), &aapl_us),
    ] {
        let lineage = AliasLineage::compute(&ns, sym, target, t0);
        ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
            lineage,
            namespace: ns,
            symbol: sym.to_owned(),
            canonical_figi: target.clone(),
            valid_from: t0,
            valid_to: None,
            known_at: t0,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: if sym == "AAPL" {
                ResolutionEvidence::TickerExchangeUnique
            } else {
                ResolutionEvidence::ExactIdentifier {
                    id_type: IdentifierKind::Isin,
                }
            },
            confidence: None,
            source: src.clone(),
        }));
    }

    // 3. Pending-only alias (never produces a DTO).
    ops.push(RosettaWriteOp::PutInstrumentVersion {
        at: t0,
        record: InstrumentRecord {
            family: FigiFamily::canonical_only(pend_figi.clone()),
            name: Some("PENDING CORP".into()),
            security_type: None,
            security_type2: None,
            isin: None,
            cusip: None,
            sedol: None,
            exchange: Some(bvmf.clone()),
            currency: None,
            asset_class: None,
            issuer_lei: None,
            issuer_open_data_id: None,
            state: ResolutionState::Pending,
            source: src.clone(),
            known_at: t0,
            superseded_known_at: None,
        },
    });
    let pend_ns = AliasNamespace::ExchangeTicker(bvmf);
    let pend_lineage = AliasLineage::compute(&pend_ns, "PEND1", &pend_figi, t0);
    ops.push(RosettaWriteOp::OpenAlias(TickerAlias {
        lineage: pend_lineage,
        namespace: pend_ns,
        symbol: "PEND1".to_owned(),
        canonical_figi: pend_figi,
        valid_from: t0,
        valid_to: None,
        known_at: t0,
        superseded_known_at: None,
        state: ResolutionState::Pending,
        evidence: ResolutionEvidence::AmbiguousCandidates { n: 2 },
        confidence: Some(0.5),
        source: src,
    }));

    store.apply(RosettaWriteBatch(ops)).await.unwrap();
    (petr4_exch_figi, aapl_gr)
}

// ---------------------------------------------------------------------------
// Test doubles: counting custom EntityResolver & fake IdentityResolutionPort.
// ---------------------------------------------------------------------------

struct CountingResolver {
    trusted: bool,
    target_figi: Figi,
    calls: AtomicUsize,
}

impl EntityResolver for CountingResolver {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(Some(if self.trusted {
            VendorTickerMapping::deterministic(
                provider.clone(),
                vendor_symbol,
                self.target_figi.clone(),
            )
        } else {
            VendorTickerMapping::fuzzy_candidate(
                provider.clone(),
                vendor_symbol,
                self.target_figi.clone(),
                0.95,
            )
        }))
    }

    fn instrument(&self, _: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}

struct DelayedFakePort {
    delay: Duration,
    calls: AtomicUsize,
}

impl IdentityResolutionPort for DelayedFakePort {
    fn resolve<'a>(
        &'a self,
        lookup: &'a IdentityLookup,
    ) -> Pin<Box<dyn Future<Output = IdentityResolution> + Send + 'a>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            if lookup.symbol == "TAEE11" {
                let resolved = ResolvedIdentity::new(
                    FigiFamily::canonical_only(Figi::parse(TAEE11_COMPOSITE).unwrap()),
                    "TAEE11".to_owned(),
                    Some(ExchangeMic::parse("BVMF").unwrap()),
                    Some(AssetClass::Eq),
                    None,
                    None,
                    ResolutionEvidence::TickerExchangeUnique,
                    ts("2026-01-01T00:00:00Z"),
                )
                .unwrap();
                IdentityResolution::Resolved(resolved)
            } else {
                IdentityResolution::NotFound
            }
        })
    }
}

struct StalledPort;

impl IdentityResolutionPort for StalledPort {
    fn resolve<'a>(
        &'a self,
        _lookup: &'a IdentityLookup,
    ) -> Pin<Box<dyn Future<Output = IdentityResolution> + Send + 'a>> {
        Box::pin(std::future::pending())
    }
}

// ---------------------------------------------------------------------------
// Integration tests (§7 Desktop and IPC)
// ---------------------------------------------------------------------------

#[test]
fn seeded_petr4_b3_isin_pending_and_unknown_follow_spec_rules() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let (_petr4_exch, aapl_gr) =
        tauri::async_runtime::block_on(seed_entity_master(&state.storage().unwrap().state));
    let h = Harness::new(state);

    // PETR4 B3 -> deterministic_verified with canonical FIGI, LEI and synthetic OpenDataId.
    let petr4 = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(
        petr4,
        json!({
            "figi": PETR4_COMPOSITE,
            "symbolDisplay": "PETR4 BVMF",
            "exchange": "BVMF",
            "assetClass": "EQ",
            "resolution": "deterministic_verified",
            "lei": SYNTHETIC_LEI,
            "openDataId": SYNTHETIC_OPENDATA_ID
        })
    );

    // US0378331005 with no exchange -> Ambiguous -> null.
    let ambig = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "US0378331005", "exchange": null, "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(ambig, serde_json::Value::Null);

    // US0378331005 scoped to XNAS -> US composite.
    let us = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "US0378331005", "exchange": "XNAS", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(us["figi"], AAPL_US_COMPOSITE);
    assert_eq!(us["resolution"], "deterministic_verified");

    // US0378331005 scoped to XETR -> GR composite.
    let gr = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "US0378331005", "exchange": "XETR", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(gr["figi"], aapl_gr.as_str());
    assert_eq!(gr["resolution"], "deterministic_verified");

    // Pending-only alias -> null.
    let pending = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PEND1", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(pending, serde_json::Value::Null);

    // Unknown with no port -> null.
    let unknown = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "ZZZZ9", "exchange": null, "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(unknown, serde_json::Value::Null);
}

#[test]
fn unknown_valid_figi_returns_canonical_input_with_null_asset_class() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let f = figi(77);

    let out = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": f.as_str(), "exchange": "XSYN", "assetClass": "EQ" } }),
        )
        .unwrap();
    assert_eq!(
        out,
        json!({
            "figi": f.as_str(),
            "symbolDisplay": f.as_str(),
            "exchange": "XSYN",
            "assetClass": null,
            "resolution": "canonical_input",
            "lei": null,
            "openDataId": null
        })
    );
}

#[test]
fn known_exchange_level_figi_canonicalizes_on_very_first_call() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let (petr4_exch, _) =
        tauri::async_runtime::block_on(seed_entity_master(&state.storage().unwrap().state));
    // Fresh IdentityState: `loaded` is unset until the very first resolve_identity call.
    let h = Harness::new(state);

    let out = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": petr4_exch.as_str(), "exchange": null, "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(out["figi"], PETR4_COMPOSITE);
    assert_eq!(out["resolution"], "deterministic_verified");
    assert_eq!(out["lei"], SYNTHETIC_LEI);
    assert_eq!(out["openDataId"], SYNTHETIC_OPENDATA_ID);
}

#[test]
fn injected_entity_resolver_step_3b_honours_a15_rules() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();

    // 1. Default AppState puts identity's own index in entity_resolver (`is_index == true`).
    let default_state = AppState::default();
    let default_slot = default_state.entity_resolver.as_ref().unwrap();
    assert!(default_state.identity.is_index(default_slot));

    // 2. Trusted injected resolver: called on local NotFound, NOT on local Resolved or Ambiguous.
    let trusted_resolver = Arc::new(CountingResolver {
        trusted: true,
        target_figi: figi(30),
        calls: AtomicUsize::new(0),
    });
    let mut state = state_with_storage(dir.path());
    tauri::async_runtime::block_on(seed_entity_master(&state.storage().unwrap().state));
    let gen_before =
        tauri::async_runtime::block_on(state.storage().unwrap().state.rosetta_generation())
            .unwrap();
    state.entity_resolver =
        Some(Arc::clone(&trusted_resolver) as Arc<dyn EntityResolver + Send + Sync>);
    assert!(!state
        .identity
        .is_index(state.entity_resolver.as_ref().unwrap()));

    let h = Harness::new(state);

    // Step 3 returns Resolved -> step 3b MUST NOT be called.
    let local_hit = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(local_hit["figi"], PETR4_COMPOSITE);
    assert_eq!(trusted_resolver.calls.load(Ordering::SeqCst), 0);

    // Step 3 returns Ambiguous -> step 3b MUST NOT be called.
    let local_ambig = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "US0378331005", "exchange": null, "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(local_ambig, serde_json::Value::Null);
    assert_eq!(trusted_resolver.calls.load(Ordering::SeqCst), 0);

    // Step 3 returns NotFound -> step 3b returns trusted mapping with null assetClass/lei/openDataId.
    let injected_hit = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "SYNTH1", "exchange": "XSYN", "assetClass": "EQ" } }),
        )
        .unwrap();
    assert_eq!(
        injected_hit,
        json!({
            "figi": figi(30).as_str(),
            "symbolDisplay": "SYNTH1",
            "exchange": "XSYN",
            "assetClass": null,
            "resolution": "deterministic_verified",
            "lei": null,
            "openDataId": null
        })
    );
    assert_eq!(trusted_resolver.calls.load(Ordering::SeqCst), 1);

    // Step 3b writes nothing: second call for SYNTH1 hits the injected resolver again (not inserted into index)
    // and StateStore generation is unchanged.
    let _ = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "SYNTH1", "exchange": "XSYN", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(trusted_resolver.calls.load(Ordering::SeqCst), 2);
    let gen_after =
        tauri::async_runtime::block_on(h.state().storage().unwrap().state.rosetta_generation())
            .unwrap();
    assert_eq!(gen_before, gen_after);

    // 3. Fuzzy injected resolver -> null.
    let fuzzy_resolver = Arc::new(CountingResolver {
        trusted: false,
        target_figi: figi(30),
        calls: AtomicUsize::new(0),
    });
    let fuzzy_state = AppState {
        entity_resolver: Some(Arc::clone(&fuzzy_resolver) as Arc<dyn EntityResolver + Send + Sync>),
        ..Default::default()
    };
    let hf = Harness::new(fuzzy_state);
    let fuzzy_out = hf
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "SYNTH2", "exchange": null, "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(fuzzy_out, serde_json::Value::Null);
    assert_eq!(fuzzy_resolver.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn storage_not_ready_and_snapshot_storage_error_retry_on_next_call() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();
    let handles = open_storage(dir.path());
    tauri::async_runtime::block_on(seed_entity_master(&handles.state));

    // Part A: Storage OnceCell not yet initialized on call 1 -> no error surfaced, retries on call 2.
    let h = Harness::new(AppState::default());
    let first = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(first, serde_json::Value::Null);

    assert!(h.state().storage.set(handles.clone()).is_ok());

    let second = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(second["figi"], PETR4_COMPOSITE);
    assert_eq!(second["resolution"], "deterministic_verified");

    // Part B: Snapshot returns StorageError on call 1 -> no error surfaced, retries & succeeds on call 2.
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_cl = Arc::clone(&attempts);
    let real_store = handles.state.clone();
    let state_b = AppState::default();
    assert!(state_b.storage.set(handles).is_ok());
    state_b
        .identity
        .set_snapshot_hook(Arc::new(move || {
            let n = attempts_cl.fetch_add(1, Ordering::SeqCst);
            let store = real_store.clone();
            Box::pin(async move {
                if n == 0 {
                    Err(StorageError::InvalidData(
                        "injected transient snapshot failure",
                    ))
                } else {
                    store.snapshot().await
                }
            })
        }))
        .unwrap();
    let hb = Harness::new(state_b);

    let b1 = hb
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(b1, serde_json::Value::Null);
    assert_eq!(attempts.load(Ordering::SeqCst), 1);

    let b2 = hb
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(b2["figi"], PETR4_COMPOSITE);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);

    // Call 3 uses loaded index without invoking the snapshot hook again.
    let b3 = hb
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(b3["figi"], PETR4_COMPOSITE);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

#[test]
fn remote_port_resolves_after_100ms_caches_in_index_and_rejects_second_attach() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let port = Arc::new(DelayedFakePort {
        delay: Duration::from_millis(100),
        calls: AtomicUsize::new(0),
    });

    attach_identity_port(&state, Arc::clone(&port) as Arc<dyn IdentityResolutionPort>).unwrap();
    let second_attach =
        attach_identity_port(&state, Arc::clone(&port) as Arc<dyn IdentityResolutionPort>);
    assert!(matches!(
        second_attach,
        Err(IpcError::InvalidArgument { .. })
    ));

    let h = Harness::new(state);

    // Call 1 hits remote port (100 ms) and inserts into in-memory index.
    let r1 = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "TAEE11", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(r1["figi"], TAEE11_COMPOSITE);
    assert_eq!(r1["resolution"], "deterministic_verified");
    assert_eq!(port.calls.load(Ordering::SeqCst), 1);

    // Call 2 resolves locally from the in-memory overlay (no second port call).
    let r2 = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "TAEE11", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(r2["figi"], TAEE11_COMPOSITE);
    assert_eq!(port.calls.load(Ordering::SeqCst), 1);

    // Negative LRU caches remote NotFound.
    let m1 = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "NOPE99", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(m1, serde_json::Value::Null);
    assert_eq!(port.calls.load(Ordering::SeqCst), 2);

    let m2 = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "NOPE99", "exchange": "B3", "assetClass": null } }),
        )
        .unwrap();
    assert_eq!(m2, serde_json::Value::Null);
    assert_eq!(port.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn stalled_remote_port_returns_none_at_2500ms() {
    ensure_trace_capture();
    let state = AppState::default();
    attach_identity_port(&state, Arc::new(StalledPort)).unwrap();

    let start = tokio::time::Instant::now();
    let res = resolve(
        &state,
        &IdentityQueryDto {
            symbol: "STALL1".to_owned(),
            exchange: Some("B3".to_owned()),
            asset_class: None,
        },
    )
    .await
    .unwrap();
    let elapsed = start.elapsed();

    assert_eq!(res, None);
    assert!(
        elapsed >= IDENTITY_REMOTE_TIMEOUT,
        "timed out too early: {elapsed:?}"
    );
    assert!(
        elapsed <= IDENTITY_REMOTE_TIMEOUT + Duration::from_millis(1),
        "exceeded 2500 ms + 1 tick: {elapsed:?}"
    );
}

#[test]
fn resolve_identity_performs_zero_state_store_writes_and_zero_layout_changes() {
    ensure_trace_capture();
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let (petr4_exch, _) =
        tauri::async_runtime::block_on(seed_entity_master(&state.storage().unwrap().state));

    // Also seed workspace layout and watchlist to prove zero user-state mutation.
    let wl_id = tauri::async_runtime::block_on(async {
        let store = &state.storage().unwrap().state;
        store
            .put_workspace_layout("main", LayoutProfile::Widescreen, r#"{"panels":["P1"]}"#)
            .await
            .unwrap();
        let wl = store.create_watchlist("core").await.unwrap();
        store
            .add_watchlist_item(
                wl,
                WatchlistItem::Figi(Figi::parse(PETR4_COMPOSITE).unwrap()),
            )
            .await
            .unwrap();
        wl
    });

    attach_identity_port(
        &state,
        Arc::new(DelayedFakePort {
            delay: Duration::from_millis(1),
            calls: AtomicUsize::new(0),
        }),
    )
    .unwrap();

    let h = Harness::new(state);
    let sqlite_path = dir.path().join("state.sqlite3");
    let wal_path = dir.path().join("state.sqlite3-wal");

    let snap_before = tauri::async_runtime::block_on(async {
        let store = h.state().storage().unwrap().state.clone();
        (
            store.rosetta_generation().await.unwrap(),
            store.snapshot().await.unwrap(),
            store
                .workspace_layout("main", LayoutProfile::Widescreen)
                .await
                .unwrap(),
            store.watchlist_items(wl_id).await.unwrap(),
            std::fs::read(&sqlite_path).unwrap(),
            std::fs::read(&wal_path).ok(),
        )
    });

    // 100 mixed resolve_identity calls: local hits, exchange-level FIGI, multi-composite ISIN,
    // unknown FIGI, pending alias, remote hit, remote miss, negative LRU hit, and invalid inputs.
    let queries = [
        json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } }),
        json!({ "query": { "symbol": petr4_exch.as_str(), "exchange": null, "assetClass": null } }),
        json!({ "query": { "symbol": "US0378331005", "exchange": null, "assetClass": null } }),
        json!({ "query": { "symbol": "US0378331005", "exchange": "XNAS", "assetClass": null } }),
        json!({ "query": { "symbol": "TAEE11", "exchange": "B3", "assetClass": null } }),
        json!({ "query": { "symbol": "PEND1", "exchange": "B3", "assetClass": null } }),
        json!({ "query": { "symbol": "MISS99", "exchange": "B3", "assetClass": null } }),
        json!({ "query": { "symbol": figi(88).as_str(), "exchange": "XSYN", "assetClass": "EQ" } }),
        json!({ "query": { "symbol": "AAPL", "exchange": "US", "assetClass": null } }),
        json!({ "query": { "symbol": "", "exchange": null, "assetClass": null } }),
    ];
    for i in 0..100 {
        let _ = h.invoke_json("resolve_identity", queries[i % queries.len()].clone());
    }

    let snap_after = tauri::async_runtime::block_on(async {
        let store = h.state().storage().unwrap().state.clone();
        (
            store.rosetta_generation().await.unwrap(),
            store.snapshot().await.unwrap(),
            store
                .workspace_layout("main", LayoutProfile::Widescreen)
                .await
                .unwrap(),
            store.watchlist_items(wl_id).await.unwrap(),
            std::fs::read(&sqlite_path).unwrap(),
            std::fs::read(&wal_path).ok(),
        )
    });

    assert_eq!(snap_before.0, snap_after.0, "generation changed");
    assert_eq!(snap_before.1, snap_after.1, "RosettaSnapshot changed");
    assert_eq!(snap_before.2, snap_after.2, "workspace layout changed");
    assert_eq!(snap_before.3, snap_after.3, "watchlist changed");
    assert_eq!(snap_before.4, snap_after.4, "state.sqlite3 bytes changed");
    assert_eq!(
        snap_before.5, snap_after.5,
        "state.sqlite3-wal bytes changed"
    );
    assert!(tauri::async_runtime::block_on(h.state().vault.read()).is_none());
    assert_eq!(h.state().broker.stats(), Default::default());
}

#[test]
fn s5_tracing_capture_never_leaks_symbols_identifiers_names_or_keys() {
    let capture = ensure_trace_capture();

    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    tauri::async_runtime::block_on(seed_entity_master(&state.storage().unwrap().state));
    attach_identity_port(
        &state,
        Arc::new(DelayedFakePort {
            delay: Duration::from_millis(1),
            calls: AtomicUsize::new(0),
        }),
    )
    .unwrap();
    let h = Harness::new(state);

    // Drive every desktop path: local hit, remote hit, ambiguous ISIN, unknown FIGI,
    // negative cache, invalid error, CNPJ/LEI/synthetic screening name/sentinel key.
    let inputs = [
        ("PETR4", Some("B3")),
        ("TAEE11", Some("B3")),
        ("AAPL", Some("US")),
        ("US0378331005", None),
        ("US0378331005", Some("XNAS")),
        ("33000167000101", None),
        ("HWUPKR0MPOU8FGXBT394", None),
        ("Fictitious Ironwood", None),
        ("TEST-KEY-DO-NOT-LOG", None),
        ("TEST-KEY-DO-NOT-LOG", None), // second call exercises negative LRU
        ("", None),                    // error path
    ];
    for (sym, exch) in inputs {
        let _ = h.invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": sym, "exchange": exch, "assetClass": null } }),
        );
    }
    let _ = h.invoke_json(
        "parse_and_resolve_command",
        json!({ "rawInput": "PETR4 B3 DES" }),
    );
    let _ = h.invoke_json(
        "parse_and_resolve_command",
        json!({ "rawInput": "TEST-KEY-DO-NOT-LOG DES" }),
    );

    // Also exercise timeout path with a stalled port on a separate paused runtime.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    rt.block_on(async {
        let stalled_state = AppState::default();
        attach_identity_port(&stalled_state, Arc::new(StalledPort)).unwrap();
        let _ = resolve(
            &stalled_state,
            &IdentityQueryDto {
                symbol: "TEST-KEY-DO-NOT-LOG".to_owned(),
                exchange: None,
                asset_class: None,
            },
        )
        .await;
    });

    let log = capture.0.lock().unwrap().clone();
    assert!(!log.is_empty(), "tracing capture must be non-empty");
    assert!(
        log.contains("identity resolved"),
        "expected resolution events in capture:\n{log}"
    );
    assert!(
        log.contains("identity remote port timed out"),
        "expected timeout event in capture:\n{log}"
    );

    let lower = log.to_ascii_lowercase();
    for forbidden in [
        "petr4",
        "taee11",
        "aapl",
        "us0378331005",
        "33000167000101",
        "hwupkr0mpou8fgxbt394",
        "99990000000000000378",
        "synthetic-od-0001",
        "fictitious",
        "test-key-do-not-log",
    ] {
        assert!(
            !lower.contains(forbidden),
            "S5 leak: {forbidden:?} found in desktop tracing capture:\n{log}"
        );
    }
}

// ---------------------------------------------------------------------------
// Release-mode performance gates (§5 P8, P9)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "release-mode performance gate P8 (SPEC-0025 §5)"]
fn perf_p8_resolve_identity_local_hit_under_1ms() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    tauri::async_runtime::block_on(seed_entity_master(&state.storage().unwrap().state));
    let h = Harness::new(state);

    let req = json!({ "query": { "symbol": "PETR4", "exchange": "B3", "assetClass": null } });

    // Warm up (initial snapshot load + first lookups).
    for _ in 0..10 {
        let out = h.invoke_json("resolve_identity", req.clone()).unwrap();
        assert_eq!(out["figi"], PETR4_COMPOSITE);
    }

    const SAMPLES: usize = 1_000;
    let mut durations = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let t0 = std::time::Instant::now();
        let out = h.invoke_json("resolve_identity", req.clone()).unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(out["figi"], PETR4_COMPOSITE);
        durations.push(elapsed);
    }
    durations.sort_unstable();
    let p95 = durations[(SAMPLES * 95) / 100];
    let p50 = durations[SAMPLES / 2];
    println!(
        "P8 desktop resolve_identity local hit: p50 = {:.1} us, p95 = {:.1} us (budget < 1000 us)",
        p50.as_secs_f64() * 1e6,
        p95.as_secs_f64() * 1e6
    );
    assert!(
        p95 < Duration::from_millis(1),
        "P8 exceeded 1 ms budget: p95 = {p95:?}"
    );
}

#[tokio::test(start_paused = true)]
#[ignore = "release-mode performance gate P9 (SPEC-0025 §5)"]
async fn perf_p9_stalled_port_returns_none_within_2500ms() {
    let state = AppState::default();
    attach_identity_port(&state, Arc::new(StalledPort)).unwrap();

    let start = tokio::time::Instant::now();
    let res = resolve(
        &state,
        &IdentityQueryDto {
            symbol: "STALLP9".to_owned(),
            exchange: Some("B3".to_owned()),
            asset_class: None,
        },
    )
    .await
    .unwrap();
    let elapsed = start.elapsed();

    println!(
        "P9 desktop resolve_identity stalled port: virtual elapsed = {} ms (budget <= 2500 ms + 1 tick)",
        elapsed.as_millis()
    );
    assert_eq!(res, None);
    assert!(
        elapsed <= IDENTITY_REMOTE_TIMEOUT + Duration::from_millis(1),
        "P9 exceeded 2500 ms + 1 tick budget: {elapsed:?}"
    );
}
