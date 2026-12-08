//! Rule S5: BYOK secrets never reach logs. A single test owns the process-global
//! `tracing` subscriber so callsite interest caching cannot make it flaky.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::{DataHubTopic, DataProvider, Figi, ProviderRequest, SeriesId};
use sentinel_providers::brapi::{Brapi, BrapiConfig, BrapiInterval};
use sentinel_providers::http::{RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::fred_alfred::FredAlfred;
use tracing_subscriber::fmt::MakeWriter;

const BRAPI_TOKEN: &str = "BRAPI-TOKEN-do-not-leak-7731";
const FRED_KEY: &str = "FRED-KEY-do-not-leak-9917";

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Capture {
        self.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn logs_captured_during_real_fetches_never_contain_secrets() {
    let cap = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // Brapi (Bearer header) with a 429 to exercise the warn path.
    let figi = Figi::parse(FIGI_PETR4).unwrap();
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 429,
        retry_after: None,
        body: vec![],
    });
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let mut symbols = HashMap::new();
    symbols.insert(figi.clone(), "PETR4".to_owned());
    let brapi = Brapi::new(
        gateway(&t),
        SecretString::new(BRAPI_TOKEN),
        BrapiConfig {
            base_url: "https://example.invalid/api/quote".into(),
            interval: BrapiInterval::Day1,
            monthly_budget: 10,
        },
        symbols,
    )
    .unwrap();
    let resolver = StubResolver::default().with("brapi", "PETR4", FIGI_PETR4);
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    };
    brapi.fetch(&req, &resolver).await.unwrap();

    // FRED (query-string api_key).
    let t2 = ScriptedTransport::new();
    t2.push(RawResponse::ok(fixture("fred_cpiaucsl_alfred.json")));
    let fred = FredAlfred::with_url(
        gateway(&t2),
        SecretString::new(FRED_KEY),
        "https://example.invalid/fred/series/observations",
    )
    .unwrap();
    let fred_req = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    };
    let q = fred.transform_query(&fred_req).unwrap();
    fred.extract_raw(&q).await.unwrap();

    // Both tokens did reach their transports...
    assert!(t2.requests()[0].url.as_str().contains(FRED_KEY));
    assert!(matches!(
        &t.requests()[0].auth,
        sentinel_providers::http::Auth::Bearer(_)
    ));

    // ...but never the logs.
    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("http response"),
        "expected debug logs: {logs}"
    );
    assert!(logs.contains("429"), "expected the 429 warning: {logs}");
    assert!(
        logs.contains("brapi") && logs.contains("fred_alfred"),
        "{logs}"
    );
    for secret in [BRAPI_TOKEN, FRED_KEY] {
        assert!(!logs.contains(secret), "secret leaked into logs: {logs}");
    }
    assert!(!logs.contains("api_key"), "query key leaked: {logs}");
    assert!(
        !logs.to_lowercase().contains("bearer"),
        "auth header leaked: {logs}"
    );
}
