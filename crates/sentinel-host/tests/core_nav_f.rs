//! Core navigation batch F through the real host path: `app.info` (`HELP`, `CMD`, `CHANGE`),
//! `app.settings` (`SET`), `user.state` (`WS`, `NOTE`, `CMD` and `CALC` history),
//! `alerts.manage` (`AL`), `security.search` (`SECF`) and `provider.list_status`
//! (`CONNECT`). Synthetic payloads only, served by a URL-routing fake transport; no real
//! key, no network.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_host::clock::FakeClock;
use sentinel_host::config::HostConfig;
use sentinel_host::HostRuntimeBuilder;
use sentinel_providers::http::{
    BoxFuture, GatewayRequest, HeadObserver, HttpTransport, RawResponse,
};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

const NOW: &str = "2026-12-08T18:00:00Z";

/// Routes the Yahoo cookie, crumb, batch quote and search endpoints. Prices are mutable.
#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
    /// Yahoo symbol → (price, previous close).
    prices: Mutex<HashMap<String, (f64, f64)>>,
}

impl Router {
    fn set(&self, symbol: &str, price: f64, prev: f64) {
        self.prices
            .lock()
            .unwrap()
            .insert(symbol.to_owned(), (price, prev));
    }

    fn count(&self, needle: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u.contains(needle))
            .count()
    }

    fn respond(&self, req: &GatewayRequest) -> RawResponse {
        let url = req.resolved_url();
        self.seen.lock().unwrap().push(url.to_string());
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        if url.host_str() == Some("fc.yahoo.com") {
            return RawResponse {
                status: 404,
                retry_after: None,
                body: Vec::new(),
            };
        }
        let path = url.path().to_owned();
        let body = if path.ends_with("/v1/test/getcrumb") {
            b"synthCrumb1".to_vec()
        } else if path.ends_with("/v7/finance/quote") {
            let prices = self.prices.lock().unwrap().clone();
            let rows: Vec<Value> = query("symbols")
                .unwrap()
                .split(',')
                .filter_map(|s| {
                    let (px, prev) = prices.get(s)?;
                    Some(json!({
                        "symbol": s,
                        "regularMarketPrice": px,
                        "regularMarketTime": ts("2026-12-08T17:45:00Z").as_second(),
                        "regularMarketPreviousClose": prev,
                        "exchangeTimezoneName": "America/New_York",
                        "gmtOffSetMilliseconds": -18_000_000,
                    }))
                })
                .collect();
            serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } }))
                .unwrap()
        } else if path.ends_with("/v1/finance/search") {
            serde_json::to_vec(&json!({ "quotes": [
                { "symbol": "SYNB3.SA", "shortname": "Synthetic Brasil", "longname": "Synthetic Brasil SA",
                  "exchange": "SAO", "quoteType": "EQUITY" },
                { "symbol": "SYNTHUS", "shortname": "Synthetic Devices", "exchange": "NMS", "quoteType": "EQUITY" },
                { "symbol": "SYNIDX.SA", "shortname": "Synthetic ETF", "exchange": "SAO", "quoteType": "ETF" },
                { "symbol": "EURUSD=X", "shortname": "EUR/USD", "exchange": "CCY", "quoteType": "CURRENCY" }
            ]}))
            .unwrap()
        } else {
            Vec::new()
        };
        if body.is_empty() {
            RawResponse {
                status: 404,
                retry_after: None,
                body: b"{}".to_vec(),
            }
        } else {
            RawResponse::ok(body)
        }
    }
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let resp = self.respond(req);
        Box::pin(async move { Ok(resp) })
    }

    fn execute_with_headers<'a>(
        &'a self,
        req: &'a GatewayRequest,
        _on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<(RawResponse, Vec<String>), ProviderError>> {
        let resp = self.respond(req);
        Box::pin(async move { Ok((resp, vec!["A3=d=SYNTHCOOKIE; Path=/".to_owned()])) })
    }
}

async fn boot(router: &Arc<Router>, personal_use: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    setup.boot().await
}

async fn call(t: &TestHost, op: &str, body: Value) -> Value {
    t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
}

async fn call_err(t: &TestHost, op: &str, body: Value) -> String {
    t.handle
        .call(ClientRole::Desktop, op, body)
        .await
        .unwrap_err()
        .code
}

async fn put(t: &TestHost, ns: &str, key: &str, value: &Value) {
    call(
        t,
        "user.state",
        json!({ "action": "put", "ns": ns, "key": key, "value_json": value.to_string() }),
    )
    .await;
}

async fn list(t: &TestHost, ns: &str) -> Vec<Value> {
    call(t, "user.state", json!({ "action": "list", "ns": ns })).await["entries"]
        .as_array()
        .unwrap()
        .clone()
}

fn command<'a>(info: &'a Value, code: &str) -> &'a Value {
    info["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["code"] == code)
        .unwrap_or_else(|| panic!("{code} missing"))
}

// ------------------------------------------------------------------------------ HELP

#[tokio::test(start_paused = true)]
async fn cmd_help_lists_every_catalog_code_with_status_scope_and_aliases() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let info = call(&t, "app.info", json!({})).await;
    let commands = info["commands"].as_array().unwrap();
    assert_eq!(commands.len(), sentinel_core::commands::catalog().len());
    assert!(!info["version"].as_str().unwrap().is_empty());
    assert_eq!(command(&info, "G")["status"], "Implemented");
    assert_eq!(command(&info, "HELP")["scope"], "global");
    assert_eq!(command(&info, "HELP")["domain"], "CoreNavigation");
    assert_eq!(command(&info, "DES")["scope"], "security");
    assert_eq!(command(&info, "HDS")["aliases"], json!(["OWN"]));
    // Statuses come from the single promotion table, never guessed.
    for c in commands {
        let code = c["code"].as_str().unwrap();
        assert_eq!(
            c["status"],
            format!("{:?}", sentinel_core::command_status::status_of(code))
        );
    }
    // The change log travels only when asked for.
    assert!(info["changelog"].as_array().unwrap().is_empty());
}

// ------------------------------------------------------------------------------ CMD

#[tokio::test(start_paused = true)]
async fn cmd_cmd_history_persists_in_the_host_and_the_catalog_is_served() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let history = json!({ "v": 1, "items": ["PETR4 B3 DES", "WEI", "AAPL US G"] });
    put(&t, "cmd.history", "recent", &history).await;
    let got = call(
        &t,
        "user.state",
        json!({ "action": "get", "ns": "cmd.history", "key": "recent" }),
    )
    .await;
    let entry = &got["entries"][0];
    assert_eq!(entry["key"], "recent");
    let value: Value = serde_json::from_str(entry["value_json"].as_str().unwrap()).unwrap();
    assert_eq!(value, history);
    assert_eq!(entry["updated_at"], NOW);
    // A missing key is an empty answer, not an error.
    let none = call(
        &t,
        "user.state",
        json!({ "action": "get", "ns": "cmd.history", "key": "nope" }),
    )
    .await;
    assert!(none["entries"].as_array().unwrap().is_empty());
    let info = call(&t, "app.info", json!({})).await;
    assert_eq!(command(&info, "CMD")["domain"], "CoreNavigation");
}

// ------------------------------------------------------------------------------ CHANGE

#[tokio::test(start_paused = true)]
async fn cmd_change_serves_the_embedded_change_log_with_function_codes() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let info = call(&t, "app.info", json!({ "include_changelog": true })).await;
    let log = info["changelog"].as_array().unwrap();
    assert!(log.len() > 20, "{}", log.len());
    for e in log {
        assert_eq!(e["date"].as_str().unwrap().len(), 10);
        assert!(!e["title"].as_str().unwrap().is_empty());
    }
    // Newest first; the derivatives batch names its function codes.
    let dates: Vec<&str> = log.iter().map(|e| e["date"].as_str().unwrap()).collect();
    let mut sorted = dates.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(dates, sorted);
    let derivs = log.iter().find(|e| e["reference"] == "#142").unwrap();
    let codes: Vec<&str> = derivs["codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(
        codes.contains(&"OMON") && codes.contains(&"ALLQ"),
        "{codes:?}"
    );
}

// ------------------------------------------------------------------------------ SET

fn builder(dir: &std::path::Path, config: HostConfig, with_path: bool) -> HostRuntimeBuilder {
    let mut b = HostRuntimeBuilder::new(storage(dir), config)
        .clock(Arc::new(FakeClock::new(ts(NOW))))
        .identity(Arc::new(FixtureIdentity::default()))
        .http_transport(Arc::new(Router::default()));
    if with_path {
        b = b.config_path(dir.join("data").join("host").join("host.toml"));
    }
    b
}

#[tokio::test(start_paused = true)]
async fn cmd_set_writes_the_personal_use_switch_to_host_toml_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data").join("host").join("host.toml");
    let host = builder(dir.path(), HostConfig::default(), true)
        .build()
        .await
        .unwrap();
    let h = host.handle();
    let get = |body: Value| {
        let h = h.clone();
        async move { h.call(ClientRole::Desktop, "app.settings", body).await }
    };
    let s = get(json!({})).await.unwrap();
    assert_eq!(s["personal_use_effective"], false);
    assert_eq!(s["personal_use_configured"], false);
    assert_eq!(s["personal_use_allowed"], true);
    assert_eq!(s["restart_required"], false);
    assert_eq!(s["profile"], "test");
    assert!(s["data_root"].as_str().unwrap().ends_with("data"));
    assert_eq!(s["config_path"], path.display().to_string());

    // Written to host.toml (other keys kept), effective after a restart.
    std::fs::write(&path, "heartbeat_interval_ms = 2000\n").unwrap();
    let s = get(json!({ "set_personal_use_sources_enabled": true }))
        .await
        .unwrap();
    assert_eq!(s["personal_use_effective"], false);
    assert_eq!(s["personal_use_configured"], true);
    assert_eq!(s["restart_required"], true);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        text,
        "heartbeat_interval_ms = 2000\npersonal_use_sources_enabled = true\n"
    );
    host.teardown().await;
    drop(host);

    // The next start reads the file: the switch is on and nothing is pending.
    let config = HostConfig::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let host = builder(dir.path(), config, true).build().await.unwrap();
    let s = host
        .handle()
        .call(ClientRole::Desktop, "app.settings", json!({}))
        .await
        .unwrap();
    assert_eq!(s["personal_use_effective"], true);
    assert_eq!(s["restart_required"], false);
    // Turning it off again is pending until the next start.
    let s = host
        .handle()
        .call(
            ClientRole::Desktop,
            "app.settings",
            json!({ "set_personal_use_sources_enabled": false }),
        )
        .await
        .unwrap();
    assert_eq!(s["personal_use_configured"], false);
    assert_eq!(s["restart_required"], true);
    host.teardown().await;
    drop(host);

    // A host without a config path is read-only.
    let dir2 = tempfile::tempdir().unwrap();
    let host = builder(dir2.path(), HostConfig::default(), false)
        .build()
        .await
        .unwrap();
    let e = host
        .handle()
        .call(
            ClientRole::Desktop,
            "app.settings",
            json!({ "set_personal_use_sources_enabled": true }),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, "INVALID_ARGUMENT");
    // Only the desktop role may call it.
    let e = host
        .handle()
        .call(ClientRole::Admin, "app.settings", json!({}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "FORBIDDEN_ROLE");
    host.teardown().await;
}

// ------------------------------------------------------------------------------ WS

#[tokio::test(start_paused = true)]
async fn cmd_ws_named_layouts_save_list_rename_delete_and_survive_a_restart() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let morning = json!({ "v": 1, "name": "Morning", "workspace": { "tabs": [{ "id": "t1" }] } });
    let macro_ws = json!({ "v": 1, "name": "Macro", "workspace": { "tabs": [] } });
    put(&t, "ws.layouts", "Morning", &morning).await;
    put(&t, "ws.layouts", "Macro", &macro_ws).await;
    let keys: Vec<String> = list(&t, "ws.layouts")
        .await
        .iter()
        .map(|e| e["key"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(keys, ["Macro", "Morning"]);
    // Rename = put under the new name + delete the old one.
    put(&t, "ws.layouts", "Open", &morning).await;
    call(
        &t,
        "user.state",
        json!({ "action": "delete", "ns": "ws.layouts", "key": "Morning" }),
    )
    .await;
    // Validation: not JSON, a bad namespace and the reserved alerts namespace are refused.
    assert_eq!(
        call_err(
            &t,
            "user.state",
            json!({ "action": "put", "ns": "ws.layouts", "key": "x", "value_json": "{oops" })
        )
        .await,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call_err(
            &t,
            "user.state",
            json!({ "action": "list", "ns": "Bad NS" })
        )
        .await,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call_err(
            &t,
            "user.state",
            json!({ "action": "list", "ns": "alerts" })
        )
        .await,
        "INVALID_ARGUMENT"
    );

    // Persisted by the host: a new host on the same data root sees the same layouts.
    let TestHost { host, dir, .. } = t;
    host.teardown().await;
    drop(host);
    let t = Setup::new(NOW).boot_in(dir).await;
    let entries = list(&t, "ws.layouts").await;
    let keys: Vec<&str> = entries.iter().map(|e| e["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["Macro", "Open"]);
    let open: Value = serde_json::from_str(entries[1]["value_json"].as_str().unwrap()).unwrap();
    assert_eq!(open, morning);
}

// ------------------------------------------------------------------------------ NOTE

#[tokio::test(start_paused = true)]
async fn cmd_note_notes_per_security_and_workspace_round_trip() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let sec = json!({ "v": 1, "scope": "sec", "figi": FIGI_PETR4, "symbol": "PETR4 B3",
                      "title": "Thesis", "body": "Dividend story; watch capex.", "tags": ["oil"] });
    let ws = json!({ "v": 1, "scope": "ws", "title": "Today", "body": "Payrolls at 10:30." });
    put(&t, "notes", "n-1", &sec).await;
    put(&t, "notes", "n-2", &ws).await;
    let entries = list(&t, "notes").await;
    assert_eq!(entries.len(), 2);
    let first: Value = serde_json::from_str(entries[0]["value_json"].as_str().unwrap()).unwrap();
    assert_eq!(first["figi"], FIGI_PETR4);
    assert_eq!(first["body"], "Dividend story; watch capex.");
    call(
        &t,
        "user.state",
        json!({ "action": "delete", "ns": "notes", "key": "n-1" }),
    )
    .await;
    assert_eq!(list(&t, "notes").await.len(), 1);
}

// ------------------------------------------------------------------------------ CALC

#[tokio::test(start_paused = true)]
async fn cmd_calc_history_is_kept_by_the_host() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let history = json!({ "v": 1, "items": [
        { "expr": "cagr(100, 150, 3)", "result": "14.4714%" },
        { "expr": "2^10", "result": "1024" }
    ]});
    put(&t, "calc.history", "recent", &history).await;
    let entries = list(&t, "calc.history").await;
    let got: Value = serde_json::from_str(entries[0]["value_json"].as_str().unwrap()).unwrap();
    assert_eq!(got, history);
}

// ------------------------------------------------------------------------------ AL

async fn alerts(t: &TestHost, body: Value) -> Value {
    call(t, "alerts.manage", body).await
}

/// Lists until every armed alert carries an evaluation (virtual time).
async fn evaluated(t: &TestHost) -> Value {
    for _ in 0..200 {
        let resp = alerts(t, json!({ "action": "list" })).await;
        let done = resp["alerts"].as_array().unwrap().iter().all(|a| {
            a["state"] == "triggered"
                || !a["last_known_at"].is_null()
                || !a["status_code"].is_null()
        });
        if done {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("alerts never evaluated");
}

fn alert<'a>(resp: &'a Value, ticker: &str) -> &'a Value {
    resp["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["spec"]["ticker"] == ticker)
        .unwrap_or_else(|| panic!("{ticker} missing"))
}

#[tokio::test(start_paused = true)]
async fn cmd_al_price_and_change_alerts_fire_once_from_the_host_quotes() {
    let router = Arc::new(Router::default());
    router.set("SYNTHUS", 190.0, 200.0);
    router.set("SYNB3.SA", 30.0, 29.0);
    let t = boot(&router, true).await;
    let put_alert = |ticker: &str, exchange: &str, condition: &str, threshold: f64| {
        json!({ "action": "put", "alert": {
            "ticker": ticker, "exchange": exchange, "condition": condition,
            "threshold": threshold, "note": "synthetic"
        }})
    };
    let r = alerts(&t, put_alert("synthus", "US", "price_above", 195.0)).await;
    assert!(r["put_id"].as_str().unwrap().starts_with("al-"));
    assert_eq!(r["evaluating"], true);
    assert_eq!(r["source"], "yahoo");
    assert_eq!(r["personal_use"], true);
    alerts(&t, put_alert("SYNB3", "B3", "change_pct_above", 3.0)).await;
    alerts(&t, put_alert("SYNTHUS", "US", "change_pct_below", -4.0)).await;
    alerts(&t, put_alert("GONE", "US", "price_below", 1.0)).await;

    let r = evaluated(&t).await;
    // 190 < 195: armed, with the evaluated price and change.
    let above = &r["alerts"][0];
    assert_eq!(above["spec"]["ticker"], "SYNTHUS");
    assert_eq!(above["state"], "armed");
    assert_eq!(above["last_price"], 190.0);
    assert!((above["last_change_pct"].as_f64().unwrap() + 5.0).abs() < 1e-9);
    assert_eq!(above["last_known_at"], NOW);
    // SYNB3 +3.45% ≥ 3%: triggered with its price and a trigger sequence.
    let b3 = alert(&r, "SYNB3");
    assert_eq!(b3["state"], "triggered", "{r}");
    assert_eq!(b3["trigger_price"], 30.0);
    assert_eq!(b3["triggered_at"], NOW);
    // SYNTHUS −5% ≤ −4%: triggered too; sequences are distinct.
    let down = &r["alerts"][2];
    assert_eq!(down["state"], "triggered");
    let mut seqs = vec![
        b3["trigger_seq"].as_u64().unwrap(),
        down["trigger_seq"].as_u64().unwrap(),
    ];
    seqs.sort_unstable();
    assert_eq!(seqs, [1, 2]);
    assert_eq!(r["trigger_seq"], 2);
    // A symbol the source does not quote is an honest status, never a price.
    let gone = alert(&r, "GONE");
    assert_eq!(gone["state"], "armed");
    assert_eq!(gone["status_code"], "NO_QUOTE");
    assert!(gone["last_price"].is_null());

    // One batched quote request per evaluation; a triggered alert fires once.
    let quotes = router.count("/v7/finance/quote");
    router.set("SYNTHUS", 199.0, 200.0);
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    let r = evaluated(&t).await;
    assert!(router.count("/v7/finance/quote") > quotes);
    let above = &r["alerts"][0];
    assert_eq!(above["state"], "triggered");
    assert_eq!(above["trigger_seq"], 3);
    assert_eq!(alert(&r, "SYNB3")["trigger_seq"], b3["trigger_seq"]);

    // Re-arm and delete.
    let id = above["spec"]["id"].as_str().unwrap().to_owned();
    let r = alerts(&t, json!({ "action": "rearm", "id": id })).await;
    assert_eq!(r["alerts"][0]["state"], "armed");
    let r = alerts(&t, json!({ "action": "delete", "id": id })).await;
    assert_eq!(r["alerts"].as_array().unwrap().len(), 3);
    // Validation.
    assert_eq!(
        call_err(
            &t,
            "alerts.manage",
            put_alert("AA PL", "US", "price_above", 1.0)
        )
        .await,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call_err(
            &t,
            "alerts.manage",
            put_alert("AAPL", "US", "price_above", -1.0)
        )
        .await,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call_err(
            &t,
            "alerts.manage",
            json!({ "action": "rearm", "id": "nope" })
        )
        .await,
        "INVALID_ARGUMENT"
    );
}

#[tokio::test(start_paused = true)]
async fn cmd_al_without_personal_use_alerts_persist_but_say_no_source() {
    let router = Arc::new(Router::default());
    router.set("SYNTHUS", 500.0, 200.0);
    let t = boot(&router, false).await;
    alerts(
        &t,
        json!({ "action": "put", "alert": {
            "ticker": "SYNTHUS", "exchange": "US", "condition": "price_above", "threshold": 1.0
        }}),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    let r = alerts(&t, json!({ "action": "list" })).await;
    assert_eq!(r["evaluating"], false);
    assert!(r["source"].is_null());
    let a = &r["alerts"][0];
    assert_eq!(a["state"], "armed");
    assert_eq!(a["status_code"], "NO_SOURCE");
    assert!(a["last_price"].is_null());
    assert_eq!(
        router.count("yahoo"),
        0,
        "no network while personal use is off"
    );
}

// ------------------------------------------------------------------------------ SECF

#[tokio::test(start_paused = true)]
async fn cmd_secf_finds_by_ticker_through_identity_and_by_name_with_personal_use() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let r = call(&t, "security.search", json!({ "query": "PETR4 B3" })).await;
    let first = &r["hits"][0];
    assert_eq!(first["ticker"], "PETR4");
    assert_eq!(first["exchange"], "B3");
    assert_eq!(first["figi"], FIGI_PETR4);
    assert_eq!(first["source"], "identity");
    assert_eq!(r["personal_use"], true);

    let r = call(
        &t,
        "security.search",
        json!({ "query": "synthetic", "limit": 10 }),
    )
    .await;
    let hits = r["hits"].as_array().unwrap();
    let pairs: Vec<(String, String, String)> = hits
        .iter()
        .map(|h| {
            (
                h["ticker"].as_str().unwrap().to_owned(),
                h["exchange"].as_str().unwrap().to_owned(),
                h["asset_class"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        pairs,
        [
            ("SYNB3".into(), "B3".into(), "EQ".into()),
            ("SYNTHUS".into(), "US".into(), "EQ".into()),
            ("SYNIDX".into(), "B3".into(), "ETF".into()),
            ("EURUSD".into(), "FX".into(), "CUR".into()),
        ]
    );
    assert_eq!(hits[0]["name"], "Synthetic Brasil SA");
    assert_eq!(hits[0]["source"], "yahoo");
    assert!(hits[0]["figi"].is_null());

    // Personal use off: identity only, no network.
    let router2 = Arc::new(Router::default());
    let t2 = boot(&router2, false).await;
    let r = call(&t2, "security.search", json!({ "query": "synthetic" })).await;
    assert!(r["hits"].as_array().unwrap().is_empty());
    assert_eq!(r["personal_use"], false);
    assert_eq!(router2.count("yahoo"), 0);
    assert_eq!(
        call_err(&t2, "security.search", json!({ "query": "  " })).await,
        "INVALID_ARGUMENT"
    );
}

// ------------------------------------------------------------------------------ CONNECT

#[tokio::test(start_paused = true)]
async fn cmd_connect_lists_every_provider_with_health_and_the_personal_use_gate() {
    let t = boot(&Arc::new(Router::default()), false).await;
    let rows = call(&t, "provider.list_status", json!({})).await;
    let rows = rows.as_array().unwrap();
    let ids: Vec<&str> = rows
        .iter()
        .map(|r| r["provider_id"].as_str().unwrap())
        .collect();
    for id in ["brapi", "tiingo", "yahoo"] {
        assert!(ids.contains(&id), "{id} missing from {ids:?}");
    }
    let brapi = rows.iter().find(|r| r["provider_id"] == "brapi").unwrap();
    assert_eq!(brapi["byok_required"], true);
    assert!(brapi["state"].is_string());
    let s = call(&t, "app.settings", json!({})).await;
    assert_eq!(s["personal_use_effective"], false);
}
