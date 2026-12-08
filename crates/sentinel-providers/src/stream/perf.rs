//! Release-mode performance gate (SPEC-0007 §5): `sonic-rs` frame parse plus
//! microstructure normalization (lot units in the adapters, integer ticks on the venue
//! grid) on the recorded Polymarket, Binance and Hyperliquid fixtures, cycled to at
//! least 10,000 frames each. `benches/` and `Cargo.toml` are protected, so this is an
//! ignored test:
//!
//! ```text
//! cargo test --release -p sentinel-providers stream::perf -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sentinel_core::VenueSymbol;

use crate::http::{HttpGateway, ScriptedTransport};
use crate::official::clock::{Clock, FixedClock};
use crate::stream::perps::binance::{weight_limiter, BinanceAdapter, BinanceEndpoints, SymbolMeta};
use crate::stream::perps::hyperliquid::HyperliquidAdapter;
use crate::stream::perps::normalize::{TickRule, BINANCE_DEFAULT_FUNDING_SECS};
use crate::stream::polymarket::{latency_limiter, PolymarketAdapter, PolymarketEndpoints};
use crate::stream::ws_supervisor::{VenueAdapter, VenueEvent};

const FRAMES_PER_VENUE: usize = 10_000;
const P95_BUDGET: Duration = Duration::from_micros(20);
const MIN_FRAMES_PER_SEC: f64 = 50_000.0;

const POLYMARKET_FRAMES: &str = include_str!("fixtures/polymarket/ws_frames.jsonl");
const BINANCE_FRAMES: &str = include_str!("fixtures/binance/ws_frames.jsonl");
const HYPERLIQUID_FRAMES: &str = include_str!("fixtures/hyperliquid/ws_frames.jsonl");
const POLYMARKET_TOKEN: &str =
    "7000000000000000000000000000000000000000000000000000000000000000000000000001";

fn clock() -> Arc<dyn Clock> {
    Arc::new(FixedClock("2026-12-07T00:00:01Z".parse().unwrap()))
}

fn sym(s: &str) -> VenueSymbol {
    VenueSymbol::new(s).unwrap()
}

/// Integer-tick normalization of every book price (the `book.rs` grid check).
fn normalize(event: &VenueEvent, rules: &mut [TickRule], acc: &mut i64) {
    let mut tick = |idx: usize, price: f64| {
        if let Some(rule) = rules.get(idx) {
            *acc = acc.wrapping_add(rule.ticks(price).unwrap_or(-1));
        }
    };
    match event {
        VenueEvent::Snapshot { idx, frame } => {
            for &(price, _) in frame.bids.iter().chain(&frame.asks) {
                tick(*idx, price);
            }
        }
        VenueEvent::Delta { idx, frame } => {
            for c in &frame.changes {
                tick(*idx, c.price);
            }
        }
        VenueEvent::Tick { idx, rule } => {
            if let Some(r) = rules.get_mut(*idx) {
                *r = *rule;
            }
        }
        _ => {}
    }
}

struct Report {
    frames: usize,
    p50: Duration,
    p95: Duration,
    p99: Duration,
    per_sec: f64,
}

fn measure(adapter: &mut dyn VenueAdapter, fixture: &str) -> Report {
    let lines: Vec<&str> = fixture.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut rules: Vec<TickRule> = adapter.instruments().iter().map(|s| s.tick).collect();
    let mut out = Vec::with_capacity(16);
    let mut acc = 0_i64;
    // Warm-up pass over the fixture (allocator, caches).
    for line in &lines {
        out.clear();
        adapter.parse(line, &mut out).unwrap();
    }
    let mut latencies = Vec::with_capacity(FRAMES_PER_VENUE);
    let start = Instant::now();
    for i in 0..FRAMES_PER_VENUE {
        let line = lines[i % lines.len()];
        let t = Instant::now();
        out.clear();
        adapter.parse(line, &mut out).unwrap();
        for event in &out {
            normalize(event, &mut rules, &mut acc);
        }
        latencies.push(t.elapsed());
    }
    let total = start.elapsed();
    std::hint::black_box(acc);
    latencies.sort_unstable();
    let pct = |p: usize| latencies[(latencies.len() * p / 100).min(latencies.len() - 1)];
    Report {
        frames: FRAMES_PER_VENUE,
        p50: pct(50),
        p95: pct(95),
        p99: pct(99),
        per_sec: FRAMES_PER_VENUE as f64 / total.as_secs_f64(),
    }
}

#[test]
#[ignore = "release-mode performance gate: cargo test --release -p sentinel-providers stream::perf -- --ignored"]
fn frame_parse_p95_under_20us() {
    let mut polymarket = PolymarketAdapter::new(
        &[sym(POLYMARKET_TOKEN)],
        PolymarketEndpoints::production(),
        HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            latency_limiter(1_500).unwrap(),
        ),
    )
    .unwrap();
    let mut binance = BinanceAdapter::new(
        &[(
            sym("BTCUSDT"),
            SymbolMeta {
                tick: 0.1,
                funding_interval_secs: BINANCE_DEFAULT_FUNDING_SECS,
            },
        )],
        BinanceEndpoints::production(),
        HttpGateway::with_transport(
            Arc::new(ScriptedTransport::new()),
            weight_limiter().unwrap(),
        ),
        clock(),
    )
    .unwrap();
    let mut hyperliquid = HyperliquidAdapter::new(
        &[sym("BTC"), sym("kPEPE")],
        "ws://loopback.test/ws",
        clock(),
    )
    .unwrap();
    let venues: [(&str, &mut dyn VenueAdapter, &str); 3] = [
        ("polymarket", &mut polymarket, POLYMARKET_FRAMES),
        ("binance", &mut binance, BINANCE_FRAMES),
        ("hyperliquid", &mut hyperliquid, HYPERLIQUID_FRAMES),
    ];
    let mut failures = Vec::new();
    for (venue, adapter, fixture) in venues {
        let r = measure(adapter, fixture);
        let line = format!(
            "stream::perf {venue}: frames={} p50={:?} p95={:?} p99={:?} throughput={:.0} frames/s",
            r.frames, r.p50, r.p95, r.p99, r.per_sec
        );
        let _ = writeln!(std::io::stderr().lock(), "{line}");
        if r.frames < FRAMES_PER_VENUE || r.p95 >= P95_BUDGET || r.per_sec < MIN_FRAMES_PER_SEC {
            failures.push(line);
        }
    }
    assert!(failures.is_empty(), "performance gate failed: {failures:?}");
}
