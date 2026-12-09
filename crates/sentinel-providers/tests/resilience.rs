//! SPEC-0028 M1 resilience tests (§4.2, §4.2.10 mapping). Offline: paused virtual time
//! and `ScriptedTransport`, except the one loopback test for header casing.
//!
//! Unless noted, the spacing `GAP` is a fixed cell of 110 ms, burst 1.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod policy_support;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rand::rngs::SmallRng;
use rand::SeedableRng;
use sentinel_core::{ProviderId, ProviderManifest};
use sentinel_providers::http::{
    parse_retry_after, Admission, BoxFuture, BreakerState, GatewayRequest, HttpGateway,
    HttpTransport, RawResponse, RequestBudget, RequestOptions, ReqwestTransport, RetryPolicy,
    ScriptedTransport, TransportKind, BREAKER_COOLDOWN,
};
use sentinel_providers::policy::limits::{max_cost_per_request, windows_for, CredentialState};
use sentinel_providers::policy::{policy, LimitUnitName};
use sentinel_providers::rate_limit::{CompositeLimiter, LimitUnit, Window};
use sentinel_providers::{ProviderError, ProviderRegistry, RateLimiter, SecretString};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

const MS: fn(u64) -> Duration = Duration::from_millis;
const GAP: Duration = Duration::from_millis(110);

fn gap_limiter() -> RateLimiter {
    RateLimiter::gcra_fixed_window(1, GAP, 1).unwrap()
}

fn free_limiter() -> RateLimiter {
    RateLimiter::token_bucket(10_000, 10_000.0).unwrap()
}

fn gw_with(t: &ScriptedTransport, limiter: RateLimiter) -> HttpGateway {
    HttpGateway::with_transport(Arc::new(t.clone()), limiter)
        .with_admission(Arc::new(Admission::new()))
        .with_rng_seed(28)
}

fn status(code: u16) -> RawResponse {
    RawResponse {
        status: code,
        retry_after: None,
        body: vec![],
    }
}

fn status_ra(code: u16, retry_after: Duration) -> RawResponse {
    RawResponse {
        status: code,
        retry_after: Some(retry_after),
        body: vec![],
    }
}

fn req(path: &str) -> GatewayRequest {
    GatewayRequest::new("resilience", &format!("https://x.test/{path}")).unwrap()
}

fn no_transient(policy: RetryPolicy) -> RetryPolicy {
    RetryPolicy {
        max_retries_transient: 0,
        ..policy
    }
}

/// Dispatch offsets (from `t0`) of every recorded request, in order.
fn offsets(t: &ScriptedTransport, t0: Instant) -> Vec<Duration> {
    t.requests().iter().map(|r| r.at - t0).collect()
}

// ------------------------------------------------------------------ rate limiting

#[test]
fn policy_sec_edgar_at_most_10_per_s() {
    // #1: the sec_edgar policy row spaces requests >= 100 ms.
    let row = policy().unwrap().row("sec_edgar").unwrap();
    let windows = windows_for(row, CredentialState::None).unwrap();
    assert_eq!(windows.len(), 1);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    rt.block_on(async {
        let limiter = CompositeLimiter::new(&windows).unwrap();
        let waits: Vec<Duration> = (0..5).map(|_| limiter.reserve(1).unwrap()).collect();
        assert_eq!(waits, [MS(0), MS(100), MS(200), MS(300), MS(400)]);
    });
}

#[tokio::test(start_paused = true)]
async fn rl_sequential_calls_spaced_by_gap() {
    // #2
    let t = ScriptedTransport::new();
    for _ in 0..4 {
        t.push(RawResponse::ok("{}"));
    }
    let gw = gw_with(&t, gap_limiter());
    let t0 = Instant::now();
    for i in 0..4 {
        gw.get(&req(&format!("s{i}"))).await.unwrap();
    }
    assert_eq!(offsets(&t, t0), [MS(0), MS(110), MS(220), MS(330)]);
}

async fn spawn_gets(gw: &HttpGateway, n: usize) {
    let mut handles = Vec::new();
    for i in 0..n {
        let gw = gw.clone();
        handles.push(tokio::spawn(async move {
            gw.get(&req(&format!("c{i}"))).await.unwrap();
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn rl_simultaneous_callers_consecutive_slots() {
    // #3
    let t = ScriptedTransport::new();
    for _ in 0..3 {
        t.push(RawResponse::ok("{}"));
    }
    let gw = gw_with(&t, gap_limiter());
    let t0 = Instant::now();
    spawn_gets(&gw, 3).await;
    let mut at = offsets(&t, t0);
    at.sort();
    assert_eq!(at, [MS(0), MS(110), MS(220)]);
}

#[tokio::test(start_paused = true)]
async fn rl_concurrent_tasks_queue_without_burst() {
    // #4
    let t = ScriptedTransport::new();
    for _ in 0..5 {
        t.push(RawResponse::ok("{}"));
    }
    let gw = gw_with(&t, gap_limiter());
    let t0 = Instant::now();
    spawn_gets(&gw, 5).await;
    let mut at = offsets(&t, t0);
    at.sort();
    assert_eq!(at.len(), 5);
    for w in at.windows(2) {
        assert!(w[1] - w[0] >= GAP, "{at:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn rl_idle_source_no_burst_credit() {
    // #5: idle 10 s, then 2 calls: 0 and 110 ms.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("{}"));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, gap_limiter());
    tokio::time::advance(Duration::from_secs(10)).await;
    let t0 = Instant::now();
    gw.get(&req("a")).await.unwrap();
    gw.get(&req("b")).await.unwrap();
    assert_eq!(offsets(&t, t0), [MS(0), MS(110)]);
}

#[tokio::test(start_paused = true)]
async fn rl_partial_wait_no_drift() {
    // #6: calls at 0 and 60 ms: the second waits 50 ms; a third at 220 ms waits 0.
    let t = ScriptedTransport::new();
    for _ in 0..3 {
        t.push(RawResponse::ok("{}"));
    }
    let gw = gw_with(&t, gap_limiter());
    let t0 = Instant::now();
    gw.get(&req("a")).await.unwrap();
    tokio::time::advance(MS(60)).await;
    gw.get(&req("b")).await.unwrap();
    assert_eq!(Instant::now() - t0, MS(110), "second waited exactly 50 ms");
    tokio::time::advance(MS(110)).await;
    gw.get(&req("c")).await.unwrap();
    assert_eq!(offsets(&t, t0), [MS(0), MS(110), MS(220)]);
}

#[tokio::test(start_paused = true)]
async fn rl_providers_independent() {
    // #7
    let ta = ScriptedTransport::new();
    let tb = ScriptedTransport::new();
    ta.push(RawResponse::ok("{}"));
    tb.push(RawResponse::ok("{}"));
    let a = gw_with(&ta, gap_limiter());
    let b = gw_with(&tb, gap_limiter());
    let t0 = Instant::now();
    let (qa, qb) = (req("a"), req("b"));
    let (ra, rb) = tokio::join!(a.get(&qa), b.get(&qb));
    ra.unwrap();
    rb.unwrap();
    assert_eq!(offsets(&ta, t0), [MS(0)]);
    assert_eq!(offsets(&tb, t0), [MS(0)]);
}

#[test]
fn policy_every_provider_declares_limits() {
    // #8: in Sentinel no provider may be unlisted (§4.3.4 rule 10).
    let report = policy_support::run_real_gate();
    let rule10: Vec<_> = report.violations.iter().filter(|v| v.rule == 10).collect();
    assert!(rule10.is_empty(), "{rule10:?}");
}

#[tokio::test(start_paused = true)]
async fn rl_token_bucket_tolerance_exact() {
    // §4.2.5: token_bucket(3, 1.5/s): three waits of exactly 0 ns, a fourth of
    // 666_666_667 ns.
    let rl = RateLimiter::token_bucket(3, 1.5).unwrap();
    let waits: Vec<Duration> = (0..4).map(|_| rl.reserve(1).unwrap()).collect();
    assert_eq!(
        waits,
        [
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::from_nanos(666_666_667)
        ]
    );
}

fn composite_windows() -> [Window; 2] {
    [
        Window {
            max: 2,
            per: Duration::from_secs(1),
            burst: 2,
            unit: LimitUnit::Request,
        },
        Window {
            max: 3,
            per: Duration::from_secs(10),
            burst: 3,
            unit: LimitUnit::Request,
        },
    ]
}

#[tokio::test(start_paused = true)]
async fn rl_composite_multi_window_releases() {
    // §4.2.6 normative vector.
    let expected = [
        Duration::ZERO,
        Duration::ZERO,
        Duration::from_nanos(500_000_000),
        Duration::from_nanos(3_333_333_333),
    ];
    let limiter = CompositeLimiter::new(&composite_windows()).unwrap();
    let waits: Vec<Duration> = (0..4).map(|_| limiter.reserve(1).unwrap()).collect();
    assert_eq!(waits, expected);

    // The same windows layered on a permissive profile limiter release identically.
    let profile = sentinel_core::RateLimit {
        kind: sentinel_core::RateLimitKind::TokenBucket,
        requests: 1000,
        per_seconds: 1,
        burst: Some(1000),
    };
    let rl = RateLimiter::from_profile_with_windows(&profile, &composite_windows()).unwrap();
    let t0 = Instant::now();
    let mut handles = Vec::new();
    for _ in 0..4 {
        let rl = rl.clone();
        handles.push(tokio::spawn(async move {
            rl.acquire(1).await.unwrap();
            Instant::now()
        }));
        tokio::task::yield_now().await;
    }
    let mut released = Vec::new();
    for h in handles {
        released.push(h.await.unwrap() - t0);
    }
    // Tokio timers fire on a 1 ms grid: each release is at the exact instant rounded
    // up to the next millisecond, never earlier.
    for (got, want) in released.iter().zip(expected) {
        assert!(*got >= want && *got < want + MS(1), "{released:?}");
    }
}

const OPENFIGI_TOML: &str = r#"
id = "openfigi"
region = "Global"
asset_classes = ["EQ"]
protocols = ["rest"]
pit_vintages = false
byok_required = false
commercial_redistribution_allowed = false
contract_tests = []

[rate_limit]
kind = "fixed_window"
requests = 25
per_seconds = 60
"#;

#[tokio::test(start_paused = true)]
async fn per_credential_openfigi_selection() {
    // §4.2.7 selection vector.
    let row = policy().unwrap().row("openfigi").unwrap();
    let requests = |state| -> Vec<(u32, Duration)> {
        windows_for(row, state)
            .unwrap()
            .into_iter()
            .filter(|w| w.unit == LimitUnit::Request)
            .map(|w| (w.max, w.per))
            .collect()
    };
    assert_eq!(
        requests(CredentialState::None),
        [(25, Duration::from_secs(60))]
    );
    assert_eq!(
        requests(CredentialState::Key),
        [(25, Duration::from_secs(6))]
    );
    assert_eq!(
        max_cost_per_request(row, CredentialState::None, LimitUnitName::Job),
        Some(10)
    );
    assert_eq!(
        max_cost_per_request(row, CredentialState::Key, LimitUnitName::Job),
        Some(100)
    );

    // Each credential fingerprint gets its own limiter; a key change drops the old one.
    let mut reg = ProviderRegistry::new();
    reg.register(ProviderManifest::from_toml_str(OPENFIGI_TOML).unwrap())
        .unwrap();
    let id = ProviderId::new("openfigi").unwrap();
    let k1 = SecretString::new("key-one");
    let k2 = SecretString::new("key-two");
    let a = reg
        .limiter_for_credential(&id, CredentialState::Key, Some(&k1))
        .unwrap();
    let again = reg
        .limiter_for_credential(&id, CredentialState::Key, Some(&k1))
        .unwrap();
    assert!(a.same_as(&again), "same key, same limiter");
    let b = reg
        .limiter_for_credential(&id, CredentialState::Key, Some(&k2))
        .unwrap();
    assert!(!a.same_as(&b), "a key change gives a fresh limiter");
    assert_eq!(b.extra_windows().len(), 2);
    let none = reg
        .limiter_for_credential(&id, CredentialState::None, None)
        .unwrap();
    assert!(!none.same_as(&b));
    assert!(none
        .extra_windows()
        .iter()
        .any(|w| w.unit == LimitUnit::Request && w.per == Duration::from_secs(60)));
}

// ------------------------------------------------------------------ gateway retries

#[tokio::test(start_paused = true)]
async fn gw_retry_padded_to_next_slot() {
    // #9: 502 then 200 with backoff_base = 40 ms (< GAP): released at exactly 110 ms.
    let t = ScriptedTransport::new();
    t.push(status(502));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, gap_limiter()).with_retry_policy(RetryPolicy {
        backoff_base: MS(40),
        ..RetryPolicy::default()
    });
    let t0 = Instant::now();
    gw.get(&req("x")).await.unwrap();
    assert_eq!(offsets(&t, t0), [MS(0), MS(110)]);
}

#[tokio::test(start_paused = true)]
async fn gw_backoff_longer_than_gap_not_padded() {
    // #10: 503 with Retry-After: 1, then 200: the retry is released at exactly 1 s.
    let t = ScriptedTransport::new();
    t.push(status_ra(503, Duration::from_secs(1)));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, gap_limiter());
    let t0 = Instant::now();
    gw.get(&req("x")).await.unwrap();
    assert_eq!(offsets(&t, t0), [MS(0), Duration::from_secs(1)]);
}

const S: &str = "S3cr3tT0kenValue";

#[test]
fn err_invalid_url_not_chained_a() {
    // #11
    let err = GatewayRequest::new("x", &format!("not a url ?token={S}")).unwrap_err();
    assert_eq!(err.to_string(), "invalid request URL");
}

fn assert_no_url_parts(err: &ProviderError, parts: &[&str]) {
    let mut chain = vec![err.to_string(), format!("{err:?}")];
    let mut src = std::error::Error::source(err);
    while let Some(e) = src {
        chain.push(e.to_string());
        src = e.source();
    }
    for text in &chain {
        for part in parts {
            assert!(!text.contains(part), "{part:?} leaked into {text:?}");
        }
    }
}

#[test]
fn err_invalid_url_not_chained_b() {
    // #12
    let url = format!("https://user:{S}@[bad-host/private-path?token={S}");
    let err = GatewayRequest::new("x", &url).unwrap_err();
    assert_eq!(err.to_string(), "invalid request URL");
    assert!(std::error::Error::source(&err).is_none());
    assert_no_url_parts(&err, &[S, "user", "bad-host", "private-path", "token"]);
}

#[tokio::test]
async fn err_invalid_url_not_chained_c() {
    // #13: a URL the parser accepts but the production transport rejects (scheme).
    let url = format!("ftp://user:{S}@x.test/private-path?token={S}");
    let req = GatewayRequest::new("x", &url).unwrap();
    let gw = HttpGateway::with_transport(
        Arc::new(ReqwestTransport::new(Duration::from_secs(5)).unwrap()),
        free_limiter(),
    );
    let err = gw.get(&req).await.unwrap_err();
    assert_eq!(err.to_string(), "invalid request URL");
    assert_eq!(err.transport_kind(), Some(TransportKind::InvalidUrl));
    assert!(std::error::Error::source(&err).is_none());
    assert_no_url_parts(&err, &[S, "user", "private-path", "token", "ftp"]);
}

#[tokio::test(start_paused = true)]
async fn gw_transport_error_then_success_ok() {
    // #16
    let t = ScriptedTransport::new();
    t.push_transport_error(TransportKind::Connect);
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    gw.get(&req("x")).await.unwrap();
    assert_eq!(t.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn gw_transient_retried_twice_exponential() {
    // #17
    for code in [502, 503, 504] {
        let t = ScriptedTransport::new();
        for _ in 0..3 {
            t.push(status(code));
        }
        t.push(RawResponse::ok("never reached"));
        let gw = gw_with(&t, free_limiter());
        let t0 = Instant::now();
        let err = gw.get(&req("x")).await.unwrap_err();
        assert!(
            matches!(err, ProviderError::Status { status, .. } if status == code),
            "{err:?}"
        );
        let at = offsets(&t, t0);
        assert_eq!(at.len(), 3, "{code}: 3 attempts");
        let (d1, d2) = (at[1] - at[0], at[2] - at[1]);
        assert!(d1 >= MS(250) && d1 < MS(500), "{code}: {d1:?}");
        assert!(d2 >= MS(500) && d2 < MS(1000), "{code}: {d2:?}");
    }
}

#[test]
fn gw_jitter_within_half_to_full() {
    // #18: 1000 seeded draws per attempt, all in [base * 2^k / 2, base * 2^k).
    let p = RetryPolicy::default();
    let mut rng = SmallRng::seed_from_u64(0x5e47);
    for k in 0..2u32 {
        let full = p.backoff_base * 2u32.pow(k);
        for _ in 0..1000 {
            let d = p.draw_backoff(k, &mut rng);
            assert!(d >= full / 2 && d < full, "attempt {k}: {d:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn gw_client_errors_not_retried() {
    // #19
    for code in [400, 401, 403, 404, 410, 451, 500, 501, 505] {
        let t = ScriptedTransport::new();
        t.push(status(code));
        t.push(RawResponse::ok("never reached"));
        let gw = gw_with(&t, free_limiter());
        let err = gw.get(&req("x")).await.unwrap_err();
        assert!(
            matches!(err, ProviderError::Status { status, .. } if status == code),
            "{err:?}"
        );
        assert_eq!(t.requests().len(), 1, "{code}: one attempt");
    }
}

#[tokio::test(start_paused = true)]
async fn gw_retry_after_seconds_honoured() {
    // #20
    let t = ScriptedTransport::new();
    t.push(status_ra(429, Duration::from_secs(3)));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    let t0 = Instant::now();
    gw.get(&req("x")).await.unwrap();
    assert_eq!(offsets(&t, t0), [MS(0), Duration::from_secs(3)]);
}

#[tokio::test(start_paused = true)]
async fn gw_retry_after_http_date_honoured() {
    // #21: an IMF-fixdate equal to now + 5 s.
    let now: jiff::Timestamp = "2026-12-07T12:00:00Z".parse().unwrap();
    let wait = parse_retry_after("Mon, 07 Dec 2026 12:00:05 GMT", now).unwrap();
    assert_eq!(wait, Duration::from_secs(5));
    let t = ScriptedTransport::new();
    t.push(status_ra(429, wait));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    let t0 = Instant::now();
    gw.get(&req("x")).await.unwrap();
    assert_eq!(offsets(&t, t0), [MS(0), Duration::from_secs(5)]);
}

#[tokio::test(start_paused = true)]
async fn gw_retry_after_beyond_max_wait_throttled() {
    // #22: 429 with Retry-After: 11 > max_wait 10 s.
    let t = ScriptedTransport::new();
    t.push(status_ra(429, Duration::from_secs(11)));
    t.push(RawResponse::ok("never reached"));
    let gw = gw_with(&t, free_limiter());
    let t0 = Instant::now();
    let err = gw.get(&req("a")).await.unwrap_err();
    assert!(
        matches!(err, ProviderError::Throttled { retry_after, .. } if retry_after == Duration::from_secs(11)),
        "{err:?}"
    );
    assert_eq!(t.requests().len(), 1);
    assert_eq!(Instant::now(), t0, "the gateway never slept");
    // The limiter block is still registered: a second caller fails fast.
    let err = gw.get(&req("b")).await.unwrap_err();
    assert!(matches!(err, ProviderError::Saturated { .. }), "{err:?}");
    assert_eq!(t.requests().len(), 1);
    // Q6: a background job raising max_wait to 120 s waits the block out instead.
    let ok = gw
        .get_with(
            &req("c"),
            RequestOptions {
                max_wait: Some(Duration::from_secs(120)),
            },
        )
        .await
        .unwrap();
    assert_eq!(ok.body, b"never reached");
    assert_eq!(offsets(&t, t0)[1], Duration::from_secs(11));
}

#[tokio::test(start_paused = true)]
async fn gw_retry_budget_stops() {
    // #23: the first attempt fails after 19.8 s: no retry.
    let t = ScriptedTransport::new();
    t.push_transport_error_after(MS(19_800), TransportKind::Connect);
    t.push(RawResponse::ok("never reached"));
    let gw = gw_with(&t, free_limiter());
    let err = gw.get(&req("x")).await.unwrap_err();
    assert_eq!(err.transport_kind(), Some(TransportKind::Connect));
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn gw_post_retried_only_when_idempotent() {
    // #24 (SPEC-0025 CS-2): a POST is retried only when the caller set
    // `with_idempotent(true)`, before or after the body; by default it is not.
    let body = br#"{"seriesid":["CUUR0000SA0"],"startyear":"2024"}"#.to_vec();
    let post = || req("timeseries").with_json_body(body.clone());
    let cases = [
        ("default", post(), false),
        ("explicit false", post().with_idempotent(false), false),
        ("true after body", post().with_idempotent(true), true),
        (
            "true before body",
            req("timeseries")
                .with_idempotent(true)
                .with_json_body(body.clone()),
            true,
        ),
    ];
    for first in [
        Ok(429_u16),
        Ok(502),
        Ok(503),
        Ok(504),
        Err(TransportKind::Connect),
        Err(TransportKind::BodyRead),
    ] {
        for (label, post_req, retried) in &cases {
            assert_eq!(post_req.idempotent, *retried, "{label}");
            let t = ScriptedTransport::new();
            match first {
                Ok(code) => t.push(status(code)),
                Err(kind) => t.push_transport_error(kind),
            }
            t.push(RawResponse::ok("{}"));
            let gw = gw_with(&t, free_limiter());
            let result = gw.post(post_req).await;
            let seen = t.requests();
            assert!(
                seen.iter()
                    .all(|r| r.method == "POST" && r.body.as_deref() == Some(body.as_slice())),
                "{first:?} {label}: every attempt is the same POST"
            );
            if *retried {
                assert_eq!(result.unwrap().body, b"{}", "{first:?} {label}");
                assert_eq!(seen.len(), 2, "{first:?} {label}: retried once");
            } else {
                let err = result.unwrap_err();
                assert!(
                    !matches!(err, ProviderError::CircuitOpen { .. }),
                    "{first:?} {label}: {err:?}"
                );
                assert_eq!(seen.len(), 1, "{first:?} {label}: exactly one attempt");
            }
        }
    }
}

/// One-shot loopback server: answers each of `responses` on its own connection.
async fn serve(responses: Vec<String>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        for response in responses {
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
        }
    });
    base
}

#[tokio::test]
async fn gw_retry_after_header_case_insensitive() {
    // #25: `retry-after` and `RETRY-AFTER` are both honoured on the wire.
    for header in ["retry-after", "RETRY-AFTER"] {
        let base = serve(vec![
            format!(
                "HTTP/1.1 429 Too Many Requests\r\n{header}: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned(),
        ])
        .await;
        let gw = HttpGateway::with_transport(
            Arc::new(ReqwestTransport::new(Duration::from_secs(5)).unwrap()),
            free_limiter(),
        );
        let started = std::time::Instant::now();
        let resp = gw
            .get(&GatewayRequest::new("loopback", &format!("{base}/x")).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.body, b"ok");
        assert!(
            started.elapsed() >= Duration::from_secs(1),
            "{header}: the 1 s Retry-After was honoured"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn gw_body_read_failure_retried() {
    // #27
    let t = ScriptedTransport::new();
    t.push_transport_error(TransportKind::BodyRead);
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    gw.get(&req("x")).await.unwrap();
    assert_eq!(t.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn gw_503_retry_after_blocks_limiter() {
    let t = ScriptedTransport::new();
    t.push(status_ra(503, Duration::from_secs(2)));
    t.push(RawResponse::ok("{}"));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    let t0 = Instant::now();
    let first = tokio::spawn({
        let gw = gw.clone();
        async move { gw.get(&req("a")).await }
    });
    tokio::task::yield_now().await;
    let second = gw.get(&req("b")).await;
    second.unwrap();
    first.await.unwrap().unwrap();
    let at = offsets(&t, t0);
    assert_eq!(at[0], Duration::ZERO);
    assert!(
        at[1] >= Duration::from_secs(2) && at[2] >= Duration::from_secs(2),
        "{at:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn gw_503_without_retry_after_does_not_block() {
    let t = ScriptedTransport::new();
    t.push(status(503));
    t.push(RawResponse::ok("{}"));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    let t0 = Instant::now();
    let first = tokio::spawn({
        let gw = gw.clone();
        async move { gw.get(&req("a")).await }
    });
    tokio::task::yield_now().await;
    gw.get(&req("b")).await.unwrap();
    assert_eq!(
        Instant::now(),
        t0,
        "the concurrent caller was released at 0"
    );
    first.await.unwrap().unwrap();
    let at = offsets(&t, t0);
    assert_eq!(&at[..2], [Duration::ZERO, Duration::ZERO]);
}

#[tokio::test(start_paused = true)]
async fn gw_limiter_block_beyond_max_wait_saturated() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("never reached"));
    let limiter = free_limiter();
    limiter.on_throttled(Some(Duration::from_secs(30)));
    let gw = gw_with(&t, limiter);
    let t0 = Instant::now();
    let err = gw.get(&req("x")).await.unwrap_err();
    assert!(
        matches!(err, ProviderError::Saturated { waited, .. } if waited.is_zero()),
        "{err:?}"
    );
    assert!(t.requests().is_empty(), "0 transport calls");
    assert_eq!(Instant::now(), t0, "the virtual clock is unchanged");
}

// ------------------------------------------------------------------ circuit breaker

fn breaker_gw(t: &ScriptedTransport) -> HttpGateway {
    gw_with(t, free_limiter()).with_retry_policy(no_transient(RetryPolicy::default()))
}

async fn open_breaker(t: &ScriptedTransport, gw: &HttpGateway) {
    for i in 0..5 {
        t.push(status(503));
        let _ = gw.get(&req(&format!("o{i}"))).await.unwrap_err();
    }
    assert!(matches!(gw.health().state, BreakerState::Open { .. }));
}

#[tokio::test(start_paused = true)]
async fn br_opens_after_5_and_fails_fast() {
    // #29
    let t = ScriptedTransport::new();
    let gw = breaker_gw(&t);
    open_breaker(&t, &gw).await;
    assert_eq!(t.requests().len(), 5);
    t.push(RawResponse::ok("never reached"));
    let err = gw.get(&req("sixth")).await.unwrap_err();
    assert!(
        matches!(err, ProviderError::CircuitOpen { retry_after, .. } if retry_after == Duration::from_secs(60)),
        "{err:?}"
    );
    assert_eq!(t.requests().len(), 5, "0 transport calls");
    assert_eq!(gw.health().short_circuited, 1);
    assert_eq!(gw.health().opened_total, 1);
}

#[tokio::test(start_paused = true)]
async fn br_probe_success_closes() {
    // #30
    let t = ScriptedTransport::new();
    let gw = breaker_gw(&t);
    open_breaker(&t, &gw).await;
    tokio::time::advance(BREAKER_COOLDOWN).await;
    assert_eq!(gw.health().state, BreakerState::HalfOpen);
    t.push(RawResponse::ok("{}"));
    gw.get(&req("probe")).await.unwrap();
    assert_eq!(gw.health().state, BreakerState::Closed);
    assert_eq!(gw.health().consecutive_unhealthy, 0);
}

#[tokio::test(start_paused = true)]
async fn br_probe_failure_reopens_single_probe() {
    // #31: 3 concurrent at +60 s: 1 transport call; 503 => Open again for 60 s; the
    // others get retry_after == 1 s.
    let t = ScriptedTransport::new();
    let gw = breaker_gw(&t);
    open_breaker(&t, &gw).await;
    let opened = Instant::now();
    tokio::time::advance(BREAKER_COOLDOWN).await;
    t.push_after(MS(1), status(503));
    let mut handles = Vec::new();
    for i in 0..3 {
        let gw = gw.clone();
        handles.push(tokio::spawn(
            async move { gw.get(&req(&format!("p{i}"))).await },
        ));
    }
    let mut fast = Vec::new();
    for h in handles {
        match h.await.unwrap().unwrap_err() {
            ProviderError::CircuitOpen { retry_after, .. } => fast.push(retry_after),
            ProviderError::Status { status: 503, .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(fast, [Duration::from_secs(1); 2]);
    assert_eq!(t.requests().len(), 6, "5 opening calls + exactly 1 probe");
    match gw.health().state {
        BreakerState::Open { until } => {
            assert_eq!(until, opened + BREAKER_COOLDOWN + MS(1) + BREAKER_COOLDOWN);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(gw.health().opened_total, 2);
}

#[tokio::test(start_paused = true)]
async fn br_client_error_resets_streak() {
    // #32: 4x503, 404, 4x503: still Closed.
    let t = ScriptedTransport::new();
    let gw = breaker_gw(&t);
    for code in [503, 503, 503, 503, 404, 503, 503, 503, 503] {
        t.push(status(code));
        let _ = gw.get(&req("x")).await.unwrap_err();
    }
    assert_eq!(gw.health().state, BreakerState::Closed);
    assert_eq!(gw.health().consecutive_unhealthy, 4);
}

#[tokio::test(start_paused = true)]
async fn br_dropped_probe_releases_slot() {
    // #33: the probe future is dropped => the next call probes.
    let t = ScriptedTransport::new();
    let gw = breaker_gw(&t);
    open_breaker(&t, &gw).await;
    tokio::time::advance(BREAKER_COOLDOWN).await;
    t.push_after(Duration::from_secs(30), RawResponse::ok("too late"));
    let dropped = tokio::time::timeout(MS(5), gw.get(&req("probe"))).await;
    assert!(dropped.is_err(), "probe future dropped by the timeout");
    assert_eq!(gw.health().state, BreakerState::HalfOpen);
    t.push(RawResponse::ok("{}"));
    gw.get(&req("next")).await.unwrap();
    assert_eq!(t.requests().len(), 7, "the next call reached the transport");
    assert_eq!(gw.health().state, BreakerState::Closed);
}

#[tokio::test(start_paused = true)]
async fn gw_invalid_url_not_retried_not_counted() {
    // #34
    let t = ScriptedTransport::new();
    let gw = gw_with(&t, free_limiter());
    t.push(status(500));
    let _ = gw.get(&req("x")).await.unwrap_err();
    assert_eq!(gw.health().consecutive_unhealthy, 1);
    t.push_transport_error(TransportKind::InvalidUrl);
    t.push(RawResponse::ok("never reached"));
    let err = gw.get(&req("y")).await.unwrap_err();
    assert_eq!(err.to_string(), "invalid request URL");
    assert_eq!(t.requests().len(), 2, "1 attempt");
    assert_eq!(gw.health().consecutive_unhealthy, 1, "unchanged");
}

#[tokio::test(start_paused = true)]
async fn gw_tls_failure_not_retried_not_counted() {
    // #35: 6x Tls: Closed, 6 attempts.
    let t = ScriptedTransport::new();
    let gw = gw_with(&t, free_limiter());
    for i in 0..6 {
        t.push_transport_error(TransportKind::Tls);
        let err = gw.get(&req(&format!("t{i}"))).await.unwrap_err();
        assert_eq!(err.transport_kind(), Some(TransportKind::Tls));
    }
    assert_eq!(t.requests().len(), 6);
    assert_eq!(gw.health().state, BreakerState::Closed);
    assert_eq!(gw.health().consecutive_unhealthy, 0);
}

#[tokio::test(start_paused = true)]
async fn br_5xx_counts_4xx_501_505_do_not() {
    // #36
    for (code, opens) in [(500, true), (501, false), (505, false)] {
        let t = ScriptedTransport::new();
        let gw = breaker_gw(&t);
        for _ in 0..5 {
            t.push(status(code));
            let _ = gw.get(&req("x")).await.unwrap_err();
        }
        let open = matches!(gw.health().state, BreakerState::Open { .. });
        assert_eq!(open, opens, "{code}");
    }
}

// ------------------------------------------------------------------ budget counter

/// A per-provider budget that counts one unit per HTTP response received (§4.2.8).
#[derive(Default)]
struct ResponseBudget(AtomicU64);

impl RequestBudget for ResponseBudget {
    fn charge(&self) -> Result<(), ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn refund(&self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn budget_counts_per_provider_across_endpoints() {
    // #37: two endpoints, one counter.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("{}"));
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    let budget = Arc::new(ResponseBudget::default());
    for path in ["quote/PETR4", "quote/list"] {
        gw.get(&req(path).with_budget(Arc::clone(&budget) as Arc<dyn RequestBudget>))
            .await
            .unwrap();
    }
    assert_eq!(budget.0.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn budget_counts_responses_not_transport_failures() {
    // #38: 429, then Connect, then 200: counter == 2.
    let t = ScriptedTransport::new();
    t.push(status_ra(429, MS(100)));
    t.push_transport_error(TransportKind::Connect);
    t.push(RawResponse::ok("{}"));
    let gw = gw_with(&t, free_limiter());
    let budget = Arc::new(ResponseBudget::default());
    gw.get(&req("x").with_budget(Arc::clone(&budget) as Arc<dyn RequestBudget>))
        .await
        .unwrap();
    assert_eq!(t.requests().len(), 3);
    assert_eq!(budget.0.load(Ordering::SeqCst), 2);
}

// ------------------------------------------------------------------ single-flight

fn sf_gw(t: &ScriptedTransport) -> HttpGateway {
    gw_with(t, free_limiter()).with_single_flight()
}

#[tokio::test(start_paused = true)]
async fn sf_followers_share_one_transport_call() {
    let t = ScriptedTransport::new();
    t.push_after(MS(10), RawResponse::ok("shared"));
    let gw = sf_gw(&t);
    let mut handles = Vec::new();
    for _ in 0..10 {
        let gw = gw.clone();
        handles.push(tokio::spawn(async move { gw.get(&req("same")).await }));
    }
    for h in handles {
        assert_eq!(h.await.unwrap().unwrap().body, b"shared");
    }
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn sf_followers_share_error() {
    let t = ScriptedTransport::new();
    t.push_after(MS(10), status(404));
    let gw = sf_gw(&t);
    let mut handles = Vec::new();
    for _ in 0..10 {
        let gw = gw.clone();
        handles.push(tokio::spawn(async move { gw.get(&req("same")).await }));
    }
    let mut errors = Vec::new();
    for h in handles {
        errors.push(h.await.unwrap().unwrap_err().to_string());
    }
    assert_eq!(errors.len(), 10);
    assert!(
        errors.iter().all(|e| e == &errors[0] && e.contains("404")),
        "{errors:?}"
    );
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn sf_leader_cancel_promotes_follower() {
    let t = ScriptedTransport::new();
    t.push_after(
        Duration::from_secs(10),
        RawResponse::ok("leader, cancelled"),
    );
    // The promoted call takes time, so the other followers join it.
    t.push_after(MS(10), RawResponse::ok("promoted"));
    let gw = sf_gw(&t);
    let outcome = tokio::time::timeout(Duration::from_secs(5), async {
        let leader = tokio::spawn({
            let gw = gw.clone();
            async move { gw.get(&req("same")).await }
        });
        tokio::task::yield_now().await;
        let mut followers = Vec::new();
        for _ in 0..3 {
            let gw = gw.clone();
            followers.push(tokio::spawn(async move { gw.get(&req("same")).await }));
        }
        tokio::task::yield_now().await;
        leader.abort();
        let mut bodies = Vec::new();
        for f in followers {
            bodies.push(f.await.unwrap().unwrap().body);
        }
        bodies
    })
    .await
    .expect("followers never hang");
    assert!(outcome.iter().all(|b| b == b"promoted"), "{outcome:?}");
    assert_eq!(t.requests().len(), 2, "exactly 2 transport calls");
}

/// Transport whose first call re-enters the gateway with the same request.
struct Reentrant {
    gw: OnceLock<HttpGateway>,
    calls: AtomicU32,
}

impl HttpTransport for Reentrant {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        Box::pin(async move {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                let gw = self.gw.get().unwrap().clone();
                gw.get(req).await
            } else {
                Ok(RawResponse::ok("inner"))
            }
        })
    }
}

#[tokio::test(start_paused = true)]
async fn sf_reentrant_same_task_runs_directly() {
    let transport = Arc::new(Reentrant {
        gw: OnceLock::new(),
        calls: AtomicU32::new(0),
    });
    let gw = HttpGateway::with_transport(
        Arc::clone(&transport) as Arc<dyn HttpTransport>,
        free_limiter(),
    )
    .with_admission(Arc::new(Admission::new()))
    .with_single_flight();
    assert!(transport.gw.set(gw.clone()).is_ok());
    let resp = tokio::time::timeout(Duration::from_secs(5), gw.get(&req("same")))
        .await
        .expect("a re-entrant call never awaits itself")
        .unwrap();
    assert_eq!(resp.body, b"inner");
    assert_eq!(transport.calls.load(Ordering::SeqCst), 2);
}

// ------------------------------------------------------------------ admission

fn hanging(t: &ScriptedTransport, n: usize, delay: Duration) {
    for _ in 0..n {
        t.push_after(delay, RawResponse::ok("{}"));
    }
}

#[tokio::test(start_paused = true)]
async fn adm_global_cap_24() {
    let t = ScriptedTransport::new();
    hanging(&t, 25, Duration::from_secs(10));
    let adm = Arc::new(Admission::new());
    let gw = HttpGateway::with_transport(Arc::new(t.clone()), free_limiter())
        .with_admission(Arc::clone(&adm));
    let mut handles = Vec::new();
    for i in 0..25 {
        let gw = gw.clone();
        let r = GatewayRequest::new("adm", &format!("https://h{}.test/{i}", i % 5)).unwrap();
        handles.push(tokio::spawn(async move { gw.get(&r).await }));
    }
    tokio::time::sleep(MS(1)).await;
    assert_eq!(adm.in_flight(), 24);
    assert_eq!(t.requests().len(), 24, "the 25th waits for a global permit");
    for h in handles {
        h.await.unwrap().unwrap();
    }
    assert_eq!(t.requests().len(), 25);
}

#[tokio::test(start_paused = true)]
async fn adm_per_host_cap_6() {
    let t = ScriptedTransport::new();
    hanging(&t, 7, Duration::from_secs(10));
    let adm = Arc::new(Admission::new());
    let gw = HttpGateway::with_transport(Arc::new(t.clone()), free_limiter())
        .with_admission(Arc::clone(&adm));
    let mut handles = Vec::new();
    for i in 0..7 {
        let gw = gw.clone();
        handles.push(tokio::spawn(
            async move { gw.get(&req(&format!("p{i}"))).await },
        ));
    }
    tokio::time::sleep(MS(1)).await;
    assert_eq!(adm.in_flight_for("x.test"), 6);
    assert_eq!(t.requests().len(), 6);
    for h in handles {
        h.await.unwrap().unwrap();
    }
    assert_eq!(t.requests().len(), 7);
}

#[tokio::test(start_paused = true)]
async fn adm_wait_20s_then_saturated() {
    let t = ScriptedTransport::new();
    hanging(&t, 6, Duration::from_secs(30));
    let gw = gw_with(&t, free_limiter());
    let mut busy = Vec::new();
    for i in 0..6 {
        let gw = gw.clone();
        busy.push(tokio::spawn(
            async move { gw.get(&req(&format!("b{i}"))).await },
        ));
    }
    tokio::time::sleep(MS(1)).await;
    let t0 = Instant::now();
    let err = gw.get(&req("seventh")).await.unwrap_err();
    assert!(
        matches!(err, ProviderError::Saturated { waited, .. } if waited == Duration::from_secs(20)),
        "{err:?}"
    );
    assert_eq!(Instant::now() - t0, Duration::from_secs(20));
    assert_eq!(t.requests().len(), 6);
    // Not counted by the breaker.
    assert_eq!(gw.health().consecutive_unhealthy, 0);
    assert_eq!(gw.health().state, BreakerState::Closed);
    for h in busy {
        h.await.unwrap().unwrap();
    }
}
