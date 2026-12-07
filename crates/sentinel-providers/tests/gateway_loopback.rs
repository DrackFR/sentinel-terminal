//! Production transport (`reqwest`) over loopback only: `Retry-After` in both RFC 9110
//! forms, a 429 whose body is truncated, and the validated `User-Agent` override on the
//! wire. No vendor endpoint is contacted.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use sentinel_providers::http::{
    GatewayRequest, HttpGateway, HttpTransport, ReqwestTransport, ResponseHead,
};
use sentinel_providers::official::clock::FixedClock;
use sentinel_providers::{ProviderError, RateLimiter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// Gateway clock: Monday 2026-12-07 12:00:00 UTC.
const NOW: &str = "2026-12-07T12:00:00Z";

/// One-shot HTTP/1.1 server: captures the request head, writes `response` verbatim
/// and closes the connection. Returns the base URL and the captured request.
async fn serve_once(response: String) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = sock.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            seen.extend_from_slice(&buf[..n]);
        }
        sock.write_all(response.as_bytes()).await.unwrap();
        let _ = sock.shutdown().await;
        String::from_utf8_lossy(&seen).into_owned()
    });
    (base, task)
}

fn http_429(retry_after: &str, content_length: usize, body: &str) -> String {
    format!(
        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {retry_after}\r\nContent-Length: {content_length}\r\nConnection: close\r\n\r\n{body}"
    )
}

fn transport() -> ReqwestTransport {
    ReqwestTransport::new(Duration::from_secs(5))
        .unwrap()
        .with_clock(Arc::new(FixedClock(NOW.parse::<Timestamp>().unwrap())))
}

/// Gateway with no 429 retries over a sequential limiter, so one call = one attempt.
fn gateway() -> (HttpGateway, RateLimiter) {
    let limiter = RateLimiter::sequential_burst_one(Duration::ZERO);
    let gw =
        HttpGateway::with_transport(Arc::new(transport()), limiter.clone()).with_max_retries(0);
    (gw, limiter)
}

fn throttled_wait(err: &ProviderError) -> Duration {
    match err {
        ProviderError::Throttled { retry_after, .. } => *retry_after,
        other => panic!("expected Throttled, got {other:?}"),
    }
}

#[tokio::test]
async fn http_date_retry_after_in_the_future_blocks_until_that_date() {
    // IMF-fixdate two minutes after the gateway clock.
    let (base, server) = serve_once(http_429("Mon, 07 Dec 2026 12:02:00 GMT", 0, "")).await;
    let (gw, limiter) = gateway();
    let err = gw
        .get(&GatewayRequest::new("loopback", &format!("{base}/x")).unwrap())
        .await
        .unwrap_err();
    assert_eq!(
        throttled_wait(&err),
        Duration::from_secs(120),
        "not the 50-75 ms jitter"
    );
    assert!(limiter.block_remaining() > Duration::from_secs(119));
    server.await.unwrap();
}

#[tokio::test]
async fn http_date_retry_after_in_the_past_falls_back_to_the_minimal_backoff() {
    let (base, server) = serve_once(http_429("Mon, 07 Dec 2026 11:00:00 GMT", 0, "")).await;
    let (gw, limiter) = gateway();
    let err = gw
        .get(&GatewayRequest::new("loopback", &format!("{base}/x")).unwrap())
        .await
        .unwrap_err();
    let wait = throttled_wait(&err);
    // Clamped to zero, so only the first jittered backoff step (50-75 ms) applies.
    assert!(
        wait >= Duration::from_millis(50) && wait <= Duration::from_millis(75),
        "{wait:?}"
    );
    assert!(limiter.block_remaining() <= Duration::from_millis(75));
    server.await.unwrap();
}

#[tokio::test]
async fn a_truncated_429_body_still_registers_the_block() {
    // Promises 100 body bytes, sends 7, closes: reading the body fails.
    let truncated = || http_429("30", 100, "partial");

    // The head reaches the observer before the body read fails.
    let (base, server) = serve_once(truncated()).await;
    let heads = Mutex::new(Vec::<ResponseHead>::new());
    let record = |h: &ResponseHead| heads.lock().unwrap().push(*h);
    let req = GatewayRequest::new("loopback", &format!("{base}/x")).unwrap();
    let raw = transport().execute_observed(&req, &record).await;
    assert!(matches!(raw, Err(ProviderError::Transport(_))), "{raw:?}");
    assert_eq!(
        heads.lock().unwrap().as_slice(),
        [ResponseHead {
            status: 429,
            retry_after: Some(Duration::from_secs(30)),
        }]
    );
    server.await.unwrap();

    // Through the gateway: the block is registered despite the body error.
    let (base, server) = serve_once(truncated()).await;
    let (gw, limiter) = gateway();
    let err = gw
        .get(&GatewayRequest::new("loopback", &format!("{base}/x")).unwrap())
        .await
        .unwrap_err();
    assert_eq!(throttled_wait(&err), Duration::from_secs(30));
    assert!(limiter.block_remaining() > Duration::from_secs(29));
    server.await.unwrap();
}

fn user_agent_lines(raw_request: &str) -> Vec<String> {
    raw_request
        .lines()
        .filter(|l| l.to_ascii_lowercase().starts_with("user-agent:"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn validated_user_agent_override_reaches_the_wire() {
    let ok = || "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned();

    // Gateway-wide override (ASCII spaces trimmed after validation).
    let (base, server) = serve_once(ok()).await;
    let gw = HttpGateway::with_transport(
        Arc::new(transport()),
        RateLimiter::token_bucket(10, 10.0).unwrap(),
    )
    .with_user_agent("  Sentinel research ops@example.org  ")
    .unwrap();
    let resp = gw
        .get(&GatewayRequest::new("sec", &format!("{base}/x")).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.body, b"ok");
    assert_eq!(
        user_agent_lines(&server.await.unwrap()),
        ["user-agent: Sentinel research ops@example.org"]
    );

    // Per-request override wins over the gateway default.
    let (base, server) = serve_once(ok()).await;
    let req = GatewayRequest::new("sec", &format!("{base}/y"))
        .unwrap()
        .with_user_agent("Sentinel per-request ops@example.org")
        .unwrap();
    gw.get(&req).await.unwrap();
    assert_eq!(
        user_agent_lines(&server.await.unwrap()),
        ["user-agent: Sentinel per-request ops@example.org"]
    );
}
