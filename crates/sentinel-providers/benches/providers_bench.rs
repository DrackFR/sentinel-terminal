//! SPEC-0004 section 5 benchmarks.
//!
//! * `cotahist_parse_100k`: 100,000 x 245-byte lines, streamed (budget: median < 40 ms).
//!   Peak RAM is the in-memory fixture (~24.7 MB) plus one 247-byte line buffer; the
//!   parser itself never accumulates records.
//! * `rate_limiter_acquire_uncontended`: permit acquisition hot path (budget: p95 < 5 us).
//! * `sonic_rs_parse_10k_obs`: 10,000 ALFRED observations (budget: < 10 ms).
//! * `gateway_overhead`: one GET through breaker, single-flight, admission and a
//!   never-waiting limiter over an instant scripted transport (SPEC-0028 §5: p50 <= 20 us,
//!   transport excluded; the scripted push is inside the timed loop, so this is an
//!   upper bound).
//! * `redact_4k`: `redact_text` on a 4 KiB error string (SPEC-0028 §5: <= 50 us).
//! * `fold_10k`: `fold_capture` of 10,000 rows against 10,000 open segments
//!   (SPEC-0028 §5: <= 10 ms).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::future::Future;
use std::hint::black_box;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use criterion::{criterion_group, criterion_main, Criterion};
use jiff::Timestamp;
use sentinel_core::{ProviderId, SeriesId};
use sentinel_providers::http::{
    redact_text, Admission, GatewayRequest, HttpGateway, RawResponse, ScriptedTransport,
    SecretString,
};
use sentinel_providers::official::b3_cotahist::parser::{for_each_quote, format_quote_line};
use sentinel_providers::official::fred_alfred::{parse_observations, FredQuery, REALTIME_EPOCH};
use sentinel_providers::RateLimiter;

fn cotahist_file(lines: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(lines * 247);
    for i in 0..lines {
        let ticker = format!("TCK{:04}", i % 1000);
        let day = (i / 1000) % 28 + 1;
        let line = format_quote_line(
            (2026, 1 + (i / 28_000 % 12) as u32, day as u32),
            &ticker,
            [3100, 3250, 3050, 3199],
            1_000_000 + i as u64,
            319_000_000,
            1,
        );
        out.extend_from_slice(line.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out
}

fn bench_cotahist(c: &mut Criterion) {
    let data = cotahist_file(100_000);
    c.bench_function("cotahist_parse_100k", |b| {
        b.iter(|| {
            let mut acc = 0.0f64;
            let stats = for_each_quote(black_box(data.as_slice()), |q| {
                acc += q.close;
                Ok(())
            })
            .unwrap();
            black_box((acc, stats.quotes))
        });
    });
}

fn poll_ready<F: Future>(fut: F) -> Option<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    match pin!(fut).poll(&mut cx) {
        Poll::Ready(v) => Some(v),
        Poll::Pending => None,
    }
}

fn bench_rate_limiter(c: &mut Criterion) {
    // Token bucket whose refill vastly outpaces the benchmark: never waits.
    let bucket = RateLimiter::token_bucket(u32::MAX, 1.0e12).unwrap();
    c.bench_function("rate_limiter_acquire_uncontended", |b| {
        b.iter(|| {
            let permit = poll_ready(bucket.acquire(black_box(1))).unwrap().unwrap();
            black_box(permit.waited)
        });
    });
    let gcra =
        RateLimiter::gcra_fixed_window(1_000_000_000, Duration::from_secs(1), 1_000_000).unwrap();
    c.bench_function("rate_limiter_acquire_uncontended_gcra", |b| {
        b.iter(|| {
            let permit = poll_ready(gcra.acquire(black_box(1))).unwrap().unwrap();
            black_box(permit.waited)
        });
    });
}

fn alfred_body(n: usize) -> Vec<u8> {
    let mut s = String::with_capacity(n * 110 + 256);
    s.push_str(&format!(
        r#"{{"realtime_start":"1776-07-04","realtime_end":"2026-12-07","count":{n},"offset":0,"limit":100000,"observations":["#
    ));
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        let (y, m) = (1900 + i / 12 % 120, i % 12 + 1);
        s.push_str(&format!(
            r#"{{"realtime_start":"2026-10-15","realtime_end":"9999-12-31","date":"{y:04}-{m:02}-01","value":"{}.{:03}"}}"#,
            100 + i % 900,
            i % 1000
        ));
    }
    s.push_str("]}");
    s.into_bytes()
}

fn bench_sonic(c: &mut Criterion) {
    let body = alfred_body(10_000);
    let query = FredQuery {
        series_id: SeriesId::new("fred.CPIAUCSL").unwrap(),
        fred_id: "CPIAUCSL".into(),
        observation_start: None,
        observation_end: None,
        realtime_start: REALTIME_EPOCH,
        realtime_end: jiff::civil::date(2026, 12, 7),
        as_of: "2026-12-07T12:00:00Z".parse::<Timestamp>().unwrap(),
    };
    let id = ProviderId::new("fred_alfred").unwrap();
    c.bench_function("sonic_rs_parse_10k_obs", |b| {
        b.iter(|| {
            let obs = parse_observations(black_box(&body), &query, &id).unwrap();
            black_box(obs.len())
        });
    });
}

fn bench_gateway_overhead(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let t = ScriptedTransport::new();
    let gw = HttpGateway::with_transport(
        Arc::new(t.clone()),
        RateLimiter::token_bucket(u32::MAX, 1.0e12).unwrap(),
    )
    .with_admission(Arc::new(Admission::new()))
    .with_single_flight();
    let req = GatewayRequest::new("bench", "https://x.test/v1/data?series=GDP").unwrap();
    c.bench_function("gateway_overhead", |b| {
        b.iter(|| {
            t.push(RawResponse::ok(Vec::new()));
            let resp = rt.block_on(gw.get(black_box(&req))).unwrap();
            black_box(resp.status)
        });
    });
}

fn error_text_4k() -> String {
    let mut s = String::with_capacity(4096);
    let mut i = 0;
    while s.len() < 4096 - 160 {
        s.push_str(&format!(
            "attempt {i}: GET https://x.test/v1/data?series=GDP&api_key=S3cr3tT0kenValue              failed: connection reset; Authorization: Bearer abc{i}
"
        ));
        i += 1;
    }
    s.truncate(4096);
    s
}

fn bench_redact(c: &mut Criterion) {
    let text = error_text_4k();
    let secret = SecretString::new("S3cr3tT0kenValue");
    c.bench_function("redact_4k", |b| {
        b.iter(|| black_box(redact_text(black_box(&text), &[&secret])).len());
    });
}

fn bench_fold(c: &mut Criterion) {
    use jiff::civil::Date;
    use sentinel_providers::vintage::{
        apply_deltas, fold_capture, open_segments, Capture, VintageSegment,
    };

    let first: Date = "1990-01-01".parse().unwrap();
    let rows: Vec<(Date, Option<f64>, bool)> = (0..10_000)
        .map(|i| {
            let d = first.checked_add(jiff::Span::new().days(i)).unwrap();
            (d, Some(i as f64 * 0.5), false)
        })
        .collect();
    let none = |_: Date| -> Option<Timestamp> { None };
    let capture = |at: &str, rows: &[(Date, Option<f64>, bool)]| -> Vec<VintageSegment> {
        let mut segments = Vec::new();
        let cap = Capture {
            series_id: "bench.series",
            vintage_prefix: "bench",
            captured_at: at.parse().unwrap(),
            rows,
            official_known_at: &none,
        };
        apply_deltas(&mut segments, &fold_capture(&[], &cap));
        segments
    };
    let open = open_segments(&capture("2026-01-01T00:00:00Z", &rows));
    // Every tenth value revised: a mix of Extend and Close + New.
    let recapture: Vec<(Date, Option<f64>, bool)> = rows
        .iter()
        .enumerate()
        .map(|(i, (d, v, p))| (*d, v.map(|x| if i % 10 == 0 { x + 1.0 } else { x }), *p))
        .collect();
    let at: Timestamp = "2026-02-01T00:00:00Z".parse().unwrap();
    c.bench_function("fold_10k", |b| {
        b.iter(|| {
            let cap = Capture {
                series_id: "bench.series",
                vintage_prefix: "bench",
                captured_at: at,
                rows: &recapture,
                official_known_at: &none,
            };
            black_box(fold_capture(black_box(&open), &cap)).len()
        });
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(100);
    targets = bench_cotahist, bench_rate_limiter, bench_sonic, bench_gateway_overhead,
        bench_redact, bench_fold
}
criterion_main!(benches);
