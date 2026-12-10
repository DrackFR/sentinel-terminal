//! PersonalBB parity batch W through the real host path: the `NSIG`, `ALRT`, `AIOD`,
//! `BRIEF` and `BI` boards of `market.board` and the `ai.ask` op behind `NASK`, `RPT`,
//! `WATCH` and `IB` (with and without a provider key in the vault), plus the Rule D3
//! `as_of` cutoff. Synthetic payloads only (fictitious issuers, stories and answers; never
//! real vendor captures or keys), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::{BinarySecretReq, ClientRole};
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 18:00 UTC.
const NOW: &str = "2026-12-10T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-10T17:00:00Z";
/// A synthetic LLM key (never a real one).
const LLM_KEY: &str = "synthetic-llm-key-0001";

#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
    bodies: Mutex<Vec<String>>,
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

    fn bodies(&self) -> Vec<String> {
        self.bodies.lock().unwrap().clone()
    }
}

fn unix(at: &str) -> i64 {
    ts(at).as_second()
}

/// `h` hours before `NOW`, in seconds.
fn ago(h: i64) -> i64 {
    unix(NOW) - h * 3600
}

const FED_FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel>
<title>Synthetic Fed press releases</title>
<link>https://www.federalreserve.gov/</link>
<description>Synthetic test feed</description>
<item>
  <title>Synthetic FOMC holds the interest rate steady</title>
  <link>https://www.federalreserve.gov/newsevents/pressreleases/monetary20261209a.htm</link>
  <guid isPermaLink="true">https://www.federalreserve.gov/newsevents/pressreleases/monetary20261209a.htm</guid>
  <pubDate>Wed, 09 Dec 2026 19:00:00 GMT</pubDate>
</item>
<item>
  <title>Synthetic Board finalizes bank capital requirements</title>
  <link>https://www.federalreserve.gov/newsevents/pressreleases/bcreg20261208a.htm</link>
  <guid isPermaLink="true">https://www.federalreserve.gov/newsevents/pressreleases/bcreg20261208a.htm</guid>
  <pubDate>Tue, 08 Dec 2026 15:00:00 GMT</pubDate>
</item>
</channel></rss>"#;

/// `ACME`: one story a day at 06:00 UTC-ish for 20 days, then a five-story burst over
/// the last 24 h from three outlets (one multi-source event).
fn acme_news() -> Vec<u8> {
    let mut news = Vec::new();
    for d in 2..=21 {
        news.push(
            json!({ "uuid": format!("a-{d}"), "title": format!("Acme routine update number {d}"),
            "publisher": "Daily Wire", "link": format!("https://example.org/a{d}"),
            "providerPublishTime": ago(24 * d + 12), "relatedTickers": ["ACME"] }),
        );
    }
    for (k, p) in ["Wire One", "Wire Two", "Wire Three", "Wire One", "Wire Two"]
        .iter()
        .enumerate()
    {
        news.push(
            json!({ "uuid": format!("b-{k}"), "title": "Acme agrees to buy Widgetco in cash deal",
            "publisher": p, "link": format!("https://example.org/b{k}"),
            "providerPublishTime": ago(k as i64 + 1), "relatedTickers": ["ACME", "WDGT"] }),
        );
    }
    // Published after `NOW`: withheld.
    news.push(
        json!({ "uuid": "c-1", "title": "Acme story from the future", "publisher": "Wire One",
        "link": "https://example.org/c1", "providerPublishTime": ago(-1) }),
    );
    serde_json::to_vec(&json!({ "quotes": [], "news": news })).unwrap()
}

fn other_news(symbol: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({ "quotes": [], "news": [
        { "uuid": format!("{symbol}-1"), "title": format!("{symbol} oil output rises at offshore field"),
          "publisher": "Energy Desk", "link": "https://example.org/o1",
          "providerPublishTime": ago(3), "relatedTickers": [symbol] }
    ] }))
    .unwrap()
}

/// 260 daily closes ending yesterday: `start + step·k`.
fn daily_chart(symbol: &str, start: f64, step: f64) -> Vec<u8> {
    let ts: Vec<i64> = (0..260).map(|k| ago(24 * (260 - k) - 3)).collect();
    let px: Vec<f64> = (0..260).map(|k| start + step * k as f64).collect();
    serde_json::to_vec(&json!({ "chart": { "result": [{
        "meta": { "currency": "USD", "symbol": symbol, "gmtoffset": -18_000,
                  "exchangeTimezoneName": "America/New_York", "instrumentType": "EQUITY",
                  "regularMarketPrice": px[259], "regularMarketTime": ago(3) },
        "timestamp": ts,
        "indicators": { "quote": [{ "open": px, "high": px, "low": px, "close": px,
            "volume": px.iter().map(|_| 1000.0).collect::<Vec<_>>() }] }
    }], "error": null } }))
    .unwrap()
}

const TICKER_MAP: &str = r#"{"fields":["cik","name","ticker","exchange"],"data":[
  [1234567,"Acme Synthetic Corp","ACME","Nasdaq"]]}"#;

fn submissions() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "cik": "1234567", "name": "Acme Synthetic Corp", "tickers": ["ACME"], "exchanges": ["Nasdaq"],
        "filings": { "recent": {
            "accessionNumber": ["0001234567-26-000003", "0001234567-26-000002", "0001234567-26-000001", "0001234567-26-000000"],
            "filingDate": ["2026-12-09", "2026-11-30", "2026-11-20", "2026-06-01"],
            "reportDate": ["2026-12-09", "2026-11-30", "2026-09-30", "2026-03-31"],
            "acceptanceDateTime": ["2026-12-09T21:05:00.000Z", "2026-11-30T21:00:00.000Z", "2026-11-20T21:00:00.000Z", "2026-06-01T21:00:00.000Z"],
            "form": ["8-K", "SC 13G", "10-Q", "10-Q"],
            "items": ["1.01,9.01", "", "", ""],
            "primaryDocument": ["acme-8k.htm", "acme-13g.htm", "acme-10q.htm", "acme-10q0.htm"],
            "isXBRL": [0, 0, 1, 1]
        }, "files": [] }
    }))
    .unwrap()
}

const COMPLETION: &str = r#"{"id":"cmpl-synthetic","model":"claude-sonnet-5-5","choices":[{"index":0,
  "message":{"role":"assistant","content":"Acme agreed to buy Widgetco [3]. Not a recommendation."}}],
  "usage":{"prompt_tokens":321,"completion_tokens":12}}"#;

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        self.seen.lock().unwrap().push(url.to_string());
        if let Some(b) = req.json_body() {
            self.bodies
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(b).into_owned());
        }
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match (host.as_str(), path.as_str()) {
            ("www.federalreserve.gov", "/feeds/press_all.xml") => FED_FEED.as_bytes().to_vec(),
            (_, "/v1/finance/search") => match query("q").as_deref() {
                Some("ACME") => acme_news(),
                Some(s) => other_news(s),
                None => Vec::new(),
            },
            (_, p) if p.starts_with("/v8/finance/chart/") => {
                let sym = p
                    .trim_start_matches("/v8/finance/chart/")
                    .replace("%5E", "^");
                match sym.as_str() {
                    "ACME" => daily_chart("ACME", 100.0, 0.5),
                    "^GSPC" => daily_chart("^GSPC", 5000.0, 1.0),
                    _ => Vec::new(),
                }
            }
            ("www.sec.gov", "/files/company_tickers_exchange.json") => {
                TICKER_MAP.as_bytes().to_vec()
            }
            ("data.sec.gov", "/submissions/CIK0001234567.json") => submissions(),
            ("api.anthropic.com", "/v1/chat/completions") => COMPLETION.as_bytes().to_vec(),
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

async fn boot(router: &Arc<Router>, personal_use: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    setup.boot().await
}

async fn call(
    t: &TestHost,
    op: &str,
    body: Value,
) -> Result<Value, sentinel_core::shp1::ErrorPayload> {
    t.handle.call(ClientRole::Desktop, op, body).await
}

fn board_req(board: &str, key: &str, params: Value, as_of: &str) -> Value {
    json!({ "board": board, "key": key, "params": params, "as_of": as_of })
}

/// Asks until `done` holds (cold caches fill in the background).
async fn settled(t: &TestHost, op: &str, body: Value, done: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..120 {
        last = call(t, op, body.clone()).await.unwrap();
        if done(&last) {
            return last;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("{op} never settled: {last}");
}

fn table<'a>(resp: &'a Value, name: &str) -> &'a Value {
    resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("table {name} missing: {resp}"))
}

fn col<'a>(t: &'a Value, name: &str) -> &'a Vec<Value> {
    let c = t["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("column {name} missing"));
    c["num"]
        .as_array()
        .or_else(|| c["text"].as_array())
        .unwrap()
}

fn rows(t: &Value) -> usize {
    t["columns"][0]["num"]
        .as_array()
        .or_else(|| t["columns"][0]["text"].as_array())
        .map_or(0, Vec::len)
}

async fn put_secret(t: &TestHost, provider: &str, key_name: &str, value: &str) {
    let payload = secret_payload(&BinarySecretReq::PutSecret {
        provider_id: provider,
        key_name,
        secret: value.as_bytes(),
    });
    t.handle
        .call_secret(ClientRole::Desktop, &payload)
        .await
        .unwrap();
}

// ------------------------------------------------------------------------------ NSIG

#[tokio::test(start_paused = true)]
async fn cmd_nsig_acceleration_events_and_themes() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let body = board_req("nsig", "ACME", json!({}), NOW);
    let resp = settled(&t, "market.board", body, |r| {
        r["tables"]
            .as_array()
            .is_some_and(|ts| ts.iter().any(|t| t["name"] == "stories" && rows(t) > 0))
    })
    .await;
    // The 24 h window: five stories against 19 in the 20 covered days (z = 5 - 0.95), a signal.
    let w = table(&resp, "windows");
    assert_eq!(col(w, "window")[2], "24 h");
    assert_eq!(col(w, "count")[2], 5.0);
    assert_eq!(col(w, "status")[2], "ok");
    assert_eq!(col(w, "signal")[2], "accelerating");
    assert!((col(w, "z")[2].as_f64().unwrap() - 4.05).abs() < 1e-9);
    // One event covered by three outlets; the story from the future is withheld.
    let ev = table(&resp, "events");
    assert_eq!(rows(ev), 1);
    assert_eq!(col(ev, "outlets")[0], 3.0);
    assert_eq!(
        col(ev, "title")[0],
        "Acme agrees to buy Widgetco in cash deal"
    );
    let stories = table(&resp, "stories");
    assert_eq!(rows(stories), 25);
    assert!(!col(stories, "title")
        .iter()
        .any(|t| t == "Acme story from the future"));
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(rows(table(&resp, "hourly")), 48);
    assert!(resp["notes"]["signal"]
        .as_str()
        .unwrap()
        .contains("accelerating"));

    // The whole feed: the watch list ranked, ACME first; the Fed backlog feeds the themes.
    let body = board_req(
        "nsig",
        "*",
        json!({ "tickers": "ACME PETR4", "window": "24" }),
        NOW,
    );
    let resp = settled(&t, "market.board", body, |r| {
        r["tables"].as_array().is_some_and(|ts| {
            ts.iter().any(|t| {
                t["name"] == "rank" && col(t, "count").iter().any(|c| c.as_f64() == Some(1.0))
            })
        })
    })
    .await;
    let rank = table(&resp, "rank");
    assert_eq!(col(rank, "ticker")[0], "ACME");
    assert_eq!(
        col(rank, "status")[1],
        "n/a",
        "PETR4 has one story: no history"
    );
    assert!(col(rank, "z")[1].is_null(), "n/a is never a zero");
    assert_eq!(router.count("q=PETR4.SA"), 1);

    // Rule D3: a cutoff before the capture sees nothing.
    let past = call(
        &t,
        "market.board",
        board_req("nsig", "ACME", json!({}), BEFORE),
    )
    .await
    .unwrap();
    assert_eq!(rows(table(&past, "stories")), 0);
}

#[tokio::test(start_paused = true)]
async fn cmd_nsig_without_personal_use_reads_the_official_backlog_only() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let body = board_req("nsig", "*", json!({ "tickers": "ACME" }), NOW);
    let resp = settled(&t, "market.board", body, |r| r["notes"]["stories"] == "2").await;
    assert_eq!(router.count("/v1/finance/search"), 0);
    assert!(resp["notes"]["feeds"]
        .as_str()
        .unwrap()
        .contains("yahoo off: NO_SOURCE"));
    assert_eq!(resp["source"]["personal_use"], false);
    let bad = call(
        &t,
        "market.board",
        board_req("nsig", "*", json!({ "Bad": "x" }), NOW),
    )
    .await;
    assert_eq!(bad.unwrap_err().code, "INVALID_ARGUMENT");
}

// ------------------------------------------------------------------------------ ALRT

#[tokio::test(start_paused = true)]
async fn cmd_alrt_us_filings_need_the_sec_contact() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let body = board_req(
        "alrt",
        "*",
        json!({ "tickers": "ACME", "market": "US" }),
        NOW,
    );
    // No vault: the US half says why, no request.
    let resp = call(&t, "market.board", body.clone()).await.unwrap();
    assert!(resp["notes"]["halves"]
        .as_str()
        .unwrap()
        .starts_with("US: "));
    assert_eq!(resp["source"]["state"], "unavailable");
    assert_eq!(router.count("sec.gov"), 0);

    t.unlock().await;
    put_secret(
        &t,
        "sec_edgar",
        "user_agent",
        "Synthetic Tester desk@acme-research.io",
    )
    .await;
    let resp = settled(&t, "market.board", body, |r| {
        r["notes"]["halves"]
            .as_str()
            .is_some_and(|h| h.ends_with("filings"))
    })
    .await;
    let f = table(&resp, "filings");
    // Within 30 days: the 8-K and the 10-Q; the 13G is not an alert form, June is too old.
    assert_eq!(col(f, "kind"), &vec![json!("8-K"), json!("10-Q")]);
    assert_eq!(col(f, "importance")[0], "HIGH");
    assert_eq!(
        col(f, "subject")[0],
        "Acme Synthetic Corp — 1.01 material agreement; 9.01 exhibits"
    );
    assert_eq!(col(f, "ticker")[0], "ACME");
    assert_eq!(resp["notes"]["high"], "1");
    // HIGH only.
    let high = call(
        &t,
        "market.board",
        board_req(
            "alrt",
            "ACME",
            json!({ "tickers": "ACME", "only": "HIGH" }),
            NOW,
        ),
    )
    .await
    .unwrap();
    assert_eq!(rows(table(&high, "filings")), 1);
    // Rule D3: the filings index was captured after a Dec 9 cutoff, so none of it shows.
    let past = call(
        &t,
        "market.board",
        board_req(
            "alrt",
            "*",
            json!({ "tickers": "ACME" }),
            "2026-12-09T20:00:00Z",
        ),
    )
    .await
    .unwrap();
    assert_eq!(rows(table(&past, "filings")), 0);
}

// ------------------------------------------------------------------------------ AIOD

#[tokio::test(start_paused = true)]
async fn cmd_aiod_template_summary_against_the_benchmark() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        "market.board",
        board_req("aiod", "ACME", json!({}), NOW),
        |r| {
            r["tables"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["name"] == "summary" && rows(t) >= 3))
        },
    )
    .await;
    let s = table(&resp, "summary");
    assert_eq!(col(s, "section")[0], "session");
    let first = col(s, "text")[0].as_str().unwrap();
    assert!(first.starts_with("ACME rose 0.22% in the "), "{first}");
    assert!(first.contains("for the S&P 500"));
    assert_eq!(col(s, "function")[0], "CHART");
    // No quote summary was served: the analyst / dividend sentences are left out.
    assert!(!col(s, "section")
        .iter()
        .any(|x| x == "analysts" || x == "dividends"));
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["notes"]["benchmark"], "S&P 500");
    assert!(resp["notes"]["disclaimer"]
        .as_str()
        .unwrap()
        .contains("no AI"));
    let h = table(&resp, "headlines");
    assert_eq!(rows(h), 3);
    // A key is required; personal use off: no source, no request.
    let err = call(&t, "market.board", board_req("aiod", "*", json!({}), NOW)).await;
    assert_eq!(err.unwrap_err().code, "INVALID_ARGUMENT");
    let off_router = Arc::new(Router::default());
    let off = boot(&off_router, false).await;
    let resp = call(
        &off,
        "market.board",
        board_req("aiod", "ACME", json!({}), NOW),
    )
    .await
    .unwrap();
    assert_eq!(resp["source"]["reason"], "NO_SOURCE");
    assert_eq!(off_router.count("/v8/finance/chart"), 0);
}

// ----------------------------------------------------------------------------- BRIEF

#[tokio::test(start_paused = true)]
async fn cmd_brief_daily_edition_without_ai() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let body = board_req(
        "brief",
        "*",
        json!({ "tickers": "ACME", "hours": "48" }),
        NOW,
    );
    let resp = settled(&t, "market.board", body, |r| {
        r["tables"].as_array().is_some_and(|ts| {
            ts.iter()
                .any(|t| t["name"] == "brief" && col(t, "section").iter().any(|s| s == "Companies"))
        })
    })
    .await;
    let b = table(&resp, "brief");
    let sections = col(b, "section");
    assert_eq!(sections[0], "Need to know");
    assert_eq!(col(b, "lead")[0], "3 outlets");
    assert!(sections.iter().any(|s| s == "Central banks"));
    let cb = sections.iter().position(|s| s == "Central banks").unwrap();
    assert_eq!(
        col(b, "text")[cb],
        "Synthetic FOMC holds the interest rate steady"
    );
    let co = sections.iter().position(|s| s == "Companies").unwrap();
    assert!(col(b, "lead")[co].as_str().unwrap().starts_with("ACME · "));
    assert_eq!(resp["notes"]["edition"], "2026-12-10");
    assert!(resp["notes"]["method"]
        .as_str()
        .unwrap()
        .contains("without AI"));
}

// -------------------------------------------------------------------------------- BI

#[tokio::test(start_paused = true)]
async fn cmd_bi_industry_home_and_dashboard() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let home = settled(
        &t,
        "market.board",
        board_req("bi", "*", json!({}), NOW),
        |r| {
            r["tables"].as_array().is_some_and(|ts| {
                ts.iter().any(|t| {
                    t["name"] == "industries"
                        && col(t, "stories").iter().any(|c| c.as_f64() > Some(0.0))
                })
            })
        },
    )
    .await;
    let ind = table(&home, "industries");
    assert_eq!(rows(ind), 13);
    let codes = col(ind, "code");
    let econ = codes.iter().position(|c| c == "ECON").unwrap();
    let fin = codes.iter().position(|c| c == "FIN").unwrap();
    assert_eq!(col(ind, "stories")[econ], 1.0);
    assert_eq!(col(ind, "stories")[fin], 1.0);
    assert_eq!(
        col(ind, "latest")[econ],
        "Synthetic FOMC holds the interest rate steady"
    );
    assert_eq!(
        router.count("/v1/finance/search"),
        0,
        "the home reads the backlog only"
    );

    let energy = settled(
        &t,
        "market.board",
        board_req("bi", "ENERGY", json!({}), NOW),
        |r| {
            r["tables"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["name"] == "news" && rows(t) >= 2))
        },
    )
    .await;
    assert_eq!(energy["notes"]["industry"], "Energy");
    let c = table(&energy, "companies");
    assert_eq!(
        col(c, "ticker"),
        &vec![json!("XOM"), json!("CVX"), json!("PETR4"), json!("PRIO3")]
    );
    assert!(col(table(&energy, "news"), "title")
        .iter()
        .any(|x| x == "PETR4.SA oil output rises at offshore field"));
    assert_eq!(energy["source"]["personal_use"], true);
    let err = call(&t, "market.board", board_req("bi", "NOPE", json!({}), NOW)).await;
    assert_eq!(err.unwrap_err().code, "INVALID_ARGUMENT");
}

// ----------------------------------------------------------------- NASK / RPT / WATCH / IB

async fn ask(t: &TestHost, body: Value) -> Value {
    call(t, "ai.ask", body).await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn cmd_nask_says_ai_not_configured_without_a_key() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let nask = json!({ "tool": "nask", "prompt": "What did the Fed say?", "as_of": NOW });
    // A locked vault says so; an unlocked one without a key says AI is not configured.
    let locked = ask(&t, nask.clone()).await;
    assert_eq!(locked["reason"], "VAULT_LOCKED");
    t.unlock().await;
    let resp = ask(&t, nask).await;
    assert_eq!(resp["configured"], false);
    assert_eq!(resp["reason"], "AI_NOT_CONFIGURED");
    assert_eq!(resp["text"], "");
    // The context it would send is still shown.
    let ctx = resp["context"].as_array().unwrap();
    assert!(
        ctx.iter()
            .any(|c| c["text"].as_str().unwrap().contains("FOMC holds")),
        "{resp}"
    );
    assert_eq!(router.count("anthropic"), 0);
    // Bad requests.
    for body in [
        json!({ "tool": "nask", "prompt": " ", "as_of": NOW }),
        json!({ "tool": "chat", "prompt": "x", "as_of": NOW }),
        json!({ "tool": "rpt", "as_of": NOW }),
    ] {
        let err = call(&t, "ai.ask", body.clone()).await.unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT", "{body}");
    }
}

#[tokio::test(start_paused = true)]
async fn cmd_nask_answers_with_the_owners_key_and_numbered_context() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    t.unlock().await;
    put_secret(&t, "anthropic", "api_key", LLM_KEY).await;
    // Warm the security news cache first (cold Yahoo answers arrive in the background).
    settled(
        &t,
        "market.board",
        board_req("nsig", "ACME", json!({}), NOW),
        |r| {
            r["tables"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["name"] == "stories" && rows(t) > 0))
        },
    )
    .await;
    let dry = ask(
        &t,
        json!({ "tool": "nask", "symbols": ["ACME"], "prompt": "Why is Acme in the news?", "dry_run": true, "as_of": NOW }),
    )
    .await;
    assert_eq!(dry["configured"], true);
    assert_eq!(dry["provider"], "anthropic");
    assert_eq!(dry["text"], "");
    assert_eq!(
        router.count("api.anthropic.com"),
        0,
        "a dry run never calls the provider"
    );

    let resp = ask(
        &t,
        json!({ "tool": "nask", "symbols": ["ACME"], "prompt": "Why is Acme in the news?", "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["configured"], true);
    assert_eq!(
        resp["text"],
        "Acme agreed to buy Widgetco [3]. Not a recommendation."
    );
    assert_eq!(resp["model"], "claude-sonnet-5-5");
    assert_eq!(resp["input_tokens"], 321);
    assert_eq!(
        router.count("https://api.anthropic.com/v1/chat/completions"),
        1
    );
    let sent = router.bodies().pop().unwrap();
    assert!(sent.contains("Why is Acme in the news?"));
    assert!(sent.contains("Acme agrees to buy Widgetco in cash deal"));
    assert!(
        !sent.contains(LLM_KEY),
        "the key travels only in the auth header"
    );
    let ctx = resp["context"].as_array().unwrap();
    assert_eq!(ctx[0]["n"], 1);
    assert!(ctx.iter().any(|c| c["personal_use"] == true));
}

#[tokio::test(start_paused = true)]
async fn cmd_rpt_research_report_from_the_terminals_data() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    t.unlock().await;
    put_secret(&t, "anthropic", "api_key", LLM_KEY).await;
    put_secret(
        &t,
        "sec_edgar",
        "user_agent",
        "Synthetic Tester desk@acme-research.io",
    )
    .await;
    // Warm the chart and filing caches.
    settled(
        &t,
        "market.board",
        board_req("aiod", "ACME", json!({}), NOW),
        |r| {
            r["tables"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["name"] == "summary" && rows(t) >= 3))
        },
    )
    .await;
    settled(
        &t,
        "market.board",
        board_req("alrt", "*", json!({ "tickers": "ACME" }), NOW),
        |r| {
            r["notes"]["halves"]
                .as_str()
                .is_some_and(|h| h.ends_with("filings"))
        },
    )
    .await;
    let resp = ask(
        &t,
        json!({ "tool": "rpt", "symbols": ["ACME"], "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["configured"], true);
    assert!(!resp["text"].as_str().unwrap().is_empty());
    let sources: Vec<&str> = resp["context"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["source"].as_str().unwrap())
        .collect();
    assert!(sources.contains(&"market:session"), "{sources:?}");
    assert!(sources.contains(&"filing"));
    assert!(sources.contains(&"news"));
    let sent = router.bodies().pop().unwrap();
    assert!(sent.contains("## Bull case"));
    assert!(sent.contains("Never give a buy or sell recommendation"));
}

#[tokio::test(start_paused = true)]
async fn cmd_watch_filing_digest_for_the_inbox() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    t.unlock().await;
    put_secret(
        &t,
        "sec_edgar",
        "user_agent",
        "Synthetic Tester desk@acme-research.io",
    )
    .await;
    settled(
        &t,
        "market.board",
        board_req("alrt", "*", json!({ "tickers": "ACME" }), NOW),
        |r| {
            r["notes"]["halves"]
                .as_str()
                .is_some_and(|h| h.ends_with("filings"))
        },
    )
    .await;
    // Without an LLM key: the new filings are listed, no digest.
    let resp = ask(
        &t,
        json!({ "tool": "watch", "symbols": ["ACME"], "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["reason"], "AI_NOT_CONFIGURED");
    let ctx = resp["context"].as_array().unwrap();
    assert_eq!(ctx.len(), 1, "only the 8-K is within 7 days: {resp}");
    assert!(ctx[0]["text"].as_str().unwrap().contains("8-K [HIGH]"));
    // With a key: a digest.
    put_secret(&t, "anthropic", "api_key", LLM_KEY).await;
    let resp = ask(
        &t,
        json!({ "tool": "watch", "symbols": ["ACME"], "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["configured"], true);
    assert!(!resp["text"].as_str().unwrap().is_empty());
    assert!(router
        .bodies()
        .pop()
        .unwrap()
        .contains("Digest the new filings"));
}

#[tokio::test(start_paused = true)]
async fn cmd_ib_rooms_persist_and_ask_answers_in_the_room() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    // Rooms and messages live in the host's user state (Rule S4).
    let msg = json!({ "room": "Chats", "messages": [
        { "at": NOW, "from": "me", "text": "Watching $ACME today" }
    ] });
    call(
        &t,
        "user.state",
        json!({ "action": "put", "ns": "ib", "key": "room:Chats", "value_json": msg.to_string() }),
    )
    .await
    .unwrap();
    let list = call(&t, "user.state", json!({ "action": "list", "ns": "ib" }))
        .await
        .unwrap();
    assert_eq!(list["entries"][0]["key"], "room:Chats");
    // `/ask` in a room: no key → says so; with a key → a short answer.
    t.unlock().await;
    let resp = ask(
        &t,
        json!({ "tool": "ib", "prompt": "What is the Fed doing?", "as_of": NOW }),
    )
    .await;
    assert_eq!(resp["reason"], "AI_NOT_CONFIGURED");
    put_secret(&t, "openai", "api_key", LLM_KEY).await;
    let resp = ask(
        &t,
        json!({ "tool": "ib", "prompt": "What is the Fed doing?", "as_of": NOW }),
    )
    .await;
    // OpenAI's endpoint is not routed here: the failure is reported, never hidden.
    assert_eq!(resp["configured"], true);
    assert_eq!(resp["provider"], "openai");
    assert_eq!(resp["text"], "");
    assert!(resp["reason"].as_str().is_some());
    assert_eq!(
        router.count("https://api.openai.com/v1/chat/completions"),
        1
    );
}
