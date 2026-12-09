//! The `CRYP` crypto monitor through the real host path (SPEC-0021 Amendment A3):
//! `market.crypto_snapshot` over the Binance USD-M and Hyperliquid REST endpoints
//! (spot index, mark, funding, open interest, 15-minute and daily bars), the polling
//! cadences and the Rule D3 `as_of` cutoff. Synthetic payloads only (never real venue
//! captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Tuesday 2026-12-08, 18:00 UTC.
const NOW: &str = "2026-12-08T18:00:00Z";
const MIN15: i64 = 15 * 60 * 1_000;
const DAY: i64 = 86_400_000;

/// Routes the venue URLs to synthetic bodies and records every request.
#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
    hyperliquid_down: AtomicBool,
}

impl Router {
    fn urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, needle: &str) -> usize {
        self.urls().iter().filter(|u| u.contains(needle)).count()
    }
}

fn ms(at: &str) -> i64 {
    ts(at).as_millisecond()
}

/// Synthetic level of a symbol (Binance pair or Hyperliquid coin).
fn level(symbol: &str) -> f64 {
    match symbol.trim_end_matches("USDT") {
        "BTC" => 90_000.0,
        "ETH" => 3_000.0,
        "SOL" => 200.0,
        other => 10.0 + other.bytes().map(f64::from).sum::<f64>() / 10.0,
    }
}

/// 15-minute bars from 2026-12-03 00:00 to 2026-12-08 17:45 UTC: `close = L + k/2`.
fn intraday(symbol: &str) -> Vec<(i64, f64, f64, f64, f64, i64)> {
    let start = ms("2026-12-03T00:00:00Z");
    let end = ms("2026-12-08T17:45:00Z");
    let l = level(symbol);
    (0..)
        .map(|k| (k, start + k * MIN15))
        .take_while(|(_, t)| *t <= end)
        .map(|(k, t)| {
            let c = l + k as f64 / 2.0;
            (t, c - 0.25, c + 1.0, c - 1.0, c, t + MIN15 - 1)
        })
        .collect()
}

/// Daily bars from 2026-01-01 to 2026-12-08 (the forming day): `open = L + d − 1`,
/// `close = L + d`.
fn daily(symbol: &str) -> Vec<(i64, f64, f64, f64, f64, i64)> {
    let start = ms("2026-01-01T00:00:00Z");
    let end = ms("2026-12-08T00:00:00Z");
    let l = level(symbol);
    (0..)
        .map(|d| (d, start + d * DAY))
        .take_while(|(_, t)| *t <= end)
        .map(|(d, t)| {
            let c = l + d as f64;
            (t, c - 1.0, c + 2.0, c - 2.0, c, t + DAY - 1)
        })
        .collect()
}

fn binance_klines(bars: &[(i64, f64, f64, f64, f64, i64)]) -> Vec<u8> {
    let rows: Vec<Value> = bars
        .iter()
        .map(|(t, o, h, l, c, ct)| {
            json!([
                t,
                o.to_string(),
                h.to_string(),
                l.to_string(),
                c.to_string(),
                "0",
                ct,
                "0",
                0,
                "0",
                "0",
                "0"
            ])
        })
        .collect();
    serde_json::to_vec(&rows).unwrap()
}

fn hl_candles(coin: &str, interval: &str, bars: &[(i64, f64, f64, f64, f64, i64)]) -> Vec<u8> {
    let rows: Vec<Value> = bars
        .iter()
        .map(|(t, o, h, l, c, ct)| {
            json!({ "t": t, "T": ct, "s": coin, "i": interval, "o": o.to_string(),
                    "h": h.to_string(), "l": l.to_string(), "c": c.to_string(),
                    "v": "1.0", "n": 1 })
        })
        .collect();
    serde_json::to_vec(&rows).unwrap()
}

const BINANCE_SYMBOLS: [&str; 15] = [
    "BTCUSDT", "ETHUSDT", "XRPUSDT", "BNBUSDT", "SOLUSDT", "DOGEUSDT", "TRXUSDT", "ADAUSDT",
    "LINKUSDT", "AVAXUSDT", "XLMUSDT", "BCHUSDT", "LTCUSDT", "DOTUSDT", "ETCUSDT",
];

fn premium_index() -> Vec<u8> {
    let rows: Vec<Value> = BINANCE_SYMBOLS
        .iter()
        .map(|s| {
            json!({ "symbol": s, "markPrice": (level(s) + 1.0).to_string(),
                    "indexPrice": level(s).to_string(),
                    "estimatedSettlePrice": level(s).to_string(),
                    "lastFundingRate": "0.0001", "interestRate": "0.0001",
                    "nextFundingTime": ms("2026-12-09T00:00:00Z"),
                    "time": ms("2026-12-08T17:59:55Z") })
        })
        .collect();
    serde_json::to_vec(&rows).unwrap()
}

fn hl_contexts() -> Vec<u8> {
    serde_json::to_vec(&json!([
        { "universe": [ { "name": "BTC", "szDecimals": 5 }, { "name": "ETH", "szDecimals": 4 },
                        { "name": "SOL", "szDecimals": 2 }, { "name": "DELISTED", "szDecimals": 0 } ] },
        [
            { "funding": "0.0000125", "openInterest": "1000.5", "prevDayPx": "89000.0",
              "markPx": "90010.0", "oraclePx": "90000.0", "dayNtlVlm": "1.0" },
            { "funding": "0.00001", "openInterest": "20000.0", "prevDayPx": "2990.0",
              "markPx": "3001.0", "oraclePx": "3000.0", "dayNtlVlm": "1.0" },
            { "funding": "-0.00002", "openInterest": "300000.0", "prevDayPx": "199.0",
              "markPx": "200.5", "oraclePx": "200.0", "dayNtlVlm": "1.0" },
            { "funding": "0.0", "openInterest": "0.0", "prevDayPx": "1.0",
              "markPx": null, "oraclePx": "1.0", "dayNtlVlm": "0.0" }
        ]
    ]))
    .unwrap()
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        let post: Option<Value> = req.json_body().map(|b| serde_json::from_slice(b).unwrap());
        let mut text = url.to_string();
        if let Some(body) = &post {
            text = format!("{text} {body}");
        }
        self.seen.lock().unwrap().push(text);
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let mut status = 200;
        let body = match url.path() {
            "/fapi/v1/premiumIndex" => premium_index(),
            "/fapi/v1/fundingInfo" => serde_json::to_vec(&json!([
                { "symbol": "SOLUSDT", "adjustedFundingRateCap": "0.03",
                  "adjustedFundingRateFloor": "-0.03", "fundingIntervalHours": 4,
                  "disclaimer": false }
            ]))
            .unwrap(),
            "/fapi/v1/indexPriceKlines" | "/fapi/v1/markPriceKlines" => {
                let symbol = query("pair").or_else(|| query("symbol")).unwrap();
                match query("interval").as_deref() {
                    Some("15m") => binance_klines(&intraday(&symbol)),
                    Some("1d") => binance_klines(&daily(&symbol)),
                    _ => Vec::new(),
                }
            }
            "/fapi/v1/openInterest" => {
                let symbol = query("symbol").unwrap();
                serde_json::to_vec(&json!({ "symbol": symbol, "openInterest": "12345.6",
                                            "time": ms("2026-12-08T17:59:50Z") }))
                .unwrap()
            }
            "/info" if self.hyperliquid_down.load(Ordering::SeqCst) => {
                status = 503;
                b"{}".to_vec()
            }
            "/info" => {
                let body = post.unwrap_or(Value::Null);
                match body["type"].as_str() {
                    Some("metaAndAssetCtxs") => hl_contexts(),
                    Some("candleSnapshot") => {
                        let coin = body["req"]["coin"].as_str().unwrap().to_owned();
                        let interval = body["req"]["interval"].as_str().unwrap().to_owned();
                        let bars = if interval == "1d" {
                            daily(&coin)
                        } else {
                            intraday(&coin)
                        };
                        hl_candles(&coin, &interval, &bars)
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        Box::pin(async move {
            if body.is_empty() {
                status = 404;
            }
            Ok(RawResponse {
                status,
                retry_after: None,
                body: if status == 200 { body } else { b"{}".to_vec() },
            })
        })
    }
}

async fn snapshot(t: &TestHost, as_of: &str) -> Value {
    t.handle
        .call(
            ClientRole::Desktop,
            "market.crypto_snapshot",
            json!({ "universe": "CRYP.DEFAULT", "as_of": as_of }),
        )
        .await
        .unwrap()
}

async fn settled(t: &TestHost, as_of: &str) -> Value {
    for _ in 0..400 {
        let resp = snapshot(t, as_of).await;
        if resp["refreshing"] == json!(false) {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("the CRYP refresh never settled");
}

fn row<'a>(resp: &'a Value, id: &str) -> &'a Value {
    resp["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["instrument"] == id)
        .unwrap_or_else(|| panic!("{id} missing"))
}

fn close(a: &Value, b: f64) {
    let a = a.as_f64().unwrap_or_else(|| panic!("not a number: {a}"));
    assert!((a - b).abs() < 1e-9 * b.abs().max(1.0), "{a} != {b}");
}

async fn boot(router: &Arc<Router>) -> TestHost {
    Setup::new(NOW).transport(router.clone()).boot().await
}

#[tokio::test(start_paused = true)]
async fn cmd_cryp_crypto_snapshot_coins_perps_funding_bars_and_as_of_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = settled(&t, NOW).await;
    assert_eq!(resp["universe"], "CRYP.DEFAULT");
    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 21);
    assert_eq!(rows[0]["instrument"], "spot:BTC");
    assert_eq!(rows[9]["instrument"], "spot:AVAX");
    assert_eq!(rows[15]["instrument"], "binance:BTCUSDT");
    assert_eq!(rows[20]["instrument"], "hyperliquid:SOL");
    assert!(rows.iter().all(|r| r["state"] == "live"), "{resp}");
    assert_eq!(rows.iter().filter(|r| r["kind"] == "coin").count(), 15);

    // One batched quote call per venue; bars per instrument; OI per Binance perpetual.
    assert_eq!(router.count("/fapi/v1/premiumIndex"), 1);
    assert_eq!(router.count("/fapi/v1/fundingInfo"), 1);
    assert_eq!(router.count("/fapi/v1/indexPriceKlines"), 30);
    assert_eq!(router.count("/fapi/v1/markPriceKlines"), 6);
    assert_eq!(router.count("/fapi/v1/openInterest"), 3);
    assert_eq!(router.count("metaAndAssetCtxs"), 1);
    assert_eq!(router.count("candleSnapshot"), 6);

    // A coin: the Binance spot index, its UTC-day open and previous close, the closed
    // daily closes since 1 January, the 24 h range and the five-UTC-day sparkline.
    let btc = row(&resp, "spot:BTC");
    let l = 90_000.0;
    assert_eq!(btc["last"], l);
    assert_eq!(btc["index_price"], l);
    assert!(btc["mark_price"].is_null());
    assert!(btc["funding_8h"].is_null());
    assert_eq!(btc["last_at"], "2026-12-08T17:59:55Z");
    assert_eq!(btc["known_at"], NOW);
    // Dec 8 is day 341 of 2026 (Jan 1 = 0).
    assert_eq!(btc["open_utc"], l + 340.0);
    assert_eq!(btc["prev_close"], l + 340.0);
    let daily = btc["daily"].as_array().unwrap();
    assert_eq!(
        daily.len(),
        341,
        "the forming UTC day is never a daily close"
    );
    assert_eq!(daily[0]["at"], ms("2026-01-01T00:00:00Z") / 1_000);
    assert_eq!(daily[340]["close"], l + 340.0);
    // 15-minute bar k opens at Dec 3 00:00 + 15k min: Dec 7 18:00 is k = 456, Dec 8
    // 17:45 is k = 551.
    assert_eq!(btc["hi_24h"], l + 551.0 / 2.0 + 1.0);
    assert_eq!(btc["lo_24h"], l + 456.0 / 2.0 - 1.0);
    assert_eq!(btc["close_24h_ago"], l + 455.0 / 2.0);
    let spark = btc["spark"].as_array().unwrap();
    assert_eq!(spark.len(), 4 * 96 + 72, "Dec 4 00:00 through Dec 8 17:45");
    assert_eq!(spark[0]["at"], ms("2026-12-04T00:00:00Z") / 1_000);

    // Binance perpetuals: mark, funding normalised to 8 h and APR, open interest.
    let perp = row(&resp, "binance:BTCUSDT");
    assert_eq!(perp["kind"], "perp");
    assert_eq!(perp["mark_price"], l + 1.0);
    assert_eq!(perp["last"], l + 1.0);
    assert_eq!(perp["funding_interval_hours"], 8.0);
    close(&perp["funding_8h"], 0.0001);
    close(&perp["funding_apr"], 0.0001 * 3.0 * 365.0);
    assert_eq!(perp["open_interest_base"], 12_345.6);
    close(&perp["open_interest_usd"], 12_345.6 * (l + 1.0));
    // SOLUSDT funds every 4 h (fundingInfo): its 8 h rate doubles.
    let sol = row(&resp, "binance:SOLUSDT");
    assert_eq!(sol["funding_interval_hours"], 4.0);
    close(&sol["funding_8h"], 0.0002);

    // Hyperliquid: oracle as index, hourly funding, open interest in coins.
    let hl = row(&resp, "hyperliquid:BTC");
    assert_eq!(hl["mark_price"], 90_010.0);
    assert_eq!(hl["index_price"], 90_000.0);
    assert_eq!(hl["funding_interval_hours"], 1.0);
    close(&hl["funding_8h"], 0.0001);
    close(&hl["open_interest_usd"], 1_000.5 * 90_010.0);
    close(&row(&resp, "hyperliquid:SOL")["funding_8h"], -0.00016);
    assert_eq!(
        row(&resp, "hyperliquid:BTC")["daily"]
            .as_array()
            .unwrap()
            .len(),
        341
    );

    // Rule D3: a cutoff before the capture withholds every value.
    let past = snapshot(&t, "2026-12-08T17:00:00Z").await;
    let btc = row(&past, "spot:BTC");
    assert_eq!(btc["state"], "unavailable");
    assert_eq!(btc["reason"], "NOT_KNOWN_AS_OF");
    assert!(btc["last"].is_null() && btc["spark"].as_array().unwrap().is_empty());

    // Within the cadence: served from memory, no new request.
    let before = router.urls().len();
    let again = snapshot(&t, NOW).await;
    assert_eq!(again["refreshing"], false);
    assert_eq!(router.urls().len(), before);

    // 20 s later only the quotes (and not the bars) are refreshed.
    t.clock.advance(jiff::SignedDuration::from_secs(20));
    let later = "2026-12-08T18:00:20Z";
    let resp = settled(&t, later).await;
    assert_eq!(router.count("/fapi/v1/premiumIndex"), 2);
    assert_eq!(router.count("metaAndAssetCtxs"), 2);
    assert_eq!(router.count("/fapi/v1/indexPriceKlines"), 30);
    assert_eq!(router.count("/fapi/v1/openInterest"), 3);
    assert_eq!(row(&resp, "spot:BTC")["known_at"], later);

    // A venue outage marks its rows only, with an honest reason.
    router.hyperliquid_down.store(true, Ordering::SeqCst);
    t.clock.advance(jiff::SignedDuration::from_secs(20));
    let resp = settled(&t, "2026-12-08T18:00:40Z").await;
    let hl = row(&resp, "hyperliquid:ETH");
    // The last good quote stays (captured at 18:00:20), still within the cutoff.
    assert_eq!(hl["state"], "live");
    assert_eq!(row(&resp, "spot:ETH")["state"], "live");
}

#[tokio::test(start_paused = true)]
async fn cryp_venue_down_on_first_ask_gives_a_reason_and_bad_requests_are_refused() {
    let router = Arc::new(Router::default());
    router.hyperliquid_down.store(true, Ordering::SeqCst);
    let t = boot(&router).await;
    let resp = settled(&t, NOW).await;
    let hl = row(&resp, "hyperliquid:BTC");
    assert_eq!(hl["state"], "unavailable");
    assert!(hl["reason"].as_str().is_some_and(|r| !r.is_empty()));
    assert!(hl["last"].is_null());
    assert_eq!(row(&resp, "binance:BTCUSDT")["state"], "live");
    for body in [
        json!({ "universe": "CRYP.OTHER", "as_of": NOW }),
        json!({ "universe": "CRYP.DEFAULT", "as_of": "yesterday" }),
    ] {
        let err = t
            .handle
            .call(ClientRole::Desktop, "market.crypto_snapshot", body)
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
    }
}
