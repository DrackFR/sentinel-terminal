//! Shared integration-test fixture: provisions the real `python/squant` environment ONCE per
//! test binary into `<CARGO_TARGET_TMPDIR>/squant-home` (idempotent across runs thanks to the
//! fingerprint marker). When `uv` is not installed every test prints `SKIPPED: …` and returns.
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

use sentinel_squant::uv_env::{find_uv, source_tree_squant_project};
use sentinel_squant::{
    EnvFingerprint, InstalledEnv, JobEvent, JobExit, JobKind, JobSpec, ProvisionRequest,
    PythonProject, RuntimeConfig, SQuantRuntime, ShmBatchDescriptor, UvProvisioner,
    UvProvisionerConfig, VenvProfile, WorkerPool, WorkerPoolConfig, WorkerResourceLimits,
};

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
            for (k, v) in PLANTED_SECRETS {
                // Edition 2021: set before any worker spawn, never read by the host.
                std::env::set_var(k, v);
            }
            if find_uv().is_err() {
                return None;
            }
            let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("squant-home");
            let thread_home = home.clone();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let provisioner = UvProvisioner::new(UvProvisionerConfig {
                        squant_home: thread_home.clone(),
                        squant_project: source_tree_squant_project(),
                        uv: None,
                    })
                    .unwrap();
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
        sentinel_squant::read_batch(desc).unwrap()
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
    os.kill(os.getpid(), 9)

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
