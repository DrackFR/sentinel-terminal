//! SPEC-0033 PF-5(a): the allow-listed `Accept` header surface of `GatewayRequest`,
//! recorded by `ScriptedTransport` and sent by the production `ReqwestTransport`
//! (over loopback only; no vendor endpoint is contacted).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use sentinel_providers::http::{
    GatewayRequest, HttpGateway, RawResponse, ReqwestTransport, ScriptedTransport, ACCEPT_ALLOWLIST,
};
use sentinel_providers::{ProviderError, RateLimiter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SDMX_CSV_2: &str = "application/vnd.sdmx.data+csv;version=2.0.0";
const SDMX_CSV_1: &str = "application/vnd.sdmx.data+csv;version=1.0.0";

fn req() -> GatewayRequest {
    GatewayRequest::new("bis", "https://example.invalid/api/v2/data").unwrap()
}

#[test]
fn allowlist_holds_exactly_the_two_sdmx_csv_versions() {
    assert_eq!(ACCEPT_ALLOWLIST, [SDMX_CSV_2, SDMX_CSV_1]);
}

#[test]
fn allowed_values_are_accepted_and_readable() {
    assert_eq!(req().accept(), None, "no Accept by default");
    for media_type in ACCEPT_ALLOWLIST {
        let r = req().with_accept(media_type).unwrap();
        assert_eq!(r.accept(), Some(*media_type));
    }
}

#[test]
fn values_outside_the_allowlist_are_invalid_config() {
    for bad in [
        "",
        "*/*",
        "text/html",
        "application/json",
        "application/vnd.sdmx.data+csv",
        "application/vnd.sdmx.data+csv;version=2.0.0 ",
        "APPLICATION/VND.SDMX.DATA+CSV;VERSION=2.0.0",
        "application/vnd.sdmx.data+csv;version=2.0.0\r\nX-Evil: 1",
    ] {
        let err = req().with_accept(bad).unwrap_err();
        assert!(
            matches!(err, ProviderError::InvalidConfig(_)),
            "{bad:?}: {err:?}"
        );
    }
}

#[tokio::test]
async fn scripted_transport_records_the_accept_header() {
    let transport = ScriptedTransport::new();
    transport.push(RawResponse::ok("a"));
    transport.push(RawResponse::ok("b"));
    let gw = HttpGateway::with_transport(
        Arc::new(transport.clone()),
        RateLimiter::token_bucket(10, 10.0).unwrap(),
    );

    gw.get(&req().with_accept(SDMX_CSV_2).unwrap())
        .await
        .unwrap();
    gw.get(&req()).await.unwrap();

    let seen = transport.requests();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].accept, Some(SDMX_CSV_2));
    assert_eq!(seen[1].accept, None);
}

/// One-shot HTTP/1.1 server: captures the request head, answers 200 and closes.
async fn serve_once() -> (String, tokio::task::JoinHandle<String>) {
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
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
        let _ = sock.shutdown().await;
        String::from_utf8_lossy(&seen).into_owned()
    });
    (base, task)
}

fn accept_lines(raw_request: &str) -> Vec<String> {
    raw_request
        .lines()
        .filter(|l| l.to_ascii_lowercase().starts_with("accept:"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn reqwest_transport_sends_the_accept_header_on_the_wire() {
    let gw = HttpGateway::with_transport(
        Arc::new(ReqwestTransport::new(Duration::from_secs(5)).unwrap()),
        RateLimiter::token_bucket(10, 10.0).unwrap(),
    );

    let (base, server) = serve_once().await;
    let r = GatewayRequest::new("bis", &format!("{base}/api/v2/data"))
        .unwrap()
        .with_accept(SDMX_CSV_2)
        .unwrap();
    assert_eq!(gw.get(&r).await.unwrap().body, b"ok");
    assert_eq!(
        accept_lines(&server.await.unwrap()),
        [format!("accept: {SDMX_CSV_2}")],
        "exactly one Accept header, the allow-listed value"
    );

    // Without `with_accept` the request carries no SDMX media type.
    let (base, server) = serve_once().await;
    let r = GatewayRequest::new("bis", &format!("{base}/api/v2/data")).unwrap();
    gw.get(&r).await.unwrap();
    assert!(
        accept_lines(&server.await.unwrap())
            .iter()
            .all(|l| !l.contains("sdmx")),
        "no SDMX Accept unless requested"
    );
}
