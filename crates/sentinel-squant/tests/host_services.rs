//! Host-service reverse calls (SPEC-0009 §4.7, §7 A1) and in-worker egress (§4.8).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::{limits, run, Ctx};
use sentinel_core::AnalyticalBatch;
use sentinel_squant::{
    EgressRule, HostCallContext, HostCallReply, HostFuture, HostService, JobExit, NetworkPolicy,
    SQuantError,
};

/// Echoes the payload reversed and every input batch back; counts calls and input rows.
#[derive(Default)]
struct Echo {
    calls: AtomicUsize,
    rows: AtomicUsize,
}

impl HostService for Echo {
    fn name(&self) -> &'static str {
        "echo"
    }

    fn call(
        &self,
        ctx: HostCallContext,
        method: &str,
        payload: Vec<u8>,
        inputs: Vec<AnalyticalBatch>,
    ) -> HostFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.rows.fetch_add(
            inputs.iter().map(AnalyticalBatch::num_rows).sum(),
            Ordering::SeqCst,
        );
        let method = method.to_owned();
        Box::pin(async move {
            if method == "rows_json" {
                let rows: Vec<u32> = (0..5_000).collect();
                return Ok(HostCallReply {
                    payload: serde_json::to_vec(&rows).unwrap(),
                    outputs: Vec::new(),
                });
            }
            let mut reply = payload;
            reply.reverse();
            reply.extend_from_slice(format!("|job={}", ctx.job_id.0).as_bytes());
            Ok(HostCallReply {
                payload: reply,
                outputs: inputs,
            })
        })
    }
}

const HOST_JOBS: &str = r#"
import builtins
import pyarrow as pa
from squant._runtime import host, job

def round_trip():
    n = 100_000
    table = pa.table({"i": pa.array(range(n), pa.int64()), "x": pa.array([i * 0.5 for i in range(n)], pa.float64())})
    payload, tables = host.call("echo", "run", b"ping", [table])
    assert payload.startswith(b"gnip|job="), payload
    assert len(tables) == 1 and tables[0].equals(table)
    job.context().emit("ok", pa.table({"rows": [tables[0].num_rows]}))

def empty_call():
    host.call("echo", "noop")

def not_allowlisted():
    host.call("vault", "read", b"{}")

def forged_nonce():
    ctx = job.context()
    host._call(ctx.job_id, "f" * 64, "echo", "run", b"x", ())

def remember_nonce():
    builtins._squant_old_nonce = job.context()._nonce
    host.call("echo", "run", b"ok")

def stale_nonce():
    ctx = job.context()
    host._call(ctx.job_id, builtins._squant_old_nonce, "echo", "run", b"x", ())

def json_rows_payload():
    import json
    host.call("echo", "run", json.dumps(list(range(5_000))).encode())

def json_rows_reply():
    host.call("echo", "rows_json")

def egress_denied():
    import socket
    socket.create_connection(("203.0.113.10", 80), timeout=0.5)

def egress_allowed(port):
    import socket
    socket.create_connection(("127.0.0.1", port), timeout=2).close()
    try:
        socket.getaddrinfo("example.invalid", 443)
    except PermissionError:
        return
    raise AssertionError("resolution of a non-allowlisted host must be denied")
"#;

fn expect_error(exit: &JobExit, kind: &str) {
    match exit {
        JobExit::Error { kind: got, .. } => assert_eq!(got, kind, "{exit:?}"),
        other => panic!("expected {kind}, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_services_round_trip_deny_and_reject_forged_nonces() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("hosty", &[("hostjobs.py", HOST_JOBS)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));
    let echo = Arc::new(Echo::default());
    pool.register_host_service(echo.clone()).unwrap();
    assert!(matches!(
        pool.register_host_service(Arc::new(Echo::default())),
        Err(SQuantError::HostServiceAlreadyRegistered(name)) if name == "echo"
    ));
    let allow: BTreeSet<String> = ["echo".to_owned()].into();
    let job = |function: &str| {
        let mut spec = ctx.call(&project, "hostjobs", function);
        spec.host_services = allow.clone();
        spec
    };

    let out = run(&pool, job("round_trip")).await;
    out.assert_ok();
    assert_eq!(echo.rows.load(Ordering::SeqCst), 100_000);

    let out = run(&pool, job("not_allowlisted")).await;
    expect_error(&out.exit, "PermissionError");

    let calls = echo.calls.load(Ordering::SeqCst);
    let out = run(&pool, job("forged_nonce")).await;
    expect_error(&out.exit, "PermissionError");
    assert_eq!(
        echo.calls.load(Ordering::SeqCst),
        calls,
        "forged call must not reach the service"
    );

    run(&pool, job("remember_nonce")).await.assert_ok();
    let calls = echo.calls.load(Ordering::SeqCst);
    let out = run(&pool, job("stale_nonce")).await;
    expect_error(&out.exit, "PermissionError");
    assert_eq!(
        echo.calls.load(Ordering::SeqCst),
        calls,
        "stale nonce must be rejected"
    );

    // An allowlist entry is required even for registered services.
    let mut spec = job("empty_call");
    spec.host_services.clear();
    expect_error(&run(&pool, spec).await.exit, "PermissionError");
    run(&pool, job("empty_call")).await.assert_ok();

    // JSON analytical payloads are refused in both directions.
    expect_error(
        &run(&pool, job("json_rows_payload")).await.exit,
        "ValueError",
    );
    expect_error(&run(&pool, job("json_rows_reply")).await.exit, "ValueError");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn egress_policy_is_enforced_inside_workers() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("netjobs", &[("hostjobs.py", HOST_JOBS)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 2));

    let out = run(&pool, ctx.call(&project, "hostjobs", "egress_denied")).await;
    expect_error(&out.exit, "PermissionError");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            drop(stream);
        }
    });
    let mut spec = ctx.call(&project, "hostjobs", "egress_allowed");
    spec.args_json = format!("{{\"port\": {port}}}").into_bytes();
    spec.network = NetworkPolicy::AllowList(vec![EgressRule {
        host: "127.0.0.1".into(),
        port,
    }]);
    run(&pool, spec).await.assert_ok();

    let mut spec = ctx.call(&project, "hostjobs", "egress_denied");
    spec.network = NetworkPolicy::AllowList(vec![EgressRule {
        host: "127.0.0.1".into(),
        port,
    }]);
    expect_error(&run(&pool, spec).await.exit, "PermissionError");

    for host in ["10.0.0.0/8", "api.elections.kalshi.com", "*.kalshi.com"] {
        let mut spec = ctx.call(&project, "hostjobs", "egress_denied");
        spec.network = NetworkPolicy::AllowList(vec![EgressRule {
            host: host.into(),
            port: 443,
        }]);
        assert!(
            matches!(
                pool.submit(spec).await,
                Err(SQuantError::InvalidEgressRule(_))
            ),
            "{host} must be rejected before dispatch"
        );
    }
}
