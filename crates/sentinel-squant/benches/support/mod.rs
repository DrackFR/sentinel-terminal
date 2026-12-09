//! Bench support: provisions the squant env once into `<CARGO_TARGET_TMPDIR>/squant-home`
//! and builds warm pools. Prints `SKIPPED` and returns `None` when `uv` is unavailable.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sentinel_squant::uv_env::find_uv;
use sentinel_squant::{
    EnvFingerprint, JobEvent, JobExit, JobKind, JobSpec, ProvisionRequest, PythonProject,
    RuntimeConfig, SQuantRuntime, UvBinary, UvProvisioner, VenvProfile, WorkerPool,
    WorkerPoolConfig, WorkerResourceLimits,
};

pub struct Bench {
    pub rt: tokio::runtime::Runtime,
    pub runtime: Arc<SQuantRuntime>,
    pub fingerprint: EnvFingerprint,
    pub _tmp: tempfile::TempDir,
}

pub fn setup() -> Option<Bench> {
    if find_uv().is_err() {
        println!("SKIPPED: `uv` not found (set SQUANT_UV or add uv to PATH)");
        return None;
    }
    install_test_key();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("squant-home");
    let fingerprint = rt.block_on(async {
        let candidates: Vec<PathBuf> = find_uv().into_iter().collect();
        let provisioner = UvProvisioner::new(UvBinary::locate(&candidates).unwrap(), home.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        provisioner
            .provision(
                ProvisionRequest {
                    project: PythonProject::Squant,
                    profile: VenvProfile::Numpy2Default,
                    layers: BTreeSet::new(),
                    overlay_lock: None,
                    offline: false,
                },
                tx,
            )
            .await
            .unwrap()
    });
    let tmp = tempfile::tempdir().unwrap();
    let config = RuntimeConfig::new(home, tmp.path().join("projects"));
    let runtime = SQuantRuntime::new(config).unwrap();
    Some(Bench {
        rt,
        runtime,
        fingerprint,
        _tmp: tmp,
    })
}

impl Bench {
    pub fn pool(&self, max_workers: usize) -> WorkerPool {
        WorkerPool::with_runtime(
            WorkerPoolConfig {
                name: "bench".into(),
                maxima: WorkerResourceLimits {
                    max_workers,
                    ..WorkerResourceLimits::default()
                },
                idle_shutdown: Duration::from_secs(600),
                env: self.fingerprint,
                roots: self.runtime.sandbox_roots(),
            },
            Arc::clone(&self.runtime),
        )
        .unwrap()
    }

    pub fn builtin(&self, function: &str) -> JobSpec {
        JobSpec::new(
            JobKind::Callable {
                module: "squant._runtime.builtins".into(),
                function: function.into(),
            },
            self.fingerprint,
            "2030-01-01T00:00:00Z".parse().unwrap(),
        )
    }
}

/// Runs a job to completion, panicking unless it ends `Ok`; returns its events.
pub async fn run_ok(pool: &WorkerPool, spec: JobSpec) -> Vec<JobEvent> {
    let events = pool.submit(spec).await.unwrap().collect().await;
    match events.last() {
        Some(JobEvent::Finished {
            exit: JobExit::Ok, ..
        }) => events,
        other => panic!("bench job failed: {other:?}"),
    }
}

/// `(p50, p95)` in milliseconds.
pub fn percentiles(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    let at =
        |q: f64| samples[((samples.len() as f64 * q).ceil() as usize).clamp(1, samples.len()) - 1];
    (at(0.50), at(0.95))
}

pub fn report(metric: &str, samples: Vec<f64>, budget_ms: f64) {
    let n = samples.len();
    let (p50, p95) = percentiles(samples);
    let status = if p95 < budget_ms {
        "pass"
    } else if p95 <= budget_ms * 1.2 {
        "within +20% tolerance"
    } else {
        "FAIL"
    };
    println!(
        "BENCH {metric}: n={n} p50={p50:.3} ms p95={p95:.3} ms budget<{budget_ms} ms -> {status}"
    );
}

/// Fixed test key of the M1 test `RecordTagSource` (SPEC-0009 §4.8.1 A2.1: "M1 tests install a
/// test tag source that computes the HMAC itself with a fixed test key", standing in for
/// `sentinel-host`).
pub const TEST_POLICY_KEY: &[u8; 32] = b"sentinel-squant-test-policy-key!";

/// While set, the test source refuses every request (a locked vault).
pub static TEST_SOURCE_LOCKED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

struct TestTagSource;

impl sentinel_squant::RecordTagSource for TestTagSource {
    fn record_tag(
        &self,
        req: &sentinel_squant::RecordTagRequest,
    ) -> Result<sentinel_squant::RecordTag, sentinel_squant::SQuantError> {
        use hmac::{KeyInit, Mac};
        if TEST_SOURCE_LOCKED.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(sentinel_squant::SQuantError::PolicyKeyUnavailable);
        }
        let mut mac = <hmac::Hmac<sha2::Sha256> as KeyInit>::new_from_slice(TEST_POLICY_KEY)
            .map_err(|_| sentinel_squant::SQuantError::PolicyKeyUnavailable)?;
        mac.update(b"sentinel-squant-record");
        mac.update(&[0]);
        mac.update(&(req.rtype as u16).to_be_bytes());
        mac.update(&1u16.to_be_bytes());
        mac.update(
            &u32::try_from(req.scope.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        mac.update(req.scope.as_bytes());
        mac.update(&req.body_sha256);
        Ok(sentinel_squant::RecordTag::from_bytes(
            mac.finalize().into_bytes().into(),
        ))
    }
}

pub fn install_test_key() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        sentinel_squant::install_record_tag_source(std::sync::Arc::new(TestTagSource)).unwrap();
    });
}
