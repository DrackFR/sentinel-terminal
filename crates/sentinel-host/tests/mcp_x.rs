//! Parity batch X, `MCP`: the bridge over the real OS endpoint. The desktop turns it on
//! (`mcp.manage`), the host writes a per-session ticket with `K_squant`, and a client
//! holding only that ticket authenticates as Squant and reaches the read-only tools of
//! `mcp.read`, nothing else. Off removes the ticket and refuses Squant calls.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use common::*;
use sentinel_core::mcp_wire::{McpTicket, MCP_CALLS_PER_MIN, MCP_TICKET_PATH};
use sentinel_core::shp1::{ClientRole, FrameKind};
use sentinel_host::ipc::auth::{client_handshake, role_key};
use serde_json::json;
use zeroize::Zeroizing;

const TOKEN: [u8; 32] = [0x3c; 32];

async fn serve() -> (
    String,
    sentinel_host::HostHandle,
    tokio::task::JoinHandle<()>,
    tempfile::TempDir,
) {
    let t = Setup::new("2026-12-10T15:00:00Z").boot().await;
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

fn read_ticket(dir: &std::path::Path) -> Option<McpTicket> {
    let text = std::fs::read_to_string(dir.join("data").join(MCP_TICKET_PATH)).ok()?;
    serde_json::from_str(&text).ok()
}

async fn mcp_read(
    conn: &mut Conn,
    id: u64,
    tool: &str,
    args: serde_json::Value,
) -> (FrameKind, serde_json::Value) {
    request(
        conn,
        id,
        "mcp.read",
        json!({"tool": tool, "args_json": args.to_string()}),
    )
    .await
}

#[tokio::test]
async fn cmd_mcp_bridge_serves_read_only_tools_to_the_ticket_holder_only() {
    let (ep, handle, task, dir) = serve().await;
    let mut desktop = connect(&ep).await;
    client_handshake(
        &mut desktop,
        ClientRole::Desktop,
        &role_key(&TOKEN, ClientRole::Desktop),
    )
    .await
    .unwrap();

    // Off by default: no ticket, and a Squant caller is refused.
    let (_, status) = request(&mut desktop, 1, "mcp.manage", json!({"action": "status"})).await;
    assert_eq!(status["payload"]["enabled"], false);
    assert_eq!(status["payload"]["ticket_written"], false);
    assert!(read_ticket(dir.path()).is_none());
    let mut early = connect(&ep).await;
    client_handshake(
        &mut early,
        ClientRole::Squant,
        &role_key(&TOKEN, ClientRole::Squant),
    )
    .await
    .unwrap();
    let (kind, body) = mcp_read(&mut early, 2, "sentinel_server_info", json!({})).await;
    assert_eq!(
        (kind, body["code"].as_str()),
        (FrameKind::Error, Some("NOT_AVAILABLE"))
    );

    // On: the ticket appears, with the Squant key only.
    let (_, status) = request(&mut desktop, 3, "mcp.manage", json!({"action": "enable"})).await;
    assert_eq!(status["payload"]["enabled"], true);
    assert_eq!(status["payload"]["ticket_written"], true);
    assert_eq!(status["payload"]["tools"].as_array().unwrap().len(), 11);
    let ticket = read_ticket(dir.path()).expect("ticket");
    assert_eq!(ticket.endpoint, ep);
    assert_eq!(ticket.role, "squant");
    let key = ticket.key().unwrap();
    assert_eq!(key, *role_key(&TOKEN, ClientRole::Squant));
    assert_ne!(key, TOKEN, "the session token never leaves the host");

    // The ticket key cannot authenticate as the desktop.
    let mut forged = connect(&ep).await;
    assert!(client_handshake(&mut forged, ClientRole::Desktop, &key)
        .await
        .is_err());

    // It authenticates as Squant and reaches the bridge tools.
    let mut agent = connect(&ep).await;
    client_handshake(&mut agent, ClientRole::Squant, &key)
        .await
        .unwrap();
    let (kind, body) = mcp_read(&mut agent, 4, "sentinel_server_info", json!({})).await;
    assert_eq!(kind, FrameKind::ControlResp, "{body}");
    let p = &body["payload"];
    assert_eq!(p["content_trust"], "untrusted_data");
    assert_eq!(p["served_at"], "2026-12-10T15:00:00Z");
    let info: serde_json::Value = serde_json::from_str(p["result_json"].as_str().unwrap()).unwrap();
    assert_eq!(info["read_only"], true);
    assert_eq!(info["tools"].as_array().unwrap().len(), 11);

    let (kind, body) = mcp_read(
        &mut agent,
        5,
        "sentinel_market_clock",
        json!({"markets": ["XNYS"]}),
    )
    .await;
    assert_eq!(kind, FrameKind::ControlResp, "{body}");
    let clock: serde_json::Value =
        serde_json::from_str(body["payload"]["result_json"].as_str().unwrap()).unwrap();
    assert!(clock.to_string().contains("XNYS"), "{clock}");

    let (kind, body) = mcp_read(
        &mut agent,
        6,
        "sentinel_fields_catalog",
        json!({"query": "zqxjprice"}),
    )
    .await;
    assert_eq!(kind, FrameKind::ControlResp, "{body}");

    // The user's own estimates are personal data: not served.
    let (kind, body) = mcp_read(
        &mut agent,
        7,
        "sentinel_company_data",
        json!({"kind": "est", "symbols": ["PETR4"]}),
    )
    .await;
    assert_eq!(
        (kind, body["code"].as_str()),
        (FrameKind::Error, Some("INVALID_ARGUMENT"))
    );
    // An unknown tool, a non-object argument.
    let (_, body) = mcp_read(&mut agent, 8, "sentinel_vault", json!({})).await;
    assert_eq!(body["code"], "INVALID_ARGUMENT");
    let (_, body) = request(
        &mut agent,
        9,
        "mcp.read",
        json!({"tool": "sentinel_market_clock", "args_json": "[1]"}),
    )
    .await;
    assert_eq!(body["code"], "INVALID_ARGUMENT");

    // RBAC: the ticket holder reaches no other op.
    for (op, payload) in [
        ("mcp.manage", json!({"action": "disable"})),
        ("portfolio.board", json!({})),
        ("user.state", json!({})),
        ("vault.list_metadata", json!({})),
        ("market.board", json!({})),
        ("security.search", json!({"query": "PETR4"})),
        ("host.shutdown", json!({})),
    ] {
        let (kind, body) = request(&mut agent, 10, op, payload).await;
        assert_eq!(
            (kind, body["code"].as_str()),
            (FrameKind::Error, Some("FORBIDDEN_ROLE")),
            "{op}"
        );
    }

    // The log keeps tool names and outcomes, never argument values.
    let (_, status) = request(&mut desktop, 11, "mcp.manage", json!({"action": "status"})).await;
    let log = status["payload"]["log"].as_array().unwrap();
    assert!(log.len() >= 5);
    assert_eq!(log[0]["tool"], "sentinel_market_clock");
    assert!(!status.to_string().contains("zqxj"));
    assert!(!status
        .to_string()
        .contains(&sentinel_core::shp1::encode_hex(&key)));

    // Off: the ticket goes and the Squant caller is refused again.
    let (_, status) = request(&mut desktop, 12, "mcp.manage", json!({"action": "disable"})).await;
    assert_eq!(status["payload"]["enabled"], false);
    assert!(read_ticket(dir.path()).is_none());
    let (_, body) = mcp_read(&mut agent, 13, "sentinel_server_info", json!({})).await;
    assert_eq!(body["code"], "NOT_AVAILABLE");

    // On again, then the host stops: the ticket dies with the session.
    request(&mut desktop, 14, "mcp.manage", json!({"action": "enable"})).await;
    assert!(read_ticket(dir.path()).is_some());
    handle.request_shutdown();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    assert!(read_ticket(dir.path()).is_none());
    assert!(
        dir.path().join("data/mcp/enabled").is_file(),
        "the choice survives restarts"
    );
}

#[tokio::test]
async fn cmd_mcp_calls_are_capped_per_minute() {
    let t = Setup::new("2026-12-10T15:00:00Z").boot().await;
    let call = |n: u32| {
        let h = t.handle.clone();
        async move {
            h.call(
                ClientRole::Desktop,
                "mcp.read",
                json!({"tool": "sentinel_server_info", "args_json": format!("{{\"n\":{n}}}")}),
            )
            .await
        }
    };
    for n in 0..MCP_CALLS_PER_MIN {
        assert!(call(n).await.is_ok(), "call {n}");
    }
    let refused = call(MCP_CALLS_PER_MIN).await.unwrap_err();
    assert_eq!(refused.code, "RATE_LIMITED");
}
