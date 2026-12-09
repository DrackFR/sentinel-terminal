//! The `WEI` world equity indices monitor through the real host path (SPEC-0021
//! Amendment A2): `market.index_snapshot` with personal-use sources off (no network,
//! honest reasons, the keyed FRED EOD fallback) and on (one batched Yahoo quote, the
//! 15-minute sparkline and the daily bases), with the Rule D3 `as_of` cutoff.
//! Synthetic payloads only (never real Yahoo or FRED captures), served by a URL-routing
//! fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Tuesday 2026-12-08, 13:00 in New York.
const NOW: &str = "2026-12-08T18:00:00Z";

/// Routes Yahoo and FRED URLs to synthetic bodies and records every URL.
#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
}

impl Router {
    fn urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, needle: &str) -> usize {
        self.urls().iter().filter(|u| u.contains(needle)).count()
    }
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a sentinel_providers::http::GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        let text = url.to_string();
        self.seen.lock().unwrap().push(text.clone());
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let body = if url.path().ends_with("/v7/finance/quote") {
            quote_batch(&query("symbols").unwrap())
        } else if let Some(symbol) = url.path().strip_prefix("/v8/finance/chart/") {
            let symbol = percent_decode(symbol);
            match query("interval").as_deref() {
                Some("15m") => intraday_chart(&symbol),
                Some("1d") => daily_chart(&symbol),
                _ => Vec::new(),
            }
        } else if url.path().ends_with("/fred/series/observations") {
            fred_page(&query("series_id").unwrap())
        } else {
            Vec::new()
        };
        Box::pin(async move {
            if body.is_empty() {
                Ok(RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                })
            } else {
                Ok(RawResponse::ok(body))
            }
        })
    }
}

fn percent_decode(s: &str) -> String {
    s.replace("%5E", "^").replace("%5e", "^")
}

fn unix(at: &str) -> i64 {
    ts(at).as_second()
}

/// Synthetic level of a symbol: S&P 500 at 6,000, the others spread around it.
fn level(symbol: &str) -> f64 {
    if symbol == "^GSPC" {
        6_000.0
    } else {
        1_000.0 + symbol.bytes().map(f64::from).sum::<f64>()
    }
}

fn quote_batch(symbols: &str) -> Vec<u8> {
    let rows: Vec<Value> = symbols
        .split(',')
        .map(|symbol| {
            let px = level(symbol);
            json!({
                "symbol": symbol,
                "regularMarketPrice": px,
                "regularMarketTime": unix("2026-12-08T17:45:00Z"),
                "regularMarketPreviousClose": px - 50.0,
                "regularMarketOpen": px - 40.0,
                "regularMarketDayHigh": px + 10.0,
                "regularMarketDayLow": px - 60.0,
                "exchangeDataDelayedBy": 0,
                "exchangeTimezoneName": "America/New_York",
                "gmtOffSetMilliseconds": -18_000_000,
            })
        })
        .collect();
    serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } })).unwrap()
}

fn chart(symbol: &str, timestamps: &[i64], closes: &[f64]) -> Vec<u8> {
    serde_json::to_vec(&json!({ "chart": { "result": [{
        "meta": { "currency": "USD", "symbol": symbol, "gmtoffset": -18_000,
                  "exchangeTimezoneName": "America/New_York", "instrumentType": "INDEX",
                  "regularMarketPrice": level(symbol),
                  "regularMarketTime": unix("2026-12-08T17:45:00Z") },
        "timestamp": timestamps,
        "indicators": { "quote": [{
            "open": closes, "high": closes, "low": closes, "close": closes,
            "volume": closes.iter().map(|_| 0.0).collect::<Vec<_>>()
        }] }
    }], "error": null } }))
    .unwrap()
}

/// Three US sessions of 15-minute closes (Dec 4, 7 and 8; four bars each).
fn intraday_chart(symbol: &str) -> Vec<u8> {
    let mut timestamps = Vec::new();
    let mut closes = Vec::new();
    for (day, base) in [
        ("2026-12-04", 5_900.0),
        ("2026-12-07", 5_950.0),
        ("2026-12-08", 5_990.0),
    ] {
        for (i, minute) in ["14:30", "14:45", "15:00", "15:15"].iter().enumerate() {
            timestamps.push(unix(&format!("{day}T{minute}:00Z")));
            closes.push(base + i as f64);
        }
    }
    chart(symbol, &timestamps, &closes)
}

/// Daily closes at 14:30Z (09:30 in New York): the bases of the 2026-12-08 session.
fn daily_chart(symbol: &str) -> Vec<u8> {
    let rows = [
        ("2025-12-08", 5_000.0), // 1Y base
        ("2025-12-31", 5_500.0), // YTD base
        ("2026-09-08", 5_700.0), // 3M base
        ("2026-11-06", 5_800.0), // 1M base
        ("2026-12-01", 5_900.0), // 5D base
        ("2026-12-02", 5_910.0),
        ("2026-12-03", 5_920.0),
        ("2026-12-04", 5_930.0),
        ("2026-12-07", 5_950.0), // previous session
        ("2026-12-08", 5_990.0), // today's partial bar (never a base)
    ];
    let timestamps: Vec<i64> = rows
        .iter()
        .map(|(d, _)| unix(&format!("{d}T14:30:00Z")))
        .collect();
    let closes: Vec<f64> = rows.iter().map(|(_, c)| *c).collect();
    chart(symbol, &timestamps, &closes)
}

/// One ALFRED page; the 2026-12-07 close is first published on 2026-12-08, so it is
/// knowable only from 2026-12-09 00:00 Chicago (after "now") and must be withheld.
fn fred_page(series: &str) -> Vec<u8> {
    let scale = if series == "SP500" { 1.0 } else { 3.0 };
    let obs: Vec<Value> = [
        ("2025-12-31", "2026-01-02", 5_800.0),
        ("2026-12-03", "2026-12-04", 6_100.0),
        ("2026-12-04", "2026-12-07", 6_150.0),
        ("2026-12-07", "2026-12-08", 6_200.0),
    ]
    .iter()
    .map(|(date, rt, v)| {
        json!({ "realtime_start": rt, "realtime_end": "9999-12-31", "date": date,
                "value": format!("{:.2}", v * scale) })
    })
    .collect();
    serde_json::to_vec(
        &json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs }),
    )
    .unwrap()
}

async fn snapshot(t: &TestHost, as_of: &str) -> Value {
    t.handle
        .call(
            ClientRole::Desktop,
            "market.index_snapshot",
            json!({ "universe": "WEI.CASH", "as_of": as_of }),
        )
        .await
        .unwrap()
}

/// Asks until the background refresh is over (virtual time; the provider limiter paces
/// the Yahoo requests).
async fn settled(t: &TestHost, as_of: &str) -> Value {
    for _ in 0..200 {
        let resp = snapshot(t, as_of).await;
        if resp["refreshing"] == json!(false) {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("the WEI refresh never settled");
}

fn row<'a>(resp: &'a Value, id: &str) -> &'a Value {
    resp["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["index_id"] == id)
        .unwrap_or_else(|| panic!("{id} missing"))
}

async fn boot(router: &Arc<Router>, personal_use: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    setup.boot().await
}

#[tokio::test(start_paused = true)]
async fn cmd_wei_world_indices_snapshot_sources_bases_and_as_of_cutoff() {
    // ---- personal-use sources on: every index from Yahoo, batched -----------------
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, NOW).await;
    assert_eq!(resp["universe"], "WEI.CASH");
    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 22);
    let order: Vec<&str> = rows
        .iter()
        .map(|r| r["index_id"].as_str().unwrap())
        .collect();
    assert_eq!(&order[..3], &["idx:DJI", "idx:SPX", "idx:NDX"]);
    assert_eq!(order[21], "idx:TAIEX");
    // TOPIX is not carried by the personal-use source: it is never requested and says so.
    let topix = row(&resp, "idx:TOPIX");
    assert_eq!(topix["state"], "unavailable");
    assert_eq!(topix["reason"], "NO_SOURCE");
    assert!(rows
        .iter()
        .filter(|r| r["index_id"] != "idx:TOPIX")
        .all(|r| r["state"] == "live" && r["personal_use"] == true));
    // One quote request carries the 21 symbols; one intraday and one daily chart each.
    assert_eq!(router.count("/v7/finance/quote"), 1);
    assert_eq!(router.count("interval=15m"), 21);
    assert_eq!(router.count("interval=1d"), 21);
    assert_eq!(
        router.count("stlouisfed"),
        0,
        "FRED is not asked while Yahoo serves"
    );

    let spx = row(&resp, "idx:SPX");
    assert_eq!(spx["source"], "yahoo");
    assert_eq!(spx["last"], 6_000.0);
    assert_eq!(spx["prev_close"], 5_950.0);
    assert_eq!(spx["day_high"], 6_010.0);
    assert_eq!(spx["session_date"], "2026-12-08");
    assert_eq!(spx["last_at"], "2026-12-08T17:45:00Z");
    assert_eq!(spx["known_at"], NOW);
    assert_eq!(spx["ytd_base"], 5_500.0);
    assert_eq!(spx["close_5d"], 5_900.0);
    assert_eq!(spx["close_1m"], 5_800.0);
    assert_eq!(spx["close_3m"], 5_700.0);
    assert_eq!(spx["close_1y"], 5_000.0);
    // The sparkline holds the last two New York sessions (Dec 7 and 8) only.
    assert_eq!(spx["spark_interval"], "15m");
    let spark = spx["spark"].as_array().unwrap();
    assert_eq!(spark.len(), 8);
    assert_eq!(spark[0]["at"], unix("2026-12-07T14:30:00Z"));
    assert_eq!(spark[7]["close"], 5_993.0);

    // A second ask within the cadence is served from memory: no new request.
    let before = router.urls().len();
    let again = snapshot(&t, NOW).await;
    assert_eq!(again["refreshing"], false);
    assert_eq!(router.urls().len(), before);

    // Rule D3: a cutoff before the capture withholds every value.
    let past = snapshot(&t, "2026-12-08T17:00:00Z").await;
    let spx = row(&past, "idx:SPX");
    assert_eq!(spx["state"], "unavailable");
    assert_eq!(spx["reason"], "NOT_KNOWN_AS_OF");
    assert!(spx["last"].is_null());
    drop(t);

    // ---- personal-use sources off: no network, honest reasons --------------------
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, NOW).await;
    assert_eq!(row(&resp, "idx:SPX")["reason"], "VAULT_LOCKED");
    assert_eq!(row(&resp, "idx:DAX")["reason"], "NO_SOURCE");
    assert_eq!(row(&resp, "idx:DAX")["state"], "unavailable");
    t.unlock().await;
    t.clock.advance(jiff::SignedDuration::from_secs(20));
    let resp = settled(&t, NOW).await;
    for id in ["idx:SPX", "idx:DJI", "idx:NDX"] {
        assert_eq!(row(&resp, id)["reason"], "MISSING_CREDENTIAL", "{id}");
    }
    assert!(
        router.urls().is_empty(),
        "no request without a source: {:?}",
        router.urls()
    );

    // ---- the keyed FRED EOD fallback ---------------------------------------------
    t.put_key("fred_alfred", CANARY).await;
    t.clock.advance(jiff::SignedDuration::from_secs(20));
    let resp = settled(&t, NOW).await;
    assert_eq!(router.count("stlouisfed"), 3);
    assert_eq!(router.count("finance.yahoo"), 0, "Yahoo stays off");
    let spx = row(&resp, "idx:SPX");
    assert_eq!(spx["state"], "eod");
    assert_eq!(spx["source"], "fred_alfred");
    assert_eq!(spx["personal_use"], false);
    // The 2026-12-07 close is not knowable before 2026-12-09 (Chicago): withheld.
    assert_eq!(spx["last"], 6_150.0);
    assert_eq!(spx["session_date"], "2026-12-04");
    assert_eq!(spx["prev_close"], 6_100.0);
    assert_eq!(spx["ytd_base"], 5_800.0);
    assert_eq!(spx["known_at"], "2026-12-08T06:00:00Z");
    assert_eq!(spx["spark_interval"], "1d");
    assert_eq!(row(&resp, "idx:DJI")["last"], 18_450.0);
    assert_eq!(row(&resp, "idx:DAX")["reason"], "NO_SOURCE");
    // The fixture key never leaves the vault in a reply.
    assert!(!resp.to_string().contains(CANARY));
}

#[tokio::test]
async fn wei_snapshot_rejects_another_universe_and_a_bad_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    for body in [
        json!({ "universe": "WEI.FUT", "as_of": NOW }),
        json!({ "universe": "WEI.CASH", "as_of": "yesterday" }),
    ] {
        let err = t
            .handle
            .call(ClientRole::Desktop, "market.index_snapshot", body)
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
    }
}
