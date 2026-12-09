//! Shared integration-test fixture: provisions the real `python/squant` environment ONCE per
//! test binary into `<CARGO_TARGET_TMPDIR>/squant-home-<worktree hash>` (one home per checkout,
//! never shared between worktrees; idempotent across runs thanks to the fingerprint marker).
//! When `uv` is not installed every test prints `SKIPPED: …` and returns, unless
//! `SQUANT_REQUIRE_UV=1` is set, in which case a missing `uv` fails the test.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stderr,
    clippy::missing_panics_doc
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use sentinel_squant::uv_env::find_uv;
use sentinel_squant::{
    EnvFingerprint, InstalledEnv, JobEvent, JobExit, JobKind, JobSpec, ProvisionRequest,
    PythonProject, RuntimeConfig, SQuantRuntime, ShmBatchDescriptor, UvBinary, UvProvisioner,
    VenvProfile, WorkerPool, WorkerPoolConfig, WorkerResourceLimits,
};

/// `<CARGO_TARGET_TMPDIR>/squant-home-<hash of this checkout>`.
pub fn test_home() -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    env!("CARGO_MANIFEST_DIR").hash(&mut hasher);
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("squant-home-{:016x}", hasher.finish()))
}

/// The pinned `uv` (debug test builds also accept the exact pinned version on `PATH`).
pub fn uv_binary() -> UvBinary {
    let candidates: Vec<PathBuf> = find_uv().into_iter().collect();
    UvBinary::locate(&candidates).unwrap()
}

/// Copies the shared home's downloaded interpreter archive into `home`, so an offline
/// provisioning run there installs the managed interpreter without network (the archive is
/// re-verified by `uv` against the checksum compiled into the pinned binary).
pub fn seed_python_cache(shared: &Shared, home: &Path) {
    let from = shared.home.join("uv").join("python-cache");
    let to = home.join("uv").join("python-cache");
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

/// Runs a host-side helper with the env's interpreter WITHOUT the sandbox bootstrap
/// (`-S`: no `site`, no `.pth`) and the env's `site-packages` on `sys.path`.
pub fn host_python(env: &InstalledEnv, code: &str) -> std::process::Output {
    let site = env.site_packages().unwrap();
    let prelude = format!(
        "import sys; sys.path.append({:?})\n",
        site.to_string_lossy()
    );
    std::process::Command::new(&env.venv_python)
        .args(["-S", "-I", "-B", "-c"])
        .arg(prelude + code)
        .output()
        .unwrap()
}

/// Host variables that must never reach a worker (set before any worker is spawned).
pub const PLANTED_SECRETS: [(&str, &str); 2] = [
    ("AWS_SECRET_ACCESS_KEY", "AKIA-planted-host-secret"),
    ("SENTINEL_UNMANAGED_SECRET", "planted-unmanaged-secret"),
];

pub struct Shared {
    pub home: PathBuf,
    pub fingerprint: EnvFingerprint,
    pub env: InstalledEnv,
}

/// The provisioned squant environment, or `None` when `uv` is unavailable.
pub fn shared() -> Option<&'static Shared> {
    static SHARED: OnceLock<Option<Shared>> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            install_test_key();
            capture_logs();
            for (k, v) in PLANTED_SECRETS {
                // Edition 2021: set before any worker spawn, never read by the host.
                std::env::set_var(k, v);
            }
            if find_uv().is_err() {
                assert!(
                    std::env::var("SQUANT_REQUIRE_UV").as_deref() != Ok("1"),
                    "SQUANT_REQUIRE_UV=1 but `uv` was not found"
                );
                return None;
            }
            let home = test_home();
            let thread_home = home.clone();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let provisioner = UvProvisioner::new(uv_binary(), thread_home.clone());
                    let request = |offline| ProvisionRequest {
                        project: PythonProject::Squant,
                        profile: VenvProfile::Numpy2Default,
                        layers: BTreeSet::new(),
                        overlay_lock: None,
                        offline,
                    };
                    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                    tokio::spawn(async move { while rx.recv().await.is_some() {} });
                    let fingerprint = match provisioner.provision(request(true), tx.clone()).await {
                        Ok(fp) => fp,
                        Err(e) => {
                            eprintln!("offline provisioning failed ({e}); retrying online");
                            provisioner.provision(request(false), tx).await.unwrap()
                        }
                    };
                    let env = InstalledEnv::find(&thread_home, &fingerprint).unwrap();
                    Some(Shared {
                        home: thread_home,
                        fingerprint,
                        env,
                    })
                })
            })
            .join()
            .unwrap()
        })
        .as_ref()
}

#[macro_export]
macro_rules! require_env {
    () => {
        match common::shared() {
            Some(shared) => shared,
            None => {
                eprintln!("SKIPPED: `uv` not found (set SQUANT_UV or add uv to PATH); SQuant worker tests need a provisioned env");
                return;
            }
        }
    };
}

/// Per-test runtime with its own projects/scratch roots.
pub struct Ctx {
    pub tmp: tempfile::TempDir,
    pub runtime: Arc<SQuantRuntime>,
    pub fingerprint: EnvFingerprint,
    pub shared: &'static Shared,
}

impl Ctx {
    pub fn new(shared: &'static Shared, tweak: impl FnOnce(&mut RuntimeConfig)) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = RuntimeConfig::new(shared.home.clone(), tmp.path().join("projects"));
        config.scratch_root = tmp.path().join("squant_scratch");
        tweak(&mut config);
        let runtime = SQuantRuntime::new(config).unwrap();
        Self {
            tmp,
            runtime,
            fingerprint: shared.fingerprint,
            shared,
        }
    }

    pub fn pool(&self, name: &str, maxima: WorkerResourceLimits) -> WorkerPool {
        WorkerPool::with_runtime(
            WorkerPoolConfig {
                name: name.into(),
                maxima,
                idle_shutdown: Duration::from_secs(300),
                env: self.fingerprint,
                roots: self.runtime.sandbox_roots(),
            },
            Arc::clone(&self.runtime),
        )
        .unwrap()
    }

    /// Writes a project under the projects root and returns its path.
    pub fn project(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = self.runtime.projects_root().join(name);
        for (rel, body) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    pub fn spec(&self, kind: JobKind) -> JobSpec {
        JobSpec::new(kind, self.fingerprint, ceiling())
    }

    /// A callable job in `project` (`module.function`).
    pub fn call(&self, project: &Path, module: &str, function: &str) -> JobSpec {
        let mut spec = self.spec(JobKind::Callable {
            module: module.into(),
            function: function.into(),
        });
        spec.project_root = Some(project.to_path_buf());
        spec
    }
}

/// Default knowledge ceiling of test jobs.
pub fn ceiling() -> jiff::Timestamp {
    "2030-01-01T00:00:00Z".parse().unwrap()
}

pub fn limits(ram_mb: u64, timeout_ms: u64, workers: usize) -> WorkerResourceLimits {
    WorkerResourceLimits {
        max_ram_mb: ram_mb,
        max_cpu_percent: 100,
        execution_timeout_ms: timeout_ms,
        max_workers: workers,
    }
}

pub fn noop(ctx: &Ctx) -> JobSpec {
    ctx.spec(JobKind::Callable {
        module: "squant._runtime.builtins".into(),
        function: "noop".into(),
    })
}

/// Runs a job to completion: `(exit, wall_ms, outputs, logs)`.
pub async fn run(pool: &WorkerPool, spec: JobSpec) -> Outcome {
    let events = pool.submit(spec).await.unwrap().collect().await;
    Outcome::from(events)
}

#[derive(Debug)]
pub struct Outcome {
    pub exit: JobExit,
    pub wall_ms: u64,
    pub started: bool,
    pub outputs: Vec<(String, ShmBatchDescriptor)>,
    pub logs: Vec<String>,
}

impl From<Vec<JobEvent>> for Outcome {
    fn from(events: Vec<JobEvent>) -> Self {
        let mut out = Self {
            exit: JobExit::WorkerCrashed,
            wall_ms: 0,
            started: false,
            outputs: Vec::new(),
            logs: Vec::new(),
        };
        let mut finished = false;
        for event in events {
            match event {
                JobEvent::Started { .. } => out.started = true,
                JobEvent::Output { id, batch } => out.outputs.push((id, batch)),
                JobEvent::Log { line, .. } => out.logs.push(line),
                JobEvent::Finished { exit, wall_ms, .. } => {
                    out.exit = exit;
                    out.wall_ms = wall_ms;
                    finished = true;
                }
                JobEvent::Progress { .. } => {}
            }
        }
        assert!(finished, "job ended without a Finished event");
        out
    }
}

impl Outcome {
    pub fn assert_ok(&self) {
        assert_eq!(self.exit, JobExit::Ok, "logs: {:#?}", self.logs);
    }

    pub fn output(&self, id: &str) -> arrow_array::RecordBatch {
        let (_, desc) = self
            .outputs
            .iter()
            .find(|(name, _)| name == id)
            .unwrap_or_else(|| panic!("no output `{id}`; logs: {:#?}", self.logs));
        sentinel_squant::read_batch(desc).unwrap_or_else(|e| {
            let path = sentinel_squant::shm_bridge::region_path_for(desc).unwrap();
            panic!(
                "read_batch({}) failed: {e}; region {} (dir exists: {})",
                desc.region_id,
                path.display(),
                path.parent().is_some_and(std::path::Path::exists)
            )
        })
    }
}

pub fn p95(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    let idx = ((samples.len() as f64) * 0.95).ceil() as usize - 1;
    samples[idx.min(samples.len() - 1)]
}

/// Python helpers available to test jobs as `jobs.<function>` in a project.
pub const JOBS_PY: &str = r#"
import os, random, sys, time
import numpy as np
import pyarrow as pa
import squant as sq
from squant._runtime import job, host

def crash():
    # Not os.kill(os.getpid(), 9): on Windows that opens the own process by PID for
    # PROCESS_TERMINATE, which the sandbox's restrictive process DACL refuses (SPEC-0009 §4.1).
    os._exit(9)

def spin():
    while True:
        pass

def sleep(seconds=30.0):
    time.sleep(seconds)

def bomb(mb):
    blocks = []
    while True:
        blocks.append(bytearray(mb * 1024 * 1024))

def env_keys():
    keys = sorted(os.environ)
    job.context().emit("keys", pa.table({"key": keys, "value_len": [len(os.environ[k]) for k in keys]}))

def seeded():
    ctx = job.context()
    ctx.emit("draws", pa.table({"np": np.random.random(500), "py": [random.random() for _ in range(500)]}))

def beyond_ceiling():
    from datetime import timedelta
    ctx = job.context()
    sq.prices("BBG000BLNNH6", as_of_date=ctx.as_of_ceiling + timedelta(days=1), adjustment="raw")

def print_lines(n=3):
    for i in range(n):
        print(f"line {i}")
    print("token=supersecretvalue", file=sys.stderr)

def progress():
    ctx = job.context()
    ctx.progress(50, "half")
    ctx.emit("small", pa.table({"x": [1, 2, 3]}))
"#;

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

/// Everything `tracing` emitted in this test process at TRACE (log canary, §7 A2.1 TL-1).
pub static CAPTURED_LOGS: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

struct CaptureWriter;

impl std::io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut logs) = CAPTURED_LOGS.lock() {
            logs.extend_from_slice(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Installs the capturing TRACE subscriber (once per test binary).
pub fn capture_logs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
            .with_writer(|| CaptureWriter)
            .with_ansi(false)
            .try_init();
    });
}

fn base64(bytes: &[u8], alphabet: &[u8; 64]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(alphabet[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
    }
    out
}

/// Log canary: the captured output contains neither the test key (raw bytes, lowercase and
/// uppercase hex, standard and URL-safe base64) nor any of `bodies`.
pub fn assert_log_canary(bodies: &[&[u8]]) {
    let logs = CAPTURED_LOGS.lock().unwrap().clone();
    let hex: String = TEST_POLICY_KEY.iter().map(|b| format!("{b:02x}")).collect();
    let std64 = base64(
        TEST_POLICY_KEY,
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
    );
    let url64 = base64(
        TEST_POLICY_KEY,
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_",
    );
    let needles: Vec<Vec<u8>> = vec![
        TEST_POLICY_KEY.to_vec(),
        hex.clone().into_bytes(),
        hex.to_uppercase().into_bytes(),
        std64.into_bytes(),
        url64.into_bytes(),
    ];
    for needle in needles
        .iter()
        .map(Vec::as_slice)
        .chain(bodies.iter().copied())
    {
        assert!(
            !needle.is_empty() && !logs.windows(needle.len()).any(|w| w == needle),
            "log canary: a key encoding or a record body appeared in the tracing output"
        );
    }
    assert!(!logs.is_empty(), "the capturing subscriber saw nothing");
}
