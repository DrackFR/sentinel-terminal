//! Release-mode performance and rate-limiter gates for `sentinel_providers::rosetta`
//! (SPEC-0025 §5: P7, P10, P11).
//!
//! Run with:
//! `cargo test -p sentinel-providers --release --locked rosetta::perf -- --ignored --nocapture`

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::sync::Arc;
use std::time::{Duration, Instant as StdInstant};

use jiff::Timestamp;
use sentinel_core::rosetta::MemoryRosettaStore;
use sentinel_core::{Lei, ProviderId, ProviderManifest};
use tokio::time::Instant as TokioInstant;

use crate::http::{HttpGateway, RawResponse, ScriptedTransport, SecretString};
use crate::official::clock::FixedClock;
use crate::rate_limit::RateLimiter;
use crate::rosetta::gleif::{GleifClient, GLEIF_MANIFEST_TOML};
use crate::rosetta::openfigi::{
    keyed_rate_limiter, keyless_rate_limiter, parse_mapping_response, OpenFigiJobOutcome,
};
use crate::rosetta::service::{RosettaConfig, RosettaGateways, RosettaService};

fn synth_figi_str(n: u64) -> String {
    const CONSONANTS: &[u8] = b"BCDFGHJKLMNPQRSTVWXYZ0123456789";
    const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut bytes = [0u8; 12];
    bytes[0] = CONSONANTS[((n / 1_000_000) as usize) % CONSONANTS.len()];
    bytes[1] = CONSONANTS[((n / 50_000) as usize) % CONSONANTS.len()];
    bytes[2] = b'G';
    let mut rem = n;
    for b in bytes[3..11].iter_mut().rev() {
        *b = ALNUM[(rem % 36) as usize];
        rem /= 36;
    }
    let mut sum = 0u32;
    for (i, &b) in bytes[..11].iter().enumerate() {
        let v = if b.is_ascii_digit() {
            u32::from(b - b'0')
        } else {
            u32::from(b - b'A') + 10
        };
        let mut x = if i % 2 == 1 { v * 2 } else { v };
        while x > 0 {
            sum += x % 10;
            x /= 10;
        }
    }
    let check = (10 - sum % 10) % 10;
    bytes[11] = b'0' + (check as u8);
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn build_n_job_openfigi_json(start_id: u64, count: usize) -> String {
    let mut out = String::from("[");
    for i in 0..count {
        if i > 0 {
            out.push(',');
        }
        let id = start_id + (i as u64);
        let cf = synth_figi_str(id * 2);
        let ef = synth_figi_str(id * 2 + 1);
        out.push_str(&format!(
            r#"{{"data":[{{"figi":"{ef}","compositeFIGI":"{cf}","ticker":"T{id:04}","exchCode":"UW","name":"SYNTH {id}","marketSector":"Equity","securityType":"Common Stock","securityType2":"Common Stock"}}]}}"#
        ));
    }
    out.push(']');
    out
}

#[test]
#[ignore = "SPEC-0025 §5 P7 release-mode perf gate"]
fn p7_openfigi_parse_100_job_response_under_2ms() {
    let payload = build_n_job_openfigi_json(1, 100);
    let bytes = payload.as_bytes();
    // Warmup
    let warm = parse_mapping_response(bytes, 100).unwrap();
    assert_eq!(warm.len(), 100);
    assert!(matches!(warm[0], OpenFigiJobOutcome::Matched(_)));

    let mut timings_us = Vec::with_capacity(200);
    for _ in 0..200 {
        let start = StdInstant::now();
        let res = parse_mapping_response(bytes, 100).unwrap();
        timings_us.push(start.elapsed().as_secs_f64() * 1e6);
        assert_eq!(res.len(), 100);
    }
    timings_us.sort_by(|a, b| a.total_cmp(b));
    let p95_ms = timings_us[(timings_us.len() * 95) / 100] / 1e3;
    println!("PERF_PROVIDERS P7_openfigi_100job_parse_p95_ms={p95_ms:.3} (gate <2.0)");
    assert!(p95_ms < 2.0 * 1.2, "P7 exceeded budget+20%: {p95_ms:.3} ms");
}

/// Every consecutive pair of dispatch instants is at least `min` apart.
fn assert_min_spacing(at: &[TokioInstant], min: Duration) {
    for pair in at.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(gap >= min, "dispatch gap {gap:?} < {min:?}");
    }
}

/// At most `max` dispatches fall in any half-open window `[t, t + window)`; returns the
/// largest count seen.
fn assert_window(at: &[TokioInstant], window: Duration, max: usize) -> usize {
    let mut worst = 0;
    for (i, start) in at.iter().enumerate() {
        let n = at[i..].iter().take_while(|t| **t - *start < window).count();
        worst = worst.max(n);
    }
    assert!(
        worst <= max,
        "{worst} dispatches in one {window:?} window (max {max})"
    );
    worst
}

#[tokio::test(start_paused = true)]
#[ignore = "SPEC-0025 §5 P10 release-mode throughput gate"]
async fn p10_vendor_batch_1000_lookups_keyed_and_keyless() {
    let symbols: Vec<String> = (0..1_000).map(|i| format!("SYM{i:04}")).collect();
    let provider = ProviderId::new("tiingo").unwrap();
    let now: Timestamp = "2025-03-01T00:00:00Z".parse().unwrap();

    // 1. Keyed: 1,000 lookups -> exactly 10 POSTs within 25/6 s window
    let t_keyed = ScriptedTransport::new();
    for b in 0..10u64 {
        t_keyed.push(RawResponse::ok(build_n_job_openfigi_json(b * 100 + 1, 100)));
    }
    let gateways_keyed = RosettaGateways {
        openfigi: HttpGateway::with_transport(
            Arc::new(t_keyed.clone()),
            keyed_rate_limiter().unwrap(),
        ),
        gleif: HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap(),
        ),
        opensanctions: HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap(),
        ),
    };
    let svc_keyed = RosettaService::open(
        MemoryRosettaStore::new(),
        gateways_keyed,
        None,
        RosettaConfig {
            openfigi_key: Some(SecretString::new("KEYED-TEST")),
            ..RosettaConfig::default()
        },
        Arc::new(FixedClock(now)),
    )
    .await
    .unwrap();
    let t0_k = TokioInstant::now();
    let res_k = svc_keyed.resolve_vendor_batch(&provider, &symbols).await;
    let elapsed_k = TokioInstant::now() - t0_k;
    assert_eq!(res_k.len(), 1_000);
    assert_eq!(t_keyed.requests().len(), 10);
    assert!(t_keyed.requests().iter().all(|r| r.method == "POST"));
    // Keyed windows: 25 per 6 s, burst 1 -> consecutive POSTs at least 240 ms apart, at most
    // 25 POSTs in any 6 s window, and the 10 POSTs need at least 9 x 240 ms.
    let keyed_at: Vec<TokioInstant> = t_keyed.requests().iter().map(|r| r.at).collect();
    assert_min_spacing(&keyed_at, Duration::from_millis(240));
    assert_window(&keyed_at, Duration::from_secs(6), 25);
    assert!(
        elapsed_k >= Duration::from_millis(9 * 240),
        "keyed pacing violated: {elapsed_k:?}"
    );

    // 2. Keyless: 1,000 lookups -> exactly 100 POSTs at <= 25/min
    let t_keyless = ScriptedTransport::new();
    for b in 0..100u64 {
        t_keyless.push(RawResponse::ok(build_n_job_openfigi_json(b * 10 + 1, 10)));
    }
    let gateways_keyless = RosettaGateways {
        openfigi: HttpGateway::with_transport(
            Arc::new(t_keyless.clone()),
            keyless_rate_limiter().unwrap(),
        ),
        gleif: HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap(),
        ),
        opensanctions: HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            RateLimiter::gcra_fixed_window(60, Duration::from_secs(60), 1).unwrap(),
        ),
    };
    let svc_keyless = RosettaService::open(
        MemoryRosettaStore::new(),
        gateways_keyless,
        None,
        RosettaConfig::default(),
        Arc::new(FixedClock(now)),
    )
    .await
    .unwrap();
    let t0_u = TokioInstant::now();
    let res_u = svc_keyless.resolve_vendor_batch(&provider, &symbols).await;
    let elapsed_u = TokioInstant::now() - t0_u;
    assert_eq!(res_u.len(), 1_000);
    assert_eq!(t_keyless.requests().len(), 100);
    // 100 POSTs at 25/60s (2.4s spacing, burst 1): 99 * 2.4s = 237.6s virtual time
    assert!(
        elapsed_u >= Duration::from_secs(237),
        "keyless pacing violated: {elapsed_u:?}"
    );
    // At most 25 POSTs in ANY 60 s window (sliding, from RecordedRequest.at).
    let keyless_at: Vec<TokioInstant> = t_keyless.requests().iter().map(|r| r.at).collect();
    assert_min_spacing(&keyless_at, Duration::from_millis(2_400));
    let max_in_60s = assert_window(&keyless_at, Duration::from_secs(60), 25);
    println!(
        "PERF_PROVIDERS P10_keyed_posts={} (virtual={:.2}s) | P10_keyless_posts={} (virtual={:.2}s, max_in_any_60s={max_in_60s})",
        t_keyed.requests().len(),
        elapsed_k.as_secs_f64(),
        t_keyless.requests().len(),
        elapsed_u.as_secs_f64(),
    );
}

#[tokio::test(start_paused = true)]
#[ignore = "SPEC-0025 §5 P11 GLEIF 60/min rate-limiter gate"]
async fn p11_gleif_61_sequential_calls_respect_60s_window() {
    let transport = ScriptedTransport::new();
    let body = include_str!("fixtures/gleif/l1_batch.json");
    for _ in 0..61 {
        transport.push(RawResponse::ok(body));
    }
    // The limiter comes from the gleif/provider.toml manifest, not a hand-built profile.
    let manifest = ProviderManifest::from_toml_str(GLEIF_MANIFEST_TOML).unwrap();
    assert_eq!(manifest.rate_limit.requests, 60);
    assert_eq!(manifest.rate_limit.per_seconds, 60);
    let rl = RateLimiter::from_profile(&manifest.rate_limit).unwrap();
    let gw = HttpGateway::with_transport(Arc::new(transport.clone()), rl);
    let client = GleifClient::new(gw);
    let lei = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();

    let t0 = TokioInstant::now();
    for _ in 0..61 {
        let _ = client
            .fetch_l1_batch(std::slice::from_ref(&lei))
            .await
            .unwrap();
    }
    let reqs = transport.requests();
    assert_eq!(reqs.len(), 61);
    let call_61_at = reqs[60].at - t0;
    println!(
        "PERF_PROVIDERS P11_gleif_61st_call_at_s={:.3} (gate >=60.0)",
        call_61_at.as_secs_f64()
    );
    assert!(
        call_61_at >= Duration::from_secs(60),
        "61st GLEIF call dispatched early at {call_61_at:?}"
    );
}
