//! Parity batch X, `MCP`: the bridge over the real OS endpoint. The desktop turns it on
//! (`mcp.manage`), the host writes a per-session ticket with `K_squant`, and a client
//! holding only that ticket authenticates as Squant and reaches the read-only tools of
//! `mcp.read`, nothing else. Off removes the ticket and refuses Squant calls.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: the data-tool fixtures are written through a test-built writer.
#![allow(clippy::disallowed_methods)]

mod common;

use std::time::Duration;

use common::*;
use sentinel_core::mcp_wire::{McpTicket, MCP_AUDIT_PATH, MCP_CALLS_PER_MIN, MCP_TICKET_PATH, MCP_TOOLS};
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
    assert_eq!(status["payload"]["tools"].as_array().unwrap().len(), MCP_TOOLS.len());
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
    assert_eq!(info["tools"].as_array().unwrap().len(), MCP_TOOLS.len());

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

// ---- Data tools (SPEC-0014 §4.5 finishing pass): Parquet store via the read-only reader.

mod data {
    use super::*;
    use jiff::civil::date;
    use jiff::Timestamp;
    use sentinel_core::{
        AssetClass, BarClock, CorporateActionEvent, CorporateActionKind, CurrencyCode, Figi,
        MacroObservation, ProviderId, RawOhlcvBar, SeriesId, VintageId,
    };
    use sentinel_storage::{OhlcvProvenance, ParquetWriter};

    pub const DAILY: BarClock = BarClock::Daily { exchange_tz: None };

    pub fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    pub fn figi() -> Figi {
        Figi::parse(FIGI_PETR4).unwrap()
    }

    /// Daily bars on October `days`, close = 10 + day.
    pub fn daily(days: std::ops::RangeInclusive<i8>) -> Vec<RawOhlcvBar> {
        days.map(|d| {
            let ts = jiff::tz::TimeZone::UTC
                .to_timestamp(date(2026, 10, d).at(0, 0, 0, 0))
                .unwrap();
            let close = 10.0 + f64::from(d);
            RawOhlcvBar {
                timestamp_ns: i64::try_from(ts.as_nanosecond()).unwrap(),
                open: close,
                high: close + 1.0,
                low: close - 1.0,
                close,
                volume: 1_000.0,
            }
        })
        .collect()
    }

    pub async fn write_bars(writer: &ParquetWriter, provider: &str, bars: &[RawOhlcvBar]) {
        writer
            .write_raw_ohlcv(
                &figi(),
                AssetClass::Eq,
                "BR",
                &OhlcvProvenance {
                    source_provider: ProviderId::new(provider).unwrap(),
                    clock: DAILY,
                    captured_at: at("2026-11-15T00:00:00Z"),
                },
                bars,
            )
            .await
            .unwrap();
    }

    fn obs(month: i8, known: &str, vintage: &str, value: f64) -> MacroObservation {
        MacroObservation {
            series_id: SeriesId::new("US:CPI").unwrap(),
            observation_date: date(2026, month, 1),
            known_at: at(known),
            realtime_end: None,
            vintage_id: VintageId::new(vintage).unwrap(),
            value,
            is_preliminary: false,
            source_provider: ProviderId::new("fred_alfred").unwrap(),
            snapshot_sha256: None,
        }
    }

    /// Oct 1..=30 bars, a 2:1 split ex 2026-10-16 known 2026-10-10, and CPI with a revision.
    pub async fn fixtures(parquet_root: std::path::PathBuf) -> ParquetWriter {
        let writer = ParquetWriter::new(parquet_root);
        write_bars(&writer, "b3_cotahist", &daily(1..=30)).await;
        writer
            .write_corporate_actions(&[CorporateActionEvent {
                figi: figi(),
                kind: CorporateActionKind::Split,
                ex_date: date(2026, 10, 16),
                record_date: None,
                pay_date: None,
                known_at: at("2026-10-10T00:00:00Z"),
                ratio_numerator: 2.0,
                ratio_denominator: 1.0,
                cash_amount: None,
                currency: CurrencyCode::parse("BRL").unwrap(),
                source_provider: ProviderId::new("b3_cotahist").unwrap(),
            }])
            .await
            .unwrap();
        writer
            .write_macro_vintages(&[
                obs(9, "2026-10-15T12:30:00Z", "first", 3.0),
                obs(9, "2026-11-15T12:30:00Z", "revised", 3.2),
                obs(10, "2026-11-13T12:30:00Z", "first", 3.1),
            ])
            .await
            .unwrap();
        writer
    }
}

async fn tool(
    h: &sentinel_host::HostHandle,
    tool: &str,
    args: serde_json::Value,
) -> Result<(serde_json::Value, serde_json::Value), sentinel_core::shp1::ErrorPayload> {
    let resp = h
        .call(
            ClientRole::Desktop,
            "mcp.read",
            json!({"tool": tool, "args_json": args.to_string()}),
        )
        .await?;
    let data: serde_json::Value =
        serde_json::from_str(resp["result_json"].as_str().unwrap()).unwrap();
    Ok((resp, data))
}

#[tokio::test]
async fn cmd_mcp_data_tools_answer_point_in_time_with_provenance() {
    let t = Setup::new("2026-12-10T15:00:00Z").boot().await;
    let h = &t.handle;
    data::fixtures(h.parquet_root()).await;
    let figi = FIGI_PETR4;

    // `as_of` is mandatory on every data tool.
    for name in sentinel_core::mcp_wire::MCP_DATA_TOOLS {
        let e = tool(h, name, json!({})).await.unwrap_err();
        assert_eq!(e.code, "INVALID_ARGUMENT", "{name}");
    }

    // Prices, raw, as of now: every bar, with provenance and no path.
    let (resp, d) = tool(
        h,
        "sentinel_prices_ohlcv",
        json!({"figi": figi, "adjustment": "raw", "as_of": "now"}),
    )
    .await
    .unwrap();
    assert_eq!(resp["as_of"], "2026-12-10T15:00:00Z");
    assert_eq!(resp["content_trust"], "untrusted_data");
    assert_eq!(d["kind"], "ohlcv_summary");
    assert_eq!(d["bars"], 30);
    assert_eq!(d["first_close"], 11.0);
    assert_eq!(d["last_close"], 40.0);
    assert_eq!(d["sample"].as_array().unwrap().len(), 12);
    let p = &d["provenance"];
    assert_eq!(p["pit_enforced"], true);
    assert_eq!(p["file_count"], 1);
    assert_eq!(
        p["sources"],
        json!([{"provider_id": "b3_cotahist", "rows": 30, "personal_use": false}])
    );
    assert_eq!(p["dataset_fingerprint"].as_str().unwrap().len(), 64);
    let root = h.parquet_root().display().to_string();
    assert!(!resp.to_string().contains(&root) && !resp.to_string().contains(".parquet"));

    // A daily bar of day D is knowable at D+1 12:00Z: as of Oct 10 00:00Z, Oct 1..=8.
    let (_, d) = tool(
        h,
        "sentinel_prices_ohlcv",
        json!({"figi": figi, "adjustment": "raw", "as_of": "2026-10-10T00:00:00Z"}),
    )
    .await
    .unwrap();
    assert_eq!(d["bars"], 8);
    assert_eq!(d["last_ts"], "2026-10-08T00:00:00Z");

    // Split-adjusted: the split known on Oct 10 halves the bars before Oct 16 ...
    let (_, d) = tool(
        h,
        "sentinel_prices_ohlcv",
        json!({"figi": figi, "adjustment": "split_adjusted", "as_of": "now", "mode": "rows", "page_size": 30}),
    )
    .await
    .unwrap();
    assert_eq!(d["kind"], "ohlcv_rows");
    assert_eq!(d["actions_applied"], 1);
    assert_eq!(d["bars"][0]["close"], 5.5);
    assert_eq!(d["bars"][29]["close"], 40.0);
    // ... but not as of Oct 5, before the split was announced.
    let (_, d) = tool(
        h,
        "sentinel_prices_ohlcv",
        json!({"figi": figi, "adjustment": "split_adjusted", "as_of": "2026-10-05T00:00:00Z"}),
    )
    .await
    .unwrap();
    assert_eq!((d["bars"].as_u64(), d["actions_applied"].as_u64()), (Some(3), Some(0)));
    assert_eq!(d["first_close"], 11.0);

    // Macro: no value before the first release, the first vintage, then the revision.
    let cpi = |as_of: &str| json!({"series_id": "US:CPI", "as_of": as_of});
    let (_, d) = tool(h, "sentinel_macro_series_pit", cpi("2026-10-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(d["count"], 0);
    let (_, d) = tool(h, "sentinel_macro_series_pit", cpi("2026-11-14T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(d["count"], 2);
    assert_eq!(d["sample"][0]["value"], 3.0);
    assert_eq!(d["sample"][0]["vintage_id"], "first");
    assert_eq!(d["provenance"]["distinct_vintages"], 1);
    let (_, d) = tool(h, "sentinel_macro_series_pit", cpi("now")).await.unwrap();
    assert_eq!(d["sample"][0]["value"], 3.2);
    assert_eq!(d["last_known_at"], "2026-11-13T12:30:00Z");
    assert_eq!(d["provenance"]["known_at_max"], "2026-11-15T12:30:00Z");

    // Corporate actions: known_at <= as_of.
    let (_, d) = tool(
        h,
        "sentinel_corporate_actions",
        json!({"figi": figi, "as_of": "2026-10-09T00:00:00Z"}),
    )
    .await
    .unwrap();
    assert_eq!(d["events"], json!([]));
    let (_, d) = tool(
        h,
        "sentinel_corporate_actions",
        json!({"figi": figi, "as_of": "now", "kinds": ["split"]}),
    )
    .await
    .unwrap();
    assert_eq!(d["events"][0]["kind"], "split");
    assert_eq!(d["events"][0]["ex_date"], "2026-10-16");

    // Catalog: what was stored and known at as_of, no paths.
    let (_, d) = tool(h, "sentinel_catalog_search", json!({"as_of": "now"}))
        .await
        .unwrap();
    let items = d["items"].as_array().unwrap();
    let ids: Vec<(&str, &str)> = items
        .iter()
        .map(|i| (i["kind"].as_str().unwrap(), i["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        ids,
        [
            ("macro_series", "US:CPI"),
            ("ohlcv_instrument", figi),
            ("corporate_actions", figi)
        ]
    );
    let (_, d) = tool(
        h,
        "sentinel_catalog_search",
        json!({"as_of": "2026-09-01T00:00:00Z"}),
    )
    .await
    .unwrap();
    assert_eq!(d["items"], json!([]));
    let (_, d) = tool(
        h,
        "sentinel_catalog_search",
        json!({"as_of": "now", "query": "cpi"}),
    )
    .await
    .unwrap();
    assert_eq!(d["items"].as_array().unwrap().len(), 1);
    assert!(!d.to_string().contains(&root));

    // Bad arguments are refused without echoing them.
    for (name, args) in [
        ("sentinel_prices_ohlcv", json!({"figi": figi, "as_of": "now"})),
        ("sentinel_prices_ohlcv", json!({"figi": "NOTAFIGI", "adjustment": "raw", "as_of": "now"})),
        ("sentinel_prices_ohlcv", json!({"figi": figi, "adjustment": "raw", "as_of": "now", "mode": "export"})),
        ("sentinel_prices_ohlcv", json!({"figi": figi, "adjustment": "raw", "as_of": "now", "page_size": 1001})),
        ("sentinel_macro_series_pit", json!({"series_id": "US:CPI", "as_of": "now", "sql": "select 1"})),
        ("sentinel_macro_series_pit", json!({"series_id": "US:CPI", "as_of": "last tuesday"})),
        ("sentinel_corporate_actions", json!({"figi": figi, "as_of": "now", "kinds": ["merger"]})),
    ] {
        let e = tool(h, name, args).await.unwrap_err();
        assert_eq!(e.code, "INVALID_ARGUMENT", "{name}");
        assert!(!e.message.contains("NOTAFIGI") && !e.message.contains("select"));
    }
}

#[tokio::test]
async fn cmd_mcp_data_tools_page_with_cursors() {
    let t = Setup::new("2026-12-10T15:00:00Z").boot().await;
    let h = &t.handle;
    let writer = data::fixtures(h.parquet_root()).await;
    let args = json!({"figi": FIGI_PETR4, "adjustment": "raw", "as_of": "now", "mode": "rows", "page_size": 12});

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for page in 0..3 {
        let mut a = args.clone();
        if let Some(c) = &cursor {
            a["cursor"] = json!(c);
        }
        let (_, d) = tool(h, "sentinel_prices_ohlcv", a).await.unwrap();
        assert_eq!(d["page"]["total"], 30);
        for b in d["bars"].as_array().unwrap() {
            seen.push(b["close"].as_f64().unwrap());
        }
        cursor = d["page"]["next_cursor"].as_str().map(str::to_owned);
        assert_eq!(cursor.is_some(), page < 2, "page {page}");
    }
    let expected: Vec<f64> = (1..=30).map(|d| 10.0 + f64::from(d)).collect();
    assert_eq!(seen, expected);

    // A cursor belongs to its arguments; a forged one is refused.
    let (_, d) = tool(h, "sentinel_prices_ohlcv", args.clone()).await.unwrap();
    let c = d["page"]["next_cursor"].as_str().unwrap().to_owned();
    let mut other = args.clone();
    other["adjustment"] = json!("split_adjusted");
    other["cursor"] = json!(c);
    assert_eq!(
        tool(h, "sentinel_prices_ohlcv", other).await.unwrap_err().code,
        "CURSOR_INVALID"
    );
    let mut forged = args.clone();
    forged["cursor"] = json!(format!("{}00", &c[..c.len() - 2]));
    assert_eq!(
        tool(h, "sentinel_prices_ohlcv", forged).await.unwrap_err().code,
        "CURSOR_INVALID"
    );

    // New data under the same dataset makes the old cursor stale.
    data::write_bars(&writer, "b3_cotahist", &data::daily(31..=31)).await;
    let mut stale = args.clone();
    stale["cursor"] = json!(c);
    assert_eq!(
        tool(h, "sentinel_prices_ohlcv", stale).await.unwrap_err().code,
        "CURSOR_STALE"
    );
}

#[tokio::test]
async fn cmd_mcp_audit_keeps_argument_hashes_never_values() {
    let t = Setup::new("2026-12-10T15:00:00Z").boot().await;
    let h = &t.handle;
    data::fixtures(h.parquet_root()).await;
    tool(h, "sentinel_server_info", json!({})).await.unwrap();
    tool(
        h,
        "sentinel_macro_series_pit",
        json!({"series_id": "US:CPI", "as_of": "now"}),
    )
    .await
    .unwrap();
    tool(
        h,
        "sentinel_prices_ohlcv",
        json!({"figi": FIGI_PETR4, "as_of": "now"}),
    )
    .await
    .unwrap_err();

    let text = std::fs::read_to_string(t.dir.path().join("data").join(MCP_AUDIT_PATH)).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    let outcomes: Vec<&str> = lines.iter().map(|l| l["outcome"].as_str().unwrap()).collect();
    assert_eq!(outcomes, ["ok", "ok", "INVALID_ARGUMENT"]);
    for l in &lines {
        let hash = l["args_sha256"].as_str().unwrap();
        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    assert_ne!(lines[1]["args_sha256"], lines[2]["args_sha256"]);
    assert!(!text.contains("US:CPI") && !text.contains(FIGI_PETR4));

    let status = h
        .call(ClientRole::Desktop, "mcp.manage", json!({"action": "status"}))
        .await
        .unwrap();
    assert_eq!(status["log"][0]["args_sha256"], lines[2]["args_sha256"]);
}
