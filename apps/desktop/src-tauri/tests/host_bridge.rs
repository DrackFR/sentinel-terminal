//! SPEC-0006 Amendment A4 (A4.1, A4.2): the desktop host bridge against an in-process fake
//! host built from `sentinel_core::shp1` (never `sentinel-host`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::app::{state_with_storage, Harness};
use common::fake_host::{
    connected, data_ready, job_failed, serve_handshake, Answer, Script, JOB, TOKEN,
};
use common::{figi, SEC};
use sentinel_core::shp1::ClientRole;
use sentinel_core::{BarClock, RawOhlcvBar};
use sentinel_desktop_lib::host::client::{handshake, HandshakeError, SessionToken};
use sentinel_desktop_lib::host::{
    FundamentalsSyncArgs, HostStateDto, OhlcvSyncArgs, OhlcvSyncStateDto,
};
use sentinel_desktop_lib::IpcError;
use serde_json::json;
use zeroize::Zeroizing;

fn args(n: u32) -> OhlcvSyncArgs {
    OhlcvSyncArgs {
        figi: figi(n).as_str().to_owned(),
        ticker: "PETR4".into(),
        exchange: Some("B3".into()),
        start_date: None,
        end_date: None,
        force: false,
    }
}

fn accept_script(state: &'static str, counter: Arc<AtomicUsize>) -> Script {
    Arc::new(move |op, _| {
        if op == "provider.trigger_sync" {
            counter.fetch_add(1, Ordering::SeqCst);
            let job = if state == "fresh" { "" } else { JOB };
            Answer::Ok(json!({ "job_id": job, "state": state }))
        } else {
            Answer::Ok(json!({}))
        }
    })
}

#[tokio::test]
async fn handshake_as_desktop_succeeds_and_a_wrong_host_mac_is_refused() {
    let token = SessionToken::from_bytes(TOKEN);
    let key = token.role_key(ClientRole::Desktop);

    let (mut c, mut s) = tokio::io::duplex(4096);
    let (ready, ok) = tokio::join!(
        handshake(&mut c, &key),
        serve_handshake(&mut s, &TOKEN, false)
    );
    assert!(ok);
    let ready = ready.unwrap();
    assert_eq!(ready.protocol_version, 1);

    let (mut c, mut s) = tokio::io::duplex(4096);
    let host = tokio::spawn(async move { serve_handshake(&mut s, &TOKEN, true).await });
    let ready = handshake(&mut c, &key).await;
    assert_eq!(ready.unwrap_err(), HandshakeError::BadHostMac);
    drop(c);
    let host_saw_auth = host.await.unwrap();
    // The client aborts before it sends its own MAC.
    assert!(!host_saw_auth);
}

#[tokio::test(start_paused = true)]
async fn request_ohlcv_sync_maps_every_terminal_event() {
    // DataReady -> completed.
    let n = Arc::new(AtomicUsize::new(0));
    let (h, fake) = connected(accept_script("accepted", Arc::clone(&n)), "pw").await;
    let ev = fake.events.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        ev.send(data_ready(JOB, 5_000_000_000)).unwrap();
    });
    let dto = h.request_ohlcv_sync(args(1)).await.unwrap();
    assert_eq!(dto.state, OhlcvSyncStateDto::Completed);
    assert_eq!(dto.rows_written, u32::MAX, "rowsWritten saturates");
    assert_eq!(dto.provider_id.as_deref(), Some("brapi"));
    assert_eq!(serde_json::to_value(dto.freshness).unwrap(), json!("*"));

    // JobFailed(UPSTREAM) -> Err(Host { UPSTREAM }) (a fresh host, so JOB is unknown).
    let (h2, fake2) = connected(accept_script("accepted", Arc::clone(&n)), "pw").await;
    let ev2 = fake2.events.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        ev2.send(job_failed(JOB, "UPSTREAM")).unwrap();
    });
    assert_eq!(
        h2.request_ohlcv_sync(args(2)).await,
        Err(IpcError::host("UPSTREAM"))
    );

    // Fresh -> fresh, no wait.
    let (h3, _f3) = connected(accept_script("fresh", Arc::clone(&n)), "pw").await;
    let dto = h3.request_ohlcv_sync(args(3)).await.unwrap();
    assert_eq!(dto.state, OhlcvSyncStateDto::Fresh);
    assert!(dto.job_id.is_empty());

    // Timeout -> running (paused clock: 60 s pass instantly).
    let (h4, _f4) = connected(accept_script("joined", Arc::clone(&n)), "pw").await;
    let dto = h4.request_ohlcv_sync(args(4)).await.unwrap();
    assert_eq!(dto.state, OhlcvSyncStateDto::Running);
    assert_eq!(dto.job_id, JOB);

    // A restart while waiting -> HOST_RESTARTED.
    let (h5, _f5) = connected(accept_script("accepted", Arc::clone(&n)), "pw").await;
    let h5b = h5.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        h5b.detach();
    });
    assert_eq!(
        h5.request_ohlcv_sync(args(5)).await,
        Err(IpcError::host("HOST_RESTARTED"))
    );
    drop(h);
}

/// `request_fundamentals_sync` sends the `fundamentals` dataset with no date range, maps
/// the terminal event like `request_ohlcv_sync`, and shares its single-flight entry only
/// with fundamentals requests (a bars request for the same FIGI sends its own frame).
#[tokio::test(start_paused = true)]
async fn request_fundamentals_sync_sends_the_fundamentals_dataset() {
    let datasets = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let seen = Arc::clone(&datasets);
    let script: Script = Arc::new(move |op, payload| {
        if op == "provider.trigger_sync" {
            seen.lock().unwrap().push(payload.clone());
            Answer::Ok(json!({ "job_id": JOB, "state": "accepted" }))
        } else {
            Answer::Ok(json!({}))
        }
    });
    let (h, fake) = connected(script, "pw").await;
    let ev = fake.events.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        ev.send(data_ready(JOB, 7)).unwrap();
    });
    let fundamentals = FundamentalsSyncArgs {
        figi: figi(9).as_str().to_owned(),
        ticker: "SYNF".into(),
        exchange: Some("US".into()),
        force: false,
    };
    let (a, b, bars) = tokio::join!(
        h.request_fundamentals_sync(fundamentals.clone()),
        h.request_fundamentals_sync(fundamentals),
        h.request_ohlcv_sync(args(9))
    );
    let a = a.unwrap();
    assert_eq!(a.state, OhlcvSyncStateDto::Completed);
    assert_eq!(a.rows_written, 7);
    assert_eq!(Ok(a), b);
    assert!(bars.is_ok());
    let sent = datasets.lock().unwrap().clone();
    assert_eq!(sent.len(), 2, "one frame per (dataset, FIGI)");
    let req = sent
        .iter()
        .find(|p| p["dataset"] == "fundamentals")
        .expect("a fundamentals frame");
    assert_eq!(req["start"], serde_json::Value::Null);
    assert_eq!(req["end"], serde_json::Value::Null);
    assert_eq!(req["ticker"], "SYNF");
    assert_eq!(req["exchange"], "US");
}

#[tokio::test(start_paused = true)]
async fn concurrent_syncs_for_one_figi_send_one_frame() {
    let n = Arc::new(AtomicUsize::new(0));
    let (h, fake) = connected(accept_script("accepted", Arc::clone(&n)), "pw").await;
    let ev = fake.events.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        ev.send(data_ready(JOB, 12)).unwrap();
    });
    let (a, b, c) = tokio::join!(
        h.request_ohlcv_sync(args(7)),
        h.request_ohlcv_sync(args(7)),
        h.request_ohlcv_sync(args(7))
    );
    assert_eq!(
        n.load(Ordering::SeqCst),
        1,
        "one provider.trigger_sync frame"
    );
    let a = a.unwrap();
    assert_eq!(a.state, OhlcvSyncStateDto::Completed);
    assert_eq!(a.rows_written, 12);
    assert_eq!(Ok(a.clone()), b);
    assert_eq!(Ok(a), c);
}

#[tokio::test]
async fn vault_and_key_commands_use_binary_secret_frames() {
    let n = Arc::new(AtomicUsize::new(0));
    let (h, fake) = connected(accept_script("fresh", n), "correct horse").await;
    assert_eq!(
        h.vault_unlock(Zeroizing::new("wrong".into())).await,
        Err(IpcError::VaultLocked)
    );
    assert!(!h.status().vault_unlocked);
    h.vault_unlock(Zeroizing::new("correct horse".into()))
        .await
        .unwrap();
    assert!(h.status().vault_unlocked);
    h.put_secret("brapi", "api_key", Zeroizing::new("k-123".into()))
        .await
        .unwrap();
    h.delete_secret("brapi", "api_key").await.unwrap();
    h.vault_lock().await.unwrap();
    assert!(!h.status().vault_unlocked);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.unlock_ok, 1);
    assert_eq!(
        seen.plain_json_secret_ops, 0,
        "secrets never travel as JSON"
    );
    assert_eq!(
        seen.put_secrets,
        vec![("brapi".to_owned(), "api_key".to_owned(), b"k-123".to_vec())]
    );
    assert!(seen.ops.contains(&"vault.delete_secret".to_owned()));
    assert!(seen.ops.contains(&"vault.lock".to_owned()));
}

#[tokio::test]
async fn host_error_codes_are_mapped_and_unknown_codes_become_protocol() {
    let script: Script = Arc::new(|op, _| match op {
        "vault.list_metadata" => Answer::Error("VAULT_LOCKED"),
        "quota.reset_provider" => Answer::Error("QUOTA_RESET_REFUSED"),
        "provider.set_enabled" => Answer::Error("SOMETHING_NEW"),
        _ => Answer::Ok(json!({})),
    });
    let (h, _f) = connected(script, "pw").await;
    assert_eq!(h.list_metadata().await, Err(IpcError::VaultLocked));
    assert_eq!(
        h.reset_quota("brapi").await,
        Err(IpcError::host("QUOTA_RESET_REFUSED"))
    );
    assert_eq!(
        h.set_provider_enabled("b3_cotahist", true).await,
        Err(IpcError::host("HOST_PROTOCOL"))
    );
}

#[test]
fn commands_reach_the_host_through_tauri_and_metadata_never_carries_values() {
    // No host: every host command answers HOST_UNAVAILABLE, and validation runs first.
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let err = h.invoke_json("list_byok_metadata", json!({})).unwrap_err();
    assert_eq!(
        err,
        json!({ "kind": "host", "detail": { "code": "HOST_UNAVAILABLE" } })
    );
    let status = h.invoke_json("host_status", json!({})).unwrap();
    assert_eq!(status["state"], "disabled");
    assert_eq!(status["vaultUnlocked"], false);
    let err = h
        .invoke_json(
            "byok_put_secret",
            json!({ "args": { "providerId": "brapi", "keyName": "Bad Name", "secret": "x" } }),
        )
        .unwrap_err();
    assert_eq!(err["kind"], "invalid_argument");
    let err = h
        .invoke_json(
            "request_ohlcv_sync",
            json!({ "args": { "figi": figi(1).as_str(), "ticker": "PETR4", "exchange": null,
                              "startDate": null, "endDate": null, "force": false } }),
        )
        .unwrap_err();
    assert_eq!(err["kind"], "invalid_argument");
    assert_eq!(err["detail"]["field"], "exchange");

    // A connected host: metadata comes from vault.list_metadata.
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_with_storage(dir.path());
    let script: Script = Arc::new(|op, _| match op {
        "vault.list_metadata" => Answer::Ok(json!([
            { "provider_id": "brapi", "key_name": "api_key", "updated_at": "2026-12-09T00:00:00Z" }
        ])),
        _ => Answer::Ok(json!({})),
    });
    let (host, fake) = tauri::async_runtime::block_on(connected(script, "pw"));
    state.host = host;
    let h = Harness::new(state);
    let list = h.invoke_json("list_byok_metadata", json!({})).unwrap();
    assert_eq!(
        list,
        json!([{ "providerId": "brapi", "keyName": "api_key", "updatedAtUtc": "2026-12-09T00:00:00Z" }])
    );
    h.invoke_json(
        "byok_put_secret",
        json!({ "args": { "providerId": "tiingo", "keyName": "api_key", "secret": "k-9" } }),
    )
    .unwrap();
    h.invoke_json(
        "byok_delete_secret",
        json!({ "providerId": "tiingo", "keyName": "api_key" }),
    )
    .unwrap();
    let status = h.invoke_json("host_status", json!({})).unwrap();
    assert_eq!(status["state"], "ready");
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.put_secrets.len(), 1);
    assert!(seen.ops.contains(&"vault.delete_secret".to_owned()));
}

#[test]
fn host_written_partition_is_visible_without_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let f = figi(11);
    let day = 86_400 * SEC;
    let t0 = 1_767_225_600 * SEC; // 2026-01-01
    let fetch = |h: &Harness| -> usize {
        let bytes = h
            .invoke_raw(
                "fetch_ohlcv_arrow",
                json!({ "args": { "figi": f.as_str(), "startNs": t0.to_string(),
                    "endNs": (t0 + 30 * day).to_string(), "mode": "Raw",
                    "asOfUtc": "2026-06-01T00:00:00Z" } }),
            )
            .unwrap();
        sentinel_desktop_lib::arrow_ipc::decode_stream(&bytes)
            .unwrap()
            .iter()
            .map(arrow_array::RecordBatch::num_rows)
            .sum()
    };
    assert_eq!(fetch(&h), 0);
    // The host's writer commits into the same data root while the desktop store is open.
    let bars: Vec<RawOhlcvBar> = (0..5)
        .map(|i| RawOhlcvBar {
            timestamp_ns: t0 + (i + 1) * day,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.5,
            volume: 100.0,
        })
        .collect();
    let provenance = sentinel_storage::OhlcvProvenance {
        source_provider: sentinel_core::ProviderId::new("brapi").unwrap(),
        clock: BarClock::Daily { exchange_tz: None },
        captured_at: jiff::Timestamp::from_second(1_780_000_000).unwrap(),
    };
    // SPEC-0003 A3 W1: test code may stand in for the host's single writer.
    #[allow(clippy::disallowed_methods)]
    let writer = sentinel_storage::ParquetWriter::new(
        sentinel_storage::StorageConfig::new(dir.path()).parquet_root,
    );
    tauri::async_runtime::block_on(writer.write_raw_ohlcv(
        &f,
        sentinel_core::AssetClass::Eq,
        "BR",
        &provenance,
        &bars,
    ))
    .unwrap();
    assert_eq!(fetch(&h), 5);
    // Unused here: keeps the state type checked against the A4 field.
    assert_eq!(h.state().host.status().state, HostStateDto::Disabled);
}

// ------------------------------- A4.2.4 identity port ------------------------------------

fn lookup(symbol: &str, exchange: Option<&str>) -> sentinel_core::rosetta::IdentityLookup {
    use sentinel_core::rosetta::{classify_exchange_token, IdentityLookup, LookupHint};
    IdentityLookup::new(
        symbol,
        LookupHint::User {
            exchange: exchange.map(classify_exchange_token),
        },
        None,
        jiff::Timestamp::from_second(1_780_000_000).unwrap(),
    )
    .unwrap()
}

fn resolved_reply(canonical: &str) -> serde_json::Value {
    json!({ "status": "resolved",
        "family": { "canonical": canonical, "exchange_level": null, "composite": canonical, "share_class": null },
        "symbol_display": "PETR4 BZ", "exchange": "BVMF", "asset_class": "EQ",
        "issuer_lei": null, "issuer_open_data_id": null,
        "evidence": { "kind": "ticker_exchange_unique" },
        "known_at": "2026-12-01T00:00:00Z" })
}

#[tokio::test]
async fn identity_port_is_attached_exactly_once() {
    use sentinel_desktop_lib::commands::identity::attach_identity_port;
    use sentinel_desktop_lib::host::identity::install_on_first_ready;
    use sentinel_desktop_lib::AppState;

    let state = Arc::new(AppState::default());
    let calls = Arc::new(AtomicUsize::new(0));
    {
        let (state, calls) = (Arc::clone(&state), Arc::clone(&calls));
        install_on_first_ready(&state.host.clone(), move |port| {
            calls.fetch_add(1, Ordering::SeqCst);
            attach_identity_port(&state, port).unwrap();
        });
    }
    let script: Script = Arc::new(|_, _| Answer::Ok(json!({})));
    // Two handshakes (a host restart): the port is attached once and follows the handle.
    let _f1 = common::fake_host::attach_fake(&state.host, Arc::clone(&script), "pw").await;
    state.host.detach();
    let _f2 = common::fake_host::attach_fake(&state.host, script, "pw").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let again = sentinel_desktop_lib::host::identity::HostIdentityPort::new(state.host.clone());
    assert!(attach_identity_port(&state, Arc::new(again)).is_err());
}

#[tokio::test(start_paused = true)]
async fn identity_port_resolves_through_the_host_and_never_fabricates() {
    use sentinel_core::rosetta::port::IdentityResolutionPort;
    use sentinel_core::rosetta::{IdentityResolution, UnavailableReason};
    use sentinel_desktop_lib::host::identity::HostIdentityPort;

    let canonical = figi(21).as_str().to_owned();
    let reply = resolved_reply(&canonical);
    let script: Script = Arc::new(move |op, payload| match (op, payload["symbol"].as_str()) {
        ("identity.resolve", Some("PETR4")) => Answer::Ok(reply.clone()),
        ("identity.resolve", Some("BADFIGI")) => {
            let mut bad = reply.clone();
            bad["family"]["canonical"] = json!("NOT-A-FIGI");
            Answer::Ok(bad)
        }
        ("identity.resolve", Some("SLOW")) => Answer::Silent,
        ("identity.resolve", _) => Answer::Ok(json!({ "status": "not_found" })),
        _ => Answer::Ok(json!({})),
    });
    let (h, fake) = connected(script, "pw").await;
    let port = HostIdentityPort::new(h.clone());

    match port.resolve(&lookup("PETR4", Some("B3"))).await {
        IdentityResolution::Resolved(r) => assert_eq!(r.family.canonical.as_str(), canonical),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        port.resolve(&lookup("VALE3", Some("B3"))).await,
        IdentityResolution::NotFound
    ));
    assert!(matches!(
        port.resolve(&lookup("BADFIGI", Some("B3"))).await,
        IdentityResolution::Unavailable {
            reason: UnavailableReason::Upstream
        }
    ));
    assert!(matches!(
        port.resolve(&lookup("SLOW", Some("B3"))).await,
        IdentityResolution::Unavailable {
            reason: UnavailableReason::Timeout
        }
    ));
    // Every lookup above reached the host.
    assert!(
        fake.seen
            .lock()
            .unwrap()
            .ops
            .iter()
            .filter(|o| *o == "identity.resolve")
            .count()
            >= 4
    );
    // No host: Unavailable, never an identity.
    h.detach();
    assert!(matches!(
        port.resolve(&lookup("PETR4", Some("B3"))).await,
        IdentityResolution::Unavailable { .. }
    ));
}
