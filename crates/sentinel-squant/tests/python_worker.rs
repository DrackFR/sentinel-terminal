//! Real-Python integration tests of the pool (provisioning for real, the worker channel, a
//! 100k-row Arrow round trip, timeout / cancel / crash recycle, idle shutdown).
//!
//! Gated: they run only with `SENTINEL_SQUANT_PYTHON_TESTS=1` (they need `uv` and, on the
//! first run, the network). `SENTINEL_SQUANT_TEST_ENVS` reuses an envs root across runs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arrow_array::{Float64Array, Int64Array, RecordBatch};
use arrow_schema::{DataType, Field, Schema};
use sentinel_squant::env::{find_uv, EnvState};
use sentinel_squant::{
    BridgeFuture, BridgeReply, CallContext, HostBridge, JobEvent, JobExit, JobKind, JobSpec,
    Profile, PythonProject, UvProvisioner, WorkerPool, WorkerPoolConfig,
};
use serde_json::{json, Value};

fn enabled() -> bool {
    std::env::var("SENTINEL_SQUANT_PYTHON_TESTS").as_deref() == Ok("1")
}

fn project() -> PythonProject {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../python/squant");
    PythonProject::Squant {
        dir: dunce_canon(dir),
    }
}

fn dunce_canon(p: PathBuf) -> PathBuf {
    let c = std::fs::canonicalize(&p).unwrap();
    let s = c.to_string_lossy().into_owned();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
}

fn bars(n: usize) -> Vec<u8> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("timestamp_ns", DataType::Int64, false),
        Field::new("open", DataType::Float64, false),
        Field::new("high", DataType::Float64, false),
        Field::new("low", DataType::Float64, false),
        Field::new("close", DataType::Float64, false),
        Field::new("volume", DataType::Float64, false),
    ]));
    let ts: Int64Array = (0..n as i64)
        .map(|i| 1_600_000_000_000_000_000 + i * 60_000_000_000)
        .collect();
    let px = || {
        Arc::new(
            (0..n)
                .map(|i| 100.0 + (i % 97) as f64)
                .collect::<Float64Array>(),
        )
    };
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![Arc::new(ts), px(), px(), px(), px(), px()],
    )
    .unwrap();
    let mut buf = Vec::new();
    let mut w = arrow_ipc::writer::StreamWriter::try_new(&mut buf, &schema).unwrap();
    w.write(&batch).unwrap();
    w.finish().unwrap();
    drop(w);
    buf
}

fn rows(ipc: &[u8]) -> usize {
    let reader = arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(ipc), None).unwrap();
    reader.map(|b| b.unwrap().num_rows()).sum()
}

/// Serves `data.ohlcv` with a fixed 100k-row table and records the ceilings it saw.
struct FakeHost {
    table: Vec<u8>,
    seen: std::sync::Mutex<Vec<(String, Value, jiff::Timestamp)>>,
}

impl HostBridge for FakeHost {
    fn call(&self, ctx: CallContext, method: String, params: Value) -> BridgeFuture {
        self.seen
            .lock()
            .unwrap()
            .push((method.clone(), params, ctx.as_of_ceiling));
        let table = self.table.clone();
        Box::pin(async move {
            match method.as_str() {
                "data.ohlcv" => Ok(BridgeReply {
                    meta: json!({}),
                    arrow: Some(table),
                }),
                _ => Err(format!("`{method}` is not served by the fake host")),
            }
        })
    }
}

async fn provisioned(envs: PathBuf) -> PathBuf {
    let prov = UvProvisioner::new(find_uv(), envs);
    let started = Instant::now();
    let env = prov
        .provision(&project(), &Profile::core(), |e| {
            eprintln!("provision [{}] {:>3}% {}", e.phase, e.pct, e.message);
        })
        .await
        .expect("provision core");
    eprintln!(
        "provisioned core in {:.1}s (offline={}) at {}",
        started.elapsed().as_secs_f64(),
        env.marker.offline,
        env.dir.display()
    );
    assert!(matches!(
        prov.status(&project(), &Profile::core()).unwrap(),
        EnvState::Ready { .. }
    ));
    env.python
}

fn script(code: &str) -> JobSpec {
    JobSpec::new(JobKind::Script {
        code: code.to_owned(),
        filename: Some("test_job.py".into()),
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_python_pool_end_to_end() {
    if !enabled() {
        eprintln!("skipped: set SENTINEL_SQUANT_PYTHON_TESTS=1");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let envs = std::env::var_os("SENTINEL_SQUANT_TEST_ENVS")
        .map_or_else(|| tmp.path().join("envs"), PathBuf::from);
    let python = provisioned(envs).await;

    let fake = Arc::new(FakeHost {
        table: bars(100_000),
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let mut cfg = WorkerPoolConfig::new("test", python, tmp.path().join("scratch"));
    cfg.max_workers = 2;
    cfg.idle_shutdown = Duration::from_secs(2);
    cfg.default_timeout = Duration::from_secs(60);
    let pool = WorkerPool::new(cfg, fake.clone()).unwrap();

    // 1. Data through the host bridge + 100k-row Arrow round trip.
    let code = r#"
import time, squant as sq
t0 = time.perf_counter()
df = sq.data.ohlcv("BBG000B9XRY4", as_of="2024-01-01T00:00:00Z")
t1 = time.perf_counter()
assert len(df) == 100_000, len(df)
print(f"python: fetched {len(df)} rows in {(t1 - t0) * 1000:.1f} ms")
sq.output.table(df.drop(columns=["time"]), id="bars")
"#;
    let started = Instant::now();
    let summary = pool.submit(script(code)).unwrap().wait().await;
    let round_trip = started.elapsed();
    assert_eq!(
        summary.exit,
        JobExit::Ok {
            result: Value::Null
        },
        "{:?}",
        summary.logs
    );
    let out = &summary.outputs[0];
    assert_eq!(out.rows, Some(100_000));
    assert_eq!(rows(out.arrow.as_ref().unwrap()), 100_000);
    eprintln!("{}", summary.logs.join("\n"));
    eprintln!(
        "100k-row round trip (host -> python -> host, first job incl. worker start): {:.1} ms",
        round_trip.as_secs_f64() * 1000.0
    );
    // A warm second run measures the channel, not the interpreter start.
    let started = Instant::now();
    let warm = pool.submit(script(code)).unwrap().wait().await;
    assert!(matches!(warm.exit, JobExit::Ok { .. }));
    eprintln!(
        "100k-row round trip (warm worker): {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen[0].0, "data.ohlcv");
    assert_eq!(seen[0].1["as_of"], "2024-01-01T00:00:00.000000Z");

    // 2. Errors carry a user traceback; the worker is reused.
    let err = pool
        .submit(script("def f():\n    raise KeyError('nope')\nf()\n"))
        .unwrap()
        .wait()
        .await;
    match err.exit {
        JobExit::Error {
            kind, traceback, ..
        } => {
            assert_eq!(kind, "KeyError");
            assert!(traceback.unwrap().contains("test_job.py"));
        }
        other => panic!("{other:?}"),
    }

    // 3. Timeout kills and recycles the worker.
    let mut slow = script("import time\ntime.sleep(30)\n");
    slow.timeout = Some(Duration::from_secs(2));
    let t = pool.submit(slow).unwrap().wait().await;
    assert_eq!(t.exit, JobExit::Timeout);

    // 4. Cancel a running job.
    let mut h = pool
        .submit(script("import time\ntime.sleep(30)\n"))
        .unwrap();
    while let Some(ev) = h.next_event().await {
        if matches!(ev, JobEvent::Started { .. }) {
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.cancel();
    assert_eq!(h.wait().await.exit, JobExit::Cancelled);

    // 5. A hard crash is reported and the next job runs on a fresh worker.
    let crash = pool
        .submit(script("import os\nos._exit(3)\n"))
        .unwrap()
        .wait()
        .await;
    assert!(
        matches!(crash.exit, JobExit::WorkerCrashed { .. }),
        "{:?}",
        crash.exit
    );
    let after = pool.submit(script("print('alive')")).unwrap().wait().await;
    assert_eq!(after.logs, vec!["alive".to_owned()]);

    // 6. Network egress is blocked; process creation too.
    let net = pool
        .submit(script(
            "import socket\nsocket.create_connection(('example.com', 443), timeout=2)\n",
        ))
        .unwrap()
        .wait()
        .await;
    assert!(
        matches!(&net.exit, JobExit::Error { kind, .. } if kind == "PermissionError"),
        "{:?}",
        net.exit
    );
    let sub = pool
        .submit(script(
            "import subprocess, sys\nsubprocess.run([sys.executable, '-c', 'pass'])\n",
        ))
        .unwrap()
        .wait()
        .await;
    assert!(
        matches!(&sub.exit, JobExit::Error { kind, .. } if kind == "PermissionError"),
        "{:?}",
        sub.exit
    );

    // 7. A built-in widget runs.
    let store = sentinel_squant::WidgetStore::new(tmp.path().join("widgets"));
    let (entry, _) = store.get("HELLO").unwrap();
    let w = pool
        .submit(JobSpec::new(JobKind::Widget {
            path: entry.path,
            params: json!({"who": "test", "rows": 3}),
        }))
        .unwrap()
        .wait()
        .await;
    assert!(matches!(w.exit, JobExit::Ok { .. }), "{:?}", w.exit);
    assert_eq!(w.outputs.len(), 2);

    // 8. Idle workers shut down.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(pool.stats().live, 0);
    pool.shutdown();
}
