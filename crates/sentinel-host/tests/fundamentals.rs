//! Vertical slice 2, PR2: `provider.trigger_sync` for the `fundamentals` dataset over SEC
//! EDGAR (offline: an in-memory SEC double, synthetic filers only). Every test that
//! constructs a `ParquetWriter` (through the host) lives under `tests/` (W1 rule 4).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use arrow_array::{Array, Float64Array, StringArray, TimestampNanosecondArray};
use common::*;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::fundamentals::IssuerId;
use sentinel_core::shp1::{BinarySecretReq, ClientRole, HostEvent};
use sentinel_core::SecCik;
use sentinel_host::clock::FakeClock;
use sentinel_providers::http::{GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use sentinel_storage::AnalyticalStore;
use serde_json::{json, Value};

const NOW: &str = "2026-03-04T12:00:00Z";
/// Synthetic, syntactically valid SEC contact (never a real person).
const CONTACT: &str = "SentinelTest fixtures-ops@sentinel-terminal.dev";
const CANARY_CONTACT: &str = "CanaryApp canary-contact-77@sentinel-terminal.dev";
const CIK: &str = "1234567";
const FIGI_SYNF: &str = FIGI_OTHER;

const ACC_10Q: &str = "0001234567-24-000090";
const ACC_10K: &str = "0001234567-24-000120";
const ACC_10KA: &str = "0001234567-25-000020";
/// Accepted 2026-03-04 08:00 New York (13:00Z): after `NOW`, before the facts body ends.
const ACC_LATE: &str = "0001234567-26-000030";

// --------------------------------------------------------------------- SEC double

type Fut<'a> = Pin<Box<dyn Future<Output = Result<RawResponse, ProviderError>> + Send + 'a>>;

/// Serves SEC documents by URL suffix and records every request (URL and User-Agent).
/// `on_facts` moves the host clock while the CompanyFacts body is "downloading".
#[derive(Default)]
struct SecDouble {
    docs: Mutex<HashMap<&'static str, Vec<u8>>>,
    seen: Mutex<Vec<(String, Option<String>)>>,
    on_facts: Mutex<Option<(FakeClock, Timestamp)>>,
}

const TICKERS_PATH: &str = "/files/company_tickers_exchange.json";
const SUBS_PATH: &str = "/submissions/CIK0001234567.json";
const FACTS_PATH: &str = "/api/xbrl/companyfacts/CIK0001234567.json";

impl SecDouble {
    fn set(&self, path: &'static str, body: &Value) {
        self.docs
            .lock()
            .unwrap()
            .insert(path, serde_json::to_vec(body).unwrap());
    }

    fn urls(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(u, _)| u.clone())
            .collect()
    }
}

impl HttpTransport for SecDouble {
    fn execute<'a>(&'a self, req: &'a GatewayRequest) -> Fut<'a> {
        Box::pin(async move {
            let url = req.url.as_str().to_owned();
            self.seen
                .lock()
                .unwrap()
                .push((url.clone(), req.user_agent().map(str::to_owned)));
            let docs = self.docs.lock().unwrap();
            let Some((path, body)) = docs.iter().find(|(p, _)| url.ends_with(**p)) else {
                return Ok(RawResponse {
                    status: 404,
                    retry_after: None,
                    body: Vec::new(),
                });
            };
            if *path == FACTS_PATH {
                if let Some((clock, at)) = self.on_facts.lock().unwrap().as_ref() {
                    clock.set(*at);
                }
            }
            Ok(RawResponse::ok(body.clone()))
        })
    }
}

// --------------------------------------------------------------------- fixtures

fn tickers() -> Value {
    json!({"fields": ["cik", "name", "ticker", "exchange"], "data": [
        [1_234_567, "Synthetic Filer Corp", "SYNF", "Nasdaq"],
        [7_654_321, "Other Synthetic Inc", "DUPE", "NYSE"],
        [7_654_322, "Another Synthetic Inc", "DUPE", "Nasdaq"]
    ]})
}

/// `(accession, filingDate, acceptanceDateTime NY wall, form)`.
const FILINGS: [(&str, &str, &str, &str); 4] = [
    (ACC_LATE, "2026-03-04", "2026-03-04T08:00:00.000Z", "8-K"),
    (ACC_10KA, "2025-01-15", "2025-01-15T17:00:00.000Z", "10-K/A"),
    (ACC_10K, "2024-11-01", "2024-11-01T06:01:36.000Z", "10-K"),
    (ACC_10Q, "2024-08-01", "2024-08-01T16:31:02.000Z", "10-Q"),
];

fn submissions(tickers: &[&str]) -> Value {
    let col = |i: usize| -> Vec<&str> {
        FILINGS
            .iter()
            .map(|f| match i {
                0 => f.0,
                1 => f.1,
                2 => f.2,
                _ => f.3,
            })
            .collect()
    };
    json!({
        "cik": CIK,
        "name": "Synthetic Filer Corp",
        "tickers": tickers,
        "exchanges": ["Nasdaq"],
        "sic": "3571",
        "sicDescription": "Electronic Computers",
        "fiscalYearEnd": "0928",
        "website": "",
        "addresses": {"business": {"street1": "1 SYNTHETIC WAY", "street2": null,
            "city": "TESTVILLE", "stateOrCountry": "CA", "zipCode": "90000"}},
        "filings": {"recent": {
            "accessionNumber": col(0),
            "filingDate": col(1),
            "reportDate": col(1),
            "acceptanceDateTime": col(2),
            "form": col(3),
            "primaryDocument": ["a.htm", "b.htm", "c.htm", "d.htm"]
        }, "files": []}
    })
}

fn fact(start: Option<&str>, end: &str, val: f64, accn: &str, form: &str, filed: &str) -> Value {
    let mut f = json!({"end": end, "val": val, "accn": accn, "fy": 2024, "fp": "FY",
        "form": form, "filed": filed});
    if let Some(s) = start {
        f["start"] = json!(s);
    }
    f
}

/// CompanyFacts: a 10-Q, a 10-K (with a comparative year), optionally a 10-K/A that
/// restates FY2024 revenue, a late 8-K fact, and an `srt` fact that is never persisted.
fn company_facts(with_amendment: bool, with_late: bool) -> Value {
    let mut revenue = vec![
        fact(
            Some("2023-10-01"),
            "2024-06-29",
            290.0e9,
            ACC_10Q,
            "10-Q",
            "2024-08-01",
        ),
        fact(
            Some("2022-10-02"),
            "2023-09-30",
            383.0e9,
            ACC_10K,
            "10-K",
            "2024-11-01",
        ),
        fact(
            Some("2023-10-01"),
            "2024-09-28",
            391.0e9,
            ACC_10K,
            "10-K",
            "2024-11-01",
        ),
    ];
    if with_amendment {
        revenue.push(fact(
            Some("2023-10-01"),
            "2024-09-28",
            391.5e9,
            ACC_10KA,
            "10-K/A",
            "2025-01-15",
        ));
    }
    if with_late {
        revenue.push(fact(
            Some("2025-09-28"),
            "2025-12-27",
            124.0e9,
            ACC_LATE,
            "8-K",
            "2026-03-04",
        ));
    }
    json!({
        "cik": 1_234_567,
        "entityName": "Synthetic Filer Corp",
        "facts": {
            "dei": {"EntityCommonStockSharesOutstanding": {"units": {"shares": [
                fact(None, "2024-10-18", 15.1e9, ACC_10K, "10-K", "2024-11-01")
            ]}}},
            "us-gaap": {"Revenues": {"units": {"USD": revenue}}},
            "srt": {"SyntheticSegmentRevenue": {"units": {"USD": [
                fact(Some("2023-10-01"), "2024-09-28", 1.0, ACC_10K, "10-K", "2024-11-01")
            ]}}}
        }
    })
}

fn fundamentals_req(figi: &str, ticker: &str, exchange: &str, force: bool) -> Value {
    json!({"dataset": "fundamentals", "figi": figi, "ticker": ticker,
        "exchange": exchange, "start": null, "end": null, "force": force})
}

fn sec_double(with_amendment: bool, with_late: bool) -> Arc<SecDouble> {
    let sec = Arc::new(SecDouble::default());
    sec.set(TICKERS_PATH, &tickers());
    sec.set(SUBS_PATH, &submissions(&["SYNF"]));
    sec.set(FACTS_PATH, &company_facts(with_amendment, with_late));
    sec
}

async fn boot(sec: &Arc<SecDouble>) -> TestHost {
    boot_setup(sec).boot().await
}

fn boot_setup(sec: &Arc<SecDouble>) -> Setup {
    let mut setup = Setup::new(NOW).transport(sec.clone());
    setup.identity = Arc::new(
        FixtureIdentity::default()
            .with("SYNF", "US", FIGI_SYNF)
            .with("DUPE", "US", FIGI_PETR4)
            .with("ZZZZ", "US", FIGI_PETR4)
            .with("PETR4", "B3", FIGI_PETR4),
    );
    setup
}

async fn put_contact(t: &TestHost, contact: &str) {
    let payload = secret_payload(&BinarySecretReq::PutSecret {
        provider_id: "sec_edgar",
        key_name: "user_agent",
        secret: contact.as_bytes(),
    });
    t.handle
        .call_secret(ClientRole::Desktop, &payload)
        .await
        .unwrap();
}

async fn ready(sec: &Arc<SecDouble>) -> TestHost {
    let t = boot(sec).await;
    t.unlock().await;
    put_contact(&t, CONTACT).await;
    t
}

async fn run(t: &TestHost, req: Value) -> HostEvent {
    let mut events = t.handle.events();
    let resp = t.sync(req).await.unwrap();
    assert_eq!(state(&resp), "accepted");
    wait_job(&mut events, &job_id(&resp)).await
}

fn issuer() -> IssuerId {
    IssuerId::SecCik(SecCik::parse(CIK).unwrap())
}

/// Every stored fact row: `(vintage_id, concept, value, known_at, captured_at)`.
async fn stored_facts(t: &TestHost, as_of: &str) -> Vec<(String, String, f64, i64, i64)> {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let batch = store
        .query_fundamental_facts_arrow(&issuer(), &[], ts(as_of), false)
        .await
        .unwrap();
    let b = batch.record_batch();
    let text = |n: &str| {
        b.column_by_name(n)
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .clone()
    };
    let time = |n: &str| {
        b.column_by_name(n)
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap()
            .clone()
    };
    let (vintage, concept, known, captured) = (
        text("vintage_id"),
        text("concept"),
        time("known_at"),
        time("captured_at"),
    );
    let value = b
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .clone();
    (0..b.num_rows())
        .map(|i| {
            (
                vintage.value(i).to_owned(),
                concept.value(i).to_owned(),
                value.value(i),
                known.value(i),
                captured.value(i),
            )
        })
        .collect()
}

fn ns(s: &str) -> i64 {
    i64::try_from(ts(s).as_nanosecond()).unwrap()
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
                ("fundamentals", "sec_edgar")
            );
            (row_count, partition_paths)
        }
        other => panic!("expected DataReady, got {other:?}"),
    }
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

// --------------------------------------------------------------------- tests

/// Brief PR2 test "missing contact → MISSING_CREDENTIAL" (and a template contact, and a
/// locked vault): synchronous refusals with zero SEC requests.
#[tokio::test]
async fn missing_or_invalid_sec_contact_is_refused_before_any_request() {
    let sec = sec_double(false, false);
    let t = boot(&sec).await;
    let req = fundamentals_req(FIGI_SYNF, "SYNF", "US", false);
    assert_eq!(t.sync(req.clone()).await.unwrap_err().code, "VAULT_LOCKED");
    t.unlock().await;
    assert_eq!(
        t.sync(req.clone()).await.unwrap_err().code,
        "MISSING_CREDENTIAL"
    );
    // An API key under the wrong name is not a contact.
    t.put_key("sec_edgar", CANARY).await;
    assert_eq!(
        t.sync(req.clone()).await.unwrap_err().code,
        "MISSING_CREDENTIAL"
    );
    assert!(sec.urls().is_empty());
    assert!(t.parquet_files().is_empty());
}

/// A template or otherwise invalid contact is refused at `vault.put_secret` with the
/// connector's own reason (never the input), and nothing is stored.
#[tokio::test]
async fn invalid_sec_contact_is_refused_when_saved_with_the_exact_reason() {
    let sec = sec_double(false, false);
    let t = boot(&sec).await;
    t.unlock().await;
    for (bad, reason) in [
        (
            "Sample Company Name AdminContact@<sample company domain>.com",
            "contains a template placeholder",
        ),
        (
            "SentinelTest someone@example.com",
            "contact email is a placeholder",
        ),
        ("SentinelTest", "must include a contact email"),
        (
            "fixtures-ops@sentinel-terminal.dev",
            "must include an application name",
        ),
    ] {
        let payload = secret_payload(&BinarySecretReq::PutSecret {
            provider_id: "sec_edgar",
            key_name: "user_agent",
            secret: bad.as_bytes(),
        });
        let err = t
            .handle
            .call_secret(ClientRole::Desktop, &payload)
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_CREDENTIAL", "{bad}");
        assert_eq!(err.message, reason, "{bad}");
    }
    // Nothing was stored: the sync still sees no contact at all.
    let req = fundamentals_req(FIGI_SYNF, "SYNF", "US", false);
    assert_eq!(t.sync(req).await.unwrap_err().code, "MISSING_CREDENTIAL");
    // A valid contact is accepted.
    put_contact(&t, CONTACT).await;
}

/// A contact stored before save-time validation existed (written straight into the vault)
/// is refused at sync time with `INVALID_CREDENTIAL` and the reason, never the input.
#[tokio::test]
async fn stored_invalid_sec_contact_is_refused_at_sync_with_the_reason() {
    use sentinel_core::ProviderId;
    use sentinel_storage::{SecretString, StateStore, Vault};

    let dir = tempfile::tempdir().unwrap();
    {
        let state = StateStore::open(&storage(dir.path())).await.unwrap();
        let vault = Vault::open(&state, SecretString::new("CANARY-VAULT-PASS-99"))
            .await
            .unwrap();
        vault
            .put_secret(
                &ProviderId::new("sec_edgar").unwrap(),
                "user_agent",
                SecretString::new("LegacyApp legacy-owner@example.com"),
            )
            .await
            .unwrap();
    }
    let sec = sec_double(false, false);
    let t = boot_setup(&sec).boot_in(dir).await;
    t.unlock().await;
    let req = fundamentals_req(FIGI_SYNF, "SYNF", "US", false);
    let err = t.sync(req).await.unwrap_err();
    assert_eq!(err.code, "INVALID_CREDENTIAL");
    assert_eq!(err.message, "contact email is a placeholder");
    assert!(!err.message.contains("Legacy") && !err.message.contains("example"));
    assert_eq!(
        t.handle.health().get("sec_edgar").copied(),
        Some(sentinel_core::shp1::ProviderHealthState::MissingCredential)
    );
    assert!(sec.urls().is_empty());
}

/// Brief PR2 test "dataset validation matrix" (host side): a date range is refused, an
/// exchange with no fundamentals source has no route (B3 routes to CVM since PR4).
#[tokio::test]
async fn fundamentals_requests_are_validated_and_routed() {
    let sec = sec_double(false, false);
    let t = ready(&sec).await;
    let mut ranged = fundamentals_req(FIGI_SYNF, "SYNF", "US", false);
    ranged["start"] = json!("2024-01-02");
    assert_eq!(t.sync(ranged).await.unwrap_err().code, "INVALID_ARGUMENT");
    let unrouted = fundamentals_req(FIGI_PETR4, "PETR4", "XLON", false);
    assert_eq!(t.sync(unrouted).await.unwrap_err().code, "NO_ROUTE");
    let mut other = fundamentals_req(FIGI_SYNF, "SYNF", "US", false);
    other["dataset"] = json!("fundamentals_v2");
    assert_eq!(t.sync(other).await.unwrap_err().code, "INVALID_ARGUMENT");
    assert!(sec.urls().is_empty());
}

/// Brief PR2 test "0 or 2 CIKs → IDENTITY_MISMATCH, nothing fetched": only SEC's ticker
/// file is read, nothing is written, and the failure cooldown refuses a retry.
#[tokio::test]
async fn zero_or_two_ciks_fail_identity_mismatch_and_fetch_nothing_else() {
    for ticker in ["DUPE", "ZZZZ"] {
        let sec = sec_double(false, false);
        let t = ready(&sec).await;
        let req = fundamentals_req(FIGI_PETR4, ticker, "US", false);
        match run(&t, req.clone()).await {
            HostEvent::JobFailed { code, dataset, .. } => {
                assert_eq!(
                    (code.as_str(), dataset.as_str()),
                    ("IDENTITY_MISMATCH", "fundamentals")
                );
            }
            other => panic!("{ticker}: {other:?}"),
        }
        let urls = sec.urls();
        assert_eq!(urls.len(), 1, "{ticker}: {urls:?}");
        assert!(urls[0].ends_with(TICKERS_PATH));
        assert!(t.parquet_files().is_empty(), "{ticker}");
        assert_eq!(t.sync(req).await.unwrap_err().code, "IDENTITY_MISMATCH");
    }
}

/// D1: the one CIK's Submissions `tickers` must confirm the link, else nothing more is
/// fetched (no CompanyFacts) and nothing is written.
#[tokio::test]
async fn submissions_tickers_must_confirm_the_link() {
    let sec = sec_double(false, false);
    sec.set(SUBS_PATH, &submissions(&["SYNX"]));
    let t = ready(&sec).await;
    match run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", false)).await {
        HostEvent::JobFailed { code, .. } => assert_eq!(code, "IDENTITY_MISMATCH"),
        other => panic!("{other:?}"),
    }
    let urls = sec.urls();
    assert_eq!(urls.len(), 2);
    assert!(urls.iter().all(|u| !u.ends_with(FACTS_PATH)));
    assert!(t.parquet_files().is_empty());
}

/// Brief PR2 tests "`captured_at` read after the body" and "every row `known_at <=
/// captured_at`": a filing accepted while the CompanyFacts body downloads is kept (it
/// would be dropped with a `captured_at` read before the body), every row is stamped
/// with the post-body instant, and no row is known after it.
#[tokio::test]
async fn first_sync_writes_link_profile_and_facts_with_d3_stamps() {
    let sec = sec_double(false, true);
    let t = ready(&sec).await;
    let body_done = ts("2026-03-04T14:00:00Z");
    *sec.on_facts.lock().unwrap() = Some((t.clock.clone(), body_done));
    let (rows, paths) = data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", false)).await);
    // 1 link + 1 profile + 5 facts (3 revenue + 1 late revenue + 1 dei; srt never).
    assert_eq!(rows, 7);
    assert_eq!(paths.len(), 3);
    assert!(paths.iter().any(|p| p.starts_with("issuer_links/")));
    assert!(paths.iter().any(|p| p.starts_with("company_profiles/")));
    assert!(paths.iter().any(|p| p.starts_with("fundamentals_facts/")));
    // Fair access: three requests, each with the stored contact as User-Agent.
    let seen = sec.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|(_, ua)| ua.as_deref() == Some(CONTACT)));

    let facts = stored_facts(&t, "2100-01-01T00:00:00Z").await;
    assert_eq!(facts.len(), 5);
    assert!(facts.iter().all(|f| f.1 != "SyntheticSegmentRevenue"));
    for (vintage, _, _, known, captured) in &facts {
        assert_eq!(*captured, ns("2026-03-04T14:00:00Z"), "{vintage}");
        assert!(known <= captured, "{vintage}: known_at after captured_at");
    }
    let late = facts
        .iter()
        .find(|f| f.0 == ACC_LATE)
        .expect("late filing kept");
    assert_eq!(late.3, ns("2026-03-04T13:00:00Z"));
    let tenk = facts.iter().find(|f| f.0 == ACC_10K).unwrap();
    assert_eq!(
        tenk.3,
        ns("2024-11-01T10:01:36Z"),
        "acceptance-based known_at"
    );

    // The link and the profile are readable at their capture instant.
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let figi = sentinel_core::Figi::parse(FIGI_SYNF).unwrap();
    let link = store.query_issuer_link_arrow(&figi, ts(NOW)).await.unwrap();
    assert_eq!(link.record_batch().num_rows(), 1);
    let profile = store
        .query_company_profile_arrow(&issuer(), ts(NOW))
        .await
        .unwrap();
    let p = profile.record_batch();
    assert_eq!(p.num_rows(), 1);
    let address = p
        .column_by_name("address")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap()
        .value(0)
        .to_owned();
    assert_eq!(address, "1 SYNTHETIC WAY, TESTVILLE, CA 90000");
    let before = store
        .query_issuer_link_arrow(&figi, ts("2026-03-04T11:59:59Z"))
        .await
        .unwrap();
    assert_eq!(
        before.record_batch().num_rows(),
        0,
        "link known from its capture"
    );
}

/// Brief PR2 test "a second sync on the same payload writes 0 rows": the freshness
/// cooldown answers `fresh`, and a forced re-sync classifies every publication as
/// unchanged (SPEC-0029 §4.3.3 case 2) and writes nothing.
#[tokio::test]
async fn a_second_sync_on_the_same_payload_writes_zero_rows() {
    let sec = sec_double(false, false);
    let t = ready(&sec).await;
    let (first, _) = data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", false)).await);
    assert_eq!(first, 6);
    let files = file_bytes(&t);
    let resp = t
        .sync(fundamentals_req(FIGI_SYNF, "SYNF", "US", false))
        .await
        .unwrap();
    assert_eq!(state(&resp), "fresh");
    t.clock.advance(SignedDuration::from_mins(2));
    let (rows, paths) = data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", true)).await);
    assert_eq!((rows, paths.len()), (0, 0));
    assert_eq!(file_bytes(&t), files, "nothing written or rewritten");
}

/// Brief PR2 test "a 10-K/A adds rows": only the amendment's facts are appended, earlier
/// files are untouched, and an `as_of` before the amendment still sees the original.
#[tokio::test]
async fn a_10ka_adds_rows_and_never_rewrites() {
    let sec = sec_double(false, false);
    let t = ready(&sec).await;
    data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", false)).await);
    let files = file_bytes(&t);
    sec.set(FACTS_PATH, &company_facts(true, false));
    t.clock.advance(SignedDuration::from_mins(2));
    let (rows, paths) = data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", true)).await);
    assert_eq!(rows, 1, "the amendment's one fact");
    assert_eq!(paths.len(), 1);
    let after = file_bytes(&t);
    assert_eq!(after.len(), files.len() + 1);
    for (path, bytes) in &files {
        let now = after.iter().find(|(p, _)| p == path).expect("file kept");
        assert_eq!(&now.1, bytes, "file rewritten: {}", path.display());
    }
    let restated = |facts: &[(String, String, f64, i64, i64)]| {
        facts
            .iter()
            .filter(|f| f.1 == "Revenues")
            .max_by_key(|f| f.3)
            .map(|f| f.2)
    };
    assert_eq!(
        restated(&stored_facts(&t, "2100-01-01T00:00:00Z").await),
        Some(391.5e9)
    );
    assert_eq!(
        restated(&stored_facts(&t, "2025-01-15T21:59:59Z").await),
        Some(391.0e9)
    );
    let amendment = stored_facts(&t, "2100-01-01T00:00:00Z")
        .await
        .into_iter()
        .find(|f| f.0 == ACC_10KA)
        .unwrap();
    assert_eq!(amendment.3, ns("2025-01-15T22:00:00Z"));
}

/// Rule S5: the SEC contact never appears in a reply, an event or a stored file.
#[tokio::test]
async fn the_sec_contact_never_leaves_the_vault_except_as_the_user_agent() {
    let sec = sec_double(false, false);
    let t = boot(&sec).await;
    t.unlock().await;
    put_contact(&t, CANARY_CONTACT).await;
    let mut events = t.handle.events();
    let resp = t
        .sync(fundamentals_req(FIGI_SYNF, "SYNF", "US", false))
        .await
        .unwrap();
    assert!(!resp.to_string().contains("canary"));
    let event = wait_job(&mut events, &job_id(&resp)).await;
    assert!(!format!("{event:?}").to_lowercase().contains("canary"));
    let err = t
        .sync(fundamentals_req(FIGI_SYNF, "ZZZZ", "US", false))
        .await
        .unwrap_err();
    assert!(!format!("{err:?}").to_lowercase().contains("canary"));
    for (path, bytes) in file_bytes(&t) {
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        assert!(!text.contains("canary"), "{}", path.display());
    }
    let seen = sec.seen.lock().unwrap().clone();
    assert!(seen
        .iter()
        .all(|(_, ua)| ua.as_deref() == Some(CANARY_CONTACT)));
}

/// FA (`fa.statements`) end to end: the host syncs EDGAR facts into the store, the same
/// read the desktop performs (`latest_per_key` at `as_of`) feeds `build_statement`, and
/// the annual income statement is "as restated" yet never shows a publication that was
/// not yet public at `as_of` (D3: no look-ahead).
#[tokio::test]
async fn cmd_fa_statements_come_from_synced_facts_as_restated_without_look_ahead() {
    use sentinel_core::fundamentals::{build_statement, Freq, Statement};

    let sec = sec_double(false, false);
    let t = ready(&sec).await;
    data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", false)).await);
    sec.set(FACTS_PATH, &company_facts(true, false));
    t.clock.advance(SignedDuration::from_mins(2));
    data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", true)).await);

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    // The annual revenue cells `(period_label, value)` of the statement at `as_of`.
    let annual_revenue = |as_of: &str| {
        let store = &store;
        let as_of = ts(as_of);
        async move {
            let facts = store
                .query_fundamental_facts_arrow(&issuer(), &[], as_of, true)
                .await
                .unwrap();
            let out = build_statement(
                &issuer(),
                facts.record_batch(),
                Statement::Income,
                Freq::Annual,
                5,
                None,
                as_of,
            );
            out.map(|out| {
                let text = |n: &str| {
                    out.column_by_name(n)
                        .unwrap()
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .unwrap()
                        .clone()
                };
                let (ids, labels) = (text("line_id"), text("period_label"));
                let values = out
                    .column_by_name("value")
                    .unwrap()
                    .as_any()
                    .downcast_ref::<Float64Array>()
                    .unwrap()
                    .clone();
                (0..out.num_rows())
                    .filter(|&i| ids.value(i) == "revenue" && !values.is_null(i))
                    .map(|i| (labels.value(i).to_owned(), values.value(i)))
                    .collect::<Vec<_>>()
            })
        }
    };

    // After the 10-K/A (known 2025-01-15 22:00Z) FY2024 is restated; FY2023 is the
    // 10-K's comparative.
    let restated = annual_revenue("2100-01-01T00:00:00Z").await.unwrap();
    assert_eq!(
        restated,
        vec![
            ("FY2023".to_owned(), 383.0e9),
            ("FY2024".to_owned(), 391.5e9)
        ]
    );
    // One second before the amendment became public the original 10-K still stands.
    let original = annual_revenue("2025-01-15T21:59:59Z").await.unwrap();
    assert_eq!(
        original,
        vec![
            ("FY2023".to_owned(), 383.0e9),
            ("FY2024".to_owned(), 391.0e9)
        ]
    );
    // Before the 10-K itself (known 2024-11-01 10:01:36Z) there is no annual column.
    let before_10k = annual_revenue("2024-11-01T10:01:35Z").await.unwrap();
    assert!(before_10k.is_empty(), "{before_10k:?}");
}

// ------------------------------------------------- batch H: CF, RA and KPI kernels

/// `company_facts` with an amendment plus the income, cash-flow and balance lines the
/// CF/RA/KPI kernels read (synthetic values; FY2023 and FY2024 from the 10-K).
fn rich_facts() -> Value {
    let mut body = company_facts(true, false);
    let year =
        |start: &str, end: &str, v: f64| fact(Some(start), end, v, ACC_10K, "10-K", "2024-11-01");
    let fy23 = ("2022-10-02", "2023-09-30");
    let fy24 = ("2023-10-01", "2024-09-28");
    let flows = |a: f64, b: f64| json!({"units": {"USD": [year(fy23.0, fy23.1, a), year(fy24.0, fy24.1, b)]}});
    let gaap = body["facts"]["us-gaap"].as_object_mut().unwrap();
    gaap.insert("NetIncomeLoss".into(), flows(97.0e9, 94.0e9));
    gaap.insert("OperatingIncomeLoss".into(), flows(114.0e9, 123.0e9));
    gaap.insert(
        "NetCashProvidedByUsedInOperatingActivities".into(),
        flows(110.0e9, 118.0e9),
    );
    gaap.insert(
        "PaymentsToAcquirePropertyPlantAndEquipment".into(),
        flows(11.0e9, 9.0e9),
    );
    gaap.insert(
        "EarningsPerShareDiluted".into(),
        json!({"units": {"USD/shares": [year(fy23.0, fy23.1, 6.13), year(fy24.0, fy24.1, 6.08)]}}),
    );
    gaap.insert(
        "StockholdersEquity".into(),
        json!({"units": {"USD": [
            fact(None, "2023-09-30", 62.0e9, ACC_10K, "10-K", "2024-11-01"),
            fact(None, "2024-09-28", 57.0e9, ACC_10K, "10-K", "2024-11-01")
        ]}}),
    );
    body
}

/// Syncs `rich_facts` and returns the store.
async fn rich_store() -> (TestHost, AnalyticalStore) {
    let sec = sec_double(false, false);
    sec.set(FACTS_PATH, &rich_facts());
    let t = ready(&sec).await;
    data_ready(run(&t, fundamentals_req(FIGI_SYNF, "SYNF", "US", false)).await);
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    (t, store)
}

/// `(row_id, period_label) -> value` of an `fa_statement`-shaped batch.
fn metric_cells(b: &arrow_array::RecordBatch, id: &str) -> Vec<(String, Option<f64>)> {
    let text = |n: &str| {
        b.column_by_name(n)
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .clone()
    };
    let (ids, labels) = (text("line_id"), text("period_label"));
    let values = b
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .clone();
    (0..b.num_rows())
        .filter(|&i| ids.value(i) == id)
        .map(|i| {
            (
                labels.value(i).to_owned(),
                (!values.is_null(i)).then(|| values.value(i)),
            )
        })
        .collect()
}

fn close(y: i16, m: i8, d: i8, c: f64) -> (jiff::civil::Date, f64) {
    (jiff::civil::date(y, m, d), c)
}

#[tokio::test]
async fn cmd_cf_filings_and_cash_flow_view_from_synced_facts() {
    use sentinel_core::fundamentals::{build_metrics, list_filings, Freq, MetricSet};

    let (_t, store) = rich_store().await;
    let as_of = ts("2100-01-01T00:00:00Z");
    let facts = store
        .query_fundamental_facts_arrow(&issuer(), &[], as_of, false)
        .await
        .unwrap();

    // Filings: one row per stored filing, newest first, the amendment flagged.
    let filings = list_filings(&issuer(), facts.record_batch(), as_of).unwrap();
    let col = |n: &str| {
        filings
            .column_by_name(n)
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .clone()
    };
    let (forms, known) = (col("form"), col("known_at_utc"));
    let listed: Vec<(&str, &str)> = (0..filings.num_rows())
        .map(|i| (forms.value(i), known.value(i)))
        .collect();
    assert_eq!(listed[0].0, "10-K/A");
    assert!(listed[0].1.starts_with("2025-01-15T22:00:00"), "{listed:?}");
    assert_eq!(listed[1].0, "10-K");
    assert!(listed[1].1.starts_with("2024-11-01T10:01:36"), "{listed:?}");
    assert_eq!(listed[2].0, "10-Q");
    let amendment = filings
        .column_by_name("amendment")
        .unwrap()
        .as_any()
        .downcast_ref::<arrow_array::BooleanArray>()
        .unwrap()
        .clone();
    assert!(amendment.value(0) && !amendment.value(1));

    // Cash flow by fiscal year: CFO, capex, FCF = CFO − capex and margins on the
    // restated revenue.
    let cf = build_metrics(
        &issuer(),
        facts.record_batch(),
        MetricSet::CashFlow,
        Freq::Annual,
        5,
        None,
        &[],
        as_of,
    )
    .unwrap();
    assert_eq!(
        metric_cells(&cf, "cfo"),
        [
            ("FY2023".into(), Some(110.0e9)),
            ("FY2024".into(), Some(118.0e9))
        ]
    );
    assert_eq!(
        metric_cells(&cf, "fcf"),
        [
            ("FY2023".into(), Some(99.0e9)),
            ("FY2024".into(), Some(109.0e9))
        ]
    );
    let margin = metric_cells(&cf, "fcf_margin")[1].1.unwrap();
    assert!((margin - 109.0 / 391.5 * 100.0).abs() < 1e-9, "{margin}");
    // No investing/financing totals were filed: those rows are left out, not zero.
    assert!(metric_cells(&cf, "cfi").is_empty());

    // Before the 10-K was public there is no annual cash flow at all (D3).
    let early = ts("2024-11-01T10:01:35Z");
    let facts = store
        .query_fundamental_facts_arrow(&issuer(), &[], early, false)
        .await
        .unwrap();
    let cf = build_metrics(
        &issuer(),
        facts.record_batch(),
        MetricSet::CashFlow,
        Freq::Annual,
        5,
        None,
        &[],
        early,
    )
    .unwrap();
    assert!(metric_cells(&cf, "cfo").is_empty());
}

#[tokio::test]
async fn cmd_ra_ratios_restated_and_multiples_at_first_filing() {
    use sentinel_core::fundamentals::{build_metrics, Freq, MetricSet};

    let (_t, store) = rich_store().await;
    let as_of = ts("2100-01-01T00:00:00Z");
    let facts = store
        .query_fundamental_facts_arrow(&issuer(), &[], as_of, false)
        .await
        .unwrap();
    // A close the day of the 10-K (not yet known at 10:01Z) must not be used.
    let closes = [
        close(2024, 10, 30, 190.0),
        close(2024, 10, 31, 200.0),
        close(2024, 11, 1, 260.0),
        close(2025, 1, 15, 300.0),
    ];
    let ra = build_metrics(
        &issuer(),
        facts.record_batch(),
        MetricSet::Ratios,
        Freq::Annual,
        5,
        None,
        &closes,
        as_of,
    )
    .unwrap();
    let fy24 = |id: &str| {
        metric_cells(&ra, id)
            .into_iter()
            .find(|(l, _)| l == "FY2024")
            .and_then(|(_, v)| v)
    };
    let near = |got: Option<f64>, want: f64| {
        let got = got.unwrap_or_else(|| panic!("missing, want {want}"));
        assert!((got - want).abs() < 1e-9, "{got} vs {want}");
    };
    // Margins and growth on the restated revenue (391.5).
    near(fy24("net_margin"), 94.0 / 391.5 * 100.0);
    near(fy24("operating_margin"), 123.0 / 391.5 * 100.0);
    near(fy24("revenue_growth"), (391.5 / 383.0 - 1.0) * 100.0);
    // ROE on average equity.
    near(fy24("roe"), 94.0 / ((57.0 + 62.0) / 2.0) * 100.0);
    // Multiples at the 10-K's first publication: the 2024-10-31 close and the revenue
    // first reported (391.0), with the cover-page share count.
    near(fy24("price_at_filing"), 200.0);
    near(fy24("pe"), 200.0 / 6.08);
    near(fy24("ps"), 200.0 * 15.1e9 / 391.0e9);
    near(fy24("pb"), 200.0 * 15.1e9 / 57.0e9);

    // Without any close there is no multiple, and the ratios still stand.
    let bare = build_metrics(
        &issuer(),
        facts.record_batch(),
        MetricSet::Ratios,
        Freq::Annual,
        5,
        None,
        &[],
        as_of,
    )
    .unwrap();
    assert!(metric_cells(&bare, "pe").is_empty());
    assert!(!metric_cells(&bare, "roe").is_empty());
}

#[tokio::test]
async fn cmd_kpi_summary_uses_latest_known_data_and_withholds_after_a_split_jump() {
    use sentinel_core::fundamentals::build_kpis;

    let (_t, store) = rich_store().await;
    let as_of = ts("2026-03-04T12:00:00Z");
    let facts = store
        .query_fundamental_facts_arrow(&issuer(), &[], as_of, false)
        .await
        .unwrap();
    let kpis = |closes: &[(jiff::civil::Date, f64)]| {
        let b = build_kpis(&issuer(), facts.record_batch(), None, closes, as_of).unwrap();
        let ids = b
            .column_by_name("metric_id")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .clone();
        let values = b
            .column_by_name("value")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap()
            .clone();
        (0..b.num_rows())
            .map(|i| {
                (
                    ids.value(i).to_owned(),
                    (!values.is_null(i)).then(|| values.value(i)),
                )
            })
            .collect::<HashMap<String, Option<f64>>>()
    };
    let closes = [close(2026, 3, 2, 240.0), close(2026, 3, 3, 250.0)];
    let k = kpis(&closes);
    let near = |got: Option<f64>, want: f64| {
        let got = got.unwrap_or_else(|| panic!("missing, want {want}"));
        assert!((got - (want)).abs() / want.abs() < 1e-12, "{got} vs {want}");
    };
    near(k["market_cap"], 250.0 * 15.1e9);
    near(k["pe"], 250.0 / 6.08);
    near(k["roe"], 94.0 / ((57.0 + 62.0) / 2.0) * 100.0);
    near(k["revenue_growth"], (391.5 / 383.0 - 1.0) * 100.0);

    // A 2:1 split-like jump after the last filing: the per-share multiples are withheld
    // rather than mixing pre- and post-split figures.
    let split = [close(2026, 3, 2, 500.0), close(2026, 3, 3, 250.0)];
    let k = kpis(&split);
    assert_eq!(k["pe"], None);
    assert_eq!(k["market_cap"], None);
    // Without prices, the fundamentals still stand.
    let k = kpis(&[]);
    assert_eq!(k["pe"], None);
    near(k["roe"], 94.0 / ((57.0 + 62.0) / 2.0) * 100.0);
}
