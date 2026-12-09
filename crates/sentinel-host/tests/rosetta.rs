//! M1-R (SPEC-0026 §0.2, §4.4.2): with SPEC-0025 compiled in and no identity test seam,
//! the host resolves through `RosettaService` over its own `StateStore`, so a typed
//! ticker reaches a real job. Offline: OpenFIGI and brapi answer from a scripted transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::*;
use sentinel_core::shp1::{ClientRole, HostEvent};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use serde_json::json;

fn rosetta_setup(transport: Arc<ScriptedTransport>) -> Setup {
    Setup::new("2026-03-04T12:00:00Z").transport(transport)
}

async fn boot_rosetta(transport: Arc<ScriptedTransport>) -> TestHost {
    let setup = rosetta_setup(transport);
    let dir = tempfile::tempdir().unwrap();
    let host = sentinel_host::HostRuntimeBuilder::new(storage(dir.path()), setup.config)
        .clock(Arc::new(setup.clock.clone()))
        .http_transport(setup.transport.unwrap())
        .build()
        .await
        .unwrap();
    let handle = host.handle();
    TestHost {
        host,
        handle,
        clock: setup.clock,
        dir,
    }
}

fn openfigi_petr4() -> RawResponse {
    let body = json!([{ "data": [{
        "figi": FIGI_PETR4,
        "name": "PETROBRAS PN",
        "ticker": "PETR4",
        "exchCode": "BZ",
        "compositeFIGI": FIGI_PETR4,
        "securityType": "Common Stock",
        "marketSector": "Equity",
        "shareClassFIGI": "BBG001TCP234",
        "securityType2": "Common Stock",
        "securityDescription": "PETR4"
    }]}]);
    RawResponse::ok(serde_json::to_vec(&body).unwrap())
}

#[tokio::test]
async fn identity_resolve_answers_a_canonical_figi_from_the_index() {
    let transport = Arc::new(ScriptedTransport::new());
    let t = boot_rosetta(transport.clone()).await;
    let resp = t
        .handle
        .call(
            ClientRole::Desktop,
            "identity.resolve",
            json!({"symbol": FIGI_PETR4, "namespace_hint": {"kind": "user", "exchange": null},
                   "asset_class": null, "as_of": "2026-03-04T12:00:00Z"}),
        )
        .await
        .unwrap();
    assert_eq!(resp["status"], "resolved", "{resp}");
    assert_eq!(resp["family"]["canonical"], FIGI_PETR4);
}

#[tokio::test]
async fn a_typed_ticker_resolves_through_rosetta_and_reaches_real_bars() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(openfigi_petr4());
    transport.push(brapi_body("PETR4", &[d(2026, 3, 2), d(2026, 3, 3)], true));
    let t = boot_rosetta(transport.clone()).await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    assert_eq!(state(&resp), "accepted", "{resp}");
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::DataReady { row_count, .. } => assert_eq!(row_count, 2),
        other => panic!("{other:?}"),
    }
    let requests = transport.requests();
    assert_eq!(requests[0].method, "POST", "OpenFIGI mapping first");
    // Another FIGI for the same listing is refused before any vendor call.
    let before = transport.requests().len();
    let err = t
        .sync(sync_req(FIGI_OTHER, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(err.code, "IDENTITY_UNVERIFIED");
    assert_eq!(transport.requests().len(), before);
}

#[tokio::test]
async fn vault_changes_rebuild_the_service_and_keep_resolving() {
    let transport = Arc::new(ScriptedTransport::new());
    let t = boot_rosetta(transport.clone()).await;
    t.unlock().await;
    t.put_key("openfigi", "CANARY-OPENFIGI-KEY").await;
    t.handle
        .call(ClientRole::Desktop, "vault.lock", json!({}))
        .await
        .unwrap();
    // Re-keys run in the background; the index keeps answering throughout.
    for _ in 0..3 {
        let resp = t
            .handle
            .call(
                ClientRole::Desktop,
                "identity.resolve",
                json!({"symbol": FIGI_PETR4, "namespace_hint": {"kind": "user", "exchange": null},
                       "asset_class": null, "as_of": "2026-03-04T12:00:00Z"}),
            )
            .await
            .unwrap();
        assert_eq!(resp["status"], "resolved");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    t.host.teardown().await;
}
