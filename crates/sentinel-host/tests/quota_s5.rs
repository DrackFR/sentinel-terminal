//! SPEC-0026 §0.7 "Quota and force" (through the real Tiingo / brapi connectors over a
//! scripted transport and the host's MeteredTransport) and "S5" (canary scan).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use sentinel_core::shp1::{ClientRole, HostEvent, ProviderHealthState};
use sentinel_providers::http::{RawResponse, ScriptedTransport, TransportKind};
use serde_json::{json, Value};

fn tiingo_body(dates: &[jiff::civil::Date]) -> RawResponse {
    let rows: Vec<Value> = dates
        .iter()
        .map(|d| {
            json!({"date": format!("{d}T00:00:00.000Z"), "open": 1.0, "high": 2.0, "low": 0.5,
                   "close": 1.5, "volume": 100.0, "adjClose": 99.0})
        })
        .collect();
    RawResponse::ok(serde_json::to_vec(&rows).unwrap())
}

fn ledger(dir: &Path, provider: &str) -> Value {
    let path = dir
        .join("data")
        .join("host")
        .join("quota")
        .join(format!("{provider}.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

async fn finish(t: &TestHost, body: Value) -> HostEvent {
    let mut events = t.handle.events();
    let resp = t.sync(body).await.unwrap();
    wait_job(&mut events, &job_id(&resp)).await
}

#[tokio::test]
async fn retries_are_charged_and_settle_to_zero_outstanding() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 503,
        retry_after: None,
        body: Vec::new(),
    });
    transport.push(tiingo_body(&[d(2026, 3, 2), d(2026, 3, 3)]));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    t.unlock_with_key("tiingo").await;
    let event = finish(&t, sync_req(FIGI_OTHER, "AAPL", "US")).await;
    assert!(
        matches!(event, HostEvent::DataReady { row_count: 2, .. }),
        "{event:?}"
    );
    let file = ledger(t.dir.path(), "tiingo");
    assert_eq!(file["hour"]["charged"], 2);
    assert_eq!(file["day"]["charged"], 2);
    assert_eq!(file["outstanding_reserved"], 0);
    assert_eq!(transport.requests().len(), 2);
    // Unadjusted prices only (Rule D3): adjClose 99.0 is never stored.
    assert!(t.parquet_files().len() == 1);
}

#[tokio::test]
async fn a_pre_send_connect_failure_is_refunded() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push_transport_error(TransportKind::Connect);
    transport.push(tiingo_body(&[d(2026, 3, 3)]));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    t.unlock_with_key("tiingo").await;
    let event = finish(&t, sync_req(FIGI_OTHER, "AAPL", "US")).await;
    assert!(matches!(event, HostEvent::DataReady { .. }), "{event:?}");
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(ledger(t.dir.path(), "tiingo")["hour"]["charged"], 1);
}

/// Paused clock: after a 429 the Tiingo limiter (50 / 3600 s) blocks for about one token
/// period, which runs in virtual time here. Every attempt the vendor saw is charged.
#[tokio::test(start_paused = true)]
async fn throttling_ends_rate_limited_and_arms_a_host_wide_cooldown() {
    let transport = Arc::new(ScriptedTransport::new());
    for _ in 0..5 {
        transport.push(RawResponse {
            status: 429,
            retry_after: Some(Duration::from_millis(10)),
            body: Vec::new(),
        });
    }
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    t.unlock_with_key("tiingo").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_OTHER, "AAPL", "US")).await.unwrap();
    let id = job_id(&resp);
    let event = tokio::time::timeout(Duration::from_secs(3_600), async {
        loop {
            let event = events.recv().await.unwrap();
            if matches!(&event, HostEvent::JobFailed { job_id, .. } | HostEvent::DataReady { job_id, .. } if *job_id == id) {
                return event;
            }
        }
    })
    .await
    .unwrap();
    match event {
        HostEvent::JobFailed { code, .. } => assert_eq!(code, "RATE_LIMITED"),
        other => panic!("{other:?}"),
    }
    let attempts = transport.requests().len();
    assert!((1..=5).contains(&attempts), "{attempts}");
    assert_eq!(
        ledger(t.dir.path(), "tiingo")["hour"]["charged"].as_u64(),
        Some(attempts as u64)
    );
    assert_eq!(ledger(t.dir.path(), "tiingo")["outstanding_reserved"], 0);
    let err = t
        .sync(sync_req(FIGI_OTHER, "AAPL", "US"))
        .await
        .unwrap_err();
    assert_eq!(err.code, "RATE_LIMITED");
    assert_eq!(transport.requests().len(), attempts);
}

#[tokio::test]
async fn a_refused_include_raw_records_two_brapi_attempts() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 403,
        retry_after: None,
        body: Vec::new(),
    });
    transport.push(brapi_body("PETR4", &[d(2026, 3, 3)], false));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport)
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    finish(&t, sync_req(FIGI_PETR4, "PETR4", "B3")).await;
    assert_eq!(ledger(t.dir.path(), "brapi")["month"]["charged"], 2);
}

#[tokio::test]
async fn a_lost_ledger_fails_closed_until_a_reset_that_hands_back_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let t = Setup::new("2026-03-04T12:00:00Z").boot_in(dir).await;
    let TestHost { host, dir, .. } = t;
    host.teardown().await;
    drop(host);
    let quota = dir.path().join("data").join("host").join("quota");
    std::fs::remove_file(quota.join("tiingo.json")).unwrap();
    let transport = Arc::new(ScriptedTransport::new());
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot_in(dir)
        .await;
    assert_eq!(
        t.handle.health().get("tiingo"),
        Some(&ProviderHealthState::Degraded)
    );
    t.unlock_with_key("tiingo").await;
    let err = t
        .sync(sync_req(FIGI_OTHER, "AAPL", "US"))
        .await
        .unwrap_err();
    assert_eq!(err.code, "QUOTA_EXHAUSTED");
    // Still refused next month; the file is left missing.
    t.clock.set(ts("2026-04-02T12:00:00Z"));
    assert_eq!(
        t.sync(sync_req(FIGI_OTHER, "AAPL", "US"))
            .await
            .unwrap_err()
            .code,
        "QUOTA_EXHAUSTED"
    );
    assert!(!quota.join("tiingo.json").exists());
    assert!(transport.requests().is_empty());
    // A reset on the healthy brapi ledger is refused and changes nothing.
    let before = std::fs::read(quota.join("brapi.json")).unwrap();
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "quota.reset_provider",
            json!({"provider_id": "brapi"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "QUOTA_RESET_REFUSED");
    assert_eq!(std::fs::read(quota.join("brapi.json")).unwrap(), before);
    let mut events = t.handle.events();
    t.handle
        .call(
            ClientRole::Desktop,
            "quota.reset_provider",
            json!({"provider_id": "tiingo"}),
        )
        .await
        .unwrap();
    match events.try_recv().unwrap() {
        HostEvent::ProviderHealthChanged { detail, .. } => {
            assert_eq!(detail.as_deref(), Some("quota_ledger_reset"));
        }
        other => panic!("{other:?}"),
    }
    let file = ledger(t.dir.path(), "tiingo");
    assert_eq!(
        (
            file["hour"]["charged"].as_u64(),
            file["day"]["charged"].as_u64()
        ),
        (Some(50), Some(1000))
    );
    assert_eq!(file["month"]["symbols_saturated"], true);
    assert_eq!(file["resets"].as_array().unwrap().len(), 1);
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "quota.reset_provider",
            json!({"provider_id": "tiingo"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "QUOTA_RESET_REFUSED");
    // Still exhausted for the rest of the month; accepted next month.
    assert_eq!(
        t.sync(sync_req(FIGI_OTHER, "AAPL", "US"))
            .await
            .unwrap_err()
            .code,
        "QUOTA_EXHAUSTED"
    );
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "quota.reset_provider",
            json!({"provider_id": "kalshi"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
    assert!(transport.requests().is_empty());
}

// -------------------------------------------------------------------------- S5

#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

fn scan(dir: &Path, needles: &[&str], hits: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, needles, hits);
        } else if let Ok(bytes) = std::fs::read(&path) {
            for needle in needles {
                if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                    hits.push(format!("{} in {}", needle, path.display()));
                }
            }
        }
    }
}

#[tokio::test]
async fn canaries_never_reach_logs_frames_jobs_ledgers_or_parquet() {
    let logs = Buffer(Arc::new(Mutex::new(Vec::new())));
    let _guard = tracing::subscriber::set_default(sentinel_host::logging::subscriber(
        sentinel_host::logging::LogSink::Buffer(Arc::clone(&logs.0)),
        sentinel_host::logging::LogLevel::Debug,
    ));
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 400,
        retry_after: None,
        body: Vec::new(),
    });
    transport.push(brapi_body("PETR4", &[d(2026, 3, 2), d(2026, 3, 3)], true));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    let mut events = t.handle.events();
    t.unlock_with_key("brapi").await; // passphrase CANARY-VAULT-PASS-99, key CANARY-API-KEY-88
    let mut frames = Vec::new();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    frames.push(resp.to_string());
    let id = job_id(&resp);
    loop {
        let event = events.recv().await.unwrap();
        frames.push(serde_json::to_string(&event).unwrap());
        if matches!(&event, HostEvent::DataReady { job_id, .. } | HostEvent::JobFailed { job_id, .. } if *job_id == id)
        {
            break;
        }
    }
    for op in ["vault.list_metadata", "provider.list_status", "health.ping"] {
        frames.push(
            t.handle
                .call(ClientRole::Desktop, op, json!({}))
                .await
                .unwrap()
                .to_string(),
        );
    }
    // The key travelled only as a bearer header, never in a URL.
    let requests = transport.requests();
    assert!(!requests.is_empty());
    assert!(requests.iter().all(|r| !r.url.as_str().contains(CANARY)));
    let needles = [CANARY, "CANARY-VAULT-PASS-99"];
    for frame in &frames {
        for needle in needles {
            assert!(!frame.contains(needle), "{frame}");
        }
    }
    let log_text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    for needle in needles {
        assert!(!log_text.contains(needle), "{log_text}");
    }
    let mut hits = Vec::new();
    // Ledgers, history floor, ingestion_jobs (state.sqlite3) and Parquet. The vault rows
    // in state.sqlite3 are AES-256-GCM ciphertext.
    scan(&t.dir.path().join("data"), &needles, &mut hits);
    assert!(hits.is_empty(), "{hits:?}");
}
