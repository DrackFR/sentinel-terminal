//! The derivatives / FX batch through the real host path (SPEC-0021 Amendment A5):
//! `OMON`, `OVD` and the `OVME` prefill (`market.option_chain`), `FX`
//! (`market.fx_snapshot`), `HYPE`, `DOM` and `TAS` (`market.perp_detail`) and `ALLQ`
//! (`market.all_quotes`), with personal-use sources on and off and the Rule D3 `as_of`
//! cutoff. Synthetic payloads only (never real vendor captures), served by a URL- and
//! body-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Tuesday 2026-12-08, 13:00 in New York.
const NOW: &str = "2026-12-08T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-08T17:00:00Z";
const DAY: i64 = 86_400;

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
        let body = if let Some(symbol) = path.strip_prefix("/v7/finance/options/") {
            options(symbol, query("date").map(|d| d.parse().unwrap()))
        } else if path.ends_with("/v7/finance/quote") {
            quote_batch(&query("symbols").unwrap())
        } else if let Some(rest) = path.strip_prefix("/dados/serie/bcdata.sgs.") {
            sgs(rest.trim_end_matches("/dados"))
        } else if path.ends_with("/fapi/v1/premiumIndex") {
            premium_index()
        } else if path.ends_with("/fapi/v1/fundingInfo") {
            b"[]".to_vec()
        } else if path.ends_with("/info") {
            hl_info(body_json.as_ref().unwrap())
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

// ----------------------------------------------------------------- Yahoo options

/// Listed expiries of the synthetic underlying: 3, 10, 38, 73, 101, 192 and 374 days out.
fn expiries() -> Vec<i64> {
    let base = ts("2026-12-08T00:00:00Z").as_second();
    [3, 10, 38, 73, 101, 192, 374]
        .iter()
        .map(|d| base + d * DAY)
        .collect()
}

/// Strikes 180..=220 step 5 around a spot of 200; vendor IV `0.2 + |K − 200| / 1000`
/// (calls) and `+ 0.01` (puts); calls trade 10 + i, puts 20 + i.
fn options(symbol: &str, date: Option<i64>) -> Vec<u8> {
    if symbol != "XYZ" {
        return serde_json::to_vec(&json!({ "optionChain": { "result": [], "error": null } }))
            .unwrap();
    }
    let exp = date.unwrap_or(expiries()[0]);
    let side = |put: bool| -> Vec<Value> {
        (0..9)
            .map(|i| {
                let k = 180.0 + 5.0 * f64::from(i);
                let iv = 0.2 + (k - 200.0).abs() / 1000.0 + if put { 0.01 } else { 0.0 };
                json!({
                    "contractSymbol": format!("XYZ{exp}{}{k}", if put { "P" } else { "C" }),
                    "strike": k,
                    "bid": if i == 0 && !put { 0.0 } else { 2.0 + f64::from(i) / 10.0 },
                    "ask": 2.2 + f64::from(i) / 10.0,
                    "lastPrice": 2.1,
                    "change": -0.1,
                    "volume": if put { 20 + i } else { 10 + i },
                    "openInterest": 100,
                    "impliedVolatility": iv,
                    "inTheMoney": if put { k > 200.0 } else { k < 200.0 },
                    "lastTradeDate": ts("2026-12-08T17:30:00Z").as_second(),
                    "expiration": exp,
                })
            })
            .collect()
    };
    serde_json::to_vec(&json!({ "optionChain": { "result": [{
        "underlyingSymbol": "XYZ",
        "expirationDates": expiries(),
        "quote": { "regularMarketPrice": 200.0, "regularMarketPreviousClose": 198.0,
                   "regularMarketTime": ts("2026-12-08T17:45:00Z").as_second(),
                   "currency": "USD", "longName": "Xyz Corp" },
        "options": [{ "expirationDate": exp, "calls": side(false), "puts": side(true) }]
    }], "error": null } }))
    .unwrap()
}

// --------------------------------------------------------------- Yahoo quotes / BCB

fn fx_level(symbol: &str) -> Option<f64> {
    Some(match symbol {
        "EURUSD=X" => 1.10,
        "USDBRL=X" => 5.40,
        "EURBRL=X" => 5.94,
        "USDJPY=X" => 150.0,
        "ARSBRL=X" => return None,
        s if s.ends_with("=X") => 2.0,
        "PETR4.SA" => 38.0,
        "PBR-A" => 14.0,
        _ => return None,
    })
}

fn quote_batch(symbols: &str) -> Vec<u8> {
    let rows: Vec<Value> = symbols
        .split(',')
        .filter_map(|s| {
            let px = fx_level(s)?;
            Some(json!({
                "symbol": s,
                "regularMarketPrice": px,
                "regularMarketTime": ts("2026-12-08T17:55:00Z").as_second(),
                "regularMarketPreviousClose": px * 0.99,
                "regularMarketOpen": px * 0.995,
                "regularMarketDayHigh": px * 1.01,
                "regularMarketDayLow": px * 0.98,
                "fiftyTwoWeekHigh": px * 1.2,
                "fiftyTwoWeekLow": px * 0.8,
                "currency": if s.ends_with(".SA") { "BRL" } else { "USD" },
                "gmtOffSetMilliseconds": 0,
            }))
        })
        .collect();
    serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } })).unwrap()
}

fn sgs(code: &str) -> Vec<u8> {
    let rows: &[(&str, &str)] = match code {
        "1" => &[("04/12/2026", "5.3000"), ("07/12/2026", "5.3012")],
        "21619" => &[("04/12/2026", "5.8300"), ("07/12/2026", "5.8313")],
        _ => &[],
    };
    serde_json::to_vec(
        &rows
            .iter()
            .map(|(d, v)| json!({ "data": d, "valor": v }))
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

// ---------------------------------------------------------- Binance / Hyperliquid

fn premium_index() -> Vec<u8> {
    serde_json::to_vec(&json!([
        { "symbol": "BTCUSDT", "markPrice": "90010", "indexPrice": "90000",
          "lastFundingRate": "0.0001", "nextFundingTime": 1, "time": ts(NOW).as_millisecond() },
        { "symbol": "ETHUSDT", "markPrice": "3001", "indexPrice": "3000",
          "lastFundingRate": "0.0002", "nextFundingTime": 1, "time": ts(NOW).as_millisecond() }
    ]))
    .unwrap()
}

fn hl_info(body: &Value) -> Vec<u8> {
    let now_ms = ts(NOW).as_millisecond();
    let v = match body["type"].as_str().unwrap() {
        "metaAndAssetCtxs" => json!([
            { "universe": [{ "name": "BTC", "szDecimals": 5 }, { "name": "HYPE", "szDecimals": 2 }] },
            [
                { "funding": "0.0000125", "openInterest": "1000", "prevDayPx": "89000",
                  "markPx": "90020", "oraclePx": "90005", "dayNtlVlm": "5000000",
                  "premium": "0.0001", "midPx": "90019.5" },
                { "funding": "-0.00001", "openInterest": "200000", "prevDayPx": "30",
                  "markPx": "31", "oraclePx": "31.1", "dayNtlVlm": "100000",
                  "premium": "-0.0002", "midPx": "31.05" }
            ]
        ]),
        "l2Book" => {
            assert_eq!(body["coin"], "BTC");
            json!({ "coin": "BTC", "time": now_ms - 500, "levels": [
                [{ "px": "90019", "sz": "1.5", "n": 3 }, { "px": "90018", "sz": "2", "n": 1 }],
                [{ "px": "90020", "sz": "0.5", "n": 2 }, { "px": "90021", "sz": "4", "n": 6 }]
            ] })
        }
        "recentTrades" => json!([
            { "coin": "BTC", "side": "B", "px": "90020", "sz": "0.1", "time": now_ms - 1_000,
              "hash": "0x0", "tid": 1, "users": ["0xa", "0xb"] },
            { "coin": "BTC", "side": "A", "px": "90019", "sz": "0.3", "time": now_ms - 2_000,
              "hash": "0x0", "tid": 2, "users": ["0xa", "0xb"] }
        ]),
        "fundingHistory" => {
            let start = body["startTime"].as_i64().unwrap();
            assert_eq!(start, now_ms - 7 * 24 * 3_600_000);
            json!([
                { "coin": "BTC", "fundingRate": "0.00001", "premium": "0.0001", "time": now_ms - 7_200_000 },
                { "coin": "BTC", "fundingRate": "0.0000125", "premium": "0.0002", "time": now_ms - 3_600_000 }
            ])
        }
        other => panic!("unexpected info type {other}"),
    };
    serde_json::to_vec(&v).unwrap()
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

/// Asks until the background refresh is over (virtual time).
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

fn chain_req(symbol: &str, expiry: Option<i64>, view: &str, as_of: &str) -> Value {
    json!({ "symbol": symbol, "expiry": expiry, "view": view, "as_of": as_of })
}

fn approx(v: &Value, expected: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"));
    assert!((got - expected).abs() < 1e-9, "{got} vs {expected}");
}

fn find<'a>(list: &'a Value, key: &str, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|r| r[key] == id)
        .unwrap_or_else(|| panic!("{id} missing"))
}

// ---------------------------------------------------------------------- OMON / OVME

#[tokio::test(start_paused = true)]
async fn cmd_omon_option_chain_nearest_and_selected_expiry_with_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("XYZ", None, "chain", NOW),
    )
    .await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "yahoo");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["source"]["known_at"], NOW);
    assert_eq!(resp["underlying"]["price"], 200.0);
    assert_eq!(resp["underlying"]["name"], "Xyz Corp");
    assert_eq!(resp["expiries"], json!(expiries()));
    assert_eq!(resp["expiry"], expiries()[0]);
    let contracts = resp["contracts"].as_array().unwrap();
    assert_eq!(contracts.len(), 18);
    assert!(contracts[..9].iter().all(|c| c["side"] == "call"));
    assert!(contracts[9..].iter().all(|c| c["side"] == "put"));
    // A zero bid is "no bid", never a price of 0.
    assert_eq!(contracts[0]["bid"], Value::Null);
    approx(&contracts[4]["iv"], 0.2);
    assert_eq!(contracts[4]["strike"], 200.0);
    assert_eq!(contracts[13]["volume"], 24.0);
    assert_eq!(router.count("/v7/finance/options/XYZ"), 1);

    // A chosen expiry is its own request and cache entry.
    let second = expiries()[1];
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("XYZ", Some(second), "chain", NOW),
    )
    .await;
    assert_eq!(resp["expiry"], second);
    assert_eq!(router.count(&format!("date={second}")), 1);

    // Rule D3: a cutoff before the capture withholds the chain.
    let resp = call(
        &t,
        "market.option_chain",
        chain_req("XYZ", None, "chain", BEFORE),
    )
    .await;
    assert_eq!(resp["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(resp["contracts"].as_array().unwrap().is_empty());

    // An unknown underlying is an honest upstream reason; B3 is not covered.
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("NOPE", None, "chain", NOW),
    )
    .await;
    assert_eq!(resp["source"]["state"], "unavailable");
    assert!(resp["source"]["reason"].is_string());
    let resp = call(
        &t,
        "market.option_chain",
        chain_req("PETR4.SA", None, "chain", NOW),
    )
    .await;
    // B3 underlyings go to brapi Pro (batch K, `market_board_k.rs`), never to Yahoo;
    // the vault is locked here.
    assert_eq!(resp["source"]["reason"], "VAULT_LOCKED");
    assert_eq!(router.count("PETR4"), 0);

    // Personal-use sources off: no request, NO_SOURCE.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = call(
        &t,
        "market.option_chain",
        chain_req("XYZ", None, "chain", NOW),
    )
    .await;
    assert_eq!(resp["source"]["reason"], "NO_SOURCE");
    assert!(router.urls().is_empty());
    // Bad requests are refused.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.option_chain",
            chain_req("x y", None, "chain", NOW),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_ovme_prefills_spot_strike_iv_and_expiry_from_the_chain() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let third = expiries()[2];
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("XYZ", Some(third), "chain", NOW),
    )
    .await;
    // The OVME inputs: spot, the ATM call's strike, vendor IV and mid, the expiry.
    assert_eq!(resp["underlying"]["price"], 200.0);
    let call = find(&resp["contracts"], "contract", &format!("XYZ{third}C200"));
    assert_eq!(call["strike"], 200.0);
    approx(&call["iv"], 0.2);
    approx(&call["bid"], 2.4);
    approx(&call["ask"], 2.6);
    assert_eq!(resp["expiry"], third);
    let put = find(&resp["contracts"], "contract", &format!("XYZ{third}P210"));
    approx(&put["iv"], 0.22);
    assert_eq!(put["in_the_money"], true);
}

// ------------------------------------------------------------------------------ OVD

#[tokio::test(start_paused = true)]
async fn cmd_ovd_overview_summarizes_volume_open_interest_and_smiles() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("XYZ", None, "overview", NOW),
    )
    .await;
    assert_eq!(resp["view"], "overview");
    assert_eq!(resp["source"]["state"], "live");
    let summaries = resp["summaries"].as_array().unwrap();
    // Every listed expiry is near one target maturity (7…365 days): all seven.
    assert_eq!(summaries.len(), 7);
    assert_eq!(summaries[0]["expiry"], expiries()[0]);
    let s = &summaries[0];
    // Calls trade 10..18, puts 20..28.
    approx(&s["call_volume"], 126.0);
    approx(&s["put_volume"], 216.0);
    approx(&s["call_open_interest"], 900.0);
    // ATM (200): call 0.20, put 0.21.
    approx(&s["atm_iv"], 0.205);
    assert_eq!(s["smile"].as_array().unwrap().len(), 9);
    approx(&s["smile"][0]["put_iv"], 0.23);
    // One request per expiry (the nearest is reused).
    assert_eq!(router.count("/v7/finance/options/XYZ"), 7);
    assert!(resp["contracts"].as_array().unwrap().is_empty());
}

// ------------------------------------------------------------------------------- FX

#[tokio::test(start_paused = true)]
async fn cmd_fx_snapshot_yahoo_pairs_ranges_and_ptax_fallback() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let req = json!({ "universe": "FX.DEFAULT", "as_of": NOW });
    let resp = settled(&t, "market.fx_snapshot", req.clone()).await;
    let rows = &resp["rows"];
    assert_eq!(rows.as_array().unwrap().len(), 17);
    let eur = find(rows, "pair", "EURUSD");
    assert_eq!(eur["state"], "live");
    assert_eq!(eur["source"], "yahoo");
    assert_eq!(eur["personal_use"], true);
    approx(&eur["last"], 1.10);
    approx(&eur["prev_close"], 1.10 * 0.99);
    approx(&eur["year_high"], 1.10 * 1.2);
    approx(&eur["day_low"], 1.10 * 0.98);
    assert_eq!(eur["known_at"], NOW);
    // One batched quote for every pair.
    assert_eq!(router.count("/v7/finance/quote"), 1);
    // A pair Yahoo does not answer has no value (never a guess).
    let ars = find(rows, "pair", "ARSBRL");
    assert_eq!(ars["state"], "unavailable");
    assert_eq!(ars["last"], Value::Null);
    // Rule D3: before the capture, everything is withheld.
    let before = call(
        &t,
        "market.fx_snapshot",
        json!({ "universe": "FX.DEFAULT", "as_of": BEFORE }),
    )
    .await;
    let usd = find(&before["rows"], "pair", "USDBRL");
    assert_eq!(usd["last"], Value::Null);
    assert_eq!(usd["reason"], "NOT_KNOWN_AS_OF");

    // Personal-use sources off: PTAX (keyless, official) for USDBRL, EURBRL and EURUSD.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, "market.fx_snapshot", req).await;
    let rows = &resp["rows"];
    let usd = find(rows, "pair", "USDBRL");
    assert_eq!(usd["state"], "eod");
    assert_eq!(usd["source"], "bcb");
    assert_eq!(usd["personal_use"], false);
    approx(&usd["last"], 5.3012);
    approx(&usd["prev_close"], 5.3);
    assert_eq!(usd["ref_date"], "2026-12-07");
    let eur = find(rows, "pair", "EURUSD");
    approx(&eur["last"], 5.8313 / 5.3012);
    approx(&find(rows, "pair", "EURBRL")["last"], 5.8313);
    let gbp = find(rows, "pair", "GBPUSD");
    assert_eq!(gbp["reason"], "NO_SOURCE");
    assert_eq!(router.count("/v7/finance/quote"), 0);
    assert_eq!(router.count("bcdata.sgs.1/"), 1);
    assert_eq!(router.count("bcdata.sgs.21619/"), 1);
    // A fixing captured after the cutoff is withheld as NOT_KNOWN_AS_OF (the widget re-asks),
    // never reported as "no source".
    let before = call(
        &t,
        "market.fx_snapshot",
        json!({ "universe": "FX.DEFAULT", "as_of": BEFORE }),
    )
    .await;
    let usd = find(&before["rows"], "pair", "USDBRL");
    assert_eq!(usd["last"], Value::Null);
    assert_eq!(usd["reason"], "NOT_KNOWN_AS_OF");
    assert_eq!(
        find(&before["rows"], "pair", "GBPUSD")["reason"],
        "NO_SOURCE"
    );
}

// ------------------------------------------------------------------ HYPE / DOM / TAS

fn perp_req(coin: &str, as_of: &str) -> Value {
    json!({ "venue": "hyperliquid", "coin": coin, "as_of": as_of })
}

#[tokio::test(start_paused = true)]
async fn cmd_hype_perp_detail_context_funding_and_cutoff() {
    let router = Arc::new(Router::default());
    // The venue is free and keyless: personal-use sources stay off.
    let t = boot(&router, false).await;
    let resp = settled(&t, "market.perp_detail", perp_req("BTC", NOW)).await;
    assert_eq!(resp["state"], "live");
    approx(&resp["mark"], 90_020.0);
    approx(&resp["oracle"], 90_005.0);
    approx(&resp["funding_rate"], 0.000_012_5);
    approx(&resp["funding_8h"], 0.000_1);
    approx(&resp["funding_apr"], 0.000_012_5 * 24.0 * 365.0);
    approx(&resp["open_interest_usd"], 1_000.0 * 90_020.0);
    approx(&resp["day_notional_volume"], 5_000_000.0);
    assert_eq!(resp["known_at"], NOW);
    let funding = resp["funding"].as_array().unwrap();
    assert_eq!(funding.len(), 2);
    assert!(funding[0]["at_ms"].as_i64() < funding[1]["at_ms"].as_i64());
    approx(&funding[1]["rate"], 0.000_012_5);
    // Rule D3.
    let before = call(&t, "market.perp_detail", perp_req("BTC", BEFORE)).await;
    assert_eq!(before["reason"], "NOT_KNOWN_AS_OF");
    assert!(before["bids"].as_array().unwrap().is_empty());
    assert!(before["funding"].as_array().unwrap().is_empty());
    // Unknown venue / coin shapes are refused.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.perp_detail",
            json!({ "venue": "dex", "coin": "BTC", "as_of": NOW }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_dom_book_levels_best_first() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, "market.perp_detail", perp_req("BTC", NOW)).await;
    let bids = resp["bids"].as_array().unwrap();
    let asks = resp["asks"].as_array().unwrap();
    assert_eq!((bids.len(), asks.len()), (2, 2));
    approx(&bids[0]["px"], 90_019.0);
    approx(&asks[0]["px"], 90_020.0);
    approx(&asks[1]["sz"], 4.0);
    assert_eq!(asks[1]["n"], 6);
    assert_eq!(resp["book_known_at"], NOW);
    assert_eq!(resp["book_at"], "2026-12-08T17:59:59.5Z");
    assert_eq!(router.count(r#""type":"l2Book""#), 1);
}

#[tokio::test(start_paused = true)]
async fn cmd_tas_trades_newest_first_without_counterparties() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, "market.perp_detail", perp_req("BTC", NOW)).await;
    let trades = resp["trades"].as_array().unwrap();
    assert_eq!(trades.len(), 2);
    assert_eq!(trades[0]["buy"], true);
    approx(&trades[1]["sz"], 0.3);
    assert!(trades[0]["at_ms"].as_i64() > trades[1]["at_ms"].as_i64());
    assert!(trades[0].get("users").is_none());
    assert_eq!(resp["trades_known_at"], NOW);
}

// ----------------------------------------------------------------------------- ALLQ

#[tokio::test(start_paused = true)]
async fn cmd_allq_crypto_venues_and_equity_cross_listing() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        "market.all_quotes",
        json!({ "symbol": "BTC", "asset_class": "crypto", "as_of": NOW }),
    )
    .await;
    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["kind"], "spot_index");
    approx(&rows[0]["last"], 90_000.0);
    assert_eq!(rows[1]["kind"], "perp");
    approx(&rows[1]["mark"], 90_010.0);
    approx(&rows[1]["funding_8h"], 0.0001);
    assert_eq!(rows[2]["venue"], "hyperliquid");
    approx(&rows[2]["last"], 90_020.0);
    approx(&rows[2]["funding_8h"], 0.0001);
    assert!(rows.iter().all(|r| r["personal_use"] == false));
    // A coin Binance does not list.
    let resp = settled(
        &t,
        "market.all_quotes",
        json!({ "symbol": "HYPE", "asset_class": "crypto", "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["rows"][0]["reason"], "NOT_LISTED");
    approx(&resp["rows"][2]["last"], 31.0);

    // Equity: the B3 share and its NYSE ADR (2 shares each), with USDBRL for parity.
    let resp = settled(
        &t,
        "market.all_quotes",
        json!({ "symbol": "PETR4", "asset_class": "equity", "as_of": NOW }),
    )
    .await;
    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows[0]["instrument"], "PETR4.SA");
    assert_eq!(rows[0]["currency"], "BRL");
    approx(&rows[0]["last"], 38.0);
    assert_eq!(rows[1]["instrument"], "PBR-A");
    approx(&rows[1]["shares_per_unit"], 2.0);
    assert_eq!(rows[1]["personal_use"], true);
    approx(&resp["usd_brl"], 5.40);
    // Rule D3.
    let before = call(
        &t,
        "market.all_quotes",
        json!({ "symbol": "PETR4", "asset_class": "equity", "as_of": BEFORE }),
    )
    .await;
    assert_eq!(before["rows"][0]["reason"], "NOT_KNOWN_AS_OF");
    assert_eq!(before["usd_brl"], Value::Null);

    // Personal use off: equities have no source, crypto venues still answer.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = call(
        &t,
        "market.all_quotes",
        json!({ "symbol": "PETR4", "asset_class": "equity", "as_of": NOW }),
    )
    .await;
    assert!(resp["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["reason"] == "NO_SOURCE"));
    assert_eq!(router.count("/v7/finance/quote"), 0);
}
