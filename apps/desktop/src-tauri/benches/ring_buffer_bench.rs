//! SPEC-0006 §5.5 gate: 500 ticks/s across 12 canonical topics (`LoopbackProducer`,
//! `ManualClock`). Each 16 ms cycle publishes 8 envelopes (500 / 62.5) and runs one
//! `flush_tick`; the flush is what is measured. A control command runs every cycle and
//! must never fail (control never queues behind ticks).
//!
//! After Criterion, a fixed-sample report prints the flush p95 (gate < 0.5 ms) and the
//! accounted ring bytes (gate ≤ 8 MB).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use criterion::{criterion_group, Criterion};
use sentinel_core::TopicPolicy;
use sentinel_desktop_lib::datahub::clock::to_ns;
use sentinel_desktop_lib::datahub::ring_buffer::ring_budget_bytes;
use sentinel_desktop_lib::datahub::{
    DataHubBroker, FrameSink, LoopbackProducer, ManualClock, WallClock,
};

const PER_CYCLE: usize = 8;
const CYCLE: Duration = Duration::from_millis(16);
const P95_CEILING: Duration = Duration::from_micros(500);
const RAM_CEILING: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct CountingSink {
    bytes: AtomicUsize,
}

impl FrameSink for CountingSink {
    fn send_frame(&self, frame: Vec<u8>) -> bool {
        self.bytes.fetch_add(frame.len(), Ordering::Relaxed);
        true
    }
}

struct Rig {
    clock: Arc<ManualClock>,
    broker: DataHubBroker,
    producer: LoopbackProducer,
}

fn rig() -> Rig {
    let clock = Arc::new(ManualClock::from_unix_ns(1_767_225_600_000_000_000));
    let broker = DataHubBroker::new(clock.clone());
    let mut producer = LoopbackProducer::standard().unwrap();
    for topic in producer.topics() {
        broker
            .subscribe_topic(&topic.to_string(), Arc::new(CountingSink::default()))
            .unwrap();
    }
    for env in producer.initial_snapshots(clock.unix_ns()) {
        broker.accept(env).unwrap();
    }
    Rig {
        clock,
        broker,
        producer,
    }
}

impl Rig {
    fn publish_cycle(&mut self) {
        self.clock.advance(CYCLE);
        let now = to_ns(self.clock.now());
        for _ in 0..PER_CYCLE {
            self.broker
                .accept(self.producer.next_envelope(now))
                .unwrap();
        }
        // A control command per cycle: never dropped, never behind the ticks.
        self.broker.set_cadence_ms(16).unwrap();
    }
}

fn bench(c: &mut Criterion) {
    let mut rig = rig();
    c.bench_function("flush_cycle_12_topics_500tps", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                rig.publish_cycle();
                let start = Instant::now();
                black_box(rig.broker.flush_tick());
                total += start.elapsed();
            }
            total
        });
    });
}

fn gate_report() {
    let mut rig = rig();
    let mut samples = Vec::with_capacity(5_000);
    let mut peak_bytes = 0;
    for _ in 0..5_000 {
        rig.publish_cycle();
        peak_bytes = peak_bytes.max(rig.broker.ring_bytes());
        let start = Instant::now();
        black_box(rig.broker.flush_tick());
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    let p50 = samples[samples.len() / 2];
    let p95 = samples[samples.len() * 95 / 100];
    let budget: usize = rig
        .producer
        .topics()
        .iter()
        .map(|t| ring_budget_bytes(&TopicPolicy::for_topic(t)))
        .sum();
    let stats = rig.broker.stats();
    println!(
        "GATE flush_cycle_12_topics_500tps cycles={} p50={:.1} us p95={:.1} us ceiling=500.0 us",
        samples.len(),
        p50.as_secs_f64() * 1e6,
        p95.as_secs_f64() * 1e6
    );
    println!(
        "GATE ring_ram budget_bytes={budget} peak_accounted_bytes={peak_bytes} ceiling_bytes={RAM_CEILING} published={} frames_sent={} dropped_overflow={}",
        stats.published, stats.frames_sent, stats.dropped_overflow
    );
    assert!(p95 < P95_CEILING, "flush p95 exceeds 0.5 ms");
    assert!(
        budget <= RAM_CEILING && peak_bytes <= budget,
        "ring RAM exceeds 8 MB"
    );
    println!("GATE_OK ring_buffer");
}

criterion_group!(benches, bench);

fn main() {
    benches();
    Criterion::default().configure_from_args().final_summary();
    gate_report();
}
