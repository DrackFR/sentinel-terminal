//! Market monitors batch A through the real host path (SPEC-0021 Amendment A3):
//! `GLCO` (`market.index_snapshot` on `GLCO.DEFAULT`), `MOST` (`market.movers`), `IMAP`
//! (`market.heatmap`) and `GRID` (`market.bars`), with personal-use sources on (Yahoo +
//! the TradingView screener) and off (no request, honest reasons, the keyed FRED spot
//! fallback), and the Rule D3 `as_of` cutoff. Synthetic payloads only (never real vendor
//! captures), served by a URL- and body-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Tuesday 2026-12-08, 13:00 in New York.
const NOW: &str = "2026-12-08T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-08T17:00:00Z";

/// Routes Yahoo, TradingView and FRED requests to synthetic bodies and records them.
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
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        let mut text = url.to_string();
        let body_json: Option<Value> = req.json_body().map(|b| serde_json::from_slice(b).unwrap());
        if let Some(b) = &body_json {
            text.push(' ');
            text.push_str(&b.to_string());
        }
        self.seen.lock().unwrap().push(text);
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let path = url.path().to_owned();
        let body = if path.ends_with("/v7/finance/quote") {
            quote_batch(&query("symbols").unwrap())
        } else if let Some(symbol) = path.strip_prefix("/v8/finance/chart/") {
            let symbol = symbol.replace("%5E", "^").replace("%3D", "=");
            match (query("range").as_deref(), query("interval").as_deref()) {
                (_, Some("15m")) => intraday_chart(&symbol),
                (Some("2y"), Some("1d")) => daily_long(&symbol),
                (Some("1d"), Some("5m")) => grid_intraday(&symbol),
                (Some("1y"), Some("1d")) => grid_daily(&symbol),
                _ => Vec::new(),
            }
        } else if path.ends_with("/fred/series/observations") {
            fred_page(&query("series_id").unwrap())
        } else if path.ends_with("/scan") {
            scan(&path, body_json.as_ref().unwrap())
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

fn unix(at: &str) -> i64 {
    ts(at).as_second()
}

// ------------------------------------------------------------------- Yahoo fixtures

/// Synthetic last price of a symbol: the long daily series ends at 359 (prev close 358).
fn level(symbol: &str) -> f64 {
    if symbol == "CL=F" {
        360.0
    } else {
        400.0 + symbol.bytes().map(f64::from).sum::<f64>() / 10.0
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
                "regularMarketPreviousClose": 358.0,
                "regularMarketOpen": 357.0,
                "regularMarketDayHigh": px + 1.0,
                "regularMarketDayLow": 356.0,
                "exchangeDataDelayedBy": 10,
                "exchangeTimezoneName": "America/New_York",
                "gmtOffSetMilliseconds": -18_000_000,
            })
        })
        .collect();
    serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } })).unwrap()
}

fn chart(symbol: &str, meta_extra: Value, rows: &[(i64, f64, f64)]) -> Vec<u8> {
    let timestamps: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let opens: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let closes: Vec<f64> = rows.iter().map(|r| r.2).collect();
    let mut meta = json!({ "currency": "USD", "symbol": symbol, "gmtoffset": -18_000,
        "exchangeTimezoneName": "America/New_York", "instrumentType": "FUTURE",
        "regularMarketPrice": level(symbol),
        "regularMarketTime": unix("2026-12-08T17:45:00Z") });
    if let (Some(m), Some(extra)) = (meta.as_object_mut(), meta_extra.as_object()) {
        m.extend(extra.clone());
    }
    serde_json::to_vec(&json!({ "chart": { "result": [{
        "meta": meta,
        "timestamp": timestamps,
        "indicators": { "quote": [{
            "open": opens, "high": closes, "low": opens, "close": closes,
            "volume": closes.iter().map(|_| 0.0).collect::<Vec<_>>()
        }] }
    }], "error": null } }))
    .unwrap()
}

/// Three sessions of 15-minute closes (the `2D` sparkline).
fn intraday_chart(symbol: &str) -> Vec<u8> {
    let mut rows = Vec::new();
    for (day, base) in [
        ("2026-12-04", 350.0),
        ("2026-12-07", 355.0),
        ("2026-12-08", 359.0),
    ] {
        for (i, minute) in ["14:30", "14:45", "15:00", "15:15"].iter().enumerate() {
            let px = base + i as f64;
            rows.push((unix(&format!("{day}T{minute}:00Z")), px, px));
        }
    }
    chart(symbol, json!({}), &rows)
}

/// 260 weekday closes ending on the 2026-12-08 session: close `100 + i`, so the prior
/// session closes are 100..=358 and the session's partial bar is 359.
fn daily_long(symbol: &str) -> Vec<u8> {
    let mut dates: Vec<Date> = Vec::new();
    let mut day = d(2026, 12, 8);
    while dates.len() < 260 {
        if day.weekday().to_monday_one_offset() <= 5 {
            dates.push(day);
        }
        day = day.checked_sub(1.day()).unwrap();
    }
    dates.reverse();
    let rows: Vec<(i64, f64, f64)> = dates
        .iter()
        .enumerate()
        .map(|(i, date)| {
            let px = 100.0 + i as f64;
            (unix(&format!("{date}T14:30:00Z")), px, px)
        })
        .collect();
    chart(symbol, json!({}), &rows)
}

/// A `1D` mini chart: four 5-minute bars, previous session close 99.
fn grid_intraday(symbol: &str) -> Vec<u8> {
    let rows: Vec<(i64, f64, f64)> = ["14:30", "14:35", "14:40", "17:55"]
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let px = 100.0 + i as f64;
            (unix(&format!("2026-12-08T{m}:00Z")), px, px + 0.5)
        })
        .collect();
    chart(symbol, json!({ "previousClose": 99.0 }), &rows)
}

/// A `1Y` mini chart: three daily bars.
fn grid_daily(symbol: &str) -> Vec<u8> {
    let rows = [
        (unix("2025-12-09T14:30:00Z"), 80.0, 81.0),
        (unix("2026-06-09T14:30:00Z"), 90.0, 91.0),
        (unix("2026-12-08T14:30:00Z"), 100.0, 101.0),
    ];
    chart(symbol, json!({}), &rows)
}

/// One ALFRED page of a spot series (first published the next day).
fn fred_page(_series: &str) -> Vec<u8> {
    let obs: Vec<Value> = [
        ("2025-12-31", "2026-01-02", 60.0),
        ("2026-12-03", "2026-12-04", 70.0),
        ("2026-12-04", "2026-12-07", 71.0),
    ]
    .iter()
    .map(|(date, rt, v)| {
        json!({ "realtime_start": rt, "realtime_end": "9999-12-31", "date": date,
                "value": format!("{v:.2}") })
    })
    .collect();
    serde_json::to_vec(
        &json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs }),
    )
    .unwrap()
}

// ------------------------------------------------------------- TradingView fixtures

/// One synthetic listing.
struct Listing {
    symbol: &'static str,
    chg: f64,
    perf_w: f64,
    traded: f64,
    close: f64,
    float_shares: f64,
    sector: &'static str,
    industry: &'static str,
}

const fn listing(
    symbol: &'static str,
    chg: f64,
    perf_w: f64,
    traded: f64,
    sector: &'static str,
    industry: &'static str,
) -> Listing {
    Listing {
        symbol,
        chg,
        perf_w,
        traded,
        close: 50.0,
        float_shares: 1e9,
        sector,
        industry,
    }
}

const US: [Listing; 5] = [
    listing(
        "NASDAQ:AAA",
        8.0,
        -1.0,
        5e8,
        "Electronic Technology",
        "Semiconductors",
    ),
    listing(
        "NYSE:BBB",
        3.0,
        10.0,
        9e8,
        "Finance",
        "Real Estate Investment Trusts",
    ),
    listing(
        "NASDAQ:CCC",
        -6.0,
        2.0,
        1e8,
        "Health Technology",
        "Pharmaceuticals: Major",
    ),
    listing(
        "NYSE:DDD",
        -1.0,
        -4.0,
        2e9,
        "Energy Minerals",
        "Integrated Oil",
    ),
    listing(
        "NASDAQ:EEE",
        0.0,
        0.0,
        3e9,
        "Miscellaneous",
        "Investment Managers",
    ),
];

const BR: [Listing; 3] = [
    listing(
        "BMFBOVESPA:PETR4",
        2.0,
        1.0,
        9e8,
        "Energy Minerals",
        "Integrated Oil",
    ),
    // A fractional lot: never ranked.
    listing(
        "BMFBOVESPA:PETR4F",
        9.0,
        9.0,
        1e6,
        "Energy Minerals",
        "Integrated Oil",
    ),
    listing(
        "BMFBOVESPA:VALE3",
        -3.0,
        -2.0,
        8e8,
        "Non-Energy Minerals",
        "Steel",
    ),
];

fn cell(l: &Listing, column: &str) -> Value {
    let ticker = l.symbol.split_once(':').unwrap().1;
    match column {
        "name" => json!(ticker),
        "description" => json!(format!("{ticker} Corp")),
        "close" => json!(l.close),
        "change" => json!(l.chg),
        "volume" => json!(l.traded / l.close),
        "Value.Traded" => json!(l.traded),
        "market_cap_basic" => json!(1e11),
        "float_shares_outstanding" => json!(l.float_shares),
        "total_shares_outstanding" => json!(l.float_shares * 1.1),
        "currency" => json!("USD"),
        "sector" => json!(l.sector),
        "industry" => json!(l.industry),
        "update_mode" => json!("delayed_streaming_900"),
        "Perf.W" => json!(l.perf_w),
        "Perf.1M" => json!(l.perf_w * 2.0),
        "Perf.YTD" => json!(l.chg * 3.0),
        "relative_volume_10d_calc" => json!(1.5),
        "type" => json!("stock"),
        _ => Value::Null,
    }
}

fn scan(path: &str, body: &Value) -> Vec<u8> {
    let columns: Vec<String> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_owned())
        .collect();
    let rows: Vec<Value> = if let Some(tickers) = body["symbols"]["tickers"].as_array() {
        // The index level: one row per known index ticker.
        tickers
            .iter()
            .filter(|t| t.as_str() == Some("SP:SPX"))
            .map(|t| {
                let d: Vec<Value> = columns
                    .iter()
                    .map(|c| match c.as_str() {
                        "name" => json!("SPX"),
                        "close" => json!(6_000.0),
                        "change" => json!(0.5),
                        _ => Value::Null,
                    })
                    .collect();
                json!({ "s": t, "d": d })
            })
            .collect()
    } else {
        let listings: &[Listing] = if path.starts_with("/brazil") {
            &BR
        } else {
            &US
        };
        listings
            .iter()
            .map(|l| {
                let d: Vec<Value> = columns.iter().map(|c| cell(l, c)).collect();
                json!({ "s": l.symbol, "d": d })
            })
            .collect()
    };
    serde_json::to_vec(&json!({ "totalCount": rows.len(), "data": rows })).unwrap()
}

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>, personal_use: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    setup.boot().await
}

async fn call(t: &TestHost, op: &str, body: Value) -> Value {
    t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
}

/// Asks until the background refresh is over (virtual time; the provider limiters pace
/// the requests).
async fn settled(t: &TestHost, op: &str, body: Value) -> Value {
    for _ in 0..400 {
        let resp = call(t, op, body.clone()).await;
        if resp["refreshing"] == json!(false) {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("{op} never settled");
}

fn find<'a>(list: &'a Value, key: &str, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|r| r[key] == id)
        .unwrap_or_else(|| panic!("{id} missing"))
}

fn glco(as_of: &str) -> Value {
    json!({ "universe": "GLCO.DEFAULT", "as_of": as_of })
}

fn movers(market: &str, window: &str, as_of: &str) -> Value {
    json!({ "market": market, "window": window, "n": 5, "as_of": as_of })
}

fn approx(v: &Value, expected: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"));
    assert!((got - expected).abs() < 1e-9, "{got} vs {expected}");
}

// --------------------------------------------------------------------------- GLCO

#[tokio::test(start_paused = true)]
async fn cmd_glco_commodities_snapshot_bases_averages_and_fred_spot_fallback() {
    // ---- personal-use sources on: every contract from Yahoo, one batched quote -------
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, "market.index_snapshot", glco(NOW)).await;
    assert_eq!(resp["universe"], "GLCO.DEFAULT");
    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 26);
    assert_eq!(rows[0]["index_id"], "cmd:CL");
    assert_eq!(rows[25]["index_id"], "cmd:GF");
    assert!(rows
        .iter()
        .all(|r| r["state"] == "live" && r["personal_use"] == true));
    assert_eq!(router.count("/v7/finance/quote"), 1);
    assert_eq!(
        router.count("CL%3DF%2CBZ%3DF") + router.count("CL=F,BZ=F"),
        1
    );
    assert_eq!(router.count("interval=15m"), 26);
    assert_eq!(router.count("range=2y"), 26);
    assert_eq!(router.count("stlouisfed"), 0);
    assert_eq!(router.count("scanner"), 0, "GLCO never asks the screener");

    let cl = find(&resp["rows"], "index_id", "cmd:CL");
    assert_eq!(cl["source"], "yahoo");
    assert_eq!(cl["last"], 360.0);
    assert_eq!(cl["prev_close"], 358.0);
    assert_eq!(cl["delay_minutes"], 10);
    assert_eq!(cl["known_at"], NOW);
    // Bases from the 259 prior session closes 100..=358.
    assert_eq!(cl["close_5d"], 354.0);
    approx(&cl["ma_50"], 333.5);
    approx(&cl["ma_200"], 258.5);
    assert_eq!(cl["spark_interval"], "15m");
    assert_eq!(cl["spark"].as_array().unwrap().len(), 8);

    // Served from memory within the cadence.
    let before = router.urls().len();
    call(&t, "market.index_snapshot", glco(NOW)).await;
    assert_eq!(router.urls().len(), before);

    // Rule D3: a cutoff before the capture withholds every value.
    let past = call(&t, "market.index_snapshot", glco(BEFORE)).await;
    let cl = find(&past["rows"], "index_id", "cmd:CL");
    assert_eq!(cl["state"], "unavailable");
    assert_eq!(cl["reason"], "NOT_KNOWN_AS_OF");
    assert!(cl["last"].is_null());
    drop(t);

    // ---- personal-use sources off: FRED spot EOD for WTI, Brent and Henry Hub --------
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    t.unlock().await;
    t.put_key("fred_alfred", CANARY).await;
    let resp = settled(&t, "market.index_snapshot", glco(NOW)).await;
    assert_eq!(router.count("finance.yahoo"), 0, "Yahoo stays off");
    assert_eq!(router.count("stlouisfed"), 3);
    for id in ["cmd:CL", "cmd:BZ", "cmd:NG"] {
        let row = find(&resp["rows"], "index_id", id);
        assert_eq!(row["state"], "eod", "{id}");
        assert_eq!(row["source"], "fred_alfred");
        assert_eq!(row["personal_use"], false);
        assert_eq!(row["last"], 71.0);
        assert_eq!(row["prev_close"], 70.0);
    }
    let gold = find(&resp["rows"], "index_id", "cmd:GC");
    assert_eq!(gold["state"], "unavailable");
    assert_eq!(gold["reason"], "NO_SOURCE");
    assert!(!resp.to_string().contains(CANARY));

    // Another universe is refused.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.index_snapshot",
            json!({ "universe": "GLCO.CURVE", "as_of": NOW }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

// --------------------------------------------------------------------------- MOST

fn picks(resp: &Value, class: &str, direction: &str) -> Vec<String> {
    resp["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["asset_class"] == class && r["direction"] == direction)
        .map(|r| r["symbol"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn cmd_most_movers_rank_equities_and_commodities_per_window() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, "market.movers", movers("US", "1D", NOW)).await;
    assert_eq!(resp["market"], "US");
    // One scanner call for the whole market, with the liquidity floor and US listings.
    assert_eq!(router.count("scanner.tradingview.com/america/scan"), 1);
    let scan = router
        .urls()
        .into_iter()
        .find(|u| u.contains("/america/scan"))
        .unwrap();
    for part in [
        r#""left":"market_cap_basic","operation":"egreater","right":2000000000.0"#,
        r#""left":"is_primary","operation":"equal","right":true"#,
        r#""sortBy":"Value.Traded""#,
        r#""to_currency":"usd""#,
    ] {
        assert!(scan.contains(part), "{part} missing in {scan}");
    }
    let equity = find(&resp["classes"], "asset_class", "equity");
    assert_eq!(equity["source"]["state"], "live");
    assert_eq!(equity["source"]["source"], "tradingview");
    assert_eq!(equity["source"]["personal_use"], true);
    assert_eq!(equity["source"]["delay_minutes"], 15);
    assert_eq!(equity["source"]["known_at"], NOW);
    assert_eq!(equity["universe_size"], 5);
    assert_eq!(picks(&resp, "equity", "gainers"), ["AAA", "BBB"]);
    assert_eq!(picks(&resp, "equity", "losers"), ["CCC", "DDD"]);
    assert_eq!(
        picks(&resp, "equity", "active"),
        ["EEE", "DDD", "BBB", "AAA", "CCC"]
    );
    let aaa = find(&resp["rows"], "symbol", "AAA");
    assert_eq!(aaa["instrument"], "tv:NASDAQ:AAA");
    assert_eq!(aaa["name"], "AAA Corp");
    assert_eq!(aaa["chg_pct"], 8.0);
    approx(&aaa["net"], 50.0 - 50.0 / 1.08);
    // Commodity movers come from the GLCO snapshot (every contract +0.56 % on the day).
    let commodity = find(&resp["classes"], "asset_class", "commodity");
    assert_eq!(commodity["source"]["source"], "yahoo");
    assert_eq!(picks(&resp, "commodity", "gainers").len(), 5);
    assert!(picks(&resp, "commodity", "losers").is_empty());

    // 5D ranks the one-week performance; the market snapshot is reused (no new scan).
    let week = call(&t, "market.movers", movers("US", "5D", NOW)).await;
    assert_eq!(picks(&week, "equity", "gainers"), ["BBB", "CCC"]);
    assert_eq!(picks(&week, "equity", "losers"), ["DDD", "AAA"]);
    assert_eq!(router.count("/america/scan"), 1);

    // B3: preferred lines kept, fractional lots dropped, no primary-listing filter.
    let br = settled(&t, "market.movers", movers("BR", "1D", NOW)).await;
    assert_eq!(picks(&br, "equity", "gainers"), ["PETR4"]);
    assert_eq!(picks(&br, "equity", "losers"), ["VALE3"]);
    let br_scan = router
        .urls()
        .into_iter()
        .find(|u| u.contains("/brazil/scan"))
        .unwrap();
    assert!(!br_scan.contains("is_primary"), "{br_scan}");

    // Rule D3: a cutoff before the capture withholds the class.
    let past = call(&t, "market.movers", movers("US", "1D", BEFORE)).await;
    let equity = find(&past["classes"], "asset_class", "equity");
    assert_eq!(equity["source"]["state"], "unavailable");
    assert_eq!(equity["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(picks(&past, "equity", "gainers").is_empty());

    // Bad requests are refused.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.movers",
            json!({ "market": "US", "window": "2W", "n": 5, "as_of": NOW }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
    drop(t);

    // ---- personal-use sources off: no request, honest empty equity class ------------
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, "market.movers", movers("US", "1D", NOW)).await;
    let equity = find(&resp["classes"], "asset_class", "equity");
    assert_eq!(equity["source"]["state"], "unavailable");
    assert_eq!(equity["source"]["reason"], "NO_SOURCE");
    assert!(picks(&resp, "equity", "gainers").is_empty());
    let commodity = find(&resp["classes"], "asset_class", "commodity");
    assert_eq!(commodity["source"]["state"], "unavailable");
    assert!(
        router.urls().is_empty(),
        "no request without a source: {:?}",
        router.urls()
    );
}

// --------------------------------------------------------------------------- IMAP

#[tokio::test(start_paused = true)]
async fn cmd_imap_heatmap_members_sectors_sizes_and_index_move() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let body = json!({ "index": "SPX", "as_of": NOW });
    let resp = settled(&t, "market.heatmap", body.clone()).await;
    assert_eq!(resp["index"], "SPX");
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["index_chg_pct"], 0.5);
    // One members scan restricted to the index's symbol set, one index-level scan.
    let urls = router.urls();
    let members = urls
        .iter()
        .find(|u| u.contains("SYML:SP;SPX"))
        .expect("symbol-set scan");
    assert!(members.contains("/america/scan"));
    assert!(urls
        .iter()
        .any(|u| u.contains("/global/scan") && u.contains(r#""tickers":["SP:SPX"]"#)));
    assert_eq!(router.count("/scan"), 2);

    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    let aaa = find(&resp["rows"], "symbol", "AAA");
    assert_eq!(aaa["sector"], "Technology");
    assert_eq!(aaa["industry"], "Semiconductors");
    assert_eq!(aaa["chg_pct"], 8.0);
    approx(&aaa["chg_vs_index_pct"], 7.5);
    assert_eq!(aaa["ytd_pct"], 24.0);
    assert_eq!(aaa["rel_volume"], 1.5);
    // Size = last × float shares of this share class.
    assert_eq!(aaa["mcap"], 5e10);
    assert_eq!(
        find(&resp["rows"], "symbol", "BBB")["sector"],
        "Real Estate"
    );
    assert_eq!(find(&resp["rows"], "symbol", "EEE")["sector"], "Other");

    // Cached within the cadence; a past cutoff withholds the map.
    call(&t, "market.heatmap", body).await;
    assert_eq!(router.count("/scan"), 2);
    let past = call(
        &t,
        "market.heatmap",
        json!({ "index": "SPX", "as_of": BEFORE }),
    )
    .await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["rows"].as_array().unwrap().is_empty());

    // Ibovespa scans the brazil path with its own set.
    let ibov = settled(
        &t,
        "market.heatmap",
        json!({ "index": "IBOV", "as_of": NOW }),
    )
    .await;
    assert!(router
        .urls()
        .iter()
        .any(|u| u.contains("/brazil/scan") && u.contains("SYML:BMFBOVESPA;IBOV")));
    assert_eq!(ibov["rows"].as_array().unwrap().len(), 3);
    assert!(
        ibov["index_chg_pct"].is_null(),
        "no fixture level: no index move"
    );
    assert!(find(&ibov["rows"], "symbol", "PETR4")["chg_vs_index_pct"].is_null());
    drop(t);

    // ---- personal-use sources off ----------------------------------------------------
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = call(
        &t,
        "market.heatmap",
        json!({ "index": "SPX", "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["source"]["state"], "unavailable");
    assert_eq!(resp["source"]["reason"], "NO_SOURCE");
    assert!(router.urls().is_empty());
}

// --------------------------------------------------------------------------- GRID

#[tokio::test(start_paused = true)]
async fn cmd_grid_bars_for_a_page_with_ranges_cutoff_and_unknown_ids() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let page = json!(["idx:SPX", "cmd:CL", "us:AAPL", "br:PETR4", "zz:NOPE"]);
    let resp = settled(
        &t,
        "market.bars",
        json!({ "instruments": page, "range": "1D", "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["range"], "1D");
    let series = resp["series"].as_array().unwrap();
    assert_eq!(series.len(), 5);
    let order: Vec<&str> = series
        .iter()
        .map(|s| s["instrument"].as_str().unwrap())
        .collect();
    assert_eq!(
        order,
        ["idx:SPX", "cmd:CL", "us:AAPL", "br:PETR4", "zz:NOPE"]
    );
    // One 5-minute chart per known instrument; the host maps ids to vendor symbols.
    assert_eq!(router.count("interval=5m"), 4);
    assert_eq!(router.count("/chart/AAPL?"), 1);
    assert_eq!(router.count("/chart/PETR4.SA?"), 1);
    let spx = &series[0];
    assert_eq!(spx["source"]["state"], "live");
    assert_eq!(spx["source"]["personal_use"], true);
    assert_eq!(spx["interval"], "5m");
    assert_eq!(spx["base_close"], 99.0);
    let bars = spx["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 4);
    assert_eq!(bars[0]["at"], unix("2026-12-08T14:30:00Z"));
    assert_eq!(bars[3]["close"], 103.5);
    assert_eq!(spx["last"], 103.5);
    let nope = &series[4];
    assert_eq!(nope["source"]["state"], "unavailable");
    assert_eq!(nope["source"]["reason"], "UNKNOWN_INSTRUMENT");
    assert!(nope["bars"].as_array().unwrap().is_empty());

    // Cached within the cadence.
    let before = router.urls().len();
    call(
        &t,
        "market.bars",
        json!({ "instruments": ["idx:SPX"], "range": "1D", "as_of": NOW }),
    )
    .await;
    assert_eq!(router.urls().len(), before);

    // Rule D3: a cutoff before the capture withholds the series.
    let past = call(
        &t,
        "market.bars",
        json!({ "instruments": ["idx:SPX"], "range": "1D", "as_of": BEFORE }),
    )
    .await;
    assert_eq!(past["series"][0]["source"]["reason"], "NOT_KNOWN_AS_OF");

    // 1Y: daily bars, the change base is the range's first open.
    let year = settled(
        &t,
        "market.bars",
        json!({ "instruments": ["cmd:GC"], "range": "1Y", "as_of": NOW }),
    )
    .await;
    let gc = &year["series"][0];
    assert_eq!(gc["interval"], "1d");
    assert_eq!(gc["base_close"], 80.0);
    assert_eq!(gc["bars"].as_array().unwrap().len(), 3);
    assert_eq!(
        router.count("/chart/GC%3DF?range=1y") + router.count("/chart/GC=F?range=1y"),
        1
    );

    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.bars",
            json!({ "instruments": ["idx:SPX"], "range": "2Y", "as_of": NOW }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
    drop(t);

    // ---- personal-use sources off ----------------------------------------------------
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = call(
        &t,
        "market.bars",
        json!({ "instruments": ["idx:SPX"], "range": "1D", "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["series"][0]["source"]["reason"], "NO_SOURCE");
    assert!(router.urls().is_empty());
}
