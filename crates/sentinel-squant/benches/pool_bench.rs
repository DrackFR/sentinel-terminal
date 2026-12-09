//! Worker-pool latency budgets (SPEC-0009 §5): warm dispatch p95 < 5 ms, submit -> Started
//! p95 < 10 ms, host-service round trip p95 < 1 ms, cold spawn p95 < 1,500 ms.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use arrow_array::{Array, Float64Array};
use criterion::{criterion_group, criterion_main, Criterion};
use sentinel_core::AnalyticalBatch;
use sentinel_squant::{
    read_batch, HostCallContext, HostCallReply, HostFuture, HostService, JobEvent, JobKind,
};

struct Noop;

impl HostService for Noop {
    fn name(&self) -> &'static str {
        "bench"
    }
    fn call(&self, _: HostCallContext, _: &str, _: Vec<u8>, _: Vec<AnalyticalBatch>) -> HostFuture {
        Box::pin(async { Ok(HostCallReply::default()) })
    }
}

const HOST_BENCH: &str = r#"
import time
import pyarrow as pa
from squant._runtime import host, job

def host_round_trips(n=500):
    for _ in range(20):
        host.call("bench", "noop")
    samples = []
    for _ in range(n):
        t0 = time.perf_counter()
        host.call("bench", "noop")
        samples.append((time.perf_counter() - t0) * 1e3)
    job.context().emit("samples", pa.table({"ms": samples}))
"#;

fn bench(c: &mut Criterion) {
    let Some(env) = support::setup() else { return };
    let pool = env.pool(1);
    env.rt.block_on(pool.warm_up(1)).unwrap();
    pool.register_host_service(Arc::new(Noop)).unwrap();

    // Warm ping and warm dispatch (submit -> Finished of a no-op job).
    let mut pings = Vec::new();
    let mut dispatch = Vec::new();
    let mut started = Vec::new();
    for i in 0..320 {
        let ping = env.rt.block_on(pool.ping()).unwrap();
        let t0 = Instant::now();
        let (to_started, to_finished) = env.rt.block_on(async {
            let mut handle = pool.submit(env.builtin("noop")).await.unwrap();
            let mut to_started = 0.0;
            while let Some(event) = handle.next_event().await {
                match event {
                    JobEvent::Started { .. } => to_started = t0.elapsed().as_secs_f64() * 1e3,
                    JobEvent::Finished { .. } => break,
                    _ => {}
                }
            }
            (to_started, t0.elapsed().as_secs_f64() * 1e3)
        });
        if i >= 20 {
            pings.push(ping.as_secs_f64() * 1e3);
            dispatch.push(to_finished);
            started.push(to_started);
        }
    }
    support::report("warm_ping_ms", pings, 5.0);
    support::report("warm_dispatch_ms", dispatch, 5.0);
    support::report("submit_to_started_warm_ms", started, 10.0);

    // Host-service round trip measured inside the worker.
    let project = env.runtime.projects_root().join("bench");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("hostbench.py"), HOST_BENCH).unwrap();
    let mut spec = env.builtin("noop");
    spec.kind = JobKind::Callable {
        module: "hostbench".into(),
        function: "host_round_trips".into(),
    };
    spec.project_root = Some(project);
    spec.host_services = BTreeSet::from(["bench".to_owned()]);
    let events = env.rt.block_on(support::run_ok(&pool, spec));
    let desc = events
        .iter()
        .find_map(|e| match e {
            JobEvent::Output { batch, .. } => Some(batch.clone()),
            _ => None,
        })
        .unwrap();
    let table = read_batch(&desc).unwrap();
    let ms = table
        .column(0)
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    support::report("host_service_round_trip_ms", ms.values().to_vec(), 1.0);

    // Cold spawn: env provisioned -> `import squant, pyarrow, duckdb` ready.
    let mut cold = Vec::new();
    for _ in 0..10 {
        let fresh = env.pool(1);
        let t0 = Instant::now();
        env.rt.block_on(fresh.warm_up(1)).unwrap();
        cold.push(t0.elapsed().as_secs_f64() * 1e3);
        env.rt.block_on(fresh.shutdown());
    }
    support::report("cold_spawn_ms", cold, 1_500.0);

    let mut group = c.benchmark_group("pool");
    group.bench_function("warm_ping", |b| {
        b.iter(|| env.rt.block_on(pool.ping()).unwrap());
    });
    group.bench_function("warm_dispatch_noop", |b| {
        b.iter(|| env.rt.block_on(support::run_ok(&pool, env.builtin("noop"))));
    });
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
