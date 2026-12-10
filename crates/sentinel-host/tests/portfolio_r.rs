//! PersonalBB parity batch R (portfolio and research) through the real host path:
//! `portfolio.write` (ledger lines, CSV import, reversals, custom fields, journal notes,
//! allocation sleeves) and `portfolio.board` (`PORT`, `LEDGER`, `ALOC`, `VTGT`, `PLAN`,
//! `LOOK`, `RMSI`, `RMST`, `UDF`, `JRNL`) over a fake transport serving synthetic brapi
//! quote histories and one fund's look-through holdings (fictitious numbers, no copied
//! vendor data, no real credentials).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::Date;
use jiff::{SignedDuration, ToSpan};
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now": Thursday 2026-12-10, mid-session in São Paulo.
const NOW: &str = "2026-12-10T15:00:00Z";
/// A cutoff before anything was recorded.
const BEFORE: &str = "2026-12-01T00:00:00Z";

// ------------------------------------------------------------------ fixtures

/// Weekday closes from 2025-01-02 to 2026-12-09 following a deterministic wave per ticker.
fn closes(ticker: &str) -> Vec<(Date, f64)> {
    let (start, amp, period, phase) = match ticker {
        "PETR4" => (30.0, 0.020, 7.0, 0.0),
        "VALE3" => (60.0, 0.012, 5.0, 1.3),
        "ITUB4" => (25.0, 0.006, 11.0, 2.1),
        "BOVA11" => (100.0, 0.008, 9.0, 0.7),
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut day = d(2025, 1, 2);
    let mut c: f64 = start;
    let mut i = 0.0_f64;
    while day <= d(2026, 12, 9) {
        if day.weekday().to_monday_one_offset() <= 5 {
            let r = amp * ((i / period) * std::f64::consts::TAU + phase).sin()
                + amp * 0.6 * ((i / 3.1) + phase * 2.0).cos();
            c *= 1.0 + r;
            out.push((day, (c * 100.0).round() / 100.0));
            i += 1.0;
        }
        day = day.checked_add(1.day()).unwrap();
    }
    out
}

fn last_close(ticker: &str) -> f64 {
    closes(ticker).last().unwrap().1
}

/// The live price brapi reports (1 % above the last close).
fn live(ticker: &str) -> f64 {
    (last_close(ticker) * 1.01 * 100.0).round() / 100.0
}

fn quote(ticker: &str) -> Option<Value> {
    let rows: Vec<Value> = closes(ticker)
        .iter()
        .map(|(day, c)| {
            let epoch = day
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
                + 13 * 3_600;
            json!({ "date": epoch, "open": c, "high": c, "low": c, "close": c, "volume": 1000 })
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(json!({ "results": [{
        "symbol": ticker, "currency": "BRL", "longName": format!("{ticker} SA"),
        "regularMarketPrice": live(ticker), "regularMarketTime": "2026-12-10T14:55:00.000Z",
        "historicalDataPrice": rows
    }]}))
}

fn bova_holdings() -> Value {
    json!({ "funds": [{
        "symbol": "BOVA11", "name": "ETF IBOV", "assetType": "etf", "referenceDate": "2026-10-31",
        "view": "lookthrough",
        "holdings": [
            { "symbol": "PETR4", "name": "PETROLEO PN", "assetClass": "equity", "sector": "Energy", "weightPercent": 30.0 },
            { "symbol": "PETR3", "name": "PETROLEO ON", "assetClass": "equity", "sector": "Energy", "weightPercent": 10.0 },
            { "symbol": "ITUB4", "name": "ITAU", "assetClass": "equity", "sector": "Finance", "weightPercent": 50.0 }
        ]
    }]})
}

// ------------------------------------------------------------------ router

#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
}

impl Router {
    fn count(&self, needle: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u.contains(needle))
            .count()
    }
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        self.seen.lock().unwrap().push(url.to_string());
        let path = url.path().to_owned();
        let body = if url.host_str() == Some("brapi.dev") {
            if let Some(t) = path.strip_prefix("/api/quote/") {
                quote(t)
            } else if path == "/api/v2/funds/holdings" {
                let sym = url
                    .query_pairs()
                    .find(|(k, _)| k == "symbols")
                    .map(|(_, v)| v.into_owned());
                (sym.as_deref() == Some("BOVA11")).then(bova_holdings)
            } else {
                None
            }
        } else {
            None
        };
        Box::pin(async move {
            Ok(match body {
                Some(b) => RawResponse::ok(serde_json::to_vec(&b).unwrap()),
                None => RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                },
            })
        })
    }
}

// ------------------------------------------------------------------ helpers

async fn boot(router: &Arc<Router>) -> TestHost {
    let t = Setup::new(NOW).transport(router.clone()).boot().await;
    t.unlock_with_key("brapi").await;
    t
}

async fn write(t: &TestHost, body: Value) -> Result<Value, sentinel_core::shp1::ErrorPayload> {
    t.handle
        .call(ClientRole::Desktop, "portfolio.write", body)
        .await
}

async fn ok(t: &TestHost, body: Value) -> Value {
    write(t, body).await.unwrap()
}

async fn board(t: &TestHost, board: &str, key: &str, params: Value, as_of: &str) -> Value {
    t.handle
        .call(
            ClientRole::Desktop,
            "portfolio.board",
            json!({ "board": board, "key": key, "params": params, "as_of": as_of }),
        )
        .await
        .unwrap()
}

fn entry(kind: &str, date: &str, ticker: Option<&str>, qty: f64, price: f64, amount: f64) -> Value {
    json!({ "action": "ledger_add", "entry": {
        "kind": kind, "trade_date": date, "ticker": ticker,
        "qty": qty, "price": price, "amount": amount
    }})
}

/// The cells of column `key` of table `name`.
fn col(resp: &Value, name: &str, key: &str) -> Vec<Value> {
    let t = resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("no table {name}: {resp}"));
    let i = t["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c["key"] == key)
        .unwrap_or_else(|| panic!("no column {key}"));
    t["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[i].clone())
        .collect()
}

fn fact(resp: &Value, label: &str) -> String {
    resp["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["label"] == label)
        .and_then(|f| f["value"].as_str())
        .unwrap_or_else(|| panic!("no fact {label}: {resp}"))
        .to_owned()
}

fn near(v: &Value, x: f64) -> bool {
    v.as_f64()
        .is_some_and(|y| (y - x).abs() < 1e-6 * x.abs().max(1.0))
}

fn row_of(resp: &Value, name: &str, key: &str, value: &str) -> usize {
    col(resp, name, key)
        .iter()
        .position(|v| v == value)
        .unwrap_or_else(|| panic!("no row {value} in {name}"))
}

// ------------------------------------------------------------------ PORT / LEDGER

#[tokio::test(start_paused = true)]
async fn cmd_port_positions_rebuilt_from_the_ledger() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    ok(&t, entry("DEPOSIT", "2026-01-02", None, 0.0, 0.0, 20_000.0)).await;
    ok(
        &t,
        entry("BUY", "2026-01-05", Some("PETR4"), 100.0, 20.0, 0.0),
    )
    .await;
    ok(
        &t,
        entry("BUY", "2026-02-05", Some("petr4"), 100.0, 30.0, 0.0),
    )
    .await;
    ok(
        &t,
        entry("SELL", "2026-03-05", Some("PETR4"), 50.0, 40.0, 0.0),
    )
    .await;
    ok(
        &t,
        entry("DIVIDEND", "2026-04-05", Some("PETR4"), 0.0, 0.0, 10.0),
    )
    .await;
    let wrong = ok(
        &t,
        entry("BUY", "2026-04-06", Some("VALE3"), 10.0, 999.0, 0.0),
    )
    .await;
    ok(
        &t,
        entry("BUY", "2026-05-06", Some("AAPL"), 5.0, 100.0, 0.0),
    )
    .await;
    // the wrong VALE3 price is corrected by a reversal and a new line
    let id: u64 = wrong["id"].as_str().unwrap().parse().unwrap();
    ok(&t, json!({ "action": "ledger_reverse", "id": id })).await;
    let again = write(&t, json!({ "action": "ledger_reverse", "id": id })).await;
    assert!(again.is_err(), "a line is reversed once");
    ok(
        &t,
        entry("BUY", "2026-04-06", Some("VALE3"), 10.0, 60.0, 0.0),
    )
    .await;
    // bad lines are refused
    assert!(write(&t, entry("BUY", "2026-04-06", None, 1.0, 1.0, 0.0))
        .await
        .is_err());
    assert!(
        write(&t, entry("BUY", "06/13/2026", Some("PETR4"), 1.0, 1.0, 0.0))
            .await
            .is_err()
    );

    let p = board(&t, "port", "", json!({}), NOW).await;
    assert_eq!(p["source"]["state"], "live");
    assert_eq!(p["source"]["source"], "brapi + manual");
    assert_eq!(p["source"]["personal_use"], false);
    let i = row_of(&p, "positions", "ticker", "PETR4");
    assert!(near(&col(&p, "positions", "qty")[i], 150.0));
    assert!(near(&col(&p, "positions", "avg")[i], 25.0));
    assert!(near(&col(&p, "positions", "realized")[i], 750.0));
    assert!(near(&col(&p, "positions", "income")[i], 10.0));
    assert!(near(&col(&p, "positions", "last")[i], live("PETR4")));
    assert!(near(&col(&p, "positions", "mv")[i], 150.0 * live("PETR4")));
    let v = row_of(&p, "positions", "ticker", "VALE3");
    assert!(
        near(&col(&p, "positions", "avg")[v], 60.0),
        "the reversed line is out"
    );
    // AAPL has no source (brapi is B3 only, personal use is off): left out, said so
    let a = row_of(&p, "positions", "ticker", "AAPL");
    assert!(col(&p, "positions", "mv")[a].is_null());
    assert!(p["notes"].to_string().contains("AAPL"));
    let mv = 150.0 * live("PETR4") + 10.0 * live("VALE3");
    assert!(fact(&p, "Market value").contains(
        &format!("{:.2}", mv % 1000.0)
            .split('.')
            .nth(1)
            .unwrap()
            .to_string()
    ));
    assert!(fact(&p, "MWR (XIRR)").ends_with("a year"));
    assert_eq!(fact(&p, "Income received"), "BRL 10.00");
    assert_eq!(router.count("/api/quote/AAPL"), 0);
    let cash = col(&p, "cash", "balance");
    let expected = 20_000.0 - 2_000.0 - 3_000.0 + 2_000.0 + 10.0 - 600.0 - 500.0;
    assert!(near(&cash[0], expected), "{cash:?}");

    let l = board(&t, "ledger", "", json!({}), NOW).await;
    assert_eq!(fact(&l, "Entries"), "9");
    assert_eq!(fact(&l, "Reversals"), "1");
    let status = col(&l, "entries", "status");
    assert!(status.contains(&json!("reversed")));
    assert!(status.contains(&json!(format!("reverses #{id}"))));

    // point in time: nothing was recorded before
    let early = board(&t, "port", "", json!({}), BEFORE).await;
    assert!(col(&early, "positions", "ticker").is_empty());
    assert_eq!(fact(&early, "Market value"), "—");
}

#[tokio::test(start_paused = true)]
async fn cmd_port_ledger_csv_import_is_all_or_nothing() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let bad = "tipo;data;ativo;quantidade;preco\nCOMPRA;05/01/2026;PETR4;100;30,50\nCOMPRA;06/01/2026;;1;1\n";
    let err = write(&t, json!({ "action": "ledger_import", "csv": bad })).await;
    assert!(err.is_err());
    let good = "tipo;data;ativo;quantidade;preco;valor\nCOMPRA;05/01/2026;PETR4;100;30,50;\nDIVIDENDO;01/02/2026;PETR4;;;12,30\n";
    let resp = ok(&t, json!({ "action": "ledger_import", "csv": good })).await;
    assert_eq!(resp["count"], 2);
    let p = board(&t, "port", "", json!({}), NOW).await;
    let i = row_of(&p, "positions", "ticker", "PETR4");
    assert!(near(&col(&p, "positions", "avg")[i], 30.5));
    assert!(near(&col(&p, "positions", "income")[i], 12.3));
    // the reserved namespaces are not reachable through user.state
    let refused = t
        .handle
        .call(
            ClientRole::Desktop,
            "user.state",
            json!({ "action": "list", "ns": "pf_ledger" }),
        )
        .await;
    assert!(refused.is_err());
}

// ------------------------------------------------------------------ JRNL

#[tokio::test(start_paused = true)]
async fn cmd_jrnl_notes_saved_filtered_and_deleted() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let a = ok(
        &t,
        json!({ "action": "journal_put", "doc": {
            "date": "2026-12-01", "kind": "thesis", "ticker": "petr4", "title": "Dividend story",
            "body": "Payout stays high while Brent holds.", "tags": ["oil"]
        }}),
    )
    .await;
    ok(
        &t,
        json!({ "action": "journal_put", "doc": {
            "date": "2026-12-05", "kind": "NOTE", "title": "Market wrap", "body": "Quiet week."
        }}),
    )
    .await;
    assert!(write(
        &t,
        json!({ "action": "journal_put", "doc": {
            "date": "2026-12-05", "kind": "DIARY", "title": "x"
        }})
    )
    .await
    .is_err());
    let all = board(&t, "jrnl", "", json!({}), NOW).await;
    assert_eq!(fact(&all, "Notes"), "2");
    assert_eq!(
        col(&all, "notes", "title")[0],
        "Market wrap",
        "newest day first"
    );
    let petr = board(&t, "jrnl", "PETR4", json!({}), NOW).await;
    assert_eq!(col(&petr, "notes", "kind"), vec![json!("THESIS")]);
    let q = board(&t, "jrnl", "", json!({ "q": "brent" }), NOW).await;
    assert_eq!(col(&q, "notes", "title"), vec![json!("Dividend story")]);
    // edit keeps the creation time; delete removes
    let id = a["id"].as_str().unwrap().to_owned();
    t.clock.advance(SignedDuration::from_hours(1));
    ok(&t, json!({ "action": "journal_put", "doc": {
        "id": id, "date": "2026-12-01", "kind": "THESIS", "ticker": "PETR4", "title": "Dividend story v2"
    }}))
    .await;
    let later = "2026-12-10T17:00:00Z";
    let edited = board(&t, "jrnl", "PETR4", json!({}), later).await;
    assert_eq!(
        col(&edited, "notes", "title"),
        vec![json!("Dividend story v2")]
    );
    ok(&t, json!({ "action": "journal_delete", "id": id })).await;
    let gone = board(&t, "jrnl", "PETR4", json!({}), later).await;
    assert!(col(&gone, "notes", "title").is_empty());
    assert!(board(&t, "jrnl", "", json!({}), BEFORE).await["facts"][0]["value"] == "0");
}

// ------------------------------------------------------------------ UDF / RMSI / RMST

async fn research(t: &TestHost) {
    ok(t, json!({ "action": "udf_define", "def": {
        "field": "UD_MOAT", "label": "Moat", "kind": "enum", "options": ["WIDE", "NARROW", "NONE"]
    }}))
    .await;
    let set = |tk: &str, f: &str, v: &str| json!({ "action": "udf_set", "ticker": tk, "field": f, "value": v });
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_IDEA_STAGE", "idea")).await;
    ok(t, set("PETR4", "UD_MOAT", "narrow")).await;
    ok(t, set("VALE3", "UD_BUYSIDE_EQ_IDEA_STAGE", "ACTIVE")).await;
    t.clock.advance(SignedDuration::from_hours(24 * 3));
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_IDEA_STAGE", "WIP")).await;
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_TARGET_BASE", "50")).await;
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_TARGET_BULL", "60")).await;
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_TARGET_BEAR", "20")).await;
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_REC", "buy")).await;
    ok(
        t,
        set("PETR4", "UD_BUYSIDE_EQ_THESIS", "Cheap on cash flow."),
    )
    .await;
    ok(t, set("PETR4", "UD_BUYSIDE_EQ_PEER_GROUP", "VALE3 ITUB4")).await;
    t.clock.advance(SignedDuration::from_hours(24 * 2));
}

#[tokio::test(start_paused = true)]
async fn cmd_udf_fields_values_and_history() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    research(&t).await;
    // values are checked against the field
    let bad = write(
        &t,
        json!({ "action": "udf_set", "ticker": "PETR4", "field": "UD_MOAT", "value": "HUGE" }),
    )
    .await;
    assert!(bad.is_err());
    let unknown = write(
        &t,
        json!({ "action": "udf_set", "ticker": "PETR4", "field": "UD_NOPE", "value": "1" }),
    )
    .await;
    assert!(unknown.is_err());
    let builtin = write(
        &t,
        json!({ "action": "udf_undefine", "field": "UD_BUYSIDE_EQ_REC" }),
    )
    .await;
    assert!(builtin.is_err());
    let now = "2026-12-15T15:00:00Z";
    let u = board(&t, "udf", "PETR4", json!({}), now).await;
    let i = row_of(&u, "values", "field", "UD_MOAT");
    assert_eq!(col(&u, "values", "value")[i], "NARROW");
    let s = row_of(&u, "values", "field", "UD_BUYSIDE_EQ_IDEA_STAGE");
    assert_eq!(col(&u, "values", "value")[s], "WIP");
    let hist = col(&u, "history", "value");
    assert!(hist.contains(&json!("IDEA")) && hist.contains(&json!("WIP")));
    let d = row_of(&u, "defs", "field", "UD_MOAT");
    assert_eq!(col(&u, "defs", "builtin")[d], false);
    // point in time: before the change the stage was IDEA
    let then = board(&t, "udf", "PETR4", json!({}), "2026-12-11T15:00:00Z").await;
    let s = row_of(&then, "values", "field", "UD_BUYSIDE_EQ_IDEA_STAGE");
    assert_eq!(col(&then, "values", "value")[s], "IDEA");
    // clearing keeps the history
    ok(
        &t,
        json!({ "action": "udf_set", "ticker": "PETR4", "field": "UD_MOAT" }),
    )
    .await;
    let cleared = board(&t, "udf", "PETR4", json!({}), "2026-12-20T00:00:00Z").await;
    let i = row_of(&cleared, "values", "field", "UD_MOAT");
    assert!(col(&cleared, "values", "value")[i].is_null());
    assert!(col(&cleared, "history", "value").contains(&json!("(cleared)")));
}

#[tokio::test(start_paused = true)]
async fn cmd_rmsi_pipeline_grouped_by_stage() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    research(&t).await;
    ok(
        &t,
        entry("BUY", "2026-12-14", Some("VALE3"), 100.0, 60.0, 0.0),
    )
    .await;
    let now = "2026-12-15T15:00:00Z";
    let r = board(&t, "rmsi", "", json!({}), now).await;
    assert_eq!(
        col(&r, "ideas", "ticker"),
        vec![json!("PETR4"), json!("VALE3")],
        "WIP before ACTIVE"
    );
    assert!(near(&col(&r, "ideas", "days_in_stage")[0], 2.0));
    assert!(near(&col(&r, "ideas", "days_in_stage")[1], 5.0));
    assert!(near(
        &col(&r, "ideas", "upside")[0],
        50.0 / live("PETR4") - 1.0
    ));
    assert_eq!(col(&r, "ideas", "held"), vec![json!(false), json!(true)]);
    assert_eq!(fact(&r, "WIP"), "1");
    let only = board(&t, "rmsi", "", json!({ "stages": "ACTIVE" }), now).await;
    assert_eq!(col(&only, "ideas", "ticker"), vec![json!("VALE3")]);
}

#[tokio::test(start_paused = true)]
async fn cmd_rmst_tearsheet_of_a_security() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    research(&t).await;
    ok(
        &t,
        json!({ "action": "journal_put", "doc": {
            "date": "2026-12-14", "kind": "DECISION", "ticker": "PETR4", "title": "Start a position"
        }}),
    )
    .await;
    let now = "2026-12-15T15:00:00Z";
    let r = board(&t, "rmst", "PETR4", json!({}), now).await;
    assert_eq!(r["title"], "PETR4 · PETR4 SA");
    assert!(fact(&r, "Idea stage").starts_with("WIP (2 days)"));
    assert_eq!(fact(&r, "Recommendation"), "BUY (2 days)");
    let px = live("PETR4");
    assert!(fact(&r, "Target base").contains(&format!("{:+.1}%", (50.0 / px - 1.0) * 100.0)));
    assert_eq!(
        fact(&r, "Risk / reward"),
        format!("{:.2}", (60.0 - px) / (px - 20.0))
    );
    assert_eq!(fact(&r, "Position"), "not held");
    assert!(r["notes"][0]
        .as_str()
        .unwrap()
        .contains("Cheap on cash flow."));
    assert_eq!(col(&r, "notes", "title"), vec![json!("Start a position")]);
    assert_eq!(
        col(&r, "peers", "ticker"),
        vec![json!("VALE3"), json!("ITUB4")]
    );
    let v = row_of(&r, "peers", "ticker", "VALE3");
    assert_eq!(col(&r, "peers", "stage")[v], "ACTIVE");
    assert!(col(&r, "fields", "field").contains(&json!("UD_MOAT")));
}

// ------------------------------------------------------------------ ALOC

#[tokio::test(start_paused = true)]
async fn cmd_aloc_sleeves_drift_and_rebalancing_trades() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    ok(
        &t,
        entry("BUY", "2026-06-01", Some("PETR4"), 1000.0, 20.0, 0.0),
    )
    .await;
    ok(
        &t,
        entry("BUY", "2026-06-01", Some("ITUB4"), 100.0, 20.0, 0.0),
    )
    .await;
    ok(
        &t,
        entry("BUY", "2026-06-01", Some("BOVA11"), 10.0, 100.0, 0.0),
    )
    .await;
    let s = ok(
        &t,
        json!({ "action": "sleeve_put", "doc": {
            "name": "Brazil equity", "asset_class": "equity", "target_pct": 60, "band_pct": 5,
            "method": "FIXED", "members": [
                { "ticker": "PETR4", "weight_pct": 50 }, { "ticker": "ITUB4", "weight_pct": 50 }
            ]
        }}),
    )
    .await;
    ok(
        &t,
        json!({ "action": "sleeve_put", "doc": {
            "name": "Index", "target_pct": 40, "method": "EW", "members": [{ "ticker": "VALE3" }]
        }}),
    )
    .await;
    assert!(write(&t, json!({ "action": "sleeve_put", "doc": {
        "name": "Bad", "target_pct": 10, "method": "FIXED", "members": [{ "ticker": "PETR4", "weight_pct": 40 }]
    }}))
    .await
    .is_err());
    let r = board(&t, "aloc", "", json!({}), NOW).await;
    let total = 1000.0 * live("PETR4") + 100.0 * live("ITUB4") + 10.0 * live("BOVA11");
    let eq = row_of(&r, "sleeves", "sleeve", "Brazil equity");
    let cur = (1000.0 * live("PETR4") + 100.0 * live("ITUB4")) / total;
    assert!(near(&col(&r, "sleeves", "current")[eq], cur));
    assert!(near(&col(&r, "sleeves", "drift")[eq], cur - 0.6));
    assert_eq!(
        col(&r, "sleeves", "status")[eq],
        if cur - 0.6 > 0.05 { "OVER" } else { "IN BAND" }
    );
    let ix = row_of(&r, "sleeves", "sleeve", "Index");
    assert_eq!(col(&r, "sleeves", "status")[ix], "UNDER");
    // PETR4 trade: to 30 % of the total
    let p = row_of(&r, "trades", "ticker", "PETR4");
    let trade = 0.3 * total - 1000.0 * live("PETR4");
    assert!(near(&col(&r, "trades", "trade_value")[p], trade));
    let qty = col(&r, "trades", "qty")[p].as_f64().unwrap();
    assert_eq!(qty % 100.0, 0.0, "B3 shares trade in lots of 100");
    assert_eq!(
        col(&r, "trades", "side")[p],
        if trade > 0.0 { "BUY" } else { "SELL" }
    );
    let v = row_of(&r, "trades", "ticker", "VALE3");
    assert!(near(&col(&r, "trades", "trade_value")[v], 0.4 * total));
    assert!(
        near(&col(&r, "trades", "price")[v], live("VALE3")),
        "a member not held is priced too"
    );
    assert_eq!(col(&r, "untagged", "ticker"), vec![json!("BOVA11")]);
    assert_eq!(fact(&r, "Σ targets"), "100.00%");
    // delete
    ok(&t, json!({ "action": "sleeve_delete", "id": s["id"] })).await;
    let after = board(&t, "aloc", "", json!({}), NOW).await;
    assert_eq!(col(&after, "sleeves", "sleeve"), vec![json!("Index")]);
}

// ------------------------------------------------------------------ VTGT

#[tokio::test(start_paused = true)]
async fn cmd_vtgt_sizes_a_list_to_the_target_vol() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let r = board(
        &t,
        "vtgt",
        "PETR4 VALE3 ITUB4",
        json!({ "target": "5", "model": "ewma", "capital": "1000000" }),
        NOW,
    )
    .await;
    assert_eq!(r["source"]["state"], "live");
    assert_eq!(col(&r, "assets", "ticker").len(), 3);
    let sigma: Vec<f64> = col(&r, "assets", "sigma")
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(sigma[0] > sigma[1] && sigma[1] > sigma[2], "{sigma:?}");
    // inverse vol: the calmest asset gets the most weight
    let w: Vec<f64> = col(&r, "assets", "w_target")
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(w[2] > w[1] && w[1] > w[0]);
    for (q, lot) in col(&r, "assets", "qty")
        .iter()
        .zip(col(&r, "assets", "lot"))
    {
        assert_eq!(q.as_f64().unwrap() % lot.as_f64().unwrap(), 0.0);
    }
    let after: f64 = fact(&r, "Suggested vol")
        .trim_end_matches('%')
        .parse()
        .unwrap();
    assert!(after <= 5.0 + 0.05 && after > 4.0, "{after}");
    assert_eq!(col(&r, "methods", "method").len(), 3);
    assert_eq!(fact(&r, "Target vol"), "5.0%");
    assert!(fact(&r, "Capital").contains("typed"));
    // the ledger mode with an empty ledger says what to do
    let empty = board(&t, "vtgt", "", json!({}), NOW).await;
    assert!(empty["notes"][0].as_str().unwrap().contains("Empty ledger"));
    // risk parity equalizes contributions (before rounding)
    let rp = board(
        &t,
        "vtgt",
        "PETR4 VALE3 ITUB4",
        json!({ "method": "rp", "lot": "frac" }),
        NOW,
    )
    .await;
    let rc: Vec<f64> = col(&rp, "assets", "rc_after")
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for x in &rc {
        assert!((x - 1.0 / 3.0).abs() < 0.01, "{rc:?}");
    }
}

// ------------------------------------------------------------------ PLAN

#[tokio::test(start_paused = true)]
async fn cmd_plan_monte_carlo_of_a_retirement_plan() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let params = json!({
        "initial": "100000", "contrib": "2000", "years": "20", "horizon": "40",
        "income": "5000", "target": "1000000", "ret": "4", "vol": "12", "infl": "4",
        "paths": "1000", "seed": "7"
    });
    let a = board(&t, "plan", "", params.clone(), NOW).await;
    let b = board(&t, "plan", "", params, NOW).await;
    assert_eq!(a, b, "same seed, same answer");
    let years = col(&a, "fan", "year");
    assert_eq!(years.len(), 41);
    let p5 = col(&a, "fan", "p5")[20].as_f64().unwrap();
    let p50 = col(&a, "fan", "p50")[20].as_f64().unwrap();
    let p95 = col(&a, "fan", "p95")[20].as_f64().unwrap();
    assert!(p5 < p50 && p50 < p95);
    let nominal = col(&a, "fan", "p50_nominal")[20].as_f64().unwrap();
    assert!((nominal / p50 - 1.04f64.powi(20)).abs() < 1e-9);
    assert!(fact(&a, "Probability of success").ends_with('%'));
    assert!(fact(&a, "Safe withdrawal rate 50/90/95%").contains(" / "));
    assert!(fact(&a, "Contribution for 80% / 90%").starts_with("BRL "));
    // without a typed initial wealth it starts from the ledger (empty: 0)
    let ledger = board(&t, "plan", "", json!({ "contrib": "1000" }), NOW).await;
    assert!(fact(&ledger, "Initial wealth").starts_with("BRL 0.00 (ledger"));
}

// ------------------------------------------------------------------ LOOK

#[tokio::test(start_paused = true)]
async fn cmd_look_opens_funds_into_their_issuers() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let r = board(&t, "look", "BOVA11:50 PETR4:30 VALE3:20", json!({}), NOW).await;
    // PETR = 30 % direct + 50 % × (30 % + 10 %) via BOVA11
    let i = row_of(&r, "issuers", "issuer", "PETR");
    assert!(near(&col(&r, "issuers", "weight")[i], 0.30 + 0.5 * 0.4));
    assert!(near(&col(&r, "issuers", "direct")[i], 0.30));
    assert!(near(&col(&r, "issuers", "via_funds")[i], 0.20));
    assert_eq!(col(&r, "issuers", "overlap")[i], true);
    assert_eq!(col(&r, "issuers", "paths")[i], "BOVA11");
    let it = row_of(&r, "issuers", "issuer", "ITUB");
    assert!(near(&col(&r, "issuers", "weight")[it], 0.25));
    // 10 % of BOVA11 did not open
    let rest = row_of(&r, "issuers", "issuer", "BOVA11 (not opened)");
    assert!(near(&col(&r, "issuers", "weight")[rest], 0.05));
    assert_eq!(col(&r, "funds", "status"), vec![json!("opened")]);
    assert!(near(&col(&r, "funds", "resolved")[0], 0.9));
    assert_eq!(fact(&r, "Largest issuer"), "PETR 50.0%");
    assert_eq!(fact(&r, "Coverage"), "95.0%");
    assert_eq!(fact(&r, "Oldest fund portfolio"), "2026-10-31");
    let e = row_of(&r, "sectors", "name", "Energy");
    assert!(near(&col(&r, "sectors", "weight")[e], 0.2));
    // only the fund symbol went to brapi
    assert_eq!(router.count("funds/holdings"), 1);
    // the ledger mode reads the open positions
    ok(
        &t,
        entry("BUY", "2026-06-01", Some("BOVA11"), 10.0, 100.0, 0.0),
    )
    .await;
    let l = board(&t, "look", "", json!({}), NOW).await;
    let i = row_of(&l, "issuers", "issuer", "PETR");
    assert!(near(&col(&l, "issuers", "weight")[i], 0.4));
}
