//! SPEC-0006 §5.1 gate: 100,000 OHLCV bars (6 columns × 8 bytes = 48 bytes/row, 4.8 MB).
//!
//! - `ohlcv_100k_encode`: `AnalyticalBatch::from_ohlcv` + Arrow IPC stream encoding.
//! - `ohlcv_100k_roundtrip`: the above + `StreamReader` decoding + a bit-exact check.
//!
//! After Criterion, a fixed-sample report prints the median and p95 of the round trip and
//! fails the bench when either reaches the 8.33 ms hard ceiling.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use arrow_array::{Float64Array, Int64Array, RecordBatch};
use criterion::{criterion_group, Criterion};
use sentinel_core::{AnalyticalBatch, RawOhlcvBar};
use sentinel_desktop_lib::arrow_ipc::{decode_stream, encode_stream};

const ROWS: usize = 100_000;
const CEILING: Duration = Duration::from_micros(8_330);

fn bars() -> Vec<RawOhlcvBar> {
    (0..ROWS)
        .map(|i| {
            let step = i32::try_from(i % 1_000).unwrap();
            let base = 100.0 + f64::from(step) / 8.0;
            RawOhlcvBar {
                timestamp_ns: 1_767_225_600_000_000_000
                    + i64::try_from(i).unwrap() * 60_000_000_000,
                open: base,
                high: base + 0.5,
                low: base - 0.5,
                close: base + 0.25,
                volume: f64::from(step) * 10.0 + 1.0,
            }
        })
        .collect()
}

fn encode(bars: &[RawOhlcvBar]) -> Vec<u8> {
    let batch = AnalyticalBatch::from_ohlcv(bars).unwrap();
    encode_stream(batch.record_batch()).unwrap()
}

fn assert_bit_exact(batch: &RecordBatch, bars: &[RawOhlcvBar]) {
    assert_eq!(batch.num_rows(), bars.len());
    let ts = batch
        .column(0)
        .as_any()
        .downcast_ref::<Int64Array>()
        .unwrap()
        .values();
    assert!(ts.iter().zip(bars).all(|(a, b)| *a == b.timestamp_ns));
    let pick: [fn(&RawOhlcvBar) -> f64; 5] =
        [|b| b.open, |b| b.high, |b| b.low, |b| b.close, |b| b.volume];
    for (col, field) in pick.iter().enumerate() {
        let values = batch
            .column(col + 1)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap()
            .values();
        assert!(values
            .iter()
            .zip(bars)
            .all(|(a, b)| a.to_bits() == field(b).to_bits()));
    }
}

fn roundtrip(bars: &[RawOhlcvBar]) -> usize {
    let bytes = encode(bars);
    let decoded = decode_stream(&bytes).unwrap();
    assert_eq!(decoded.len(), 1);
    assert_bit_exact(&decoded[0], bars);
    bytes.len()
}

fn bench(c: &mut Criterion) {
    let bars = bars();
    c.bench_function("ohlcv_100k_encode", |b| {
        b.iter(|| black_box(encode(black_box(&bars))));
    });
    c.bench_function("ohlcv_100k_roundtrip", |b| {
        b.iter(|| black_box(roundtrip(black_box(&bars))));
    });
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let rank = (p * (sorted.len() - 1) as f64).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

fn gate_report() {
    let bars = bars();
    let bytes = roundtrip(&bars);
    let mut samples: Vec<Duration> = (0..200)
        .map(|_| {
            let start = Instant::now();
            black_box(roundtrip(black_box(&bars)));
            start.elapsed()
        })
        .collect();
    samples.sort_unstable();
    let median = percentile(&samples, 0.5);
    let p95 = percentile(&samples, 0.95);
    println!(
        "GATE ohlcv_100k_roundtrip rows={ROWS} ipc_bytes={bytes} samples={} median={:.3} ms p95={:.3} ms ceiling=8.330 ms",
        samples.len(),
        median.as_secs_f64() * 1e3,
        p95.as_secs_f64() * 1e3
    );
    assert!(
        median < CEILING && p95 < CEILING,
        "ohlcv_100k_roundtrip exceeds the 8.33 ms ceiling"
    );
    println!("GATE_OK ohlcv_100k_roundtrip");
}

criterion_group!(benches, bench);

fn main() {
    benches();
    Criterion::default().configure_from_args().final_summary();
    gate_report();
}
