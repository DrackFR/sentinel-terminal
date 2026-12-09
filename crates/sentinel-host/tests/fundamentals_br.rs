//! Vertical slice 2, PR4: `provider.trigger_sync` for the `fundamentals` dataset of a B3
//! listing over CVM Dados Abertos (offline: an in-memory CVM double serving synthetic
//! archives of fictitious issuers). Every test that constructs a `ParquetWriter` (through
//! the host) lives under `tests/` (W1 rule 4).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "cvm_fixtures/mod.rs"]
mod cvm_fixtures;

use std::sync::Arc;

use arrow_array::{Array, BooleanArray, Float64Array, StringArray, TimestampNanosecondArray};
use common::*;
use cvm_fixtures::*;
use jiff::SignedDuration;
use sentinel_core::fundamentals::{build_statement, Freq, IssuerId, Statement};
use sentinel_core::shp1::HostEvent;
use sentinel_core::Figi;
use sentinel_host::clock::HostClock;
use sentinel_host::config::HostConfig;
use sentinel_storage::AnalyticalStore;
use serde_json::{json, Value};

const FIGI_ZZBB: &str = FIGI_OTHER;

fn config() -> HostConfig {
    HostConfig {
        fundamentals_br_dfp_years: 2,
        fundamentals_br_itr_years: 2,
        ..HostConfig::default()
    }
}

async fn boot(cvm: &Arc<CvmDouble>) -> TestHost {
    let mut setup = Setup::new(NOW).transport(cvm.clone());
    setup.config = config();
    setup.identity = Arc::new(
        FixtureIdentity::default()
            .with("PETR4", "B3", FIGI_PETR4)
            .with("ZZBB3", "B3", FIGI_ZZBB),
    );
    *cvm.clock.lock().unwrap() = Some(setup.clock.clone());
    let t = setup.boot().await;
    *cvm.facts_root.lock().unwrap() = Some(t.handle.parquet_root());
    t
}

fn req(figi: &str, ticker: &str, force: bool) -> Value {
    json!({"dataset": "fundamentals", "figi": figi, "ticker": ticker,
        "exchange": "B3", "start": null, "end": null, "force": force})
}

async fn run(t: &TestHost, body: Value) -> HostEvent {
    let mut events = t.handle.events();
    let resp = t.sync(body).await.unwrap();
    assert_eq!(state(&resp), "accepted");
    wait_job(&mut events, &job_id(&resp)).await
}

fn data_ready(event: HostEvent) -> (u64, Vec<String>) {
    match event {
        HostEvent::DataReady {
            row_count,
            partition_paths,
            dataset,
            provider_id,
            ..
        } => {
            assert_eq!(
                (dataset.as_str(), provider_id.as_str()),
                ("fundamentals", "cvm_dados_abertos")
            );
            (row_count, partition_paths)
        }
        other => panic!("expected DataReady, got {other:?}"),
    }
}

fn issuer() -> IssuerId {
    IssuerId::parse("cnpj", CNPJ_ALFA).unwrap()
}

fn text(b: &arrow_array::RecordBatch, name: &str) -> StringArray {
    b.column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap()
        .clone()
}

fn time(b: &arrow_array::RecordBatch, name: &str) -> TimestampNanosecondArray {
    b.column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap()
        .clone()
}

fn ns(s: &str) -> i64 {
    i64::try_from(ts(s).as_nanosecond()).unwrap()
}

/// One stored fact row.
#[derive(Debug, Clone)]
struct Stored {
    filing_key: String,
    vintage: String,
    concept: String,
    statement: String,
    consolidation: String,
    fact_source: String,
    unit: String,
    period_start: Option<i32>,
    value: f64,
    known_at: i64,
    basis: String,
    captured_at: i64,
}

async fn facts_batch(t: &TestHost, as_of: &str, latest: bool) -> arrow_array::RecordBatch {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    store
        .query_fundamental_facts_arrow(&issuer(), &[], ts(as_of), latest)
        .await
        .unwrap()
        .record_batch()
        .clone()
}

async fn stored_facts(t: &TestHost, as_of: &str) -> Vec<Stored> {
    let b = facts_batch(t, as_of, false).await;
    let (key, vintage, concept, statement) = (
        text(&b, "filing_key"),
        text(&b, "vintage_id"),
        text(&b, "concept"),
        text(&b, "statement"),
    );
    let (consolidation, source, unit, basis) = (
        text(&b, "consolidation"),
        text(&b, "fact_source"),
        text(&b, "unit"),
        text(&b, "known_at_basis"),
    );
    let (known, captured) = (time(&b, "known_at"), time(&b, "captured_at"));
    let start = b
        .column_by_name("period_start")
        .unwrap()
        .as_any()
        .downcast_ref::<arrow_array::Date32Array>()
        .unwrap()
        .clone();
    let value = b
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .clone();
    (0..b.num_rows())
        .map(|i| Stored {
            filing_key: key.value(i).to_owned(),
            vintage: vintage.value(i).to_owned(),
            concept: concept.value(i).to_owned(),
            statement: statement.value(i).to_owned(),
            consolidation: consolidation.value(i).to_owned(),
            fact_source: source.value(i).to_owned(),
            unit: unit.value(i).to_owned(),
            period_start: (!start.is_null(i)).then(|| start.value(i)),
            value: value.value(i),
            known_at: known.value(i),
            basis: basis.value(i).to_owned(),
            captured_at: captured.value(i),
        })
        .collect()
}

fn file_bytes(t: &TestHost) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    t.parquet_files()
        .into_iter()
        .map(|p| {
            let bytes = std::fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect()
}

/// `(period_label, value, derived, formula)` of one line of a statement table.
fn cells(
    out: &arrow_array::RecordBatch,
    line: &str,
) -> Vec<(String, Option<f64>, bool, Option<String>)> {
    let (ids, labels, formulas) = (
        text(out, "line_id"),
        text(out, "period_label"),
        text(out, "formula"),
    );
    let values = out
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .clone();
    let derived = out
        .column_by_name("derived")
        .unwrap()
        .as_any()
        .downcast_ref::<BooleanArray>()
        .unwrap()
        .clone();
    (0..out.num_rows())
        .filter(|&i| ids.value(i) == line)
        .map(|i| {
            (
                labels.value(i).to_owned(),
                (!values.is_null(i)).then(|| values.value(i)),
                derived.value(i),
                (!formulas.is_null(i)).then(|| formulas.value(i).to_owned()),
            )
        })
        .collect()
}

/// The stored link's share class (`None` when no link).
async fn stored_share_class(t: &TestHost, as_of: &str) -> Option<String> {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let figi = Figi::parse(FIGI_PETR4).unwrap();
    let link = store
        .query_issuer_link_arrow(&figi, ts(as_of))
        .await
        .unwrap();
    let b = link.record_batch();
    (b.num_rows() == 1).then(|| text(b, "share_class").value(0).to_owned())
}

// --------------------------------------------------------------------- tests

/// Brief PR4 test "FCA ticker → CNPJ uniqueness and share class through the host path":
/// PETR4 links to the one synthetic issuer with class PN, MIC BVMF and its CVM code; the
/// link and profile are known from the FCA capture, never before.
#[tokio::test]
async fn b3_link_is_unique_with_share_class_and_profile() {
    let cvm = cvm_double();
    let t = boot(&cvm).await;
    let (rows, paths) = data_ready(run(&t, req(FIGI_PETR4, "PETR4", false)).await);
    assert!(rows > 2);
    assert!(paths.iter().any(|p| p.starts_with("issuer_links/")));
    assert!(paths.iter().any(|p| p.starts_with("company_profiles/")));
    assert_eq!(
        paths
            .iter()
            .filter(|p| p.starts_with("fundamentals_facts/"))
            .count(),
        4,
        "one facts file per archive: {paths:?}"
    );

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let figi = Figi::parse(FIGI_PETR4).unwrap();
    let link = store
        .query_issuer_link_arrow(&figi, ts("2100-01-01T00:00:00Z"))
        .await
        .unwrap();
    let b = link.record_batch();
    assert_eq!(b.num_rows(), 1);
    assert_eq!(text(b, "issuer_scheme").value(0), "cnpj");
    assert_eq!(text(b, "issuer_id").value(0), CNPJ_ALFA);
    assert_eq!(text(b, "share_class").value(0), "PN");
    assert_eq!(text(b, "mic").value(0), "BVMF");
    assert_eq!(text(b, "source").value(0), "cvm_dados_abertos");
    assert!(text(b, "cvm_code").value(0).ends_with("99901"));
    // The FCA body completed one simulated minute after NOW: known from then on.
    let fca_captured = ns("2026-05-20T15:01:00Z");
    assert_eq!(time(b, "known_at").value(0), fca_captured);
    assert_eq!(text(b, "known_at_basis").value(0), "capture_time");
    let before = store
        .query_issuer_link_arrow(&figi, ts("2026-05-20T15:00:59Z"))
        .await
        .unwrap();
    assert_eq!(before.record_batch().num_rows(), 0);

    let profile = store
        .query_company_profile_arrow(&issuer(), ts("2100-01-01T00:00:00Z"))
        .await
        .unwrap();
    let p = profile.record_batch();
    assert_eq!(p.num_rows(), 1);
    assert_eq!(text(p, "name").value(0), NAME_ALFA);
    assert_eq!(text(p, "sector").value(0), "Petróleo e Gás");
    assert!(text(p, "address")
        .value(0)
        .starts_with("Av. Sintética, 100"));
    // Rule (a): the FCA was received 2026-04-17, the capture is later and wins.
    assert_eq!(time(p, "known_at").value(0), fca_captured);
    assert_eq!(text(p, "known_at_basis").value(0), "capture_time");

    // Only the FCA and the four statement archives were requested, in order.
    assert_eq!(
        cvm.paths(),
        [FCA_2026, DFP_2024, DFP_2025, ITR_2025, ITR_2026]
    );
}

/// Brief PR4 test "FCA ticker → CNPJ uniqueness" (refusal): a code two issuers list on
/// B3 fails `IDENTITY_MISMATCH`; nothing but the FCA is fetched and nothing is written;
/// the failure cooldown refuses a retry.
#[tokio::test]
async fn a_code_listed_by_two_issuers_fails_identity_mismatch_and_fetches_nothing_else() {
    let cvm = cvm_double();
    let t = boot(&cvm).await;
    match run(&t, req(FIGI_ZZBB, "ZZBB3", false)).await {
        HostEvent::JobFailed {
            code,
            dataset,
            provider_id,
            ..
        } => {
            assert_eq!(
                (code.as_str(), dataset.as_str(), provider_id.as_deref()),
                (
                    "IDENTITY_MISMATCH",
                    "fundamentals",
                    Some("cvm_dados_abertos")
                )
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(cvm.paths(), [FCA_2026]);
    assert!(t.parquet_files().is_empty());
    assert_eq!(
        t.sync(req(FIGI_ZZBB, "ZZBB3", false))
            .await
            .unwrap_err()
            .code,
        "IDENTITY_MISMATCH"
    );
}

/// D1, the `Y-1` fallback: with no FCA of `Y` published the link comes from `Y-1`; but
/// when the issuer already filed an FCA in `Y` that no longer lists the code, the older
/// archive is not used and nothing is written.
#[tokio::test]
async fn the_previous_fca_is_used_only_when_the_issuer_has_no_newer_filing() {
    let cvm = cvm_double();
    cvm.remove(FCA_2026);
    cvm.set(
        FCA_2025,
        fca_zip(
            2025,
            &[alfa("2025-04-10", vec![(ON, "PETR3"), (PN, "PETR4")])],
        ),
    );
    let t = boot(&cvm).await;
    data_ready(run(&t, req(FIGI_PETR4, "PETR4", false)).await);
    assert_eq!(&cvm.paths()[..2], [FCA_2026, FCA_2025]);
    assert_eq!(
        stored_share_class(&t, "2100-01-01T00:00:00Z")
            .await
            .as_deref(),
        Some("PN")
    );

    // ALFA's 2026 FCA dropped PETR4: its latest filing no longer lists the code.
    let cvm = cvm_double();
    cvm.set(
        FCA_2026,
        fca_zip(2026, &[alfa("2026-04-17", vec![(ON, "PETR3")])]),
    );
    cvm.set(
        FCA_2025,
        fca_zip(
            2025,
            &[alfa("2025-04-10", vec![(ON, "PETR3"), (PN, "PETR4")])],
        ),
    );
    let t = boot(&cvm).await;
    match run(&t, req(FIGI_PETR4, "PETR4", false)).await {
        HostEvent::JobFailed { code, .. } => assert_eq!(code, "IDENTITY_MISMATCH"),
        other => panic!("{other:?}"),
    }
    assert_eq!(cvm.paths(), [FCA_2026, FCA_2025]);
    assert!(t.parquet_files().is_empty());
}

/// Brief PR4 test "rule (a): every stored `known_at >= captured_at`": each archive's
/// rows carry the instant read after its body (the double moves the clock while a body
/// downloads), no fact is visible before Sentinel captured it, and a filing received
/// "today" is known only from its connector instant (the next São Paulo midnight).
#[tokio::test]
async fn rule_a_every_stored_known_at_is_at_least_its_capture() {
    let cvm = cvm_double();
    let t = boot(&cvm).await;
    data_ready(run(&t, req(FIGI_PETR4, "PETR4", false)).await);
    let facts = stored_facts(&t, "2100-01-01T00:00:00Z").await;
    assert!(!facts.is_empty());
    for f in &facts {
        assert!(f.known_at >= f.captured_at, "{f:?}");
        assert!(f.unit.starts_with("BRL"), "{f:?}");
    }
    // Bodies end at 15:01 (FCA), 15:02 (DFP 2024), 15:03, 15:04, 15:05 (ITR 2026).
    let captured = |key: &str| {
        let f = facts.iter().find(|f| f.filing_key == key).unwrap();
        (f.captured_at, f.known_at, f.basis.clone())
    };
    let dfp24 = ns("2026-05-20T15:02:00Z");
    assert_eq!(
        captured("dfp:2024-12-31:v1"),
        (dfp24, dfp24, "capture_time".to_owned())
    );
    let itr25 = ns("2026-05-20T15:04:00Z");
    assert_eq!(captured("itr:2025-06-30:v1").0, itr25);
    // ITR 2026 Q1 received 2026-05-20: known from 2026-05-21 00:00 São Paulo (03:00Z).
    assert_eq!(
        captured("itr:2026-03-31:v1"),
        (
            ns("2026-05-20T15:05:00Z"),
            ns("2026-05-21T03:00:00Z"),
            "source_precision_unspecified".to_owned()
        )
    );
    // Nothing is known before its capture, even though the filings are older.
    assert!(stored_facts(&t, "2026-05-20T15:01:59Z").await.is_empty());

    // Kept statements only (no DRA); both consolidations and both fact sources.
    assert!(facts.iter().all(|f| f.concept != "4.01"));
    assert!(facts.iter().any(|f| f.consolidation == "ind"));
    assert!(facts.iter().any(|f| f.fact_source == "comparative"));
    assert!(facts
        .iter()
        .any(|f| f.statement == "BPA" && f.period_start.is_none()));
    assert!(facts.iter().any(|f| f.statement == "DFC_MI"));
    // Currency in units (MIL × 1,000); EPS in R$ per share as published.
    let revenue_fy24 = facts
        .iter()
        .find(|f| {
            f.filing_key == "dfp:2024-12-31:v1"
                && f.concept == "3.01"
                && f.consolidation == "con"
                && f.fact_source == "own_filing"
        })
        .unwrap();
    assert_eq!(
        (revenue_fy24.value, revenue_fy24.unit.as_str()),
        (1_000_000.0, "BRL")
    );
    let eps_pn = facts
        .iter()
        .find(|f| f.filing_key == "dfp:2024-12-31:v1" && f.concept == "3.99.01.02")
        .unwrap();
    assert_eq!((eps_pn.value, eps_pn.unit.as_str()), (2.5, "BRL/shares"));
}

/// Brief PR4 tests "an unchanged archive writes nothing" and "a silent revision gets
/// the suffix": the BR freshness cooldown (24 h) answers `fresh` after 7 h; a forced
/// re-sync of identical archives writes nothing; CVM then edits ITR Q2 2025 without
/// bumping `VERSAO`, and only that publication is appended, under `{id}+{12hex}`, known
/// from the new capture, while an earlier `as_of` still sees the original.
#[tokio::test]
async fn unchanged_archives_write_nothing_and_a_silent_revision_gets_the_suffix() {
    let cvm = cvm_double();
    let t = boot(&cvm).await;
    data_ready(run(&t, req(FIGI_PETR4, "PETR4", false)).await);
    let files = file_bytes(&t);

    t.clock.advance(SignedDuration::from_hours(7));
    let resp = t.sync(req(FIGI_PETR4, "PETR4", false)).await.unwrap();
    assert_eq!(
        state(&resp),
        "fresh",
        "BR cooldown is 24 h, not EDGAR's 6 h"
    );

    let (rows, paths) = data_ready(run(&t, req(FIGI_PETR4, "PETR4", true)).await);
    assert_eq!((rows, paths.len()), (0, 0));
    assert_eq!(file_bytes(&t), files, "nothing written or rewritten");

    let first_view = HostClock::now(&t.clock);
    cvm.set(ITR_2025, itr_2025(305.0));
    t.clock.advance(SignedDuration::from_mins(2));
    let (rows, paths) = data_ready(run(&t, req(FIGI_PETR4, "PETR4", true)).await);
    // The Q2 filing: 2 own rows (3M, 6M) and 2 comparatives; Q3's YTD changed too.
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert_eq!(rows, 8);
    let after = file_bytes(&t);
    assert_eq!(after.len(), files.len() + 1);
    for (path, bytes) in &files {
        let now = after.iter().find(|(p, _)| p == path).expect("file kept");
        assert_eq!(&now.1, bytes, "file rewritten: {}", path.display());
    }
    let facts = stored_facts(&t, "2100-01-01T00:00:00Z").await;
    let revised: Vec<&Stored> = facts
        .iter()
        .filter(|f| f.filing_key == "itr:2025-06-30:v1" && f.vintage != "2025-06-30.v1")
        .collect();
    assert_eq!(revised.len(), 4);
    let vintage = &revised[0].vintage;
    let suffix = vintage
        .strip_prefix("2025-06-30.v1+")
        .expect("suffixed vintage");
    assert_eq!(suffix.len(), 12);
    assert!(suffix.bytes().all(|b| b.is_ascii_hexdigit()));
    for f in &revised {
        assert!(f.known_at >= f.captured_at);
        assert!(
            f.basis == "capture_time" || f.basis == "capture_floor",
            "{f:?}"
        );
    }
    let q2 = |facts: &[Stored]| {
        facts
            .iter()
            .filter(|f| {
                f.filing_key == "itr:2025-06-30:v1"
                    && f.fact_source == "own_filing"
                    && f.period_start
                        == Some(sentinel_core::fundamentals::arrow::epoch_days(d(
                            2025, 4, 1,
                        )))
            })
            .max_by_key(|f| f.known_at)
            .map(|f| f.value)
    };
    assert_eq!(q2(&facts), Some(305_000.0));
    let earlier = stored_facts(&t, &first_view.to_string()).await;
    assert_eq!(
        q2(&earlier),
        Some(300_000.0),
        "the earlier answer is unchanged"
    );
}

/// Brief PR4 tests "a Q4 derived cell is labelled `4T24`" and "EPS class PN": the
/// stored facts, with the share class of the stored link, give a quarterly income
/// statement whose Q4 2024 is FY2024 − 9M 2024 (the 9M from ITR 2025's comparative),
/// and annual EPS from the PN account, not ON.
#[tokio::test]
async fn statements_label_q4_4t24_and_take_eps_of_class_pn() {
    let cvm = cvm_double();
    let t = boot(&cvm).await;
    data_ready(run(&t, req(FIGI_PETR4, "PETR4", false)).await);
    let as_of = ts("2100-01-01T00:00:00Z");
    let class = stored_share_class(&t, "2100-01-01T00:00:00Z").await;
    assert_eq!(class.as_deref(), Some("PN"));
    let facts = facts_batch(&t, "2100-01-01T00:00:00Z", true).await;

    let quarterly = build_statement(
        &issuer(),
        &facts,
        Statement::Income,
        Freq::Quarterly,
        8,
        class.as_deref(),
        as_of,
    )
    .unwrap();
    let revenue = cells(&quarterly, "revenue");
    let labels: Vec<&str> = revenue.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(
        labels,
        ["2T24", "3T24", "4T24", "1T25", "2T25", "3T25", "4T25", "1T26"]
    );
    let q4 = revenue.iter().find(|c| c.0 == "4T24").unwrap();
    assert_eq!(q4.1, Some(300_000.0));
    assert!(q4.2, "4T24 is derived");
    assert!(q4.3.as_deref().is_some_and(|f| f.contains('−')), "{q4:?}");
    let q4_25 = revenue.iter().find(|c| c.0 == "4T25").unwrap();
    assert_eq!((q4_25.1, q4_25.2), (Some(310_000.0), true));

    let annual = build_statement(
        &issuer(),
        &facts,
        Statement::Income,
        Freq::Annual,
        5,
        class.as_deref(),
        as_of,
    )
    .unwrap();
    let eps: Vec<(String, Option<f64>)> = cells(&annual, "eps_basic")
        .into_iter()
        .map(|c| (c.0, c.1))
        .collect();
    assert!(eps.contains(&("2024".to_owned(), Some(2.5))), "{eps:?}");
    assert!(eps.contains(&("2025".to_owned(), Some(3.0))), "{eps:?}");
    let on = build_statement(
        &issuer(),
        &facts,
        Statement::Income,
        Freq::Annual,
        5,
        Some("ON"),
        as_of,
    )
    .unwrap();
    assert!(cells(&on, "eps_basic").contains(&("2024".to_owned(), Some(2.4), false, None)));
    let revenue_fy: Vec<(String, Option<f64>)> = cells(&annual, "revenue")
        .into_iter()
        .map(|c| (c.0, c.1))
        .collect();
    assert!(revenue_fy.contains(&("2024".to_owned(), Some(1_000_000.0))));
    assert!(revenue_fy.contains(&("2025".to_owned(), Some(1_200_000.0))));
}

/// B3 requests need no credential (CVM is keyless) and a locked vault does not block
/// them; EDGAR's `MISSING_CREDENTIAL` applies to US listings only.
#[tokio::test]
async fn b3_fundamentals_need_no_credential() {
    let cvm = cvm_double();
    let t = boot(&cvm).await;
    data_ready(run(&t, req(FIGI_PETR4, "PETR4", false)).await);
    let mut ranged = req(FIGI_PETR4, "PETR4", false);
    ranged["start"] = json!("2024-01-02");
    assert_eq!(t.sync(ranged).await.unwrap_err().code, "INVALID_ARGUMENT");
}
