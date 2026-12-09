//! Worker pool and Job API acceptance tests (SPEC-0009 §4.1, §4.6, §7).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arrow_array::{Array, Float64Array, StringArray};
use common::{limits, noop, run, Ctx, JOBS_PY, PLANTED_SECRETS};
use sentinel_core::{AnalyticalBatch, RawOhlcvBar};
use sentinel_squant::{
    write_batch, JobEvent, JobExit, JobKind, JobPriority, SQuantError, SQuantRuntime, WorkerPool,
    WorkerPoolConfig, WorkerResourceLimits,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn timeout_kills_within_250ms_and_pool_stays_healthy() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("loop", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let mut spec = ctx.call(&project, "jobs", "spin");
    spec.limits = Some(limits(512, 700, 1));
    let start = Instant::now();
    let out = run(&pool, spec).await;
    let elapsed = start.elapsed();
    assert_eq!(out.exit, JobExit::Timeout);
    eprintln!(
        "timeout 700 ms -> Finished after wall_ms={} (observed {elapsed:?})",
        out.wall_ms
    );
    assert!(
        out.wall_ms >= 700 && out.wall_ms < 950,
        "wall_ms {}",
        out.wall_ms
    );
    run(&pool, noop(&ctx)).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_bomb_is_contained_and_worker_recycled() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("bomb", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let mut spec = ctx.call(&project, "jobs", "bomb");
    spec.args_json = br#"{"mb": 64}"#.to_vec();
    let out = run(&pool, spec).await;
    assert_eq!(out.exit, JobExit::MemoryExceeded, "logs: {:#?}", out.logs);
    run(&pool, noop(&ctx)).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_running_and_queued_jobs() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("cancel", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 60_000, 1));
    let mut running = pool
        .submit(ctx.call(&project, "jobs", "sleep"))
        .await
        .unwrap();
    assert!(matches!(
        running.next_event().await,
        Some(JobEvent::Started { .. })
    ));
    let queued = pool.submit(noop(&ctx)).await.unwrap();
    queued.cancel().await.unwrap();
    let queued = common::Outcome::from(queued.collect().await);
    assert_eq!(queued.exit, JobExit::Cancelled);
    assert!(!queued.started, "a cancelled queued job never starts");

    let start = Instant::now();
    running.cancel().await.unwrap();
    let running = common::Outcome::from(running.collect().await);
    assert_eq!(running.exit, JobExit::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(2));
    run(&pool, noop(&ctx)).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interactive_jobs_dispatch_before_queued_batch_jobs() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("prio", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 60_000, 1));
    let mut blocker = ctx.call(&project, "jobs", "sleep");
    blocker.args_json = br#"{"seconds": 1.0}"#.to_vec();
    let blocker = pool.submit(blocker).await.unwrap();
    let mut handles = Vec::new();
    for (label, priority) in [
        ("batch-1", JobPriority::Batch),
        ("batch-2", JobPriority::Batch),
        ("scheduled", JobPriority::Scheduled),
        ("interactive", JobPriority::Interactive),
    ] {
        let mut spec = noop(&ctx);
        spec.priority = priority;
        let handle = pool.submit(spec).await.unwrap();
        handles.push(tokio::spawn(async move {
            let mut handle = handle;
            while let Some(event) = handle.next_event().await {
                if matches!(event, JobEvent::Started { .. }) {
                    return (label, Instant::now());
                }
            }
            (label, Instant::now())
        }));
    }
    common::Outcome::from(blocker.collect().await).assert_ok();
    let mut started = Vec::new();
    for h in handles {
        started.push(h.await.unwrap());
    }
    started.sort_by_key(|(_, at)| *at);
    let order: Vec<&str> = started.iter().map(|(l, _)| *l).collect();
    assert_eq!(order, ["interactive", "scheduled", "batch-1", "batch-2"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn worker_environment_is_scrubbed() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("envcheck", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let out = run(&pool, ctx.call(&project, "jobs", "env_keys")).await;
    out.assert_ok();
    let batch = out.output("keys");
    let keys = batch
        .column(0)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let keys: BTreeSet<String> = (0..keys.len()).map(|i| keys.value(i).to_owned()).collect();
    for (planted, _) in PLANTED_SECRETS {
        assert!(
            std::env::var(planted).is_ok(),
            "fixture must plant {planted}"
        );
        assert!(!keys.contains(planted), "{planted} leaked into the worker");
    }
    let allowed: BTreeSet<&str> = [
        "PATH",
        "VIRTUAL_ENV",
        "SENTINEL_READONLY_DUCKDB",
        "SENTINEL_PARQUET_ROOT",
        "SENTINEL_SCRATCH_DIR",
        "SQUANT_EGRESS_POLICY",
        "SQUANT_HOOK_PROFILE",
        "SQUANT_PROTECTED_ROOTS",
        "SQUANT_WRITABLE_ROOTS",
        "SQUANT_READABLE_FILES",
        "SQUANT_READ_DENIED_ROOTS",
        "SQUANT_READ_ALLOWED_ROOTS",
        "SQUANT_LIST_DENIED_DIRS",
        "SQUANT_INTERPRETERS",
        "PYTHONDONTWRITEBYTECODE",
        "SQUANT_SHM_DIR",
        "SQUANT_SHM_ROOT",
        "SQUANT_SHM_SCOPE",
        "SQUANT_SANDBOX_ID",
        // Set by the host on Unix to pin the locale (prevents PEP 538 coercion from adding it).
        "LC_CTYPE",
        "SQUANT_SCRATCH_QUOTA_BYTES",
        "SQUANT_LIMIT_RAM_BYTES",
        "SQUANT_LIMIT_CPU_PERCENT",
        "SQUANT_PROJECT_ROOT",
        "SQUANT_PROJECT_ID",
        "TMP",
        "TEMP",
        "TMPDIR",
        "HOME",
        "SYSTEMROOT",
        "__PYVENV_LAUNCHER__",
        "OMP_NUM_THREADS",
        "OPENBLAS_NUM_THREADS",
        "MKL_NUM_THREADS",
        "NUMEXPR_MAX_THREADS",
    ]
    .into_iter()
    .collect();
    let unexpected: Vec<&String> = keys
        .iter()
        .filter(|k| !allowed.contains(k.to_uppercase().as_str()) && !k.starts_with("SQUANT_TOKEN_"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "unexpected worker env vars: {unexpected:?}"
    );
    assert!(keys.contains("SQUANT_EGRESS_POLICY") && keys.contains("SENTINEL_SCRATCH_DIR"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_seed_is_bit_identical() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("seeds", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let mut draws = Vec::new();
    for seed in [42, 42, 7] {
        let mut spec = ctx.call(&project, "jobs", "seeded");
        spec.seed = Some(seed);
        let out = run(&pool, spec).await;
        out.assert_ok();
        draws.push(out.output("draws"));
    }
    assert_eq!(draws[0], draws[1], "same seed must be bit-identical");
    let a = draws[0]
        .column(0)
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    let c = draws[2]
        .column(0)
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    assert_ne!(a.values(), c.values());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn as_of_beyond_ceiling_raises_inside_job() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("ceiling", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let mut spec = ctx.call(&project, "jobs", "beyond_ceiling");
    spec.as_of_ceiling = "2024-01-10T00:00:00Z".parse().unwrap();
    let out = run(&pool, spec).await;
    match out.exit {
        JobExit::Error { kind, message } => {
            assert_eq!(kind, "ValueError");
            assert!(
                message.contains("as_of_date beyond job ceiling"),
                "{message}"
            );
        }
        other => panic!("expected ValueError, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dedicated_pool_honours_its_maxima_and_idle_shutdown() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("dedicated", &[("jobs.py", JOBS_PY)]);
    let maxima = WorkerResourceLimits {
        max_ram_mb: 4_608,
        max_cpu_percent: 50,
        execution_timeout_ms: 1_500,
        max_workers: 1,
    };
    let pool = WorkerPool::with_runtime(
        WorkerPoolConfig {
            name: "extract".into(),
            maxima: maxima.clone(),
            idle_shutdown: Duration::from_millis(400),
            env: ctx.fingerprint,
            roots: ctx.runtime.sandbox_roots(),
        },
        Arc::clone(&ctx.runtime),
    )
    .unwrap();
    assert_eq!(pool.maxima(), &maxima);

    // Requested limits above the maxima are clamped: a 1 h timeout becomes 1.5 s.
    let mut spec = ctx.call(&project, "jobs", "spin");
    spec.limits = Some(limits(64_000, 3_600_000, 9));
    let out = run(&pool, spec).await;
    assert_eq!(out.exit, JobExit::Timeout);
    assert!(
        out.wall_ms < 1_500 + 250,
        "clamped timeout, wall_ms {}",
        out.wall_ms
    );

    // max_workers = 1: the second job starts only after the first finished.
    let mut first = ctx.call(&project, "jobs", "sleep");
    first.args_json = br#"{"seconds": 0.4}"#.to_vec();
    let first = pool.submit(first).await.unwrap();
    let second = pool.submit(noop(&ctx)).await.unwrap();
    let first_done = tokio::spawn(async move {
        let _ = common::Outcome::from(first.collect().await);
        Instant::now()
    });
    let mut second = second;
    let mut second_started = None;
    while let Some(event) = second.next_event().await {
        if matches!(event, JobEvent::Started { .. }) {
            second_started = Some(Instant::now());
        }
    }
    assert!(second_started.unwrap() >= first_done.await.unwrap() - Duration::from_millis(50));

    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(
        pool.live_workers(),
        0,
        "idle_shutdown must stop idle workers"
    );
    run(&pool, noop(&ctx)).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn read_batch_decodes_100k_row_output_exactly() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let bars: Vec<RawOhlcvBar> = (0..100_000)
        .map(|i| RawOhlcvBar {
            timestamp_ns: i64::from(i) * 60_000_000_000,
            open: f64::from(i) * 0.25,
            high: f64::from(i) * 0.25 + 1.0,
            low: f64::from(i) * 0.25 - 1.0,
            close: f64::from(i).sqrt(),
            volume: f64::from(i % 977),
        })
        .collect();
    let batch = AnalyticalBatch::from_ohlcv(&bars)
        .unwrap()
        .into_record_batch();
    let input = write_batch(&batch).unwrap();
    let mut spec = ctx.spec(JobKind::Callable {
        module: "squant._runtime.builtins".into(),
        function: "echo_inputs".into(),
    });
    spec.inputs = vec![input.descriptor().clone()];
    let out = run(&pool, spec).await;
    out.assert_ok();
    let back = out.output("input_0");
    assert_eq!(back, batch);
    let decoded = AnalyticalBatch::new(back).to_ohlcv_bars().unwrap();
    assert_eq!(decoded, bars);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logs_progress_and_small_outputs_flow_back_redacted() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("logs", &[("jobs.py", JOBS_PY)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let out = run(&pool, ctx.call(&project, "jobs", "print_lines")).await;
    out.assert_ok();
    assert!(out.logs.iter().any(|l| l == "line 0"), "{:#?}", out.logs);
    assert!(out.logs.iter().all(|l| !l.contains("supersecretvalue")));
    let events = pool
        .submit(ctx.call(&project, "jobs", "progress"))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(events
        .iter()
        .any(|e| matches!(e, JobEvent::Progress { pct: 50, .. })));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn submit_rejects_invalid_specs_before_dispatch() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("invalid", &[("jobs.py", JOBS_PY), ("main.py", "")]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));

    let rows: Vec<u32> = (0..1_500).collect();
    let mut spec = noop(&ctx);
    spec.args_json = serde_json::to_vec(&serde_json::json!({ "rows": rows })).unwrap();
    assert!(matches!(
        pool.submit(spec).await,
        Err(SQuantError::JsonAnalyticalPayloadForbidden {
            elements: 1_500,
            ..
        })
    ));

    let mut spec = ctx.spec(JobKind::Notebook {
        notebook: "analysis.ipynb".into(),
        save_executed: false,
    });
    spec.project_root = Some(project.clone());
    assert!(matches!(
        pool.submit(spec).await,
        Err(SQuantError::Unsupported(_))
    ));

    let mut spec = ctx.spec(JobKind::Script {
        entry: "../../escape.py".into(),
    });
    spec.project_root = Some(project.clone());
    assert!(matches!(
        pool.submit(spec).await,
        Err(SQuantError::PathOutsideRoot(_))
    ));

    let mut spec = noop(&ctx);
    spec.project_root = Some(ctx.tmp.path().to_path_buf());
    assert!(matches!(
        pool.submit(spec).await,
        Err(SQuantError::PathOutsideRoot(_))
    ));

    let mut spec = noop(&ctx);
    spec.env = sentinel_squant::EnvFingerprint([0; 32]);
    assert!(matches!(
        pool.submit(spec).await,
        Err(SQuantError::EnvNotFound(_))
    ));

    let mut script = ctx.spec(JobKind::Script {
        entry: "main.py".into(),
    });
    script.project_root = Some(project);
    run(&pool, script).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn global_runtime_backs_worker_pool_new() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let config = WorkerPoolConfig {
        name: "global".into(),
        maxima: WorkerResourceLimits::default(),
        idle_shutdown: Duration::from_secs(60),
        env: ctx.fingerprint,
        roots: ctx.runtime.sandbox_roots(),
    };
    if SQuantRuntime::global().is_err() {
        assert!(matches!(
            WorkerPool::new(config.clone()),
            Err(SQuantError::RuntimeNotConfigured)
        ));
        SQuantRuntime::install_global(Arc::clone(&ctx.runtime)).unwrap();
    }
    let pool = WorkerPool::new(config).unwrap();
    run(&pool, noop(&ctx)).await.assert_ok();
    assert!(matches!(
        SQuantRuntime::install_global(Arc::clone(&ctx.runtime)),
        Err(SQuantError::RuntimeAlreadyConfigured)
    ));
}

const GUARD_JOBS: &str = r#"
import os, sys
import pyarrow as pa
from squant._runtime import job

def try_write(path):
    open(path, "w").write("tampered")

def bytecode_probe():
    import importlib
    for name in ("pyarrow.dataset", "numpy.polynomial.hermite", "duckdb.experimental"):
        try:
            importlib.import_module(name)
        except ImportError:
            pass
    job.context().emit("flags", pa.table({
        "env": [os.environ.get("PYTHONDONTWRITEBYTECODE", "")],
        "dont_write": [sys.dont_write_bytecode],
    }))
"#;

fn count_files(dir: &std::path::Path) -> usize {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            } else {
                n += 1;
            }
        }
    }
    n
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workers_cannot_touch_policy_files_or_envs() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project(
        "guarded",
        &[
            ("guardjobs.py", GUARD_JOBS),
            ("squant.toml", "[policy]\nnetwork = \"denied\"\n"),
        ],
    );
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let manifest = project.join("squant.toml");
    let before = std::fs::read(&manifest).unwrap();
    let state = shared.home.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let targets = [
        manifest.clone(),
        // Case-insensitive alias on Windows; the exact name elsewhere.
        project.join(if cfg!(windows) {
            "SQUANT-APP.toml"
        } else {
            "squant-app.toml"
        }),
        state.join("policy.json"),
        shared.home.join("registry").join("apps.json"),
    ];
    for target in targets {
        let mut spec = ctx.call(&project, "guardjobs", "try_write");
        spec.args_json = serde_json::to_vec(&serde_json::json!({ "path": target })).unwrap();
        let out = run(&pool, spec).await;
        assert!(
            matches!(&out.exit, JobExit::Error { kind, .. } if kind == "PermissionError"),
            "{target:?}: {:?}",
            out.exit
        );
        assert!(!target.exists() || target == manifest);
    }
    assert_eq!(
        std::fs::read(&manifest).unwrap(),
        before,
        "manifest must be byte-identical"
    );

    let env_files = count_files(&shared.env.dir);
    let out = run(&pool, ctx.call(&project, "guardjobs", "bytecode_probe")).await;
    out.assert_ok();
    let flags = out.output("flags");
    let env = flags
        .column(0)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    assert_eq!(env.value(0), "1");
    assert_eq!(
        count_files(&shared.env.dir),
        env_files,
        "imports must not write under envs/"
    );
}
