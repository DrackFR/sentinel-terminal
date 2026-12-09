//! Job API (§4.6): job specification, events, exits and handles.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use tokio::sync::{mpsc, Notify};

use crate::egress::NetworkPolicy;
use crate::limits::WorkerResourceLimits;
use crate::pool::PoolInner;
use crate::shm_bridge::ShmBatchDescriptor;
use crate::uv_env::EnvFingerprint;
use crate::SQuantError;

/// Pool-unique job identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

/// What a job runs.
#[derive(Debug, Clone)]
pub enum JobKind {
    /// A Python script, relative to `project_root`, executed as `__main__`.
    Script {
        /// Relative path inside the project.
        entry: PathBuf,
    },
    /// `module.function(**args)`, importable from the env or the project.
    Callable {
        /// Dotted module path.
        module: String,
        /// Function name.
        function: String,
    },
    /// A declarative dot-widget (§4.11) discovered in the project's `widgets/` directory.
    DotWidget {
        /// `^[A-Z][A-Z0-9_]{1,15}$`.
        name: String,
    },
    /// Headless `.ipynb` execution in a pool worker (A2). Lands with the embedded notebook
    /// engine (milestone M2); in M1 `submit` returns [`SQuantError::Unsupported`].
    Notebook {
        /// Relative `.ipynb` path inside the project.
        notebook: PathBuf,
        /// Write the executed notebook to the job's scratch `artifacts/`.
        save_executed: bool,
    },
}

/// Dispatch class: strict priority across classes, FIFO within a class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JobPriority {
    /// User is waiting (dispatched first).
    Interactive,
    /// Scheduled refreshes.
    Scheduled,
    /// Background batch work.
    Batch,
}

/// Full description of one job.
#[derive(Debug, Clone)]
pub struct JobSpec {
    /// What to run.
    pub kind: JobKind,
    /// Working directory; MUST canonicalize inside the SQuant projects root.
    pub project_root: Option<PathBuf>,
    /// Environment to run in.
    pub env: EnvFingerprint,
    /// Control payload (JSON object/array/null), <= 64 KiB, never analytical rows.
    pub args_json: Vec<u8>,
    /// Shared-memory Arrow inputs (keep their `ShmBatch` guards alive until `Finished`).
    pub inputs: Vec<ShmBatchDescriptor>,
    /// Rule D3: no `sq.*` call may read knowledge after this instant.
    pub as_of_ceiling: jiff::Timestamp,
    /// Requested limits, clamped to the pool maxima (never above).
    pub limits: Option<WorkerResourceLimits>,
    /// Network egress policy (§4.8).
    pub network: NetworkPolicy,
    /// Host services this job may call (§4.7).
    pub host_services: BTreeSet<String>,
    /// Dispatch class.
    pub priority: JobPriority,
    /// Seeds `random` and `numpy.random` for reproducible runs.
    pub seed: Option<u64>,
    /// Lets the job start child processes (only the env's own interpreter, guarded; §4.8
    /// A2-r3 MF-3c). `false` (default): every process creation is denied.
    pub allow_subprocess: bool,
}

impl JobSpec {
    /// A spec with defaults: no project, empty args, no inputs, denied network, no host
    /// services, `Interactive`, unseeded, pool-maximum limits.
    #[must_use]
    pub fn new(kind: JobKind, env: EnvFingerprint, as_of_ceiling: jiff::Timestamp) -> Self {
        Self {
            kind,
            project_root: None,
            env,
            args_json: Vec::new(),
            inputs: Vec::new(),
            as_of_ceiling,
            limits: None,
            network: NetworkPolicy::Denied,
            host_services: BTreeSet::new(),
            priority: JobPriority::Interactive,
            seed: None,
            allow_subprocess: false,
        }
    }
}

/// Severity of a forwarded worker log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Debug.
    Debug,
    /// `print` / `sys.stdout`.
    Info,
    /// `sys.stderr`, warnings and native stderr.
    Warn,
    /// Tracebacks.
    Error,
}

impl LogLevel {
    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "debug" => Self::Debug,
            "info" => Self::Info,
            "error" => Self::Error,
            _ => Self::Warn,
        }
    }
}

/// Events of one job, in order; `Finished` is always last.
#[derive(Debug, Clone)]
pub enum JobEvent {
    /// The job reached a worker.
    Started {
        /// Worker process id.
        worker_pid: u32,
    },
    /// Progress report from `context().progress(pct, msg)`.
    Progress {
        /// 0..=100.
        pct: u8,
        /// Short message.
        message: String,
    },
    /// stdout/stderr line, secret-redacted, <= 4 KiB.
    Log {
        /// Severity.
        level: LogLevel,
        /// Line.
        line: String,
    },
    /// An Arrow output emitted through shared memory; decode with `shm_bridge::read_batch`.
    Output {
        /// Output id.
        id: String,
        /// Region descriptor.
        batch: ShmBatchDescriptor,
    },
    /// Terminal event.
    Finished {
        /// How the job ended.
        exit: JobExit,
        /// Wall time from dispatch to end.
        wall_ms: u64,
        /// Peak resident memory of the worker, in MB (0 when unknown).
        peak_rss_mb: u64,
    },
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobExit {
    /// Completed.
    Ok,
    /// User code raised (`kind` = exception type name) or the job violated a protocol rule.
    Error {
        /// Exception type or error class.
        kind: String,
        /// Redacted message.
        message: String,
    },
    /// Killed at its execution deadline.
    Timeout,
    /// Hit the memory ceiling; the worker is recycled.
    MemoryExceeded,
    /// Cancelled through [`JobHandle::cancel`].
    Cancelled,
    /// The worker process died unexpectedly; a replacement is spawned.
    WorkerCrashed,
}

/// Cancellation state shared between a handle and the scheduler.
#[derive(Debug, Default)]
pub(crate) struct JobControl {
    cancelled: AtomicBool,
    pub(crate) notify: Notify,
}

impl JobControl {
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Handle to a submitted job.
#[derive(Debug)]
pub struct JobHandle {
    pub(crate) id: JobId,
    pub(crate) events: mpsc::Receiver<JobEvent>,
    pub(crate) control: Arc<JobControl>,
    pub(crate) pool: Weak<PoolInner>,
}

impl JobHandle {
    /// Job id.
    #[must_use]
    pub fn id(&self) -> JobId {
        self.id
    }

    /// Next event; `None` after `Finished` has been received.
    pub async fn next_event(&mut self) -> Option<JobEvent> {
        self.events.recv().await
    }

    /// Cancels the job: a queued job never starts; a running job's worker is killed (and
    /// replaced). Both end with `Finished { exit: Cancelled }`. No-op once finished.
    pub async fn cancel(&self) -> Result<(), SQuantError> {
        self.control.cancel();
        if let Some(pool) = self.pool.upgrade() {
            pool.cancel_queued(self.id);
        }
        Ok(())
    }

    /// Drains events until `Finished`, returning every event (convenience for tests/tools).
    pub async fn collect(mut self) -> Vec<JobEvent> {
        let mut out = Vec::new();
        while let Some(event) = self.next_event().await {
            let done = matches!(event, JobEvent::Finished { .. });
            out.push(event);
            if done {
                break;
            }
        }
        out
    }
}
