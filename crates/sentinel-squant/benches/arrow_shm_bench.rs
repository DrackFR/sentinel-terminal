//! 100,000 OHLCV bars Rust -> Python -> Rust through shared memory (SPEC-0009 §5):
//! budget < 8.33 ms (design target ~1.83 ms).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod support;

use std::time::Instant;

use criterion::{criterion_group, criterion_main, Criterion};
use sentinel_core::{AnalyticalBatch, RawOhlcvBar};
use sentinel_squant::{read_batch, write_batch, JobEvent};

const ROWS: usize = 100_000;
const BUDGET_MS: f64 = 8.33;

fn bars() -> arrow_array::RecordBatch {
    let bars: Vec<RawOhlcvBar> = (0..ROWS)
        .map(|i| {
            let x = i as f64;
            RawOhlcvBar {
                timestamp_ns: i as i64 * 60_000_000_000,
                open: x,
                high: x + 1.0,
                low: x - 1.0,
                close: x + 0.5,
                volume: x * 3.0,
            }
        })
        .collect();
    AnalyticalBatch::from_ohlcv(&bars)
        .unwrap()
        .into_record_batch()
}

fn bench(c: &mut Criterion) {
    let batch = bars();

    // Host-only region write + zero-copy decode (no Python).
    let mut local = Vec::new();
    for _ in 0..200 {
        let start = Instant::now();
        let guard = write_batch(&batch).unwrap();
        let desc = guard.descriptor().clone();
        std::mem::forget(guard);
        let back = read_batch(&desc).unwrap();
        local.push(start.elapsed().as_secs_f64() * 1e3);
        drop(back);
    }
    support::report("arrow_shm_100k_host_write_read_ms", local, BUDGET_MS);

    let Some(env) = support::setup() else { return };
    let pool = env.pool(1);
    env.rt.block_on(pool.warm_up(1)).unwrap();
    let round_trip = |check: bool| {
        env.rt.block_on(async {
            let input = write_batch(&batch).unwrap();
            let mut spec = env.builtin("echo_inputs");
            spec.inputs = vec![input.descriptor().clone()];
            let events = support::run_ok(&pool, spec).await;
            let desc = events
                .iter()
                .find_map(|e| match e {
                    JobEvent::Output { batch, .. } => Some(batch.clone()),
                    _ => None,
                })
                .unwrap();
            let back = read_batch(&desc).unwrap();
            if check {
                assert_eq!(back, batch, "exact numeric equality");
            }
            drop(input);
        });
    };
    round_trip(true);
    let mut samples = Vec::new();
    for _ in 0..200 {
        let start = Instant::now();
        round_trip(false);
        samples.push(start.elapsed().as_secs_f64() * 1e3);
    }
    support::report("arrow_shm_100k_round_trip_ms", samples, BUDGET_MS);

    let mut group = c.benchmark_group("arrow_shm");
    group.sample_size(30);
    group.bench_function("round_trip_100k_ohlcv", |b| b.iter(|| round_trip(false)));
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
