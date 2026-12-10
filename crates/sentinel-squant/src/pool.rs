//! Persistent warm worker pool: priority scheduling, timeouts, cancel, crash recycle, idle
//! shutdown and a host-wide worker cap.
//!
//! Workers are long-lived `python -m squant._runtime.worker` processes started through the
//! lean sandbox ([`crate::sandbox`]). A worker runs one job at a time; a worker that timed
//! out, was cancelled mid-job, hit the memory ceiling or broke the protocol is killed and its
//! slot is freed (crash recycle). A worker is reused only for the same project root; idle
//! workers are shut down after `idle_shutdown`.

use std::collections::BinaryHeap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, Notify};

use crate::channel::{read_frame, write_frame, HostMsg, WorkerMsg};
use crate::jobs::{
    BridgeReply, CallContext, CancelFlag, HostBridge, JobEvent, JobExit, JobHandle, JobId,
    JobOutput, JobPriority, JobSpec,
};
use crate::sandbox::{self, SandboxLimits, SandboxSpec, SandboxedChild};
use crate::SQuantError;

/// Workers alive across every pool of this process.
static HOST_WORKERS: AtomicUsize = AtomicUsize::new(0);
/// Host-wide ceiling (default 6).
static HOST_CAP: AtomicUsize = AtomicUsize::new(6);

/// Sets the host-wide worker ceiling shared by every pool (at least 1).
pub fn set_host_worker_cap(cap: usize) {
    HOST_CAP.store(cap.max(1), Ordering::SeqCst);
}

/// Workers currently alive across every pool.
#[must_use]
pub fn host_workers() -> usize {
    HOST_WORKERS.load(Ordering::SeqCst)
}

fn try_acquire_host_slot() -> bool {
    let cap = HOST_CAP.load(Ordering::SeqCst);
    HOST_WORKERS
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < cap).then_some(n + 1)
        })
        .is_ok()
}

fn release_host_slot() {
    let _ = HOST_WORKERS.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
}

/// Most log lines kept per job.
const MAX_LOG_LINES: u32 = 10_000;
/// Longest log line.
const MAX_LOG_LINE: usize = 4 * 1024;

/// Configuration of one pool.
#[derive(Debug, Clone)]
pub struct WorkerPoolConfig {
    /// Name (logs, scratch sub-dir).
    pub name: String,
    /// Interpreter of the provisioned env.
    pub python: PathBuf,
    /// Directories put first on the worker `PATH` (the env's `Scripts`/`bin`).
    pub path_prepend: Vec<PathBuf>,
    /// Most live workers of this pool.
    pub max_workers: usize,
    /// Per-worker ceilings.
    pub limits: SandboxLimits,
    /// Idle workers older than this are shut down.
    pub idle_shutdown: Duration,
    /// Default wall-clock limit of a job.
    pub default_timeout: Duration,
    /// How long a new worker may take to report `ready`.
    pub ready_timeout: Duration,
    /// Root of per-worker and per-project scratch dirs.
    pub scratch_root: PathBuf,
    /// Module run as the worker (`squant._runtime.worker`).
    pub worker_module: String,
    /// Extra worker variables (never secrets).
    pub extra_env: Vec<(String, String)>,
}

impl WorkerPoolConfig {
    /// Defaults: 2 workers, 2 GB / worker, 60 s idle shutdown, 120 s job timeout.
    #[must_use]
    pub fn new(name: &str, python: PathBuf, scratch_root: PathBuf) -> Self {
        let path_prepend = python.parent().map(Path::to_path_buf).into_iter().collect();
        Self {
            name: name.to_owned(),
            python,
            path_prepend,
            max_workers: 2,
            limits: SandboxLimits::default(),
            idle_shutdown: Duration::from_secs(60),
            default_timeout: Duration::from_secs(120),
            ready_timeout: Duration::from_secs(60),
            scratch_root,
            worker_module: "squant._runtime.worker".into(),
            extra_env: Vec::new(),
        }
    }
}

struct PendingJob {
    id: JobId,
    spec: JobSpec,
    as_of: jiff::Timestamp,
    events: mpsc::Sender<JobEvent>,
    cancel: Arc<CancelFlag>,
}

struct Queued {
    priority: JobPriority,
    seq: u64,
    job: PendingJob,
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.seq == other.seq
    }
}
impl Eq for Queued {}
impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Queued {
    /// Max-heap order: the most urgent class first, then the oldest submission.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .priority
            .cmp(&self.priority)
            .then(other.seq.cmp(&self.seq))
    }
}

#[derive(Default)]
struct PoolState {
    queue: BinaryHeap<Queued>,
    idle: Vec<Worker>,
    /// Live workers (idle + busy + starting).
    live: usize,
    seq: u64,
}

struct PoolInner {
    cfg: WorkerPoolConfig,
    bridge: Arc<dyn HostBridge>,
    state: Mutex<PoolState>,
    wake: Notify,
    next_job: AtomicU64,
    next_worker: AtomicU64,
    closed: AtomicBool,
}

impl PoolInner {
    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn release_slot(&self) {
        let mut st = self.lock();
        st.live = st.live.saturating_sub(1);
        drop(st);
        release_host_slot();
        self.wake.notify_one();
    }
}

/// A persistent pool of sandboxed Python workers. Cheap to clone.
#[derive(Clone)]
pub struct WorkerPool {
    inner: Arc<PoolInner>,
}

impl std::fmt::Debug for WorkerPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerPool")
            .field("name", &self.inner.cfg.name)
            .finish_non_exhaustive()
    }
}

/// Snapshot of a pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolStats {
    /// Live workers.
    pub live: usize,
    /// Idle workers.
    pub idle: usize,
    /// Queued jobs.
    pub queued: usize,
}

impl WorkerPool {
    /// Builds a pool and starts its dispatcher (needs a Tokio runtime). Dedicated pools (e.g.
    /// document extraction with `max_workers = 1`) are built the same way with their own
    /// ceilings; all pools share the host-wide cap.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`] for a zero `max_workers` or a relative interpreter path.
    pub fn new(cfg: WorkerPoolConfig, bridge: Arc<dyn HostBridge>) -> Result<Self, SQuantError> {
        if cfg.max_workers == 0 {
            return Err(SQuantError::Invalid("max_workers must be >= 1".into()));
        }
        if !cfg.python.is_absolute() {
            return Err(SQuantError::Invalid(
                "the interpreter path must be absolute".into(),
            ));
        }
        let inner = Arc::new(PoolInner {
            cfg,
            bridge,
            state: Mutex::new(PoolState::default()),
            wake: Notify::new(),
            next_job: AtomicU64::new(1),
            next_worker: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        });
        tokio::spawn(dispatcher(Arc::clone(&inner)));
        Ok(Self { inner })
    }

    /// Pool name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.inner.cfg.name
    }

    /// Queues a job. The knowledge ceiling is `min(spec.as_of, now)`.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Closed`] after [`WorkerPool::shutdown`].
    pub fn submit(&self, spec: JobSpec) -> Result<JobHandle, SQuantError> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err(SQuantError::Closed);
        }
        let now = jiff::Timestamp::now();
        let as_of = spec.as_of.map_or(now, |t| t.min(now));
        let id = JobId(self.inner.next_job.fetch_add(1, Ordering::SeqCst));
        let (tx, rx) = mpsc::channel(1024);
        let cancel = Arc::new(CancelFlag::default());
        let job = PendingJob {
            id,
            spec,
            as_of,
            events: tx,
            cancel: Arc::clone(&cancel),
        };
        {
            let mut st = self.inner.lock();
            st.seq += 1;
            let seq = st.seq;
            st.queue.push(Queued {
                priority: job.spec.priority,
                seq,
                job,
            });
        }
        self.inner.wake.notify_one();
        Ok(JobHandle {
            id,
            events: rx,
            cancel,
        })
    }

    /// Starts one worker ahead of demand (warm pool) when no worker is idle and a slot is
    /// free; a no-op otherwise. Start-up errors are logged and the slot released.
    pub fn prestart(&self) {
        let inner = Arc::clone(&self.inner);
        {
            let mut st = inner.lock();
            if inner.closed.load(Ordering::SeqCst)
                || !st.idle.is_empty()
                || st.live >= inner.cfg.max_workers
                || !try_acquire_host_slot()
            {
                return;
            }
            st.live += 1;
        }
        tokio::spawn(async move {
            match Worker::spawn(&inner).await {
                Ok(worker) => {
                    inner.lock().idle.push(worker);
                    inner.wake.notify_one();
                }
                Err(e) => {
                    tracing::warn!(pool = %inner.cfg.name, error = %e, "prestart failed");
                    inner.release_slot();
                }
            }
        });
    }

    /// Current counts.
    #[must_use]
    pub fn stats(&self) -> PoolStats {
        let st = self.inner.lock();
        PoolStats {
            live: st.live,
            idle: st.idle.len(),
            queued: st.queue.len(),
        }
    }

    /// Stops accepting jobs, cancels queued ones and kills idle workers (busy workers are
    /// killed when their job ends).
    pub fn shutdown(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        let (queued, idle) = {
            let mut st = self.inner.lock();
            let queued: Vec<Queued> = st.queue.drain().collect();
            let idle: Vec<Worker> = st.idle.drain(..).collect();
            st.live = st.live.saturating_sub(idle.len());
            (queued, idle)
        };
        for _ in &idle {
            release_host_slot();
        }
        drop(idle);
        for q in queued {
            let _ = q.job.events.try_send(JobEvent::Finished {
                exit: JobExit::Cancelled,
                wall_ms: 0,
            });
        }
        self.inner.wake.notify_one();
    }
}

impl Drop for PoolInner {
    fn drop(&mut self) {
        let st = self
            .state
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for _ in st.idle.drain(..) {
            release_host_slot();
        }
    }
}

async fn dispatcher(inner: Arc<PoolInner>) {
    let weak = Arc::downgrade(&inner);
    drop(inner);
    loop {
        let Some(inner) = weak.upgrade() else { return };
        if inner.closed.load(Ordering::SeqCst) && inner.lock().live == 0 {
            return;
        }
        loop {
            let next = {
                let mut st = inner.lock();
                // A job cancelled while queued never starts.
                while st.queue.peek().is_some_and(|q| q.job.cancel.is_set()) {
                    if let Some(q) = st.queue.pop() {
                        let _ = q.job.events.try_send(JobEvent::Finished {
                            exit: JobExit::Cancelled,
                            wall_ms: 0,
                        });
                    }
                }
                if st.queue.is_empty() {
                    None
                } else if let Some(idx) = pick_idle(&st.idle, st.queue.peek()) {
                    let worker = st.idle.swap_remove(idx);
                    st.queue.pop().map(|q| (q.job, Some(worker)))
                } else if st.live < inner.cfg.max_workers && try_acquire_host_slot() {
                    st.live += 1;
                    st.queue.pop().map(|q| (q.job, None))
                } else if !st.idle.is_empty() {
                    // At the ceiling with only other-project workers idle: recycle one.
                    let worker = st.idle.swap_remove(0);
                    st.queue.pop().map(|q| (q.job, Some(worker)))
                } else {
                    None
                }
            };
            let Some((job, worker)) = next else { break };
            tokio::spawn(run_job(Arc::clone(&inner), job, worker));
        }
        reap_idle(&inner);
        // Holding the pool for at most one tick delays its teardown by at most a second.
        tokio::select! {
            () = inner.wake.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        drop(inner);
    }
}

fn pick_idle(idle: &[Worker], next: Option<&Queued>) -> Option<usize> {
    let project = next.and_then(|q| q.job.spec.project_root.as_deref());
    idle.iter()
        .position(|w| w.project.as_deref() == project)
        .or_else(|| idle.iter().position(|w| w.project.is_none()))
}

fn reap_idle(inner: &PoolInner) {
    let limit = inner.cfg.idle_shutdown;
    let expired: Vec<Worker> = {
        let mut st = inner.lock();
        let (keep, expired): (Vec<Worker>, Vec<Worker>) = st
            .idle
            .drain(..)
            .partition(|w| w.last_used.elapsed() < limit);
        st.idle = keep;
        st.live = st.live.saturating_sub(expired.len());
        expired
    };
    for _ in &expired {
        release_host_slot();
    }
    if !expired.is_empty() {
        tracing::debug!(pool = %inner.cfg.name, n = expired.len(), "idle workers shut down");
    }
}

async fn run_job(inner: Arc<PoolInner>, job: PendingJob, worker: Option<Worker>) {
    let project = job.spec.project_root.clone();
    // Recycle a worker that last ran another project (module state must not leak).
    let worker = worker.filter(|w| w.project.is_none() || w.project == project);
    let mut worker = match worker {
        Some(w) => w,
        None => match Worker::spawn(&inner).await {
            Ok(w) => w,
            Err(e) => {
                inner.release_slot();
                let _ = job
                    .events
                    .send(JobEvent::Finished {
                        exit: JobExit::WorkerCrashed {
                            detail: e.to_string(),
                        },
                        wall_ms: 0,
                    })
                    .await;
                return;
            }
        },
    };
    let _ = job
        .events
        .send(JobEvent::Started {
            worker_pid: worker.pid,
        })
        .await;
    let started = Instant::now();
    let (exit, reusable) = if job.cancel.is_set() {
        (JobExit::Cancelled, true)
    } else {
        worker.run(&inner, &job).await
    };
    let wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if reusable && !inner.closed.load(Ordering::SeqCst) {
        worker.project = project;
        worker.last_used = Instant::now();
        inner.lock().idle.push(worker);
        inner.wake.notify_one();
    } else {
        worker.proc.kill();
        drop(worker);
        inner.release_slot();
    }
    let _ = job.events.send(JobEvent::Finished { exit, wall_ms }).await;
}

type Frame = Result<(WorkerMsg, Vec<u8>), SQuantError>;

struct Worker {
    proc: SandboxedChild,
    stdin: ChildStdin,
    frames: mpsc::Receiver<Frame>,
    stderr: Option<mpsc::Receiver<String>>,
    pid: u32,
    project: Option<PathBuf>,
    last_used: Instant,
    scratch: PathBuf,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        self.proc.kill();
    }
}

impl Worker {
    async fn spawn(inner: &PoolInner) -> Result<Self, SQuantError> {
        let cfg = &inner.cfg;
        let n = inner.next_worker.fetch_add(1, Ordering::SeqCst);
        let scratch = cfg
            .scratch_root
            .join(format!("{}-w{}-{}", cfg.name, std::process::id(), n));
        let spec = SandboxSpec {
            program: cfg.python.clone(),
            args: ["-I", "-X", "utf8", "-u", "-m", &cfg.worker_module]
                .into_iter()
                .map(OsString::from)
                .collect(),
            cwd: scratch.clone(),
            scratch_dir: scratch.clone(),
            path_prepend: cfg.path_prepend.clone(),
            env: cfg.extra_env.clone(),
            limits: cfg.limits,
            network: false,
        };
        let spawn_spec = spec.clone();
        let mut proc = tokio::task::spawn_blocking(move || sandbox::spawn(&spawn_spec))
            .await
            .map_err(|e| SQuantError::Spawn(e.to_string()))??;
        let (Some(stdin), Some(stdout), Some(stderr)) = (
            proc.child.stdin.take(),
            proc.child.stdout.take(),
            proc.child.stderr.take(),
        ) else {
            proc.kill();
            return Err(SQuantError::Spawn("worker stdio not piped".into()));
        };
        let (ftx, frames) = mpsc::channel::<Frame>(64);
        let reader = tokio::spawn(async move {
            let mut stdout = tokio::io::BufReader::with_capacity(1 << 20, stdout);
            loop {
                match read_frame(&mut stdout).await {
                    Ok(Some(frame)) => {
                        if ftx.send(Ok(frame)).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(e) => {
                        let _ = ftx.send(Err(e)).await;
                        return;
                    }
                }
            }
        });
        let (etx, erx) = mpsc::channel::<String>(1024);
        let err_reader = tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                // Drop lines rather than buffer without bound when nobody reads them.
                let _ = etx.try_send(line);
            }
        });
        let mut worker = Self {
            pid: proc.pid().unwrap_or(0),
            proc,
            stdin,
            frames,
            stderr: Some(erx),
            project: None,
            last_used: Instant::now(),
            scratch,
            tasks: vec![reader, err_reader],
        };
        let deadline = tokio::time::Instant::now() + cfg.ready_timeout;
        let mut early = Vec::new();
        loop {
            tokio::select! {
                frame = worker.frames.recv() => match frame {
                    Some(Ok((WorkerMsg::Ready { pid, python }, _))) => {
                        tracing::debug!(pool = %cfg.name, pid, python = %python, "worker ready");
                        worker.pid = pid;
                        return Ok(worker);
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e),
                    None => {
                        // Collect what the interpreter said before dying (import errors).
                        if let Some(rx) = worker.stderr.as_mut() {
                            while let Ok(line) = rx.try_recv() {
                                early.push(line);
                            }
                        }
                        let tail: Vec<String> = early.iter().rev().take(6).rev().cloned().collect();
                        return Err(SQuantError::Spawn(format!(
                            "worker exited before ready: {}",
                            tail.join(" | ")
                        )));
                    }
                },
                line = recv_opt(&mut worker.stderr) => {
                    match line {
                        Some(l) => early.push(l),
                        None => worker.stderr = None,
                    }
                }
                () = tokio::time::sleep_until(deadline) => {
                    return Err(SQuantError::Spawn("worker did not become ready in time".into()));
                }
            }
        }
    }

    async fn send(&mut self, msg: &HostMsg<'_>, blob: &[u8]) -> Result<(), SQuantError> {
        write_frame(&mut self.stdin, msg, blob).await
    }

    /// Runs one job; returns its exit and whether the worker may be reused.
    async fn run(&mut self, inner: &PoolInner, job: &PendingJob) -> (JobExit, bool) {
        let project_dir = self.scratch_for(inner, job.spec.project_root.as_deref());
        if let Err(e) = tokio::fs::create_dir_all(&project_dir).await {
            return (
                JobExit::WorkerCrashed {
                    detail: format!("scratch dir: {e}"),
                },
                true,
            );
        }
        let msg = HostMsg::Job {
            job_id: job.id.0,
            kind: &job.spec.kind,
            args: &job.spec.args,
            as_of: job.as_of.to_string(),
            project_root: job
                .spec
                .project_root
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            scratch_dir: project_dir.to_string_lossy().into_owned(),
            network: job.spec.network,
            seed: job.spec.seed,
        };
        if let Err(e) = self.send(&msg, &[]).await {
            return (
                JobExit::WorkerCrashed {
                    detail: e.to_string(),
                },
                false,
            );
        }
        let timeout = job.spec.timeout.unwrap_or(inner.cfg.default_timeout);
        let deadline = tokio::time::Instant::now() + timeout;
        let mut log_lines = 0u32;
        loop {
            tokio::select! {
                biased;
                () = job.cancel.wait() => return (JobExit::Cancelled, false),
                () = tokio::time::sleep_until(deadline) => return (JobExit::Timeout, false),
                line = recv_opt(&mut self.stderr) => match line {
                    Some(line) => emit_log(job, &mut log_lines, "stderr", line).await,
                    None => self.stderr = None,
                },
                frame = self.frames.recv() => {
                    let (msg, blob) = match frame {
                        None => return (JobExit::WorkerCrashed { detail: "worker exited".into() }, false),
                        Some(Err(e)) => return (JobExit::WorkerCrashed { detail: e.to_string() }, false),
                        Some(Ok(f)) => f,
                    };
                    match msg {
                        WorkerMsg::Log { job_id, stream, line } if job_id == job.id.0 => {
                            emit_log(job, &mut log_lines, &stream, line).await;
                        }
                        WorkerMsg::Progress { job_id, pct, mut message } if job_id == job.id.0 => {
                            truncate(&mut message, 256);
                            let pct = if pct.is_finite() { pct.clamp(0.0, 100.0) } else { 0.0 };
                            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                            let pct = pct.round() as u8;
                            let _ = job.events.send(JobEvent::Progress { pct, message }).await;
                        }
                        WorkerMsg::Output { job_id, id, kind, title, meta, rows } if job_id == job.id.0 => {
                            let arrow = (!blob.is_empty()).then_some(blob);
                            let out = JobOutput { id, kind, title, meta, rows, arrow };
                            let _ = job.events.send(JobEvent::Output(out)).await;
                        }
                        WorkerMsg::Call { job_id, call_id, method, params } if job_id == job.id.0 => {
                            let ctx = CallContext { job_id: job.id, as_of_ceiling: job.as_of };
                            let fut = inner.bridge.call(ctx, method, params);
                            let answer = tokio::select! {
                                biased;
                                () = job.cancel.wait() => return (JobExit::Cancelled, false),
                                () = tokio::time::sleep_until(deadline) => return (JobExit::Timeout, false),
                                a = fut => a,
                            };
                            let sent = match answer {
                                Ok(BridgeReply { mut meta, arrow }) => {
                                    if !meta.is_object() {
                                        meta = Value::Object(serde_json::Map::new());
                                    }
                                    if let Some(obj) = meta.as_object_mut() {
                                        obj.insert("arrow".into(), Value::Bool(arrow.is_some()));
                                    }
                                    let reply = HostMsg::Reply { call_id, ok: true, error: None, meta };
                                    self.send(&reply, arrow.as_deref().unwrap_or_default()).await
                                }
                                Err(message) => {
                                    let reply = HostMsg::Reply {
                                        call_id,
                                        ok: false,
                                        error: Some(message),
                                        meta: Value::Null,
                                    };
                                    self.send(&reply, &[]).await
                                }
                            };
                            if let Err(e) = sent {
                                return (JobExit::WorkerCrashed { detail: e.to_string() }, false);
                            }
                        }
                        WorkerMsg::Done { job_id, status, error_kind, message, traceback, result }
                            if job_id == job.id.0 =>
                        {
                            return match status.as_str() {
                                "ok" => (JobExit::Ok { result }, true),
                                _ if error_kind.as_deref() == Some("MemoryError") => {
                                    (JobExit::MemoryExceeded, false)
                                }
                                _ => (
                                    JobExit::Error {
                                        kind: error_kind.unwrap_or_else(|| "Error".into()),
                                        message: message.unwrap_or_default(),
                                        traceback,
                                    },
                                    true,
                                ),
                            };
                        }
                        // Stale frames of an earlier job, or a repeated `ready`.
                        _ => {}
                    }
                }
            }
        }
    }

    fn scratch_for(&self, inner: &PoolInner, project: Option<&Path>) -> PathBuf {
        let key = project.map_or_else(
            || "_session".to_owned(),
            |p| {
                use sha2::Digest;
                let digest = sha2::Sha256::digest(p.to_string_lossy().as_bytes());
                digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
            },
        );
        let _ = &self.scratch;
        inner.cfg.scratch_root.join("projects").join(key)
    }
}

async fn recv_opt(rx: &mut Option<mpsc::Receiver<String>>) -> Option<String> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

fn truncate(s: &mut String, max: usize) {
    if s.len() > max {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
}

async fn emit_log(job: &PendingJob, count: &mut u32, stream: &str, mut line: String) {
    *count += 1;
    if *count > MAX_LOG_LINES + 1 {
        return;
    }
    if *count == MAX_LOG_LINES + 1 {
        line = "log limit reached".into();
    }
    truncate(&mut line, MAX_LOG_LINE);
    let _ = job
        .events
        .send(JobEvent::Log {
            stream: stream.to_owned(),
            line,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queued(priority: JobPriority, seq: u64) -> Queued {
        let (tx, _rx) = mpsc::channel(1);
        Queued {
            priority,
            seq,
            job: PendingJob {
                id: JobId(seq),
                spec: JobSpec::new(crate::JobKind::Script {
                    code: String::new(),
                    filename: None,
                }),
                as_of: jiff::Timestamp::UNIX_EPOCH,
                events: tx,
                cancel: Arc::new(CancelFlag::default()),
            },
        }
    }

    #[test]
    fn interactive_jobs_go_first_then_fifo() {
        let mut heap = BinaryHeap::new();
        heap.push(queued(JobPriority::Batch, 1));
        heap.push(queued(JobPriority::Interactive, 3));
        heap.push(queued(JobPriority::Scheduled, 2));
        heap.push(queued(JobPriority::Interactive, 4));
        let order: Vec<u64> = std::iter::from_fn(|| heap.pop().map(|q| q.seq)).collect();
        assert_eq!(order, vec![3, 4, 2, 1]);
    }

    #[test]
    fn the_host_cap_is_shared() {
        set_host_worker_cap(1);
        let before = host_workers();
        if before == 0 {
            assert!(try_acquire_host_slot());
            assert!(!try_acquire_host_slot());
            release_host_slot();
        }
        set_host_worker_cap(6);
    }
}
