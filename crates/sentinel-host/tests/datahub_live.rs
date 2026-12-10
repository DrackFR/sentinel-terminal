//! Live DataHub forwarding over the real `SHP1` endpoint (SPEC-0006 A4.5, 2026-12-10):
//! a verified listing + `datahub.subscribe` make the host poll one batched (synthetic)
//! Yahoo quote and push `DataHubEnvelope` frames to the subscribed desktop connection;
//! after `datahub.unsubscribe` (or with personal-use sources off) nothing is polled or
//! pushed. Synthetic payloads only, served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::*;
use sentinel_core::shp1::{ClientRole, DataHubEnvelopeDto, FrameKind, MarketTickPayloadDto};
use sentinel_host::ipc::auth::{client_handshake, role_key};
use sentinel_host::ipc::frame::{read_frame, Frame};
use sentinel_host::runtime::HostRuntimeBuilder;
use sentinel_providers::http::{BoxFuture, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};
use zeroize::Zeroizing;

const TOKEN: [u8; 32] = [0x3c; 32];
const NOW: &str = "2026-12-10T15:00:00Z";

/// Answers `/v7/finance/quote` with a synthetic row per symbol; counts the requests.
#[derive(Default)]
struct QuoteRouter {
    quotes: AtomicUsize,
}

impl HttpTransport for QuoteRouter {
    fn execute<'a>(
        &'a self,
        req: &'a sentinel_providers::http::GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        let body = if url.path().ends_with("/v7/finance/quote") {
            self.quotes.fetch_add(1, Ordering::SeqCst);
            let symbols = url
                .query_pairs()
                .find(|(k, _)| k == "symbols")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let rows: Vec<Value> = symbols
                .split(',')
                .map(|s| {
                    json!({
                        "symbol": s,
                        "regularMarketPrice": 38.25,
                        "regularMarketTime": ts("2026-12-10T14:59:30Z").as_second(),
                        "regularMarketVolume": 1_234_500,
                        "exchangeDataDelayedBy": 0,
                        "currency": "BRL",
                    })
                })
                .collect();
            json!({"quoteResponse": {"result": rows, "error": null}})
                .to_string()
                .into_bytes()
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

async fn serve(personal_use: bool) -> (String, Arc<QuoteRouter>, tempfile::TempDir) {
    let router = Arc::new(QuoteRouter::default());
    let dir = tempfile::tempdir().unwrap();
    let mut config = sentinel_host::config::HostConfig::default();
    config.personal_use_sources_enabled = personal_use;
    let identity = Arc::new(FixtureIdentity::default().with("PETR4", "B3", FIGI_PETR4));
    let host = HostRuntimeBuilder::new(storage(dir.path()), config)
        .clock(Arc::new(sentinel_host::clock::FakeClock::new(ts(NOW))))
        .identity(identity)
        .http_transport(router.clone())
        .live_cadence(Duration::from_millis(300), Duration::from_millis(50))
        .build()
        .await
        .unwrap();
    let ep = endpoint(dir.path());
    let ep2 = ep.clone();
    tokio::spawn(async move {
        host.serve(&ep2, Zeroizing::new(TOKEN)).await.unwrap();
    });
    (ep, router, dir)
}

async fn desktop(ep: &str) -> Conn {
    let mut conn = connect(ep).await;
    client_handshake(
        &mut conn,
        ClientRole::Desktop,
        &role_key(&TOKEN, ClientRole::Desktop),
    )
    .await
    .unwrap();
    conn
}

/// The next `DataHubEnvelope` within `wait`, skipping heartbeats and events.
async fn next_envelope(conn: &mut Conn, wait: Duration) -> Option<DataHubEnvelopeDto> {
    tokio::time::timeout(wait, async {
        loop {
            let Frame::Json(header, text) = read_frame(conn, false).await.ok()? else {
                return None;
            };
            if header.frame_kind() == FrameKind::DataHubEnvelope {
                assert_eq!(header.request_id(), 0, "an unsolicited push");
                return Some(serde_json::from_str(&text).unwrap());
            }
        }
    })
    .await
    .ok()
    .flatten()
}

async fn learn_listing(conn: &mut Conn) {
    let (kind, body) = request(
        conn,
        1,
        "identity.resolve",
        json!({"symbol": "PETR4", "namespace_hint": {"kind": "user", "exchange": "B3"},
               "asset_class": null, "as_of": NOW}),
    )
    .await;
    assert_eq!(kind, FrameKind::ControlResp, "{body}");
    assert_eq!(body["payload"]["family"]["canonical"], FIGI_PETR4, "{body}");
}

#[tokio::test]
async fn a_published_tick_reaches_the_subscribed_desktop_and_stops_after_unsubscribe() {
    let (ep, router, _dir) = serve(true).await;
    let mut conn = desktop(&ep).await;
    learn_listing(&mut conn).await;
    let topic = format!("market:quote:{FIGI_PETR4}");

    let (kind, body) = request(&mut conn, 2, "datahub.subscribe", json!({"topic": topic})).await;
    assert_eq!(kind, FrameKind::ControlResp, "{body}");
    assert_eq!(body["payload"]["topic"], topic);
    assert_eq!(body["payload"]["source"], "yahoo");
    assert_eq!(body["payload"]["active_topics"], 1);

    let env = next_envelope(&mut conn, Duration::from_secs(10))
        .await
        .expect("a quote envelope");
    assert_eq!(env.topic, topic);
    assert_eq!(env.source_provider, "yahoo");
    let MarketTickPayloadDto::Quote(q) = &env.payload else {
        panic!("not a quote: {env:?}")
    };
    assert_eq!(q.last, 38.25);
    assert_eq!(q.figi, FIGI_PETR4);
    // Capture time is the host clock (Rule D3); the venue time is the quote's own.
    assert_eq!(env.received_at_ns, ts(NOW).as_nanosecond() as i64);
    assert!(q.timestamp_ns < env.received_at_ns);
    // The next cycle keeps the topic alive with a strictly larger sequence.
    let next = next_envelope(&mut conn, Duration::from_secs(10))
        .await
        .expect("a second envelope");
    assert!(next.sequence > env.sequence);
    let (_, ping) = request(&mut conn, 3, "health.ping", json!({})).await;
    assert_eq!(ping["payload"]["active_subscriptions"], 1);

    // Unsubscribe: demand drops to zero, polling and pushes stop.
    let (kind, body) = request(
        &mut conn,
        4,
        "datahub.unsubscribe",
        json!({"topic": topic}),
    )
    .await;
    assert_eq!(kind, FrameKind::ControlResp, "{body}");
    assert_eq!(body["payload"]["active_topics"], 0);
    // Drain a frame already in flight, then nothing more arrives.
    let _ = next_envelope(&mut conn, Duration::from_millis(100)).await;
    let polled = router.quotes.load(Ordering::SeqCst);
    assert!(
        next_envelope(&mut conn, Duration::from_millis(1_500))
            .await
            .is_none(),
        "no envelope after unsubscribe"
    );
    assert_eq!(router.quotes.load(Ordering::SeqCst), polled, "no more polling");
    let (_, ping) = request(&mut conn, 5, "health.ping", json!({})).await;
    assert_eq!(ping["payload"]["active_subscriptions"], 0);
}

#[tokio::test]
async fn a_closed_connection_releases_its_demand_and_other_topics_are_not_forwarded() {
    let (ep, _router, _dir) = serve(true).await;
    let mut a = desktop(&ep).await;
    learn_listing(&mut a).await;
    let mut b = desktop(&ep).await;
    let topic = format!("market:quote:{FIGI_PETR4}");
    request(&mut a, 2, "datahub.subscribe", json!({"topic": topic})).await;
    // `b` holds another topic only: it never sees `a`'s quotes.
    let (_, body) = request(
        &mut b,
        2,
        "datahub.subscribe",
        json!({"topic": format!("market:quote:{FIGI_OTHER}")}),
    )
    .await;
    assert_eq!(body["payload"]["source"], "yahoo");
    assert!(next_envelope(&mut a, Duration::from_secs(10)).await.is_some());
    assert!(next_envelope(&mut b, Duration::from_millis(800)).await.is_none());
    drop(a);
    // `b` sees the demand of `a` released (only its own topic is left).
    let mut left = 2;
    for _ in 0..40 {
        let (_, ping) = request(&mut b, 3, "health.ping", json!({})).await;
        left = ping["payload"]["active_subscriptions"].as_u64().unwrap();
        if left == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(left, 1);
}

#[tokio::test]
async fn personal_use_off_records_demand_but_polls_nothing() {
    let (ep, router, _dir) = serve(false).await;
    let mut conn = desktop(&ep).await;
    learn_listing(&mut conn).await;
    let topic = format!("market:quote:{FIGI_PETR4}");
    let (kind, body) = request(&mut conn, 2, "datahub.subscribe", json!({"topic": topic})).await;
    assert_eq!(kind, FrameKind::ControlResp);
    assert_eq!(body["payload"]["reason"], "NO_SOURCE");
    assert!(body["payload"].get("source").is_none());
    assert!(next_envelope(&mut conn, Duration::from_millis(800))
        .await
        .is_none());
    assert_eq!(router.quotes.load(Ordering::SeqCst), 0, "zero network calls");
    // A malformed topic is refused without side effect.
    let (kind, body) = request(
        &mut conn,
        3,
        "datahub.subscribe",
        json!({"topic": "market:quote:AAPL"}),
    )
    .await;
    assert_eq!(
        (kind, body["code"].as_str()),
        (FrameKind::Error, Some("INVALID_ARGUMENT"))
    );
}
