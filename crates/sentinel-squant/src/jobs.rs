//! Job model: what a job runs, its events and how it ended, plus the host bridge that answers
//! a worker's data requests.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, Notify};

/// Job identifier, unique per pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(pub u64);

/// What a job runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JobKind {
    /// Python source text run as `__main__` (the `filename` only labels tracebacks).
    Script {
        /// Source.
        code: String,
        /// Label shown in tracebacks.
        #[serde(default)]
        filename: Option<String>,
    },
    /// A `.py` file (absolute, or relative to the project root) run as `__main__`.
    File {
        /// Path.
        path: PathBuf,
    },
    /// `module.function(**args)`; the return value is emitted as output `result` (a table
    /// when it is a DataFrame/Arrow table, text otherwise).
    Callable {
        /// Importable module (from the env or the project root).
        module: String,
        /// Function name.
        function: String,
    },
    /// A dot-widget script: its `run(params)` is called with validated parameters.
    Widget {
        /// Widget file.
        path: PathBuf,
        /// Validated parameters (defaults applied).
        params: Value,
    },
}

/// Dispatch class; FIFO within a class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPriority {
    /// A user is waiting (panel run).
    Interactive,
    /// Scheduled refresh.
    Scheduled,
    /// Background batch.
    Batch,
}

/// One job submission.
#[derive(Debug, Clone)]
pub struct JobSpec {
    /// What to run.
    pub kind: JobKind,
    /// Keyword arguments (control JSON, never rows).
    pub args: Value,
    /// Working directory and import root; `None` = the job's scratch dir.
    pub project_root: Option<PathBuf>,
    /// Knowledge ceiling (Rule D3); clamped to the submit instant, never later.
    pub as_of: Option<jiff::Timestamp>,
    /// Dispatch class.
    pub priority: JobPriority,
    /// Wall-clock limit; `None` = the pool default.
    pub timeout: Option<Duration>,
    /// Outbound network for this job (off by default).
    pub network: bool,
    /// Seeds `random` / `numpy.random`.
    pub seed: Option<u64>,
}

impl JobSpec {
    /// An interactive job with defaults.
    #[must_use]
    pub fn new(kind: JobKind) -> Self {
        Self {
            kind,
            args: Value::Object(serde_json::Map::new()),
            project_root: None,
            as_of: None,
            priority: JobPriority::Interactive,
            timeout: None,
            network: false,
            seed: None,
        }
    }
}

/// One output of a job.
#[derive(Debug, Clone)]
pub struct JobOutput {
    /// Output id (unique per job; a repeated id replaces the earlier one).
    pub id: String,
    /// `table`, `chart` or `text`.
    pub kind: String,
    /// Title.
    pub title: Option<String>,
    /// Control metadata (chart spec, text body, column hints).
    pub meta: Value,
    /// Row count of the Arrow table, when there is one.
    pub rows: Option<u64>,
    /// Arrow IPC stream bytes (tables and chart data).
    pub arrow: Option<Vec<u8>>,
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq)]
pub enum JobExit {
    /// Finished; `result` is the control JSON the job returned (may be null).
    Ok {
        /// Result.
        result: Value,
    },
    /// User code raised.
    Error {
        /// Exception class.
        kind: String,
        /// Message.
        message: String,
        /// Formatted traceback (user frames).
        traceback: Option<String>,
    },
    /// The memory ceiling was hit.
    MemoryExceeded,
    /// The wall-clock limit was hit (the worker was killed and recycled).
    Timeout,
    /// Cancelled by the user (the worker was killed and recycled when running).
    Cancelled,
    /// The worker died or broke the protocol.
    WorkerCrashed {
        /// Short reason.
        detail: String,
    },
}

impl JobExit {
    /// Stable short label (`ok`, `error`, `memory`, `timeout`, `cancelled`, `crashed`).
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Ok { .. } => "ok",
            Self::Error { .. } => "error",
            Self::MemoryExceeded => "memory",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::WorkerCrashed { .. } => "crashed",
        }
    }
}

/// Event stream of one job.
#[derive(Debug, Clone)]
pub enum JobEvent {
    /// Dispatched to a worker.
    Started {
        /// Worker PID.
        worker_pid: u32,
    },
    /// A captured stdout/stderr line (≤ 4 KiB).
    Log {
        /// `stdout` or `stderr`.
        stream: String,
        /// Line.
        line: String,
    },
    /// Progress report.
    Progress {
        /// 0..=100.
        pct: u8,
        /// Message (≤ 256 bytes).
        message: String,
    },
    /// An output (table / chart / text).
    Output(JobOutput),
    /// Terminal event.
    Finished {
        /// Exit.
        exit: JobExit,
        /// Wall time in ms (queue time excluded).
        wall_ms: u64,
    },
}

/// Cancellation flag shared between a [`JobHandle`] and the pool.
#[derive(Debug, Default)]
pub(crate) struct CancelFlag {
    set: AtomicBool,
    notify: Notify,
}

impl CancelFlag {
    pub(crate) fn cancel(&self) {
        self.set.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
    pub(crate) fn is_set(&self) -> bool {
        self.set.load(Ordering::SeqCst)
    }
    pub(crate) async fn wait(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_set() {
                return;
            }
            notified.await;
        }
    }
}

/// Cancels one job; cheap to clone and keep after the handle is consumed.
#[derive(Debug, Clone)]
pub struct JobCanceller(pub(crate) Arc<CancelFlag>);

impl JobCanceller {
    /// Requests cancellation: a queued job never starts, a running job's worker is killed.
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

/// A submitted job.
#[derive(Debug)]
pub struct JobHandle {
    pub(crate) id: JobId,
    pub(crate) events: mpsc::Receiver<JobEvent>,
    pub(crate) cancel: Arc<CancelFlag>,
}

impl JobHandle {
    /// Job id.
    #[must_use]
    pub fn id(&self) -> JobId {
        self.id
    }

    /// Next event; `None` after `Finished`.
    pub async fn next_event(&mut self) -> Option<JobEvent> {
        self.events.recv().await
    }

    /// Requests cancellation.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// A detached canceller.
    #[must_use]
    pub fn canceller(&self) -> JobCanceller {
        JobCanceller(Arc::clone(&self.cancel))
    }

    /// Drains the events until `Finished`, collecting outputs and logs.
    pub async fn wait(mut self) -> JobSummary {
        let mut summary = JobSummary {
            exit: JobExit::WorkerCrashed {
                detail: "no terminal event".into(),
            },
            wall_ms: 0,
            outputs: Vec::new(),
            logs: Vec::new(),
        };
        while let Some(event) = self.next_event().await {
            match event {
                JobEvent::Output(o) => summary.outputs.push(o),
                JobEvent::Log { line, .. } => summary.logs.push(line),
                JobEvent::Finished { exit, wall_ms } => {
                    summary.exit = exit;
                    summary.wall_ms = wall_ms;
                }
                JobEvent::Started { .. } | JobEvent::Progress { .. } => {}
            }
        }
        summary
    }
}

/// What [`JobHandle::wait`] collects.
#[derive(Debug, Clone)]
pub struct JobSummary {
    /// Exit.
    pub exit: JobExit,
    /// Wall ms.
    pub wall_ms: u64,
    /// Outputs in emission order.
    pub outputs: Vec<JobOutput>,
    /// Log lines.
    pub logs: Vec<String>,
}

/// Context of one worker data request.
#[derive(Debug, Clone)]
pub struct CallContext {
    /// Requesting job.
    pub job_id: JobId,
    /// The job's knowledge ceiling: the bridge MUST NOT return anything known after it.
    pub as_of_ceiling: jiff::Timestamp,
}

/// Answer of the host bridge.
#[derive(Debug, Clone, Default)]
pub struct BridgeReply {
    /// Control JSON (`arrow: true` is set by the pool when `arrow` is present).
    pub meta: Value,
    /// Arrow IPC stream bytes.
    pub arrow: Option<Vec<u8>>,
}

/// Boxed future of a bridge call.
pub type BridgeFuture = Pin<Box<dyn Future<Output = Result<BridgeReply, String>> + Send>>;

/// Answers worker data requests (`sq.data.*`). Implemented by the composition host over its
/// own data paths; Python never reaches a vendor.
pub trait HostBridge: Send + Sync + 'static {
    /// One request. `method` is e.g. `data.ohlcv`, `data.dataset`; `params` is control JSON.
    /// Errors are short user-facing messages (raised in Python as `squant.HostError`).
    fn call(&self, ctx: CallContext, method: String, params: Value) -> BridgeFuture;
}

/// A bridge that refuses every request (pools without data access).
#[derive(Debug, Default)]
pub struct NoBridge;

impl HostBridge for NoBridge {
    fn call(&self, _ctx: CallContext, method: String, _params: Value) -> BridgeFuture {
        Box::pin(async move { Err(format!("`{method}` is not available in this pool")) })
    }
}
