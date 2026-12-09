//! Warm dispatch latency and crash recovery (SPEC-0009 §5, §7). Lives in its own test binary
//! so sibling tests spawning workers do not contend with the latency measurement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::time::{Duration, Instant};

use common::{limits, noop, p95, run, Ctx, JOBS_PY};
use sentinel_squant::JobExit;

fn kill_status(pid: u32) -> bool {
    let status = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .output()
    } else {
        std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .output()
    };
    status.unwrap().status.success()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn warm_dispatch_p95_and_crash_recovery() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("crashy", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    assert_eq!(pool.warm_up(1).await.unwrap(), 1);

    let mut dispatch = Vec::new();
    let mut pings = Vec::new();
    for _ in 0..60 {
        let start = Instant::now();
        run(&pool, noop(&ctx)).await.assert_ok();
        dispatch.push(start.elapsed().as_secs_f64() * 1e3);
        pings.push(pool.ping().await.unwrap().as_secs_f64() * 1e3);
    }
    let dispatch_p95 = p95(&mut dispatch[10..].to_vec());
    let ping_p95 = p95(&mut pings[10..].to_vec());
    eprintln!("warm dispatch p95 = {dispatch_p95:.3} ms, ping p95 = {ping_p95:.3} ms");
    assert!(
        dispatch_p95 < 5.0,
        "warm dispatch p95 {dispatch_p95:.3} ms >= 5 ms"
    );

    // In-job SIGKILL-equivalent: the worker dies, the host survives, a replacement serves.
    let crashed = run(&pool, ctx.call(&project, "jobs", "crash")).await;
    assert_eq!(crashed.exit, JobExit::WorkerCrashed);
    run(&pool, noop(&ctx)).await.assert_ok();

    let pids = pool.idle_worker_pids();
    assert_eq!(pids.len(), 1);
    if cfg!(windows) {
        // The restrictive process DACL (SPEC-0009 §4.1 A2-r3) refuses PROCESS_TERMINATE to every
        // other same-user process, so an external same-user kill is no longer possible.
        assert!(
            !kill_status(pids[0]),
            "a same-user process terminated a sandboxed worker"
        );
        run(&pool, noop(&ctx)).await.assert_ok();
    } else {
        // External kill of an idle warm worker is detected before dispatch.
        assert!(kill_status(pids[0]));
        tokio::time::sleep(Duration::from_millis(200)).await;
        run(&pool, noop(&ctx)).await.assert_ok();
    }
    assert_eq!(pool.live_workers(), 1);
}
