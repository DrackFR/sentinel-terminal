//! The news / events / prediction batch through the real host path (SPEC-0021 Amendment
//! A7): `KALSHI` / `POLY` (`market.prediction`), `N` (`news.security`) and `IPO`, `HALT`,
//! `TREND` (`market.events`), with personal-use sources on and off and the Rule D3
//! `as_of` cutoff. Synthetic payloads only (never real vendor captures), served by a
//! URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Wednesday 2026-12-09, 13:00 in New York.
const NOW: &str = "2026-12-09T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-09T17:00:00Z";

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

    fn count_host(&self, host: &str) -> usize {
        self.urls()
            .iter()
            .filter(|u| u.starts_with(&format!("https://{host}")))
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
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match (host.as_str(), path.as_str()) {
            (h, "/trade-api/v2/events") if h.contains("kalshi") => {
                if query("series_ticker").as_deref() == Some("KXFEDDECISION") {
                    KALSHI_EVENTS.as_bytes().to_vec()
                } else {
                    br#"{"cursor":"","events":[]}"#.to_vec()
                }
            }
            (h, p) if h.contains("kalshi") && p.ends_with("/orderbook") => {
                KALSHI_BOOK.as_bytes().to_vec()
            }
            (h, p) if h.contains("kalshi") && p.ends_with("/candlesticks") => {
                KALSHI_CANDLES.as_bytes().to_vec()
            }
            ("gamma-api.polymarket.com", "/events") => POLY_EVENTS.as_bytes().to_vec(),
            ("gamma-api.polymarket.com", "/public-search") => {
                format!(r#"{{"events":{POLY_EVENTS}}}"#).into_bytes()
            }
            ("clob.polymarket.com", "/book") => POLY_BOOK.as_bytes().to_vec(),
            ("clob.polymarket.com", "/prices-history") => POLY_HISTORY.as_bytes().to_vec(),
            ("api.nasdaq.com", "/api/ipo/calendar") => {
                if query("date").as_deref() == Some("2026-12") {
                    IPO_DEC.as_bytes().to_vec()
                } else {
                    IPO_JAN.as_bytes().to_vec()
                }
            }
            (_, "/rss.aspx") => HALTS.as_bytes().to_vec(),
            (_, "/v1/finance/search") => YAHOO_NEWS.as_bytes().to_vec(),
            (_, "/v1/finance/trending/US") => YAHOO_TRENDING.as_bytes().to_vec(),
            (_, p) if p.ends_with("/v7/finance/quote") => YAHOO_QUOTES.as_bytes().to_vec(),
            _ => Vec::new(),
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

// ------------------------------------------------------------- synthetic payloads

const KALSHI_EVENTS: &str = r#"{"cursor":"","events":[{"event_ticker":"KXFEDDECISION-26DEC",
  "series_ticker":"KXFEDDECISION","title":"Synthetic Fed decision","category":"Economics",
  "markets":[
    {"ticker":"KXFEDDECISION-26DEC-H0","status":"active","yes_sub_title":"Hold",
     "yes_bid_dollars":"0.6100","yes_ask_dollars":"0.6300","last_price_dollars":"0.6200",
     "previous_price_dollars":"0.5800","volume_fp":"1000.00","volume_24h_fp":"120.50",
     "open_interest_fp":"800.00","close_time":"2026-12-17T19:00:00Z"},
    {"ticker":"KXFEDDECISION-26DEC-C25","status":"active","yes_sub_title":"Cut 25",
     "yes_bid_dollars":"0.3500","yes_ask_dollars":"0.3700","volume_fp":"500","volume_24h_fp":"300"}]}]}"#;

const KALSHI_BOOK: &str = r#"{"orderbook_fp":{"yes_dollars":[["0.5800","10"],["0.6100","5"]],
  "no_dollars":[["0.3500","7"],["0.3700","2"]]}}"#;

const KALSHI_CANDLES: &str = r#"{"candlesticks":[
  {"end_period_ts":1796500000,"price":{"close_dollars":"0.55"}},
  {"end_period_ts":1796600000,"price":{"close_dollars":"0.60"}}]}"#;

const POLY_EVENTS: &str = r#"[{"id":"9001","slug":"synthetic-event","title":"Synthetic election",
  "tags":[{"slug":"politics","label":"Politics"}],"endDate":"2027-01-01T00:00:00Z",
  "markets":[
    {"id":"1","question":"Will A win?","groupItemTitle":"A","outcomes":"[\"Yes\", \"No\"]",
     "outcomePrices":"[\"0.7\", \"0.3\"]","clobTokenIds":"[\"111\", \"112\"]",
     "bestBid":0.69,"bestAsk":0.71,"lastTradePrice":0.7,"oneDayPriceChange":0.02,
     "volumeNum":5000.5,"volume24hr":300,"liquidityNum":1200,"active":true,"closed":false},
    {"id":"3","question":"Will B win?","groupItemTitle":"B","outcomes":"[\"Yes\", \"No\"]",
     "outcomePrices":"[\"0.25\", \"0.75\"]","clobTokenIds":"[\"331\", \"332\"]",
     "bestBid":0.24,"bestAsk":0.26,"volume24hr":900,"active":true,"closed":false}]}]"#;

const POLY_BOOK: &str = r#"{"bids":[{"price":"0.40","size":"10"},{"price":"0.45","size":"3"}],
  "asks":[{"price":"0.60","size":"1"},{"price":"0.50","size":"2"}]}"#;

/// Points at 17:30 and 18:30 UTC: the second is after `NOW` and never shown.
const POLY_HISTORY: &str =
    r#"{"history":[{"t":1796837400,"p":0.5},{"t":1796832000,"p":0.4},{"t":1796841000,"p":0.9}]}"#;

const IPO_DEC: &str = r#"{"data":{
  "priced":{"rows":[{"dealID":"1","proposedTickerSymbol":"XYZU","companyName":"Xyz Acquisition Corp",
    "proposedExchange":"NASDAQ Global","proposedSharePrice":"10.00","sharesOffered":"8,000,000",
    "pricedDate":"12/04/2026","dollarValueOfSharesOffered":"$80,000,000"}]},
  "upcoming":{"upcomingTable":{"rows":[{"dealID":"2","proposedTickerSymbol":"ABC","companyName":"Abc Inc",
    "proposedExchange":"NYSE","proposedSharePrice":"14.00-16.00","sharesOffered":"1,000,000",
    "expectedPriceDate":"12/11/2026","dollarValueOfSharesOffered":"$16,000,000"}]}},
  "filed":{"rows":null},"withdrawn":{"rows":null}},"status":{"rCode":200}}"#;

/// January repeats deal 2 (upcoming) and adds a filing.
const IPO_JAN: &str = r#"{"data":{"priced":{"rows":null},
  "upcoming":{"upcomingTable":{"rows":[{"dealID":"2","proposedTickerSymbol":"ABC","companyName":"Abc Inc",
    "proposedExchange":"NYSE","proposedSharePrice":"14.00-16.00","expectedPriceDate":"12/11/2026"}]}},
  "filed":{"rows":[{"dealID":"3","proposedTickerSymbol":null,"companyName":"Def Ltd",
    "filedDate":"1/5/2027","dollarValueOfSharesOffered":"$75,000,000.00"}]},
  "withdrawn":{"rows":null}},"status":{"rCode":200}}"#;

/// Two halts before `NOW` (10:15 and 12:45 New York) and one at 13:30, after it.
const HALTS: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>
<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel><title>Halts</title>
<item><title>XYZ</title><ndaq:HaltDate>12/09/2026</ndaq:HaltDate><ndaq:HaltTime>10:15:30</ndaq:HaltTime>
<ndaq:IssueSymbol>XYZ</ndaq:IssueSymbol><ndaq:IssueName>Xyz Corp</ndaq:IssueName>
<ndaq:Market>NASDAQ</ndaq:Market><ndaq:ReasonCode>LUDP</ndaq:ReasonCode>
<ndaq:ResumptionDate>12/09/2026</ndaq:ResumptionDate>
<ndaq:ResumptionQuoteTime>10:20:30</ndaq:ResumptionQuoteTime>
<ndaq:ResumptionTradeTime>10:20:30</ndaq:ResumptionTradeTime></item>
<item><title>ABC</title><ndaq:HaltDate>12/09/2026</ndaq:HaltDate><ndaq:HaltTime>12:45:00</ndaq:HaltTime>
<ndaq:IssueSymbol>ABC</ndaq:IssueSymbol><ndaq:ReasonCode>T1</ndaq:ReasonCode>
<ndaq:ResumptionDate /><ndaq:ResumptionTradeTime /></item>
<item><title>LATE</title><ndaq:HaltDate>12/09/2026</ndaq:HaltDate><ndaq:HaltTime>13:30:00</ndaq:HaltTime>
<ndaq:IssueSymbol>LATE</ndaq:IssueSymbol><ndaq:ReasonCode>T12</ndaq:ReasonCode></item>
</channel></rss>";

/// Two stories at 16:00 and 17:30 UTC and one at 18:30, after `NOW`.
const YAHOO_NEWS: &str = r#"{"quotes":[],"news":[
  {"uuid":"s-1","title":"Xyz beats estimates","publisher":"Example Wire","link":"https://example.org/1",
   "providerPublishTime":1796832000,"relatedTickers":["XYZ","ABC"]},
  {"uuid":"s-2","title":"Xyz names a new chief","publisher":"Example Wire","link":"https://example.org/2",
   "providerPublishTime":1796837400,"relatedTickers":["XYZ"]},
  {"uuid":"s-3","title":"From the future","link":"https://example.org/3","providerPublishTime":1796841000}]}"#;

const YAHOO_TRENDING: &str = r#"{"finance":{"result":[{"count":2,"quotes":[{"symbol":"XYZ"},
  {"symbol":"ABC"}]}],"error":null}}"#;

const YAHOO_QUOTES: &str = r#"{"quoteResponse":{"result":[{"symbol":"XYZ","shortName":"Xyz Corp",
  "regularMarketPrice":105.0,"regularMarketPreviousClose":100.0,"regularMarketVolume":2500000,
  "marketCap":1500000000,"regularMarketTime":1796835000,"currency":"USD"}],"error":null}}"#;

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

fn pred(venue: &str, view: &str, key: Option<&str>, extra: Value, as_of: &str) -> Value {
    let mut v = json!({ "venue": venue, "view": view, "key": key, "as_of": as_of });
    if let (Some(obj), Some(more)) = (v.as_object_mut(), extra.as_object()) {
        for (k, x) in more {
            obj.insert(k.clone(), x.clone());
        }
    }
    v
}

fn events(kind: &str, as_of: &str) -> Value {
    json!({ "kind": kind, "as_of": as_of })
}

// -------------------------------------------------------------------------- KALSHI

#[tokio::test(start_paused = true)]
async fn cmd_kalshi_markets_book_history_on_demand_without_a_cache() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        "market.prediction",
        pred("kalshi", "markets", None, json!({ "category": "FED" }), NOW),
    )
    .await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "kalshi");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["source"]["known_at"], NOW);
    let markets = resp["markets"].as_array().unwrap();
    assert_eq!(markets.len(), 2);
    // Sorted by 24 h volume; the other FED series have no open events.
    assert_eq!(markets[0]["outcome"], "Cut 25");
    assert_eq!(markets[0]["volume_unit"], "contracts");
    assert_eq!(markets[1]["probability"], 0.62);
    assert_eq!(markets[1]["book_key"], "KXFEDDECISION-26DEC-H0");
    let first = router.count("series_ticker=KXFEDDECISION");
    assert_eq!(first, 1);

    // SPEC-0036 A1: no host cache, every request asks Kalshi again.
    call(
        &t,
        "market.prediction",
        pred("kalshi", "markets", None, json!({ "category": "FED" }), NOW),
    )
    .await;
    assert_eq!(router.count("series_ticker=KXFEDDECISION"), 2);

    // A query filters the category's rows (Kalshi has no text search).
    let resp = call(
        &t,
        "market.prediction",
        pred(
            "kalshi",
            "markets",
            None,
            json!({ "category": "FED", "query": "hold" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(resp["markets"].as_array().unwrap().len(), 1);

    let resp = call(
        &t,
        "market.prediction",
        pred(
            "kalshi",
            "book",
            Some("KXFEDDECISION-26DEC-H0"),
            json!({}),
            NOW,
        ),
    )
    .await;
    assert_eq!(resp["bids"][0], json!({ "price": 0.61, "size": 5.0 }));
    assert_eq!(resp["asks"][0], json!({ "price": 0.63, "size": 2.0 }));
    assert_eq!(router.count("/markets/KXFEDDECISION-26DEC-H0/orderbook"), 1);

    let resp = call(
        &t,
        "market.prediction",
        pred(
            "kalshi",
            "history",
            Some("KXFEDDECISION-26DEC-H0"),
            json!({ "range": "1W" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(resp["history"].as_array().unwrap().len(), 2);
    assert_eq!(
        router.count("/series/KXFEDDECISION/markets/KXFEDDECISION-26DEC-H0/candlesticks"),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn cmd_kalshi_is_off_and_silent_without_personal_use() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    for (view, key) in [
        ("markets", None),
        ("book", Some("KXFEDDECISION-26DEC-H0")),
        ("history", Some("KXFEDDECISION-26DEC-H0")),
    ] {
        let resp = call(
            &t,
            "market.prediction",
            pred("kalshi", view, key, json!({}), NOW),
        )
        .await;
        assert_eq!(resp["source"]["state"], "unavailable", "{view}");
        assert_eq!(resp["source"]["reason"], "NO_SOURCE", "{view}");
        assert!(resp["markets"].as_array().unwrap().is_empty());
    }
    assert_eq!(router.count("kalshi"), 0);
    // Bad requests are refused before any network.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.prediction",
            pred("kalshi", "book", None, json!({}), NOW),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

// ---------------------------------------------------------------- PRED (SPEC-0036)

#[tokio::test(start_paused = true)]
async fn cmd_pred_unified_board_ranks_both_venues_by_usd_volume() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        "market.prediction",
        pred("all", "markets", None, json!({ "category": "FED" }), NOW),
    )
    .await;
    assert_eq!(resp["venue"], "all");
    assert_eq!(resp["category"], "FED");
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "polymarket+kalshi");
    let venues = resp["venues"].as_array().unwrap();
    assert_eq!(venues.len(), 2);
    assert!(venues.iter().all(|v| v["state"] == "live"));
    let m = resp["markets"].as_array().unwrap();
    assert_eq!(m.len(), 4);
    // US$ 24 h volume: Polymarket as is, Kalshi contracts x price.
    let order: Vec<(&str, &str)> = m
        .iter()
        .map(|r| (r["venue"].as_str().unwrap(), r["outcome"].as_str().unwrap()))
        .collect();
    assert_eq!(
        order,
        vec![
            ("polymarket", "B"),
            ("polymarket", "A"),
            ("kalshi", "Cut 25"),
            ("kalshi", "Hold")
        ]
    );
    assert!((m[2]["volume_24h_usd"].as_f64().unwrap() - 300.0 * 0.36).abs() < 1e-9);
    assert!((m[3]["volume_24h_usd"].as_f64().unwrap() - 120.5 * 0.62).abs() < 1e-9);
    assert_eq!(m[2]["volume_unit"], "contracts");
    assert_eq!(m[0]["volume_unit"], "usd");
    // A query filters every venue's rows.
    let hold = call(
        &t,
        "market.prediction",
        pred(
            "all",
            "markets",
            None,
            json!({ "category": "FED", "query": "hold" }),
            NOW,
        ),
    )
    .await;
    assert!(hold["markets"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["outcome"] == "Hold"));
    // `all` serves the markets view only.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.prediction",
            pred("all", "book", Some("111"), json!({}), NOW),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_pred_without_personal_use_shows_polymarket_and_states_kalshi_off() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(
        &t,
        "market.prediction",
        pred("all", "markets", None, json!({ "category": "FED" }), NOW),
    )
    .await;
    assert_eq!(resp["source"]["source"], "polymarket");
    let venues = resp["venues"].as_array().unwrap();
    assert_eq!(venues[0]["source"], "polymarket");
    assert_eq!(venues[1]["source"], "kalshi");
    assert_eq!(venues[1]["reason"], "NO_SOURCE");
    let m = resp["markets"].as_array().unwrap();
    assert_eq!(m.len(), 2);
    assert!(m.iter().all(|r| r["venue"] == "polymarket"));
    assert_eq!(router.count("kalshi"), 0);
    // Rule D3: nothing captured after the cutoff.
    let early = call(
        &t,
        "market.prediction",
        pred("all", "markets", None, json!({ "category": "FED" }), BEFORE),
    )
    .await;
    assert!(early["markets"].as_array().unwrap().is_empty());
}

// ---------------------------------------------------------------------------- POLY

#[tokio::test(start_paused = true)]
async fn cmd_poly_markets_search_book_history_and_cutoff() {
    let router = Arc::new(Router::default());
    // Polymarket's public data is served with personal use off too (labelled personal use).
    let t = boot(&router, false).await;
    let resp = settled(
        &t,
        "market.prediction",
        pred(
            "polymarket",
            "markets",
            None,
            json!({ "category": "POLITICS" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["category"], "POLITICS");
    let markets = resp["markets"].as_array().unwrap();
    assert_eq!(markets.len(), 2);
    assert_eq!(markets[0]["outcome"], "B");
    assert_eq!(markets[0]["volume_unit"], "usd");
    assert_eq!(markets[1]["probability"], 0.7);
    assert!(router.count("tag_slug=politics") >= 1);

    // Cached: a second ask inside the cadence makes no request.
    let before = router.count("gamma-api.polymarket.com/events");
    call(
        &t,
        "market.prediction",
        pred(
            "polymarket",
            "markets",
            None,
            json!({ "category": "POLITICS" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(router.count("gamma-api.polymarket.com/events"), before);

    // Rule D3: a cutoff before the capture withholds the listing.
    let resp = call(
        &t,
        "market.prediction",
        pred(
            "polymarket",
            "markets",
            None,
            json!({ "category": "POLITICS" }),
            BEFORE,
        ),
    )
    .await;
    assert_eq!(resp["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(resp["markets"].as_array().unwrap().is_empty());

    let resp = settled(
        &t,
        "market.prediction",
        pred(
            "polymarket",
            "markets",
            None,
            json!({ "query": "election" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(resp["markets"].as_array().unwrap().len(), 2);
    assert_eq!(router.count("/public-search?q=election"), 1);

    let resp = settled(
        &t,
        "market.prediction",
        pred("polymarket", "book", Some("111"), json!({}), NOW),
    )
    .await;
    assert_eq!(resp["bids"][0]["price"], 0.45);
    assert_eq!(resp["asks"][0]["price"], 0.5);

    let resp = settled(
        &t,
        "market.prediction",
        pred(
            "polymarket",
            "history",
            Some("111"),
            json!({ "range": "1D" }),
            NOW,
        ),
    )
    .await;
    // Oldest first; the point after `NOW` is withheld.
    assert_eq!(
        resp["history"],
        json!([
            { "at": 1_796_832_000, "probability": 0.4 },
            { "at": 1_796_837_400, "probability": 0.5 }
        ])
    );
    assert_eq!(router.count("kalshi"), 0);
}

// ------------------------------------------------------------------------------- N

#[tokio::test(start_paused = true)]
async fn cmd_n_security_news_personal_use_figi_and_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let req = json!({ "symbol": "XYZ", "figi": FIGI_OTHER, "limit": 50, "as_of": NOW });
    let resp = settled_news(&t, req.clone()).await;
    let items = resp["items"].as_array().unwrap();
    // Newest first; the story published after `NOW` is withheld.
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["headline"], "Xyz names a new chief");
    assert_eq!(items[0]["id"], "yahoo:s-2");
    assert_eq!(items[0]["export_class"], "personal_use");
    assert_eq!(items[0]["personal_use"], true);
    assert_eq!(items[0]["figis"], FIGI_OTHER);
    assert_eq!(items[1]["tickers"], "XYZ,ABC");
    assert_eq!(resp["sources"][0]["provider"], "yahoo");
    assert_eq!(resp["sources"][0]["state"], "ok");
    assert_eq!(resp["sources"][0]["items"], 2);
    assert_eq!(router.count("/v1/finance/search?q=XYZ"), 1);

    // Rule D3: a cutoff before the capture withholds everything.
    let resp = call(
        &t,
        "news.security",
        json!({ "symbol": "XYZ", "limit": 50, "as_of": BEFORE }),
    )
    .await;
    assert!(resp["items"].as_array().unwrap().is_empty());
    assert_eq!(resp["sources"][0]["reason"], "NOT_KNOWN_AS_OF");
    assert_eq!(resp["sources"][0]["state"], "pending");
}

#[tokio::test(start_paused = true)]
async fn cmd_n_security_news_is_off_without_personal_use() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = call(
        &t,
        "news.security",
        json!({ "symbol": "XYZ", "limit": 50, "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["sources"][0]["state"], "off");
    assert_eq!(resp["sources"][0]["reason"], "NO_SOURCE");
    assert!(resp["items"].as_array().unwrap().is_empty());
    assert_eq!(router.count("/v1/finance/search"), 0);
}

async fn settled_news(t: &TestHost, body: Value) -> Value {
    for _ in 0..400 {
        let resp = call(t, "news.security", body.clone()).await;
        if resp["refreshing"] == json!(false) && resp["sources"][0]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("news.security never settled");
}

// ----------------------------------------------------------------------------- IPO

#[tokio::test(start_paused = true)]
async fn cmd_ipo_calendar_this_month_and_next_without_duplicates() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, "market.events", events("ipo", NOW)).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "nasdaq");
    assert_eq!(resp["source"]["personal_use"], true);
    let ipos = resp["ipos"].as_array().unwrap();
    assert_eq!(ipos.len(), 3, "{ipos:?}");
    let abc = ipos.iter().find(|d| d["symbol"] == "ABC").unwrap();
    assert_eq!(abc["status"], "upcoming");
    assert_eq!(abc["price_range"], "14.00-16.00");
    assert_eq!(abc["date"], "2026-12-11");
    let priced = ipos.iter().find(|d| d["status"] == "priced").unwrap();
    assert_eq!(priced["price"], 10.0);
    assert_eq!(priced["amount"], 80_000_000.0);
    assert_eq!(router.count("calendar?date=2026-12"), 1);
    assert_eq!(router.count("calendar?date=2027-01"), 1);

    let resp = call(&t, "market.events", events("ipo", BEFORE)).await;
    assert_eq!(resp["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(resp["ipos"].as_array().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn cmd_ipo_and_trend_are_off_without_personal_use() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    for kind in ["ipo", "trending"] {
        let resp = call(&t, "market.events", events(kind, NOW)).await;
        assert_eq!(resp["source"]["reason"], "NO_SOURCE", "{kind}");
        assert_eq!(resp["source"]["personal_use"], true, "{kind}");
    }
    assert_eq!(router.count("api.nasdaq.com"), 0);
    assert_eq!(router.count("/v1/finance/trending"), 0);
    let err = t
        .handle
        .call(ClientRole::Desktop, "market.events", events("geo", NOW))
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

// ---------------------------------------------------------------------------- HALT

#[tokio::test(start_paused = true)]
async fn cmd_halt_official_feed_never_shows_a_future_halt() {
    let router = Arc::new(Router::default());
    // The official keyless feed runs with personal use off.
    let t = boot(&router, false).await;
    let resp = settled(&t, "market.events", events("halts", NOW)).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "nasdaq_trader");
    assert_eq!(resp["source"]["personal_use"], false);
    let halts = resp["halts"].as_array().unwrap();
    // The 13:30 New York halt (18:30 UTC) is after `NOW` and is not shown (Rule D3).
    assert_eq!(halts.len(), 2);
    assert_eq!(halts[0]["symbol"], "XYZ");
    assert_eq!(halts[0]["reason"], "LUDP");
    assert_eq!(halts[0]["halted_at"], "2026-12-09T15:15:30Z");
    assert_eq!(halts[0]["resumed_at"], "2026-12-09T15:20:30Z");
    assert_eq!(halts[1]["symbol"], "ABC");
    assert_eq!(halts[1]["resumed_at"], Value::Null);
    assert_eq!(router.count_host("www.nasdaqtrader.com"), 1);
}

// --------------------------------------------------------------------------- TREND

#[tokio::test(start_paused = true)]
async fn cmd_trend_ranks_tickers_with_quotes_and_dashes() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, "market.events", events("trending", NOW)).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "yahoo");
    assert_eq!(resp["source"]["personal_use"], true);
    let rows = resp["trending"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["rank"], 1);
    assert_eq!(rows[0]["symbol"], "XYZ");
    assert_eq!(rows[0]["name"], "Xyz Corp");
    assert_eq!(rows[0]["price"], 105.0);
    assert!((rows[0]["change_pct"].as_f64().unwrap() - 0.05).abs() < 1e-12);
    assert_eq!(rows[0]["volume"], 2_500_000.0);
    // No quote for ABC: values stay null ("—"), never invented.
    assert_eq!(rows[1]["symbol"], "ABC");
    assert_eq!(rows[1]["price"], Value::Null);
    assert_eq!(rows[1]["change_pct"], Value::Null);
    assert_eq!(router.count("/v1/finance/trending/US"), 1);
}
