//! SPEC-0026 §0.7 "Transport and auth" over the real OS endpoint (a Named Pipe on
//! Windows, a Unix Domain Socket elsewhere).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use sentinel_core::shp1::{ClientRole, FrameKind};
use sentinel_host::ipc::auth::{client_handshake, role_key, HandshakeError};
use sentinel_host::ipc::frame::{read_frame, write_bytes};
use serde_json::json;
use zeroize::Zeroizing;

const TOKEN: [u8; 32] = [0x5a; 32];

async fn serve() -> (
    String,
    sentinel_host::HostHandle,
    tokio::task::JoinHandle<()>,
    tempfile::TempDir,
) {
    let mut setup = Setup::new("2026-03-04T12:00:00Z");
    setup.config.heartbeat_interval_ms = 1_000;
    let t = setup.boot().await;
    let TestHost {
        host, handle, dir, ..
    } = t;
    let ep = endpoint(dir.path());
    let ep2 = ep.clone();
    let task = tokio::spawn(async move {
        host.serve(&ep2, Zeroizing::new(TOKEN)).await.unwrap();
    });
    (ep, handle, task, dir)
}

async fn authed(ep: &str, role: ClientRole) -> Conn {
    let mut conn = connect(ep).await;
    let ready = client_handshake(&mut conn, role, &role_key(&TOKEN, role))
        .await
        .unwrap();
    assert_eq!(ready.protocol_version, 1);
    conn
}

#[tokio::test]
async fn handshake_rbac_and_m1_op_set() {
    let (ep, handle, task, _dir) = serve().await;
    // Desktop: ping, datahub.subscribe served (SPEC-0006 A4.5), NOT_AVAILABLE on
    // datahub.request_snapshot and llm.*, events and heartbeats pushed.
    let mut desktop = authed(&ep, ClientRole::Desktop).await;
    let (kind, body) = request(&mut desktop, 7, "health.ping", json!({})).await;
    assert_eq!(kind, FrameKind::ControlResp);
    assert_eq!(body["payload"]["active_subscriptions"], 0);
    for (op, held) in [("datahub.subscribe", 1), ("datahub.unsubscribe", 0)] {
        let (kind, body) = request(
            &mut desktop,
            8,
            op,
            json!({"topic": "market:quote:BBG000B9XRY4"}),
        )
        .await;
        assert_eq!(kind, FrameKind::ControlResp, "{op}");
        assert_eq!(body["payload"]["active_topics"], held, "{op}");
    }
    for (op, payload) in [
        (
            "datahub.request_snapshot",
            json!({"topic": "market:book:BBG000B9XRY4"}),
        ),
        ("llm.plan", json!({})),
    ] {
        let (kind, body) = request(&mut desktop, 8, op, payload).await;
        assert_eq!(
            (kind, body["code"].as_str()),
            (FrameKind::Error, Some("NOT_AVAILABLE")),
            "{op}"
        );
    }
    // A heartbeat arrives on schedule.
    let beat = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match read_frame(&mut desktop, false).await {
                Ok(frame) if frame.header().frame_kind() == FrameKind::Heartbeat => break,
                Ok(_) => {}
                Err(_) => panic!("closed"),
            }
        }
    })
    .await;
    assert!(beat.is_ok(), "no heartbeat");
    // Squant: FORBIDDEN_ROLE everywhere but health.ping and llm.* (llm.update_config is
    // Desktop/Admin), NOT_AVAILABLE on llm.*.
    let mut squant = authed(&ep, ClientRole::Squant).await;
    let (kind, _) = request(&mut squant, 1, "health.ping", json!({})).await;
    assert_eq!(kind, FrameKind::ControlResp);
    for op in [
        "vault.lock",
        "vault.list_metadata",
        "vault.delete_secret",
        "datahub.subscribe",
        "datahub.request_snapshot",
        "provider.trigger_sync",
        "provider.list_status",
        "provider.set_enabled",
        "identity.resolve",
        "quota.reset_provider",
        "llm.update_config",
        "host.shutdown",
    ] {
        let (kind, body) = request(&mut squant, 2, op, json!({})).await;
        assert_eq!(
            (kind, body["code"].as_str()),
            (FrameKind::Error, Some("FORBIDDEN_ROLE")),
            "{op}"
        );
    }
    for op in [
        "llm.list_profiles",
        "llm.plan",
        "llm.stream",
        "llm.complete_structured",
        "llm.cancel",
    ] {
        let (_, body) = request(&mut squant, 3, op, json!({})).await;
        assert_eq!(body["code"], "NOT_AVAILABLE", "{op}");
    }
    // Plain-JSON vault.unlock is a protocol error and closes the connection.
    let (kind, body) = request(&mut desktop, 9, "vault.unlock", json!({"passphrase": "x"})).await;
    assert_eq!(
        (kind, body["code"].as_str()),
        (FrameKind::Error, Some("PROTOCOL_ERROR"))
    );
    assert!(read_frame(&mut desktop, false).await.is_err());
    // A bad magic closes the connection and counts.
    let before = handle.metrics().ipc_protocol_errors;
    let mut raw = authed(&ep, ClientRole::Desktop).await;
    write_bytes(
        &mut raw,
        b"XXXX\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00",
    )
    .await
    .unwrap();
    loop {
        if read_frame(&mut raw, false).await.is_err() {
            break;
        }
    }
    assert!(handle.metrics().ipc_protocol_errors > before);
    // host.shutdown ends serve().
    let mut desktop = authed(&ep, ClientRole::Desktop).await;
    let (kind, _) = request(&mut desktop, 10, "host.shutdown", json!({})).await;
    assert_eq!(kind, FrameKind::ControlResp);
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    let _ = Ordering::SeqCst;
}

#[tokio::test]
async fn wrong_token_and_admin_are_refused() {
    let (ep, handle, task, _dir) = serve().await;
    let mut conn = connect(&ep).await;
    let wrong = role_key(&[0x11; 32], ClientRole::Desktop);
    assert_eq!(
        client_handshake(&mut conn, ClientRole::Desktop, &wrong)
            .await
            .unwrap_err(),
        HandshakeError::BadMac
    );
    let mut conn = connect(&ep).await;
    assert!(client_handshake(
        &mut conn,
        ClientRole::Admin,
        &role_key(&TOKEN, ClientRole::Admin)
    )
    .await
    .is_err());
    // A squant key cannot authenticate as desktop.
    let mut conn = connect(&ep).await;
    assert!(client_handshake(
        &mut conn,
        ClientRole::Desktop,
        &role_key(&TOKEN, ClientRole::Squant)
    )
    .await
    .is_err());
    handle.request_shutdown();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn a_squatted_pipe_name_fails_closed() {
    let (ep, handle, task, _dir) = serve().await;
    // Wait for the listener, then try to create the same first instance.
    drop(connect(&ep).await);
    let squat = tokio::net::windows::named_pipe::ServerOptions::new()
        .first_pipe_instance(true)
        .create(&ep);
    assert!(squat.is_err());
    handle.request_shutdown();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}
