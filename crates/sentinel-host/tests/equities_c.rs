//! Equities batch C through the real host path: `equity.summary` (`ANR`, `EE`, `EEG`,
//! `ERN`, `DVD`, `HDS`, `SI`) and `equity.screen` (`EQS`), with personal-use sources on
//! (Yahoo quoteSummary + chart dividends, the TradingView screener) and off (no request,
//! `NO_SOURCE`), the Rule D3 `as_of` cutoff and the B3 coverage limits. Synthetic payloads
//! only (never real vendor captures), served by a URL- and body-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{
    BoxFuture, GatewayRequest, HeadObserver, HttpTransport, RawResponse,
};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test.
const NOW: &str = "2026-12-08T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-08T17:00:00Z";

/// Routes Yahoo (cookie, crumb, quoteSummary, chart) and TradingView requests.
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

    fn respond(&self, req: &GatewayRequest) -> RawResponse {
        let url = req.resolved_url();
        let mut text = url.to_string();
        let body_json: Option<Value> = req.json_body().map(|b| serde_json::from_slice(b).unwrap());
        if let Some(b) = &body_json {
            text.push(' ');
            text.push_str(&b.to_string());
        }
        self.seen.lock().unwrap().push(text);
        let path = url.path().to_owned();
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
        let body = if path.ends_with("/v1/test/getcrumb") {
            b"synthCrumb1".to_vec()
        } else if let Some(symbol) = path.strip_prefix("/v10/finance/quoteSummary/") {
            assert_eq!(query("crumb").as_deref(), Some("synthCrumb1"));
            summary(&symbol.replace("%2E", "."))
        } else if let Some(symbol) = path.strip_prefix("/v8/finance/chart/") {
            assert_eq!(query("events").as_deref(), Some("div,splits"));
            dividends_chart(&symbol.replace("%2E", "."))
        } else if path.ends_with("/scan") {
            scan(&path, body_json.as_ref().unwrap())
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

fn unix(at: &str) -> i64 {
    ts(at).as_second()
}

fn raw(v: f64) -> Value {
    json!({ "raw": v, "fmt": format!("{v}") })
}

fn day(at: &str) -> Value {
    json!({ "raw": unix(&format!("{at}T00:00:00Z")), "fmt": at })
}

// ------------------------------------------------------------- Yahoo quoteSummary fixtures

/// A synthetic quoteSummary answer. `SYNTHUS` (US) carries every module; `SYNB3.SA` (B3)
/// carries no short interest, a thin consensus and no broker actions.
fn summary(symbol: &str) -> Vec<u8> {
    let result = match symbol {
        "SYNTHUS" => json!({
            "price": { "longName": "Synthetic Devices Inc.", "currency": "USD",
                       "regularMarketPrice": raw(200.0) },
            "summaryDetail": { "dividendRate": raw(1.0), "dividendYield": raw(0.005),
                "trailingAnnualDividendRate": raw(0.96), "trailingAnnualDividendYield": raw(0.0048),
                "payoutRatio": raw(0.15), "fiveYearAvgDividendYield": raw(0.6),
                "exDividendDate": day("2026-11-10") },
            "financialData": { "currentPrice": raw(200.0), "targetMeanPrice": raw(230.0),
                "targetMedianPrice": raw(232.0), "targetHighPrice": raw(280.0),
                "targetLowPrice": raw(170.0), "numberOfAnalystOpinions": raw(40.0),
                "recommendationKey": "buy", "recommendationMean": raw(1.9),
                "financialCurrency": "USD" },
            "defaultKeyStatistics": { "sharesShort": raw(12_000_000.0),
                "sharesShortPriorMonth": raw(10_000_000.0), "shortRatio": raw(1.5),
                "shortPercentOfFloat": raw(0.008), "sharesPercentSharesOut": raw(0.0075),
                "dateShortInterest": day("2026-11-14"),
                "sharesShortPreviousMonthDate": day("2026-10-15"),
                "floatShares": raw(1_500_000_000.0), "sharesOutstanding": raw(1_600_000_000.0) },
            "recommendationTrend": { "trend": [
                { "period": "0m", "strongBuy": 10, "buy": 20, "hold": 8, "sell": 1, "strongSell": 1 },
                { "period": "-1m", "strongBuy": 9, "buy": 19, "hold": 10, "sell": 2, "strongSell": 0 } ] },
            "upgradeDowngradeHistory": { "history": [
                { "epochGradeDate": unix("2026-10-01T12:00:00Z"), "firm": "Firm A",
                  "toGrade": "Hold", "fromGrade": "Buy", "action": "down",
                  "currentPriceTarget": 190.0, "priorPriceTarget": 240.0 },
                { "epochGradeDate": unix("2026-12-01T12:00:00Z"), "firm": "Firm B",
                  "toGrade": "Buy", "fromGrade": "Hold", "action": "up",
                  "currentPriceTarget": 250.0, "priorPriceTarget": 0.0 } ] },
            "earningsTrend": { "trend": [
                { "period": "0q", "endDate": "2026-12-31", "growth": raw(0.10),
                  "earningsEstimate": { "avg": raw(2.2), "low": raw(2.0), "high": raw(2.4),
                      "yearAgoEps": raw(2.0), "numberOfAnalysts": raw(30.0), "growth": raw(0.10) },
                  "revenueEstimate": { "avg": raw(120e9), "low": raw(115e9), "high": raw(125e9),
                      "numberOfAnalysts": raw(28.0), "yearAgoRevenue": raw(110e9), "growth": raw(0.09) },
                  "epsTrend": { "current": raw(2.2), "7daysAgo": raw(2.19), "30daysAgo": raw(2.15),
                      "60daysAgo": raw(2.1), "90daysAgo": raw(2.05) },
                  "epsRevisions": { "upLast7days": raw(3.0), "upLast30days": raw(9.0),
                      "downLast30days": raw(1.0), "downLast7Days": raw(0.0) } },
                { "period": "0y", "endDate": "2027-09-30", "growth": raw(0.12),
                  "earningsEstimate": { "avg": raw(8.0), "low": raw(7.5), "high": raw(8.6),
                      "yearAgoEps": raw(7.1), "numberOfAnalysts": raw(35.0), "growth": raw(0.12) },
                  "revenueEstimate": { "avg": raw(440e9), "numberOfAnalysts": raw(33.0) },
                  "epsTrend": { "current": raw(8.0), "90daysAgo": raw(7.6) },
                  "epsRevisions": {} },
                { "period": "+5y", "growth": raw(0.11), "earningsEstimate": {},
                  "revenueEstimate": {}, "epsTrend": {}, "epsRevisions": {} } ] },
            "earningsHistory": { "history": [
                { "quarter": day("2026-09-30"), "period": "-1q", "epsActual": raw(1.9),
                  "epsEstimate": raw(1.8), "epsDifference": raw(0.1), "surprisePercent": raw(0.0556) },
                { "quarter": day("2026-06-30"), "period": "-2q", "epsActual": raw(1.5),
                  "epsEstimate": raw(1.6), "epsDifference": raw(-0.1), "surprisePercent": raw(-0.0625) } ] },
            "earnings": { "financialsChart": {
                "yearly": [ { "date": 2025, "revenue": raw(400e9), "earnings": raw(100e9) } ],
                "quarterly": [ { "date": "2Q2026", "revenue": raw(95e9), "earnings": raw(23e9) },
                               { "date": "3Q2026", "revenue": raw(110e9), "earnings": raw(29e9) } ] },
                "financialCurrency": "USD" },
            "calendarEvents": { "earnings": {
                "earningsDate": [ day("2027-01-29") ], "isEarningsDateEstimate": true,
                "earningsAverage": raw(2.2), "earningsLow": raw(2.0), "earningsHigh": raw(2.4),
                "revenueAverage": raw(120e9), "revenueLow": raw(115e9), "revenueHigh": raw(125e9) },
                "exDividendDate": day("2026-11-10"), "dividendDate": day("2026-11-14") },
            "majorHoldersBreakdown": { "insidersPercentHeld": raw(0.02),
                "institutionsPercentHeld": raw(0.6), "institutionsFloatPercentHeld": raw(0.61),
                "institutionsCount": raw(5000.0) },
            "institutionOwnership": { "ownershipList": [
                { "organization": "Small Fund Co", "pctHeld": raw(0.01), "position": raw(16e6),
                  "value": raw(3.2e9), "reportDate": day("2026-09-30"), "pctChange": raw(0.02) },
                { "organization": "Big Index Co", "pctHeld": raw(0.08), "position": raw(128e6),
                  "value": raw(25.6e9), "reportDate": day("2026-09-30"), "pctChange": raw(-0.01) } ] },
            "fundOwnership": { "ownershipList": [
                { "organization": "Total Market Fund", "pctHeld": raw(0.03), "position": raw(48e6),
                  "value": raw(9.6e9), "reportDate": day("2026-10-31"), "pctChange": raw(0.0) } ] },
            "insiderHolders": { "holders": [
                { "name": "Officer One", "relation": "Chief Executive Officer",
                  "latestTransDate": day("2026-11-02"), "transactionDescription": "Sale",
                  "positionDirect": raw(3e6) } ] }
        }),
        "SYNB3.SA" => json!({
            "price": { "longName": "Sintetica Energia S.A.", "currency": "BRL",
                       "regularMarketPrice": raw(38.0) },
            "summaryDetail": { "dividendRate": raw(4.0), "dividendYield": raw(0.105),
                "trailingAnnualDividendRate": raw(4.4), "trailingAnnualDividendYield": raw(0.116) },
            "financialData": { "currentPrice": raw(38.0), "targetMeanPrice": raw(45.0),
                "numberOfAnalystOpinions": raw(12.0), "recommendationKey": "buy",
                "financialCurrency": "BRL" },
            "defaultKeyStatistics": { "sharesOutstanding": raw(5e9) },
            "recommendationTrend": { "trend": [
                { "period": "0m", "strongBuy": 3, "buy": 6, "hold": 3, "sell": 0, "strongSell": 0 } ] },
            "earningsTrend": { "trend": [] },
            "calendarEvents": {}
        }),
        _ => return br#"{"quoteSummary":{"result":null,"error":{"code":"Not Found"}}}"#.to_vec(),
    };
    serde_json::to_vec(&json!({ "quoteSummary": { "result": [result], "error": null } })).unwrap()
}

/// Dividend events: `SYNTHUS` paid 0.20 (split-adjusted) before a 4:1 split and 0.24 after;
/// `SYNB3.SA` paid two dividends and no split.
fn dividends_chart(symbol: &str) -> Vec<u8> {
    let (events, off) = match symbol {
        "SYNTHUS" => (
            json!({
                "dividends": {
                    "a": { "amount": 0.20, "date": unix("2024-05-10T13:30:00Z") },
                    "b": { "amount": 0.24, "date": unix("2026-11-10T14:30:00Z") } },
                "splits": { "c": { "date": unix("2025-08-29T13:30:00Z"), "numerator": 4.0,
                                   "denominator": 1.0, "splitRatio": "4:1" } }
            }),
            -14_400,
        ),
        "SYNB3.SA" => (
            json!({ "dividends": {
                "a": { "amount": 1.10, "date": unix("2026-06-02T13:00:00Z") },
                "b": { "amount": 0.95, "date": unix("2026-09-01T13:00:00Z") } } }),
            -10_800,
        ),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&json!({ "chart": { "result": [{
        "meta": { "symbol": symbol, "gmtoffset": off, "currency": "USD" },
        "timestamp": [], "indicators": { "quote": [{}] }, "events": events }], "error": null } }))
    .unwrap()
}

// ------------------------------------------------------------------ screener fixture

/// (symbol, name, sector, close, change %, volume, mcap US$, P/E, div yield %)
type ScanRow = (
    &'static str,
    &'static str,
    &'static str,
    f64,
    f64,
    f64,
    f64,
    Option<f64>,
    Option<f64>,
);

/// A market universe answered in the requested column order.
fn scan(path: &str, body: &Value) -> Vec<u8> {
    let columns: Vec<String> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_owned())
        .collect();
    // (symbol, name, sector, close, change %, volume, mcap US$, P/E, div yield %)
    let universe: Vec<ScanRow> = if path.contains("/brazil/") {
        vec![
            (
                "BMFBOVESPA:SYNB3",
                "Sintetica",
                "Energy Minerals",
                38.0,
                1.2,
                3e7,
                9e10,
                Some(4.0),
                Some(10.5),
            ),
            (
                "BMFBOVESPA:BANK4",
                "Banco Sint",
                "Finance",
                30.0,
                -0.5,
                2e7,
                6e10,
                Some(8.0),
                Some(7.0),
            ),
        ]
    } else {
        vec![
            (
                "NASDAQ:SYNTHUS",
                "Synthetic Devices",
                "Electronic Technology",
                200.0,
                2.5,
                5e7,
                3.2e12,
                Some(30.0),
                Some(0.5),
            ),
            (
                "NYSE:VAL.B",
                "Value Holdings",
                "Finance",
                50.0,
                -1.0,
                2e6,
                9e10,
                Some(9.0),
                Some(4.5),
            ),
            (
                "NYSE:DIVCO",
                "Dividend Co",
                "Utilities",
                60.0,
                0.3,
                4e6,
                5e10,
                Some(18.0),
                Some(5.5),
            ),
            (
                "NASDAQ:LOSS",
                "Loss Maker",
                "Technology Services",
                5.0,
                -8.0,
                9e7,
                2e9,
                None,
                None,
            ),
            (
                "OTC:PINK",
                "Pink Sheet",
                "Finance",
                1.0,
                0.0,
                1e5,
                1e8,
                None,
                None,
            ),
        ]
    };
    let rows: Vec<Value> = universe
        .iter()
        .map(|(s, name, sector, close, chg, vol, mcap, pe, dy)| {
            let d: Vec<Value> = columns
                .iter()
                .map(|c| match c.as_str() {
                    "name" => json!(s.split_once(':').unwrap().1),
                    "description" => json!(name),
                    "close" => json!(close),
                    "change" => json!(chg),
                    "volume" => json!(vol),
                    "Value.Traded" => json!(vol * close),
                    "market_cap_basic" => json!(mcap),
                    "currency" => json!(if path.contains("/brazil/") {
                        "BRL"
                    } else {
                        "USD"
                    }),
                    "sector" => json!(sector),
                    "industry" => json!("Synthetic"),
                    "update_mode" => json!("delayed_streaming_900"),
                    "Perf.YTD" => json!(12.0),
                    "type" => json!("stock"),
                    "price_earnings_ttm" => json!(pe),
                    "dividends_yield_current" => json!(dy),
                    _ => Value::Null,
                })
                .collect();
            json!({ "s": s, "d": d })
        })
        .collect();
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

/// Asks until the background refresh is over (virtual time).
async fn settled(t: &TestHost, op: &str, body: Value) -> Value {
    for _ in 0..400 {
        let resp = call(t, op, body.clone()).await;
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("{op} never settled");
}

fn summary_req(ticker: &str, exchange: &str, section: &str, as_of: &str) -> Value {
    json!({ "ticker": ticker, "exchange": exchange, "section": section, "as_of": as_of })
}

async fn section(t: &TestHost, ticker: &str, exchange: &str, name: &str) -> Value {
    settled(
        t,
        "equity.summary",
        summary_req(ticker, exchange, name, NOW),
    )
    .await
}

fn approx(v: &Value, expected: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"));
    assert!((got - expected).abs() < 1e-9, "{got} vs {expected}");
}

fn live_personal_use(resp: &Value) {
    assert_eq!(resp["source"]["state"], "live", "{resp}");
    assert_eq!(resp["source"]["source"], "yahoo");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["source"]["known_at"], NOW);
}

// ------------------------------------------------------------------------------ ANR

#[tokio::test(start_paused = true)]
async fn cmd_anr_consensus_targets_trend_actions_one_request_and_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "analyst").await;
    live_personal_use(&resp);
    assert_eq!(resp["symbol"], "SYNTHUS");
    assert_eq!(resp["name"], "Synthetic Devices Inc.");
    assert_eq!(resp["currency"], "USD");
    let a = &resp["analyst"];
    assert_eq!(a["price"], 200.0);
    assert_eq!(a["target_mean"], 230.0);
    assert_eq!(a["target_high"], 280.0);
    assert_eq!(a["target_low"], 170.0);
    assert_eq!(a["analysts"], 40);
    assert_eq!(a["rec_key"], "buy");
    assert_eq!(a["trend"][0]["period"], "0m");
    assert_eq!(a["trend"][0]["strong_buy"], 10);
    assert_eq!(a["trend"][1]["hold"], 10);
    // Broker actions newest first; a zero prior target is "no target", not 0.
    assert_eq!(a["actions"][0]["firm"], "Firm B");
    assert_eq!(a["actions"][0]["date"], "2026-12-01");
    assert_eq!(a["actions"][0]["price_target"], 250.0);
    assert!(a["actions"][0]["prior_price_target"].is_null());
    assert_eq!(a["actions"][1]["action"], "down");
    // Only the requested section travels.
    assert!(resp["estimates"].is_null() && resp["holders"].is_null());
    // One quoteSummary (every module) behind the cookie + crumb session.
    assert_eq!(router.count("/v10/finance/quoteSummary/SYNTHUS"), 1);
    assert_eq!(router.count("modules=price%2CsummaryDetail"), 1);
    assert_eq!(router.count("fc.yahoo.com"), 1);
    assert_eq!(router.count("getcrumb"), 1);

    // Every other quoteSummary section is served from the same capture.
    let before = router.urls().len();
    for name in ["estimates", "earnings", "holders", "short"] {
        let r = section(&t, "SYNTHUS", "US", name).await;
        live_personal_use(&r);
    }
    assert_eq!(router.urls().len(), before);

    // Rule D3: a cutoff before the capture withholds the values.
    let past = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "analyst", BEFORE),
    )
    .await;
    assert_eq!(past["source"]["state"], "unavailable");
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["analyst"].is_null());

    // B3: the same source, the thin consensus it has.
    let b3 = section(&t, "SYNB3", "B3", "analyst").await;
    live_personal_use(&b3);
    assert_eq!(b3["symbol"], "SYNB3.SA");
    assert_eq!(b3["currency"], "BRL");
    assert_eq!(b3["analyst"]["target_mean"], 45.0);
    assert!(b3["analyst"]["target_high"].is_null());
    assert_eq!(b3["analyst"]["actions"], json!([]));

    // A listing the source does not know: an honest reason, no values.
    let unknown = section(&t, "NOPE", "US", "analyst").await;
    assert_eq!(unknown["source"]["state"], "unavailable");
    assert_eq!(unknown["source"]["reason"], "NO_DATA");
    assert!(unknown["analyst"].is_null());

    // Bad input is refused before any request.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "equity.summary",
            summary_req("SYNTHUS", "US", "everything", NOW),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
    drop(t);

    // Personal-use sources off: no request at all, an honest reason.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let off = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "analyst", NOW),
    )
    .await;
    assert_eq!(off["source"]["state"], "unavailable");
    assert_eq!(off["source"]["reason"], "NO_SOURCE");
    assert!(off["analyst"].is_null());
    assert_eq!(router.urls().len(), 0);
}

// ------------------------------------------------------------------------- EE / EEG

#[tokio::test(start_paused = true)]
async fn cmd_ee_consensus_by_period_as_of_capture() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "estimates").await;
    live_personal_use(&resp);
    let rows = resp["estimates"].as_array().unwrap();
    let periods: Vec<&str> = rows.iter().map(|r| r["period"].as_str().unwrap()).collect();
    assert_eq!(periods, ["0q", "0y", "+5y"]);
    let q = &rows[0];
    assert_eq!(q["end_date"], "2026-12-31");
    assert_eq!(q["eps_avg"], 2.2);
    assert_eq!(q["eps_low"], 2.0);
    assert_eq!(q["eps_high"], 2.4);
    assert_eq!(q["eps_year_ago"], 2.0);
    assert_eq!(q["eps_analysts"], 30);
    assert_eq!(q["rev_avg"], 120e9);
    assert_eq!(q["rev_analysts"], 28);
    approx(&q["rev_growth"], 0.09);
    // The long-term growth row has a growth and nothing else.
    approx(&rows[2]["growth"], 0.11);
    assert!(rows[2]["eps_avg"].is_null() && rows[2]["end_date"].is_null());
    // B3 listing without a consensus: an empty list, not invented numbers.
    let b3 = section(&t, "SYNB3", "B3", "estimates").await;
    assert_eq!(b3["estimates"], json!([]));
}

#[tokio::test(start_paused = true)]
async fn cmd_eeg_eps_trend_and_revisions_from_the_sources_record() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "estimates").await;
    let q = &resp["estimates"][0];
    // The EPS consensus now and 7/30/60/90 days ago, as the source recorded it.
    assert_eq!(q["eps_trend_current"], 2.2);
    assert_eq!(q["eps_trend_7d"], 2.19);
    assert_eq!(q["eps_trend_30d"], 2.15);
    assert_eq!(q["eps_trend_60d"], 2.1);
    assert_eq!(q["eps_trend_90d"], 2.05);
    assert_eq!(q["up_7d"], 3);
    assert_eq!(q["up_30d"], 9);
    assert_eq!(q["down_7d"], 0);
    assert_eq!(q["down_30d"], 1);
    let fy = &resp["estimates"][1];
    assert_eq!(fy["eps_trend_90d"], 7.6);
    assert!(
        fy["eps_trend_7d"].is_null(),
        "a missing point stays missing"
    );
    assert!(fy["up_7d"].is_null());
}

// ------------------------------------------------------------------------------ ERN

#[tokio::test(start_paused = true)]
async fn cmd_ern_reported_quarters_surprises_and_next_date_without_back_fill() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "earnings").await;
    live_personal_use(&resp);
    let e = &resp["earnings"];
    // Oldest first, each with the consensus the source recorded for that quarter.
    let h = e["history"].as_array().unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(h[0]["quarter_end"], "2026-06-30");
    assert_eq!(h[0]["eps_actual"], 1.5);
    assert_eq!(h[0]["eps_estimate"], 1.6);
    approx(&h[0]["surprise_pct"], -0.0625);
    assert_eq!(h[1]["quarter_end"], "2026-09-30");
    assert_eq!(h[1]["eps_estimate"], 1.8);
    // Never today's consensus (2.2 for the open quarter) copied into history.
    assert!(h.iter().all(|r| r["eps_estimate"] != 2.2));
    // Revenue and earnings per quarter and year.
    let periods = e["periods"].as_array().unwrap();
    assert_eq!(periods.len(), 3);
    assert_eq!(periods[0]["label"], "2Q2026");
    assert_eq!(periods[0]["freq"], "quarterly");
    assert_eq!(periods[1]["revenue"], 110e9);
    assert_eq!(periods[2]["label"], "2025");
    assert_eq!(periods[2]["freq"], "yearly");
    // The next report: an unconfirmed date with its consensus.
    assert_eq!(e["next"]["dates"], json!(["2027-01-29"]));
    assert_eq!(e["next"]["estimated"], true);
    assert_eq!(e["next"]["eps_avg"], 2.2);
    assert_eq!(e["next"]["rev_high"], 125e9);
    // B3 without a calendar: no next report, no history.
    let b3 = section(&t, "SYNB3", "B3", "earnings").await;
    assert!(b3["earnings"]["next"].is_null());
    assert_eq!(b3["earnings"]["history"], json!([]));
}

// ------------------------------------------------------------------------------ DVD

#[tokio::test(start_paused = true)]
async fn cmd_dvd_history_as_traded_yields_and_next_dates() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "dividends").await;
    live_personal_use(&resp);
    let d = &resp["dividends"];
    let h = d["history"].as_array().unwrap();
    assert_eq!(h.len(), 2);
    // Before the 4:1 split the as-traded amount was 4 × 0.20.
    assert_eq!(h[0]["ex_date"], "2024-05-10");
    approx(&h[0]["amount"], 0.80);
    assert_eq!(h[1]["ex_date"], "2026-11-10");
    approx(&h[1]["amount"], 0.24);
    assert_eq!(d["rate_fwd"], 1.0);
    assert_eq!(d["yield_fwd"], 0.005);
    assert_eq!(d["rate_ttm"], 0.96);
    assert_eq!(d["payout_ratio"], 0.15);
    assert_eq!(d["yield_5y_avg_pct"], 0.6);
    assert_eq!(d["next_ex_date"], "2026-11-10");
    assert_eq!(d["next_pay_date"], "2026-11-14");
    // One chart with every dividend on record, one quoteSummary.
    assert_eq!(router.count("/v8/finance/chart/SYNTHUS"), 1);
    assert_eq!(router.count("range=max"), 1);
    assert_eq!(router.count("/v10/finance/quoteSummary/SYNTHUS"), 1);

    // B3: dividends and yields of the listing (exchange-local ex-dates).
    let b3 = section(&t, "SYNB3", "B3", "dividends").await;
    live_personal_use(&b3);
    let h = b3["dividends"]["history"].as_array().unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(h[0]["ex_date"], "2026-06-02");
    approx(&h[0]["amount"], 1.10);
    assert_eq!(b3["dividends"]["yield_fwd"], 0.105);
    assert!(b3["dividends"]["next_ex_date"].is_null());

    // Rule D3: nothing captured after the cutoff is shown.
    let past = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "dividends", BEFORE),
    )
    .await;
    assert!(past["dividends"].is_null());
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
}

// ------------------------------------------------------------------------------ HDS

#[tokio::test(start_paused = true)]
async fn cmd_hds_breakdown_institutions_funds_and_insiders() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "holders").await;
    live_personal_use(&resp);
    let h = &resp["holders"];
    assert_eq!(h["insiders_pct"], 0.02);
    assert_eq!(h["institutions_pct"], 0.6);
    assert_eq!(h["institutions_float_pct"], 0.61);
    assert_eq!(h["institutions_count"], 5000);
    // Largest position first.
    assert_eq!(h["institutions"][0]["name"], "Big Index Co");
    assert_eq!(h["institutions"][0]["pct_held"], 0.08);
    assert_eq!(h["institutions"][0]["report_date"], "2026-09-30");
    assert_eq!(h["institutions"][1]["name"], "Small Fund Co");
    assert_eq!(h["funds"][0]["name"], "Total Market Fund");
    assert_eq!(h["insiders"][0]["relation"], "Chief Executive Officer");
    assert_eq!(h["insiders"][0]["date"], "2026-11-02");
    // B3 listing with no holder modules: empty lists, nulls.
    let b3 = section(&t, "SYNB3", "B3", "holders").await;
    assert!(b3["holders"]["institutions_pct"].is_null());
    assert_eq!(b3["holders"]["institutions"], json!([]));
}

// ------------------------------------------------------------------------------- SI

#[tokio::test(start_paused = true)]
async fn cmd_si_short_interest_us_only() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "short").await;
    live_personal_use(&resp);
    let s = &resp["short"];
    assert_eq!(s["shares_short"], 12_000_000.0);
    assert_eq!(s["shares_short_prior"], 10_000_000.0);
    assert_eq!(s["short_ratio"], 1.5);
    assert_eq!(s["short_pct_float"], 0.008);
    assert_eq!(s["settlement_date"], "2026-11-14");
    assert_eq!(s["prior_date"], "2026-10-15");
    assert_eq!(s["float_shares"], 1_500_000_000.0);
    // B3 publishes no short interest: NOT_COVERED, without a request.
    let before = router.urls().len();
    let b3 = call(
        &t,
        "equity.summary",
        summary_req("SYNB3", "B3", "short", NOW),
    )
    .await;
    assert_eq!(b3["source"]["state"], "unavailable");
    assert_eq!(b3["source"]["reason"], "NOT_COVERED");
    assert!(b3["short"].is_null());
    assert_eq!(router.urls().len(), before);
}

// ------------------------------------------------------------------------------ EQS

fn screen(market: &str, extra: Value) -> Value {
    let mut req = json!({ "market": market, "sector": null, "mcap_min": null, "mcap_max": null,
        "pe_min": null, "pe_max": null, "div_yield_min": null, "chg_min": null, "chg_max": null,
        "volume_min": null, "sort": "mcap", "descending": true, "limit": 100, "as_of": NOW });
    req.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    req
}

fn tickers(resp: &Value) -> Vec<String> {
    resp["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["ticker"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn cmd_eqs_screen_filters_sorts_and_links_listings() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let all = settled(&t, "equity.screen", screen("US", json!({}))).await;
    assert_eq!(all["source"]["state"], "live");
    assert_eq!(all["source"]["source"], "tradingview");
    assert_eq!(all["source"]["personal_use"], true);
    // The OTC row is not a US exchange listing; class shares use the Sentinel form.
    assert_eq!(tickers(&all), ["SYNTHUS", "VAL-B", "DIVCO", "LOSS"]);
    assert_eq!(all["total"], 4);
    assert_eq!(all["rows"][0]["exchange"], "US");
    assert_eq!(all["rows"][0]["vendor_symbol"], "NASDAQ:SYNTHUS");
    assert_eq!(all["rows"][0]["pe"], 30.0);
    assert_eq!(all["rows"][0]["div_yield_pct"], 0.5);
    assert_eq!(
        all["sectors"],
        json!([
            "Electronic Technology",
            "Finance",
            "Technology Services",
            "Utilities"
        ])
    );
    // One scan of listed US stocks (primary listings), largest first, money in US$.
    assert_eq!(router.count("scanner.tradingview.com/america/scan"), 1);
    let body = router
        .urls()
        .into_iter()
        .find(|u| u.contains("/america/scan"))
        .unwrap();
    for part in [
        "\"is_primary\"",
        "\"NASDAQ\",\"NYSE\",\"AMEX\"",
        "price_earnings_ttm",
        "dividends_yield_current",
        "\"to_currency\":\"usd\"",
    ] {
        assert!(body.contains(part), "{part} missing in {body}");
    }

    // Filters run on the cached scan: no new request.
    let value = call(
        &t,
        "equity.screen",
        screen(
            "US",
            json!({ "pe_max": 20.0, "div_yield_min": 4.0, "sort": "div_yield" }),
        ),
    )
    .await;
    assert_eq!(tickers(&value), ["DIVCO", "VAL-B"]);
    let sector = call(
        &t,
        "equity.screen",
        screen("US", json!({ "sector": "Finance" })),
    )
    .await;
    assert_eq!(tickers(&sector), ["VAL-B"]);
    let movers = call(
        &t,
        "equity.screen",
        screen(
            "US",
            json!({ "chg_max": 0.0, "volume_min": 1e6, "sort": "chg", "descending": false }),
        ),
    )
    .await;
    assert_eq!(tickers(&movers), ["LOSS", "VAL-B"]);
    let big = call(
        &t,
        "equity.screen",
        screen("US", json!({ "mcap_min": 6e10, "limit": 1 })),
    )
    .await;
    assert_eq!(tickers(&big), ["SYNTHUS"]);
    assert_eq!(big["total"], 2);
    // A P/E bound drops rows without a P/E.
    let pe = call(&t, "equity.screen", screen("US", json!({ "pe_min": 0.0 }))).await;
    assert!(!tickers(&pe).contains(&"LOSS".to_owned()));
    assert_eq!(router.count("/scan"), 1);

    // B3: its own scan, listings in the B3 form.
    let br = settled(&t, "equity.screen", screen("BR", json!({}))).await;
    assert_eq!(tickers(&br), ["SYNB3", "BANK4"]);
    assert_eq!(br["rows"][0]["exchange"], "B3");
    assert_eq!(br["rows"][0]["currency"], "BRL");
    assert_eq!(router.count("/brazil/scan"), 1);

    // Rule D3 and bad input.
    let past = call(
        &t,
        "equity.screen",
        screen("US", json!({ "as_of": BEFORE })),
    )
    .await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert_eq!(past["rows"], json!([]));
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "equity.screen",
            screen("JP", json!({})),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
    drop(t);

    // Personal-use sources off: no request, NO_SOURCE.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let off = call(&t, "equity.screen", screen("US", json!({}))).await;
    assert_eq!(off["source"]["reason"], "NO_SOURCE");
    assert_eq!(off["rows"], json!([]));
    assert_eq!(router.urls().len(), 0);
}

// ------------------------------------------------------------------- EM (batch H)

#[tokio::test(start_paused = true)]
async fn cmd_em_earnings_model_reported_then_estimates_without_back_fill() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "model").await;
    live_personal_use(&resp);
    let m = resp["model"].as_array().unwrap();
    let periods: Vec<&str> = m.iter().map(|r| r["period"].as_str().unwrap()).collect();
    assert_eq!(
        periods,
        ["Q2 2026", "Q3 2026", "Q4 2026", "FY2025", "FY2027"]
    );
    // Reported quarters: the consensus recorded for that quarter and the reported figures.
    assert_eq!(m[0]["status"], "reported");
    assert_eq!(m[0]["eps_actual"], 1.5);
    assert_eq!(m[0]["eps_estimate"], 1.6);
    approx(&m[0]["surprise_pct"], -0.0625);
    assert_eq!(m[0]["revenue_actual"], 95e9);
    assert_eq!(m[1]["earnings_actual"], 29e9);
    // The open quarter: today's consensus, its range, breadth and 30-day drift.
    assert_eq!(m[2]["status"], "estimate");
    assert_eq!(m[2]["code"], "0q");
    assert!(m[2]["eps_actual"].is_null());
    assert_eq!(m[2]["eps_estimate"], 2.2);
    assert_eq!(m[2]["eps_low"], 2.0);
    assert_eq!(m[2]["revenue_high"], 125e9);
    assert_eq!(m[2]["analysts"], 30.0);
    assert_eq!(m[2]["eps_30d_ago"], 2.15);
    // A reported year without an EPS on record shows none (never an estimate copied in).
    assert_eq!(m[3]["revenue_actual"], 400e9);
    assert!(m[3]["eps_actual"].is_null());
    assert!(m[3]["eps_estimate"].is_null());
    assert_eq!(m[4]["kind"], "year");
    assert_eq!(m[4]["eps_estimate"], 8.0);
    assert_eq!(router.count("/v10/finance/quoteSummary/SYNTHUS"), 1);

    // B3 with a thin consensus: an empty model, not invented rows.
    let b3 = section(&t, "SYNB3", "B3", "model").await;
    assert_eq!(b3["model"], json!([]));
    // Rule D3: nothing captured before the cutoff.
    let past = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "model", BEFORE),
    )
    .await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["model"].is_null());
    drop(t);

    // Personal-use sources off: no request.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let off = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "model", NOW),
    )
    .await;
    assert_eq!(off["source"]["reason"], "NO_SOURCE");
    assert!(off["model"].is_null());
    assert_eq!(router.urls().len(), 0);
}

// ------------------------------------------------------------------ EVT (batch H)

#[tokio::test(start_paused = true)]
async fn cmd_evt_calendar_then_dividend_and_split_history_newest_first() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = section(&t, "SYNTHUS", "US", "events").await;
    live_personal_use(&resp);
    let e = resp["events"].as_array().unwrap();
    let kinds: Vec<(&str, &str)> = e
        .iter()
        .map(|r| (r["kind"].as_str().unwrap(), r["date"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("earnings", "2027-01-29"),
            ("ex_dividend", "2026-11-10"),
            ("dividend_pay", "2026-11-14"),
            ("dividend", "2026-11-10"),
            ("split", "2025-08-29"),
            ("dividend", "2024-05-10"),
        ]
    );
    assert_eq!(e[0]["estimated"], true);
    assert_eq!(e[0]["value"], 2.2);
    assert_eq!(e[4]["title"], "Split 4:1");
    assert_eq!(e[4]["value"], 4.0);
    // Dividends as traded (before the split, 4 × 0.20).
    approx(&e[5]["value"], 0.80);
    // One quoteSummary and one chart, shared with DVD.
    assert_eq!(router.count("/v10/finance/quoteSummary/SYNTHUS"), 1);
    assert_eq!(router.count("/v8/finance/chart/SYNTHUS"), 1);
    let dvd = section(&t, "SYNTHUS", "US", "dividends").await;
    assert_eq!(dvd["dividends"]["history"].as_array().unwrap().len(), 2);
    assert_eq!(router.count("/v8/finance/chart/SYNTHUS"), 1);

    // B3: dividends only (no calendar, no split).
    let b3 = section(&t, "SYNB3", "B3", "events").await;
    let kinds: Vec<&str> = b3["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["dividend", "dividend"]);
    assert_eq!(b3["events"][0]["date"], "2026-09-01");

    let past = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "events", BEFORE),
    )
    .await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["events"].is_null());
}

/// The summary is cached (EM) and the dividend history is not: its first capture lands
/// after the request's `as_of`, so it is left out (D3) and the answer stays unsettled
/// until a later `as_of` sees it.
#[tokio::test(start_paused = true)]
async fn cmd_evt_cold_dividends_after_a_warm_summary_are_asked_again() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let _ = section(&t, "SYNTHUS", "US", "model").await;
    t.clock.advance(jiff::SignedDuration::from_mins(1));
    let first = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "events", NOW),
    )
    .await;
    assert_eq!(first["refreshing"], true, "{first}");
    assert!(first["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["kind"] != "dividend"));
    let later = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "events", "2026-12-08T18:01:00Z"),
    )
    .await;
    assert_eq!(later["refreshing"], false, "{later}");
    let n = later["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "dividend")
        .count();
    assert_eq!(n, 2);
    // Asking again later at the old cutoff settles: the capture is no longer this request's.
    t.clock.advance(jiff::SignedDuration::from_secs(5));
    let again = call(
        &t,
        "equity.summary",
        summary_req("SYNTHUS", "US", "events", NOW),
    )
    .await;
    assert_eq!(again["refreshing"], false);
}

// ----------------------------------------------------------------- GICS (batch H)

#[tokio::test(start_paused = true)]
async fn cmd_gics_screener_sector_tree_with_focus_and_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let req = screen(
        "US",
        json!({ "groups": true, "focus": "SYNTHUS", "limit": 1 }),
    );
    let resp = settled(&t, "equity.screen", req.clone()).await;
    assert_eq!(resp["source"]["source"], "tradingview");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["focus_sector"], "Electronic Technology");
    assert_eq!(resp["focus_industry"], "Synthetic");
    let g = resp["groups"].as_array().unwrap();
    let tree: Vec<(&str, Option<&str>)> = g
        .iter()
        .map(|r| (r["sector"].as_str().unwrap(), r["industry"].as_str()))
        .collect();
    // Sectors largest first, each followed by its industries; the OTC row is not counted.
    assert_eq!(
        tree,
        [
            ("Electronic Technology", None),
            ("Electronic Technology", Some("Synthetic")),
            ("Finance", None),
            ("Finance", Some("Synthetic")),
            ("Utilities", None),
            ("Utilities", Some("Synthetic")),
            ("Technology Services", None),
            ("Technology Services", Some("Synthetic")),
        ]
    );
    assert_eq!(g[0]["members"], 1);
    assert_eq!(g[0]["mcap_usd"], 3.2e12);
    assert_eq!(g[0]["chg_pct"], 2.5);
    assert_eq!(g[0]["perf_ytd_pct"], 12.0);
    assert_eq!(g[0]["pe_median"], 30.0);
    assert_eq!(g[0]["leaders"], json!(["SYNTHUS"]));
    assert_eq!(g[2]["leaders"], json!(["VAL-B"]));
    // A loss maker has no positive P/E: no median.
    assert!(g[6]["pe_median"].is_null());
    // Groups ride the same cached scan as EQS.
    let _ = call(&t, "equity.screen", screen("US", json!({}))).await;
    assert_eq!(router.count("/america/scan"), 1);
    // Without `groups` the screen stays as it was.
    let plain = call(&t, "equity.screen", screen("US", json!({}))).await;
    assert_eq!(plain["groups"], json!([]));

    // Rule D3 and personal-use off.
    let mut past = req.clone();
    past["as_of"] = json!(BEFORE);
    let past = call(&t, "equity.screen", past).await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert_eq!(past["groups"], json!([]));
    drop(t);
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let off = call(&t, "equity.screen", req).await;
    assert_eq!(off["source"]["reason"], "NO_SOURCE");
    assert_eq!(off["groups"], json!([]));
    assert_eq!(router.urls().len(), 0);
}
