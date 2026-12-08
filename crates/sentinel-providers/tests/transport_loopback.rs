//! Rule S5 against the PRODUCTION transport (`reqwest`), over loopback only: a 3xx to
//! another origin must not be followed, so the credential-bearing URL is never
//! forwarded (no `Referer`, no second request that would bypass the limiter), and no
//! log line contains the key.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sentinel_providers::http::{Auth, GatewayRequest, HttpGateway, ReqwestTransport, SecretString};
use sentinel_providers::{ProviderError, RateLimiter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing_subscriber::fmt::MakeWriter;

const KEY: &str = "LOOPBACK-FRED-KEY-5521";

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
async fn redirects_to_another_origin_are_not_followed_and_the_key_never_leaks() {
    let cap = Capture::default();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_writer(cap.clone())
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .finish(),
    )
    .unwrap();

    let origin_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port_a = origin_a.local_addr().unwrap().port();
    let port_b = origin_b.local_addr().unwrap().port();

    let seen_by_a = Arc::new(Mutex::new(Vec::<u8>::new()));
    let seen_a = Arc::clone(&seen_by_a);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = origin_a.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            seen_a.lock().unwrap().extend_from_slice(&buf[..n]);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port_b}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let gw = HttpGateway::with_transport(
        Arc::new(ReqwestTransport::new(Duration::from_secs(5)).unwrap()),
        RateLimiter::token_bucket(100, 100.0).unwrap(),
    );
    let req = GatewayRequest::new(
        "fred_alfred",
        &format!("http://127.0.0.1:{port_a}/fred/obs"),
    )
    .unwrap()
    .with_query("series_id", "CPIAUCSL")
    .with_auth(Auth::Query {
        name: "api_key",
        value: SecretString::new(KEY),
    });
    let err = gw.get(&req).await.unwrap_err();
    assert!(
        matches!(err, ProviderError::Status { status: 302, .. }),
        "3xx must surface as an error, got {err:?}"
    );
    assert!(!err.to_string().contains(KEY));

    // The key did go to origin A (that is the request we made) ...
    let raw_a = String::from_utf8_lossy(&seen_by_a.lock().unwrap()).to_lowercase();
    assert!(raw_a.contains(&KEY.to_lowercase()), "{raw_a}");
    assert!(
        !raw_a.contains("referer"),
        "no Referer may be sent: {raw_a}"
    );

    // ... but origin B never received a connection (redirect not followed).
    let followed = tokio::time::timeout(Duration::from_millis(300), origin_b.accept()).await;
    assert!(followed.is_err(), "the cross-origin redirect was followed");

    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.contains(KEY), "key leaked into logs: {logs}");
    assert!(!logs.contains("api_key"), "query key name leaked: {logs}");
}
