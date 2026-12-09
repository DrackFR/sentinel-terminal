#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.7.6 (logging, Rule S5): logs of the news pipeline carry the provider id,
//! endpoint index, status, lengths, hash prefixes, counters and reject reasons only,
//! never a headline, lead, item URL path or query string. This file owns its
//! process-global `tracing` subscriber (one test function).

#[path = "news_support.rs"]
mod support;

use std::io::Write;
use std::sync::{Arc, Mutex};

use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::news::sources::{bcb_press, fed_press};
use sentinel_providers::news::NewsState;
use support::{
    assert_only_endpoints, clock, news_fixture, ok, poll, scripted_gateway, status, TestSource, T0,
    T1, T2,
};
use tracing_subscriber::fmt::MakeWriter;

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

#[tokio::test]
async fn pipeline_logs_carry_no_payload_text_url_path_or_query() {
    let cap = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let t = ScriptedTransport::new();
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(ok(news_fixture("fed_press/success.xml")));
    t.push(ok(news_fixture("fed_press/revision.xml")));
    t.push(ok(news_fixture("fed_press/error.xml")));
    t.push(status(503));
    t.push(ok(vec![b' '; 2 * 1024 * 1024 + 1]));
    t.push(ok(news_fixture("identity/duplicate_guid.xml")));
    t.push(ok(news_fixture("bcb_press/notas_success.xml")));
    t.push(ok(news_fixture("bcb_press/copom_success.xml")));
    let gw = scripted_gateway(&t);
    let fed = fed_press::FedPress;
    let mut state = NewsState::default();

    let (f, _) = poll(&fed, &gw, &clock(T0), &mut state).await.unwrap();
    assert_eq!(f.items.len(), 3);
    let (f, s) = poll(&fed, &gw, &clock(T1), &mut state).await.unwrap();
    assert!(f.items.is_empty() && s.unchanged_body == 1);
    let (f, _) = poll(&fed, &gw, &clock(T2), &mut state).await.unwrap();
    assert_eq!(f.items.len(), 1);
    poll(&fed, &gw, &clock(T2), &mut state).await.unwrap_err();
    poll(&fed, &gw, &clock(T2), &mut state).await.unwrap_err();
    poll(&fed, &gw, &clock(T2), &mut state).await.unwrap_err();
    let (f, _) = poll(&fed, &gw, &clock(T2), &mut state).await.unwrap();
    assert_eq!(f.items.len(), 1);
    // A blocked source (status gate) and an enabled two-endpoint wrapper.
    poll(&bcb_press::BcbPress, &gw, &clock(T2), &mut state)
        .await
        .unwrap_err();
    let bcb = TestSource::enabled(bcb_press::BcbPress);
    let (f, _) = poll(&bcb, &gw, &clock(T2), &mut state).await.unwrap();
    assert_eq!(f.items.len(), 4);
    assert_only_endpoints(&t, &[&fed_press::DESCRIPTOR, &bcb_press::DESCRIPTOR]);

    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("fed_press"),
        "expected provider id in logs: {logs}"
    );
    assert!(
        logs.contains("bcb_press"),
        "expected provider id in logs: {logs}"
    );
    assert!(logs.contains("unchanged_body"), "{logs}");
    assert!(
        logs.contains("duplicate_in_response"),
        "reject reasons are logged: {logs}"
    );
    assert!(
        !logs.contains("SYNTHETIC"),
        "a headline or lead leaked: {logs}"
    );
    assert!(
        !logs.to_ascii_lowercase().contains("synthetic"),
        "an item URL path leaked: {logs}"
    );
    assert!(!logs.contains("utm_"), "a query string leaked: {logs}");
    assert!(!logs.contains('?'), "a query string leaked: {logs}");
    assert!(
        !logs.contains("pressreleases"),
        "an item URL leaked: {logs}"
    );
    assert!(
        !logs.contains("detalhenoticia"),
        "an item URL leaked: {logs}"
    );
    assert!(!logs.contains("sitefeeds_"), "a native key leaked: {logs}");
    // No full body SHA-256 (only a 12-character prefix may appear).
    let longest_hex = logs
        .split(|c: char| !c.is_ascii_hexdigit())
        .map(str::len)
        .max()
        .unwrap_or(0);
    assert!(longest_hex < 32, "a full hash leaked: {logs}");
}
