//! The `TOP` / `N` news monitor through the real host path (SPEC-0032 §4.3, SPEC-0021
//! Amendment A4): `news.backlog` over the RSS pipeline (the Fed press feed always, the
//! ECB feed only with personal-use sources on), the C6 rows, the category / region /
//! channel / text filters, the poll cadence and the Rule D3 `as_of` cutoff.
//! Synthetic feeds only (never real captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Tuesday 2026-12-08, 18:00 UTC.
const NOW: &str = "2026-12-08T18:00:00Z";

const FED_FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel>
<title>Synthetic Fed press releases</title>
<link>https://www.federalreserve.gov/</link>
<description>Synthetic test feed</description>
<item>
  <title>Synthetic FOMC statement for the test meeting</title>
  <link>https://www.federalreserve.gov/newsevents/pressreleases/monetary20261202a.htm</link>
  <guid isPermaLink="true">https://www.federalreserve.gov/newsevents/pressreleases/monetary20261202a.htm</guid>
  <description><![CDATA[A synthetic statement lead.]]></description>
  <pubDate>Wed, 02 Dec 2026 19:00:00 GMT</pubDate>
</item>
<item>
  <title>Synthetic Board announcement about a test bank application</title>
  <link>https://www.federalreserve.gov/newsevents/pressreleases/orders20261207a.htm</link>
  <guid isPermaLink="true">https://www.federalreserve.gov/newsevents/pressreleases/orders20261207a.htm</guid>
  <description><![CDATA[A synthetic approval lead.]]></description>
  <pubDate>Mon, 07 Dec 2026 21:30:00 GMT</pubDate>
</item>
<item>
  <title>Synthetic item far older than the item-age window</title>
  <link>https://www.federalreserve.gov/newsevents/pressreleases/other20260901a.htm</link>
  <guid isPermaLink="true">https://www.federalreserve.gov/newsevents/pressreleases/other20260901a.htm</guid>
  <pubDate>Tue, 01 Sep 2026 14:00:00 GMT</pubDate>
</item>
<item>
  <title>Synthetic item linking off the allow-listed host</title>
  <link>https://www.example.com/elsewhere.htm</link>
  <guid isPermaLink="true">https://www.example.com/elsewhere.htm</guid>
  <pubDate>Mon, 07 Dec 2026 10:00:00 GMT</pubDate>
</item>
</channel></rss>"#;

const ECB_FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel>
<title>Synthetic ECB press</title>
<link>https://www.ecb.europa.eu/</link>
<description>Synthetic test feed</description>
<item>
  <title>Synthetic monetary policy decisions</title>
  <link>https://www.ecb.europa.eu/press/pr/date/2026/html/ecb.mp261203.en.html</link>
  <guid>https://www.ecb.europa.eu/press/pr/date/2026/html/ecb.mp261203.en.html</guid>
  <pubDate>Thu, 03 Dec 2026 13:15:00 GMT</pubDate>
</item>
</channel></rss>"#;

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
        let url = req.resolved_url().to_string();
        self.seen.lock().unwrap().push(url.clone());
        let body = match url.as_str() {
            "https://www.federalreserve.gov/feeds/press_all.xml" => Some(FED_FEED),
            "https://www.ecb.europa.eu/rss/press.html" => Some(ECB_FEED),
            _ => None,
        };
        Box::pin(async move {
            Ok(match body {
                Some(b) => RawResponse::ok(b.as_bytes().to_vec()),
                None => RawResponse {
                    status: 404,
                    retry_after: None,
                    body: Vec::new(),
                },
            })
        })
    }
}

async fn backlog(t: &TestHost, extra: Value) -> Value {
    let mut body = json!({ "limit": 50, "as_of": NOW });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    t.handle
        .call(ClientRole::Desktop, "news.backlog", body)
        .await
        .unwrap()
}

async fn settled(t: &TestHost) -> Value {
    for _ in 0..200 {
        let resp = backlog(t, json!({})).await;
        if resp["refreshing"] == json!(false) {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("the news refresh never settled");
}

fn source<'a>(resp: &'a Value, id: &str) -> &'a Value {
    resp["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["provider"] == id)
        .unwrap_or_else(|| panic!("{id} missing"))
}

fn headlines(resp: &Value) -> Vec<String> {
    resp["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["headline"].as_str().unwrap().to_owned())
        .collect()
}

async fn boot(router: &Arc<Router>, personal_use: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    setup.boot().await
}

#[tokio::test(start_paused = true)]
async fn cmd_top_news_backlog_filters_sources_and_as_of_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t).await;

    // Only the enabled official feed is polled; the stale and off-host items are dropped.
    assert_eq!(router.count("federalreserve.gov"), 1);
    assert_eq!(router.count("ecb.europa.eu"), 0);
    let items = resp["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{resp}");
    assert_eq!(
        headlines(&resp),
        [
            "Synthetic Board announcement about a test bank application",
            "Synthetic FOMC statement for the test meeting",
        ],
        "newest first"
    );
    let fomc = &items[1];
    assert_eq!(fomc["source"], "Federal Reserve Board");
    assert_eq!(fomc["source_class"], "Central bank");
    assert_eq!(fomc["category"], "Central banks");
    assert_eq!(fomc["region"], "Americas");
    assert_eq!(fomc["provider"], "fed_press");
    assert_eq!(fomc["personal_use"], false);
    assert_eq!(
        fomc["url"],
        "https://www.federalreserve.gov/newsevents/pressreleases/monetary20261202a.htm"
    );
    assert_eq!(
        fomc["published_ns"],
        ts("2026-12-02T19:00:00Z").as_nanosecond() as i64
    );
    assert_eq!(fomc["received_ns"], ts(NOW).as_nanosecond() as i64);
    assert!(fomc["attribution"]
        .as_str()
        .unwrap()
        .contains("Federal Reserve"));

    // Source health: ok, off for personal use, off for a declared user agent.
    assert_eq!(source(&resp, "fed_press")["state"], "ok");
    assert_eq!(source(&resp, "fed_press")["items"], 2);
    assert_eq!(source(&resp, "ecb_press")["state"], "off");
    assert_eq!(source(&resp, "ecb_press")["reason"], "PERSONAL_USE_OFF");
    assert_eq!(source(&resp, "sec_press")["state"], "off");

    // Filters.
    let central = backlog(&t, json!({ "category": "Central banks" })).await;
    assert_eq!(central["items"].as_array().unwrap().len(), 2);
    let emea = backlog(&t, json!({ "region": "EMEA" })).await;
    assert!(emea["items"].as_array().unwrap().is_empty());
    let text = backlog(&t, json!({ "query": "fomc" })).await;
    assert_eq!(
        headlines(&text),
        ["Synthetic FOMC statement for the test meeting"]
    );
    let fed = backlog(&t, json!({ "channel": "cb.fed" })).await;
    assert_eq!(fed["items"].as_array().unwrap().len(), 2);
    let crypto = backlog(&t, json!({ "channel": "crypto" })).await;
    assert!(crypto["items"].as_array().unwrap().is_empty());
    let one = backlog(&t, json!({ "limit": 1 })).await;
    assert_eq!(one["items"].as_array().unwrap().len(), 1);

    // Rule D3: nothing was received before the capture.
    let past = backlog(&t, json!({ "as_of": "2026-12-08T17:00:00Z" })).await;
    assert!(past["items"].as_array().unwrap().is_empty());

    // Within the poll interval: no new request. After it: one poll, no duplicates.
    let again = backlog(&t, json!({})).await;
    assert_eq!(again["refreshing"], false);
    assert_eq!(router.count("federalreserve.gov"), 1);
    t.clock.advance(jiff::SignedDuration::from_mins(16));
    // The registry limiter (SPEC-0032 §4.9.1, one request per 300 s) runs on tokio time.
    tokio::time::advance(std::time::Duration::from_secs(16 * 60)).await;
    let later = "2026-12-08T18:16:00Z";
    let mut resp = backlog(&t, json!({ "as_of": later })).await;
    for _ in 0..50 {
        if resp["refreshing"] == json!(false) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        resp = backlog(&t, json!({ "as_of": later })).await;
    }
    assert_eq!(router.count("federalreserve.gov"), 2);
    assert_eq!(resp["items"].as_array().unwrap().len(), 2);

    // Bad requests are refused.
    for extra in [
        json!({ "category": "Gossip" }),
        json!({ "region": "Mars" }),
        json!({ "as_of": "yesterday" }),
        json!({ "limit": 0 }),
    ] {
        let mut body = json!({ "limit": 50, "as_of": NOW });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        let err = t
            .handle
            .call(ClientRole::Desktop, "news.backlog", body)
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT", "{extra}");
    }
}

#[tokio::test(start_paused = true)]
async fn top_personal_use_feeds_are_labelled_and_filterable_by_region() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t).await;
    assert_eq!(router.count("ecb.europa.eu"), 1);
    assert_eq!(source(&resp, "ecb_press")["state"], "ok");
    assert_eq!(source(&resp, "ecb_press")["personal_use"], true);
    let emea = backlog(&t, json!({ "region": "EMEA" })).await;
    let items = emea["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["headline"], "Synthetic monetary policy decisions");
    assert_eq!(items[0]["personal_use"], true);
    assert_eq!(items[0]["provider"], "ecb_press");
    // The Fed feed stays a non-personal-use source.
    let fed = backlog(&t, json!({ "channel": "cb.fed" })).await;
    assert!(fed["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| i["personal_use"] == false));
}
