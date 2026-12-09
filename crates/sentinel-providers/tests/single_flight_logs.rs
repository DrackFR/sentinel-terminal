//! SPEC-0028 §4.2.3: single-flight keys hash the resolved URL and the credential
//! fingerprint, and neither the key nor the secret ever reaches Debug output or logs.
//! This file owns its process-global `tracing` subscriber.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sentinel_providers::http::{
    Admission, Auth, GatewayRequest, HttpGateway, RawResponse, ScriptedTransport, SecretString,
};
use sentinel_providers::RateLimiter;
use tracing_subscriber::fmt::MakeWriter;

const KEY: &str = "SF-KEY-do-not-leak-5521";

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
async fn sf_key_never_in_debug_or_logs() {
    let cap = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let t = ScriptedTransport::new();
    t.push_after(Duration::from_millis(10), RawResponse::ok("shared"));
    let gw = HttpGateway::with_transport(
        Arc::new(t.clone()),
        RateLimiter::token_bucket(100, 100.0).unwrap(),
    )
    .with_admission(Arc::new(Admission::new()))
    .with_single_flight();
    let req = GatewayRequest::new("sf_demo", "https://x.test/series?id=1")
        .unwrap()
        .with_auth(Auth::Query {
            name: "api_key",
            value: SecretString::new(KEY),
        });

    let mut handles = Vec::new();
    for _ in 0..4 {
        let gw = gw.clone();
        let req = req.clone();
        handles.push(tokio::spawn(async move { gw.get(&req).await }));
    }
    tokio::task::yield_now().await;
    let while_running = format!("{gw:?}");
    for h in handles {
        assert_eq!(h.await.unwrap().unwrap().body, b"shared");
    }
    assert_eq!(t.requests().len(), 1, "followers shared one transport call");
    assert!(
        t.requests()[0].url.as_str().contains(KEY),
        "the key reached the transport"
    );

    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("sf_demo"), "expected gateway logs: {logs}");
    for text in [
        &logs,
        &while_running,
        &format!("{gw:?}"),
        &format!("{req:?}"),
    ] {
        assert!(!text.contains(KEY), "secret leaked: {text}");
        assert!(!text.contains("api_key"), "query credential leaked: {text}");
        // A SHA-256 key in hex would be a 64-char hex run.
        let longest_hex = text
            .split(|c: char| !c.is_ascii_hexdigit())
            .map(str::len)
            .max()
            .unwrap_or(0);
        assert!(longest_hex < 32, "a hash-like run leaked: {text}");
    }
}
