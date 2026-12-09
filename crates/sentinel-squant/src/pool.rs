//! Persistent worker pool and job scheduler (§4.1, §4.6, §4.7).
//!
//! * Warm workers are reused only by jobs with the same [`WorkerKey`] (environment, network
//!   policy, memory/CPU ceilings and project root); otherwise an idle worker is evicted.
//! * Dispatch is strict priority (`Interactive` < `Scheduled` < `Batch`), FIFO within a class.
//! * A Tokio watchdog kills a job's worker at its deadline (`Timeout`); cancellation, crashes
//!   and memory exhaustion also kill/recycle the worker and a clean replacement is spawned in
//!   the background, so the pool stays healthy.
//! * No `std` lock is ever held across `.await`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sentinel_core::AnalyticalBatch;
use tokio::sync::{mpsc, OwnedSemaphorePermit};

use crate::dot_widgets::validate_widget_name;
use crate::egress::HookProfile;
use crate::host_services::{CapabilityNonce, HostCallContext, HostService, ServiceRegistry};
use crate::jobs::{
    JobControl, JobEvent, JobExit, JobHandle, JobId, JobKind, JobPriority, JobSpec, LogLevel,
};
use crate::json_guard::{self, MAX_ARGS_BYTES, MAX_HOST_PAYLOAD_BYTES};
use crate::limits::WorkerResourceLimits;
use crate::protocol::{HostMsg, KindMsg, WorkerMsg};
use crate::redact::redact_line;
use crate::runtime::{SQuantRuntime, SandboxRoots};
/// The single sandboxed-spawn primitive (§4.1), shared with the M2 kernel broker.
pub(crate) use crate::sandbox::spawn_sandboxed;
use crate::sandbox::{resolve_inside, SandboxSpawn};
use crate::scratch::project_id_for;
use crate::shm_bridge::{self, region_path, ShmBatch, ShmBatchDescriptor};
use crate::uv_env::{EnvFingerprint, InstalledEnv};
use crate::worker::WORKER_MODULE;
use crate::worker::{Worker, WorkerKey};
use crate::SQuantError;

/// Maximum `Output` events per job; more end the job with `JobExit::Error { kind:
/// "OutputLimit" }` (§4.2 A2-r3 MF-3d).
pub const MAX_OUTPUTS: usize = 256;
/// Maximum `Log` events forwarded per job; then one `log limit reached` line, the rest dropped
/// (§4.6 A2-r3 MF-3f).
pub const MAX_LOG_EVENTS: usize = 10_000;
/// Capacity of a job's event channel. When it is full the pool stops reading that worker
/// (back-pressure) instead of buffering (§4.6 A2-r3 MF-3f).
pub const EVENT_CHANNEL_CAPACITY: usize = 1_024;
/// Minimum spacing of forwarded `Progress` events (≤ 10/s, latest wins).
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Longest forwarded `Progress` message, in bytes.
pub const MAX_PROGRESS_MESSAGE_BYTES: usize = 256;
/// Interval of the idle reaper / cross-pool dispatch retry.
const MAX_REAPER_TICK: Duration = Duration::from_millis(500);
/// Age after which orphaned shared-memory regions are swept.
const SHM_SWEEP_AGE: Duration = Duration::from_secs(3_600);

/// Configuration of one pool (SPEC-0013 R2: consumer crates may run dedicated pools).
#[derive(Debug, Clone)]
pub struct WorkerPoolConfig {
    /// Pool name (telemetry).
    pub name: String,
    /// Per-job limits are clamped to these; `max_workers` bounds live workers.
    pub maxima: WorkerResourceLimits,
    /// Idle workers are shut down after this long.
    pub idle_shutdown: Duration,
    /// Environment pre-warmed by [`WorkerPool::warm_up`].
    pub env: EnvFingerprint,
    /// Roots the sandbox path lists are computed from (A2-r2); must match the runtime's.
    pub roots: SandboxRoots,
}

/// Handle to a worker pool (cheap to clone).
#[derive(Debug, Clone)]
pub struct WorkerPool {
    inner: Arc<PoolInner>,
}

#[derive(Debug)]
pub(crate) struct PoolInner {
    name: String,
    maxima: WorkerResourceLimits,
    idle_shutdown: Duration,
    default_env: EnvFingerprint,
    runtime: Arc<SQuantRuntime>,
    services: ServiceRegistry,
    state: Mutex<PoolState>,
    next_job: AtomicU64,
    /// Clock for the MF-5 ceiling clamp (`jiff::Timestamp::now` outside tests).
    clock: fn() -> jiff::Timestamp,
}

#[derive(Debug, Default)]
struct PoolState {
    queue: BTreeMap<(JobPriority, u64), Pending>,
    idle: Vec<Worker>,
    live: usize,
    closed: bool,
    reaper: bool,
}

#[derive(Debug)]
struct Pending {
    job: PreparedJob,
    events: mpsc::Sender<JobEvent>,
    control: Arc<JobControl>,
}

#[derive(Debug)]
enum PreparedKind {
    Script(String),
    Callable(String, String),
    DotWidget(String),
}

#[derive(Debug)]
struct PreparedJob {
    id: JobId,
    kind: PreparedKind,
    project_root: Option<String>,
    project_id: Option<String>,
    args: Vec<u8>,
    inputs: Vec<ShmBatchDescriptor>,
    as_of_ceiling: jiff::Timestamp,
    limits: WorkerResourceLimits,
    host_services: BTreeSet<String>,
    seed: Option<u64>,
    nonce: CapabilityNonce,
    key: WorkerKey,
    sandbox: SandboxSpawn,
}

struct Outcome {
    exit: JobExit,
    peak_rss_mb: u64,
    reusable: bool,
}

enum Dispatch {
    Reuse(Box<Worker>),
    Spawn(Option<OwnedSemaphorePermit>),
}

fn valid_dotted(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

impl WorkerPool {
    /// Creates a pool on the process-wide runtime (see `SQuantRuntime::install_global`).
    pub fn new(config: WorkerPoolConfig) -> Result<Self, SQuantError> {
        Self::with_runtime(config, SQuantRuntime::global()?)
    }

    /// Creates a pool on an explicit runtime.
    pub fn with_runtime(
        config: WorkerPoolConfig,
        runtime: Arc<SQuantRuntime>,
    ) -> Result<Self, SQuantError> {
        Self::with_clock(config, runtime, jiff::Timestamp::now)
    }

    /// [`Self::with_runtime`] with an injected clock for the `submit` ceiling clamp (tests).
    #[doc(hidden)]
    pub fn with_clock(
        config: WorkerPoolConfig,
        runtime: Arc<SQuantRuntime>,
        clock: fn() -> jiff::Timestamp,
    ) -> Result<Self, SQuantError> {
        config.maxima.validate()?;
        // Re-parented sandbox descendants come back to the host (§4.1 A2-r3, MF-3e).
        #[cfg(target_os = "linux")]
        crate::sys::unix::become_subreaper();
        let roots = config.roots.validated()?;
        if roots != runtime.sandbox_roots().validated()? {
            return Err(SQuantError::InvalidJobSpec(
                "pool roots differ from the runtime's squant_home / projects_root".into(),
            ));
        }
        if config.idle_shutdown.is_zero() {
            return Err(SQuantError::InvalidJobSpec(
                "idle_shutdown must be positive".into(),
            ));
        }
        shm_bridge::sweep(SHM_SWEEP_AGE);
        Ok(Self {
            inner: Arc::new(PoolInner {
                name: config.name,
                maxima: config.maxima,
                idle_shutdown: config.idle_shutdown,
                default_env: config.env,
                runtime,
                services: ServiceRegistry::default(),
                state: Mutex::new(PoolState::default()),
                next_job: AtomicU64::new(1),
                clock,
            }),
        })
    }

    /// Pool name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// Pool maxima.
    #[must_use]
    pub fn maxima(&self) -> &WorkerResourceLimits {
        &self.inner.maxima
    }

    /// Registers a host service; duplicate names fail with
    /// [`SQuantError::HostServiceAlreadyRegistered`].
    pub fn register_host_service(&self, service: Arc<dyn HostService>) -> Result<(), SQuantError> {
        self.inner.services.register(service)
    }

    /// Validates and queues a job.
    pub async fn submit(&self, spec: JobSpec) -> Result<JobHandle, SQuantError> {
        let id = JobId(self.inner.next_job.fetch_add(1, Ordering::Relaxed));
        // MF-5: no ceiling may lie after the submit instant, whatever the caller passed.
        let mut spec = spec;
        spec.as_of_ceiling = clamp_ceiling(spec.as_of_ceiling, (self.inner.clock)());
        let runtime = Arc::clone(&self.inner.runtime);
        let maxima = self.inner.maxima.clone();
        let priority = spec.priority;
        let job = tokio::task::spawn_blocking(move || prepare(&runtime, &maxima, id, spec))
            .await
            .map_err(|e| SQuantError::InvalidJobSpec(format!("job preparation panicked: {e}")))??;
        let (events, rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
        let control = Arc::new(JobControl::default());
        {
            let mut state = self.inner.lock();
            if state.closed {
                return Err(SQuantError::PoolClosed);
            }
            state.queue.insert(
                (priority, id.0),
                Pending {
                    job,
                    events,
                    control: Arc::clone(&control),
                },
            );
        }
        self.inner.ensure_reaper();
        PoolInner::try_dispatch(&self.inner);
        Ok(JobHandle {
            id,
            events: rx,
            control,
            pool: Arc::downgrade(&self.inner),
        })
    }

    /// Pre-spawns up to `count` idle workers for the pool's default environment (no project,
    /// denied network, pool-maximum limits). Returns the number spawned.
    pub async fn warm_up(&self, count: usize) -> Result<usize, SQuantError> {
        let runtime = Arc::clone(&self.inner.runtime);
        let maxima = self.inner.maxima.clone();
        let env = self.inner.default_env;
        let probe = JobSpec::new(
            JobKind::Callable {
                module: "squant._runtime.builtins".into(),
                function: "noop".into(),
            },
            env,
            jiff::Timestamp::UNIX_EPOCH,
        );
        let job = tokio::task::spawn_blocking(move || prepare(&runtime, &maxima, JobId(0), probe))
            .await
            .map_err(|e| SQuantError::Spawn(format!("warm-up panicked: {e}")))??;
        self.inner.ensure_reaper();
        let mut spawned = 0;
        for _ in 0..count {
            let permit = {
                let mut state = self.inner.lock();
                if state.closed || state.live >= self.inner.maxima.max_workers {
                    break;
                }
                let Ok(permit) = Arc::clone(&self.inner.runtime.worker_slots).try_acquire_owned()
                else {
                    break;
                };
                state.live += 1;
                permit
            };
            match Worker::spawn(&job.sandbox, job.key.clone(), Some(permit)).await {
                Ok(worker) => {
                    spawned += 1;
                    PoolInner::release(&self.inner, Some(worker));
                }
                Err(e) => {
                    PoolInner::release(&self.inner, None);
                    return Err(e);
                }
            }
        }
        Ok(spawned)
    }

    /// Round-trips a ping through an idle warm worker (warm control latency).
    pub async fn ping(&self) -> Result<Duration, SQuantError> {
        let worker = self.inner.lock().idle.pop();
        let Some(mut worker) = worker else {
            return Err(SQuantError::InvalidJobSpec("no idle worker to ping".into()));
        };
        let result = worker.ping().await;
        PoolInner::release(&self.inner, Some(worker));
        result
    }

    /// Live worker processes (idle, busy and starting).
    #[must_use]
    pub fn live_workers(&self) -> usize {
        self.inner.lock().live
    }

    /// Idle warm workers.
    #[must_use]
    pub fn idle_workers(&self) -> usize {
        self.inner.lock().idle.len()
    }

    /// PIDs of idle workers (diagnostics and crash-recovery tests).
    #[must_use]
    pub fn idle_worker_pids(&self) -> Vec<u32> {
        self.inner.lock().idle.iter().map(|w| w.pid).collect()
    }

    /// Closes the pool: queued jobs finish `Cancelled`, idle workers are killed, running jobs
    /// complete and their workers are then shut down.
    pub async fn shutdown(&self) {
        let (queued, idle) = {
            let mut state = self.inner.lock();
            state.closed = true;
            let queued: Vec<Pending> = std::mem::take(&mut state.queue).into_values().collect();
            let idle = std::mem::take(&mut state.idle);
            state.live -= idle.len();
            (queued, idle)
        };
        for pending in queued {
            // A queued job has emitted nothing yet, so its channel has room.
            let _ = pending.events.try_send(JobEvent::Finished {
                exit: JobExit::Cancelled,
                wall_ms: 0,
                peak_rss_mb: 0,
            });
        }
        for worker in idle {
            worker.kill().await;
        }
        self.inner.runtime.slot_freed.notify_waiters();
    }
}

/// `min(ceiling, now)` (§4.6 A2-r3 MF-5).
pub(crate) fn clamp_ceiling(ceiling: jiff::Timestamp, now: jiff::Timestamp) -> jiff::Timestamp {
    ceiling.min(now)
}

/// Sends the terminal event; waits for room (the worker is already released) and gives up only
/// when the consumer dropped its handle.
async fn finish(events: &mpsc::Sender<JobEvent>, exit: JobExit, wall_ms: u64, peak_rss_mb: u64) {
    let _ = events
        .send(JobEvent::Finished {
            exit,
            wall_ms,
            peak_rss_mb,
        })
        .await;
}

/// Sends one event with back-pressure: waits for channel room but still honours the job's
/// cancellation and deadline. A dropped consumer is not an error (events are discarded).
async fn emit(
    events: &mpsc::Sender<JobEvent>,
    event: JobEvent,
    control: &JobControl,
    deadline: tokio::time::Instant,
) -> Result<(), JobExit> {
    loop {
        tokio::select! {
            biased;
            () = control.notify.notified() => {
                if control.is_cancelled() {
                    return Err(JobExit::Cancelled);
                }
            }
            () = tokio::time::sleep_until(deadline) => return Err(JobExit::Timeout),
            permit = events.reserve() => {
                if let Ok(permit) = permit {
                    permit.send(event);
                }
                return Ok(());
            }
        }
    }
}

/// Truncates `s` to at most `max` bytes on a character boundary.
fn truncate_utf8(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

fn prepare(
    runtime: &SQuantRuntime,
    maxima: &WorkerResourceLimits,
    id: JobId,
    spec: JobSpec,
) -> Result<PreparedJob, SQuantError> {
    // §4.8.1: without the policy key nothing runs (fail closed).
    crate::integrity::require_tags()?;
    let project_root = spec
        .project_root
        .as_deref()
        .map(|root| runtime.resolve_project_root(root))
        .transpose()?;
    let kind = match &spec.kind {
        JobKind::Notebook { .. } => {
            return Err(SQuantError::Unsupported(
                "notebook jobs land with the embedded notebook engine (milestone M2)".into(),
            ))
        }
        JobKind::Script { entry } => {
            let root = project_root.as_deref().ok_or_else(|| {
                SQuantError::InvalidJobSpec("script jobs require a project_root".into())
            })?;
            let path = resolve_inside(root, entry)?;
            PreparedKind::Script(path.to_string_lossy().into_owned())
        }
        JobKind::Callable { module, function } => {
            if !valid_dotted(module) || !valid_dotted(function) || function.contains('.') {
                return Err(SQuantError::InvalidJobSpec(
                    "callable module/function must be Python identifiers".into(),
                ));
            }
            PreparedKind::Callable(module.clone(), function.clone())
        }
        JobKind::DotWidget { name } => {
            validate_widget_name(name)?;
            if project_root.is_none() {
                return Err(SQuantError::InvalidJobSpec(
                    "dot-widget jobs require a project_root".into(),
                ));
            }
            PreparedKind::DotWidget(name.clone())
        }
    };
    json_guard::check_control_payload(&spec.args_json, MAX_ARGS_BYTES, true)?;
    for input in &spec.inputs {
        region_path(&input.region_id)?;
    }
    spec.network.validate()?;
    for service in &spec.host_services {
        if !crate::host_services::valid_service_name(service) {
            return Err(SQuantError::InvalidIdentifier(service.clone()));
        }
    }
    let config = runtime.config();
    let env = InstalledEnv::find(&config.squant_home, &spec.env)?;
    let limits = spec.limits.as_ref().unwrap_or(maxima).clamp_to(maxima);
    let project_id = project_root.as_deref().map(project_id_for);
    let scratch = runtime.scratch();
    scratch.check_quota(project_id.as_deref())?;
    let scratch_dir = scratch.project_dir(project_id.as_deref())?;
    let key = WorkerKey {
        env: spec.env,
        network: spec.network.clone(),
        max_ram_mb: limits.max_ram_mb,
        max_cpu_percent: limits.max_cpu_percent,
        project_root: project_root.clone(),
        allow_subprocess: spec.allow_subprocess,
    };
    let roots = job_roots(runtime, &env, project_root.as_deref(), &scratch_dir)?;
    let sandbox = SandboxSpawn {
        module: WORKER_MODULE.to_owned(),
        args: Vec::new(),
        env,
        limits: limits.clone(),
        network: spec.network,
        hook_profile: HookProfile::Worker,
        allow_subprocess: spec.allow_subprocess,
        squant_home: config.squant_home.clone(),
        protected_roots: roots.protected,
        writable_roots: roots.writable,
        readable_files: Vec::new(),
        read_denied_roots: roots.read_denied,
        read_allowed_roots: roots.read_allowed,
        list_denied_dirs: roots.list_denied,
        extra_env: Vec::new(),
        scratch_dir,
        scratch_quota_bytes: scratch.quota_bytes(),
        project_root: project_root.clone(),
        project_id: project_id.clone(),
        readonly_duckdb: config.readonly_duckdb.clone(),
        parquet_root: config.parquet_root.clone(),
        authorized_tokens: Vec::new(),
    };
    Ok(PreparedJob {
        id,
        kind,
        project_root: project_root.map(|p: PathBuf| p.to_string_lossy().into_owned()),
        project_id,
        args: spec.args_json,
        inputs: spec.inputs,
        as_of_ceiling: spec.as_of_ceiling,
        limits,
        host_services: spec.host_services,
        seed: spec.seed,
        nonce: CapabilityNonce::generate()?,
        key,
        sandbox,
    })
}

/// Path lists of one job's sandbox (SPEC-0009 §4.8, A2-r2 table "per process kind").
struct JobRoots {
    protected: Vec<PathBuf>,
    writable: Vec<PathBuf>,
    read_denied: Vec<PathBuf>,
    read_allowed: Vec<PathBuf>,
    list_denied: Vec<PathBuf>,
}

/// * write-protected: `<squant_home>`, `projects_root`, the scratch root, the Parquet root, the
///   production DuckDB file and its sidecars, the shared-memory root and the interpreter's
///   installation (review finding B2);
/// * writable: the job's scratch dir and, for a project job, its project dir (the private shm
///   scope is added per spawn);
/// * read-denied: `<squant_home>/{state,keys,jupyter,scheduler,run}`,
///   `<squant_home>/registry/index.toml`, `projects_root` (except the own project), the scratch
///   root (except the own scratch dir) and the shared-memory root (except the host region dir,
///   readable by exact name but not listable, and the own scope).
fn job_roots(
    runtime: &SQuantRuntime,
    env: &InstalledEnv,
    project_root: Option<&std::path::Path>,
    scratch_dir: &std::path::Path,
) -> Result<JobRoots, SQuantError> {
    let config = runtime.config();
    let home = config.squant_home.clone();
    let shm_root = shm_bridge::shm_dir()?.to_path_buf();
    let host_regions = shm_bridge::host_region_dir()?;
    let mut protected = vec![
        home.clone(),
        runtime.projects_root().to_path_buf(),
        config.scratch_root.clone(),
        shm_root.clone(),
    ];
    if let Some(root) = &config.parquet_root {
        protected.push(root.clone());
    }
    if let Some(db) = &config.readonly_duckdb {
        protected.push(db.clone());
        for suffix in [".wal", ".tmp", "-wal", "-shm", "-journal"] {
            let mut sidecar = db.clone().into_os_string();
            sidecar.push(suffix);
            protected.push(PathBuf::from(sidecar));
        }
    }
    if let Some(base) = env.base_home() {
        protected.push(base);
    }
    let mut writable = vec![scratch_dir.to_path_buf()];
    let mut read_allowed = vec![scratch_dir.to_path_buf(), host_regions.clone()];
    if let Some(project) = project_root {
        writable.push(project.to_path_buf());
        read_allowed.push(project.to_path_buf());
    }
    let mut read_denied: Vec<PathBuf> = ["state", "keys", "jupyter", "scheduler", "run"]
        .iter()
        .map(|d| home.join(d))
        .collect();
    read_denied.push(home.join("registry").join("index.toml"));
    read_denied.push(runtime.projects_root().to_path_buf());
    read_denied.push(config.scratch_root.clone());
    read_denied.push(shm_root);
    Ok(JobRoots {
        protected,
        writable,
        read_denied,
        read_allowed,
        list_denied: vec![host_regions],
    })
}

impl PoolInner {
    fn lock(&self) -> MutexGuard<'_, PoolState> {
        // A panic while holding the lock cannot leave the state logically inconsistent
        // beyond a lost worker slot; keep serving.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn cancel_queued(&self, id: JobId) {
        let pending = {
            let mut state = self.lock();
            let key = state
                .queue
                .iter()
                .find(|(_, p)| p.job.id == id)
                .map(|(k, _)| *k);
            key.and_then(|k| state.queue.remove(&k))
        };
        if let Some(pending) = pending {
            // A queued job has emitted nothing yet, so its channel has room.
            let _ = pending.events.try_send(JobEvent::Finished {
                exit: JobExit::Cancelled,
                wall_ms: 0,
                peak_rss_mb: 0,
            });
        }
    }

    fn ensure_reaper(self: &Arc<Self>) {
        {
            let mut state = self.lock();
            if state.reaper {
                return;
            }
            state.reaper = true;
        }
        let weak = Arc::downgrade(self);
        let runtime = Arc::clone(&self.runtime);
        let tick = (self.idle_shutdown / 4).clamp(Duration::from_millis(10), MAX_REAPER_TICK);
        tokio::spawn(async move {
            let mut last_sweep = Instant::now();
            loop {
                tokio::select! {
                    () = tokio::time::sleep(tick) => {}
                    () = runtime.slot_freed.notified() => {}
                }
                let Some(inner) = weak.upgrade() else { break };
                let expired: Vec<Worker> = {
                    let mut state = inner.lock();
                    if state.closed {
                        break;
                    }
                    let (keep, expired): (Vec<Worker>, Vec<Worker>) =
                        std::mem::take(&mut state.idle)
                            .into_iter()
                            .partition(|w| w.last_used.elapsed() < inner.idle_shutdown);
                    state.idle = keep;
                    state.live -= expired.len();
                    expired
                };
                if !expired.is_empty() {
                    tracing::debug!(pool = %inner.name, count = expired.len(), "idle SQuant workers shut down");
                    for worker in expired {
                        worker.kill().await;
                    }
                    inner.runtime.slot_freed.notify_waiters();
                }
                if last_sweep.elapsed() > Duration::from_secs(60) {
                    // Directory I/O stays off the async workers (Rule S2).
                    let _ = tokio::task::spawn_blocking(|| {
                        shm_bridge::sweep(SHM_SWEEP_AGE);
                        #[cfg(target_os = "linux")]
                        crate::sys::unix::reap_orphans();
                    })
                    .await;
                    last_sweep = Instant::now();
                }
                PoolInner::try_dispatch(&inner);
            }
        });
    }

    /// Dispatches as many queued jobs as capacity allows (strict priority, head of line).
    fn try_dispatch(this: &Arc<Self>) {
        loop {
            let (pending, dispatch, evicted) = {
                let mut state = this.lock();
                if state.closed {
                    return;
                }
                let Some(entry) = state.queue.first_entry() else {
                    return;
                };
                let key = entry.get().job.key.clone();
                if let Some(pos) = state.idle.iter().position(|w| w.key == key) {
                    let worker = state.idle.swap_remove(pos);
                    let pending = state.queue.pop_first().map(|(_, p)| p);
                    (pending, Dispatch::Reuse(Box::new(worker)), None)
                } else if state.live < this.maxima.max_workers {
                    if let Ok(permit) = Arc::clone(&this.runtime.worker_slots).try_acquire_owned() {
                        state.live += 1;
                        let pending = state.queue.pop_first().map(|(_, p)| p);
                        (pending, Dispatch::Spawn(Some(permit)), None)
                    } else if !state.idle.is_empty() {
                        // Host-wide cap reached: recycle our least recently used idle worker.
                        let lru = lru_index(&state.idle);
                        let mut old = state.idle.swap_remove(lru);
                        let permit = old.permit.take();
                        let pending = state.queue.pop_first().map(|(_, p)| p);
                        (pending, Dispatch::Spawn(permit), Some(old))
                    } else {
                        return;
                    }
                } else if !state.idle.is_empty() {
                    let lru = lru_index(&state.idle);
                    let mut old = state.idle.swap_remove(lru);
                    let permit = old.permit.take();
                    let pending = state.queue.pop_first().map(|(_, p)| p);
                    (pending, Dispatch::Spawn(permit), Some(old))
                } else {
                    return;
                }
            };
            let Some(pending) = pending else { return };
            let inner = Arc::clone(this);
            tokio::spawn(async move {
                if let Some(old) = evicted {
                    old.kill().await;
                }
                run_dispatched(inner, pending, dispatch).await;
            });
        }
    }

    /// Returns a worker to the idle list (or accounts for a dead one) and dispatches.
    fn release(this: &Arc<Self>, worker: Option<Worker>) {
        let dropped = {
            let mut state = this.lock();
            match worker {
                Some(mut w) if !state.closed => {
                    w.last_used = Instant::now();
                    state.idle.push(w);
                    None
                }
                other => {
                    state.live = state.live.saturating_sub(1);
                    other
                }
            }
        };
        if let Some(worker) = dropped {
            drop(worker);
        }
        this.runtime.slot_freed.notify_waiters();
        Self::try_dispatch(this);
    }

    /// Spawns a clean replacement for a killed worker (keeps its slot and permit).
    fn replace(
        this: &Arc<Self>,
        sandbox: SandboxSpawn,
        key: WorkerKey,
        permit: Option<OwnedSemaphorePermit>,
    ) {
        if this.lock().closed {
            drop(permit);
            Self::release(this, None);
            return;
        }
        let inner = Arc::clone(this);
        tokio::spawn(async move {
            match Worker::spawn(&sandbox, key, permit).await {
                Ok(worker) => Self::release(&inner, Some(worker)),
                Err(e) => {
                    tracing::warn!(pool = %inner.name, error = %e, "replacement SQuant worker failed to start");
                    Self::release(&inner, None);
                }
            }
        });
    }
}

fn lru_index(idle: &[Worker]) -> usize {
    idle.iter()
        .enumerate()
        .min_by_key(|(_, w)| w.last_used)
        .map_or(0, |(i, _)| i)
}

async fn run_dispatched(inner: Arc<PoolInner>, pending: Pending, dispatch: Dispatch) {
    let Pending {
        job,
        events,
        control,
    } = pending;
    let dispatched = Instant::now();
    let worker = match dispatch {
        Dispatch::Reuse(mut worker) => {
            if worker.is_alive() {
                Ok(*worker)
            } else {
                tracing::warn!(pool = %inner.name, pid = worker.pid, "idle SQuant worker died; respawning");
                let permit = worker.permit.take();
                drop(worker);
                Worker::spawn(&job.sandbox, job.key.clone(), permit).await
            }
        }
        Dispatch::Spawn(permit) => Worker::spawn(&job.sandbox, job.key.clone(), permit).await,
    };
    let mut worker = match worker {
        Ok(worker) => worker,
        Err(e) => {
            let kind = match &e {
                SQuantError::PolicyTampered { .. } => "PolicyTampered",
                SQuantError::PolicyKeyUnavailable => "PolicyKeyUnavailable",
                _ => "WorkerSpawnFailed",
            };
            finish(
                &events,
                JobExit::Error {
                    kind: kind.into(),
                    message: redact_line(&e.to_string(), &[]),
                },
                elapsed_ms(dispatched),
                0,
            )
            .await;
            PoolInner::release(&inner, None);
            return;
        }
    };
    if control.is_cancelled() {
        PoolInner::release(&inner, Some(worker));
        finish(&events, JobExit::Cancelled, elapsed_ms(dispatched), 0).await;
        return;
    }
    let _ = events.try_send(JobEvent::Started {
        worker_pid: worker.pid,
    });
    // The execution deadline and wall time start when the job reaches a ready worker (a cold
    // spawn is not charged to the job's timeout).
    let started = Instant::now();
    let outcome = execute(&inner, &mut worker, &job, &events, &control, started).await;
    let wall_ms = elapsed_ms(started);
    if outcome.reusable {
        PoolInner::release(&inner, Some(worker));
    } else {
        let permit = worker.permit.take();
        worker.kill().await;
        PoolInner::replace(&inner, job.sandbox.clone(), job.key.clone(), permit);
    }
    finish(&events, outcome.exit, wall_ms, outcome.peak_rss_mb).await;
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Runs one job on `worker` until it finishes, times out, is cancelled or crashes.
async fn execute(
    inner: &Arc<PoolInner>,
    worker: &mut Worker,
    job: &PreparedJob,
    events: &mpsc::Sender<JobEvent>,
    control: &Arc<JobControl>,
    dispatched: Instant,
) -> Outcome {
    let killed = |exit: JobExit, peak_rss_mb: u64| Outcome {
        exit,
        peak_rss_mb,
        reusable: false,
    };
    let deadline = tokio::time::Instant::from_std(
        dispatched + Duration::from_millis(job.limits.execution_timeout_ms),
    );
    let kind = match &job.kind {
        PreparedKind::Script(entry) => KindMsg::Script { entry },
        PreparedKind::Callable(module, function) => KindMsg::Callable { module, function },
        PreparedKind::DotWidget(name) => KindMsg::DotWidget { name },
    };
    let msg = HostMsg::Job {
        job_id: job.id.0,
        nonce: job.nonce.expose(),
        kind,
        project_root: job.project_root.as_deref(),
        inputs: &job.inputs,
        as_of_ceiling: job.as_of_ceiling.to_string(),
        as_of_ceiling_ns: job.as_of_ceiling.as_nanosecond().to_string(),
        seed: job.seed,
        host_services: job.host_services.iter().map(String::as_str).collect(),
    };
    if worker.send(&msg, &job.args).await.is_err() {
        return killed(JobExit::WorkerCrashed, 0);
    }
    let secrets = [job.nonce.expose()];
    let mut reply_guards: Vec<ShmBatch> = Vec::new();
    let mut logs = 0usize;
    let mut output_events = 0usize;
    let scope_prefix = format!("{}.", worker.shm_scope());
    let max_region_bytes = shm_bridge::max_region_bytes(job.limits.max_ram_mb);
    let mut peak_rss_mb = 0u64;
    let mut stderr_open = true;
    let mut rss_tick = tokio::time::interval(PROGRESS_INTERVAL);
    let ram_limit_mb = job.limits.max_ram_mb;
    // Progress coalescing: at most one forwarded event per PROGRESS_INTERVAL, latest wins.
    let mut last_progress: Option<Instant> = None;
    let mut pending_progress: Option<JobEvent> = None;
    // `Some(event)` = forward it (with back-pressure); `None` = dropped by the log limit.
    let mut log_event = |level: LogLevel, line: &str| -> Option<JobEvent> {
        logs += 1;
        if logs <= MAX_LOG_EVENTS {
            Some(JobEvent::Log {
                level,
                line: redact_line(line, &secrets),
            })
        } else if logs == MAX_LOG_EVENTS + 1 {
            Some(JobEvent::Log {
                level: LogLevel::Warn,
                line: "log limit reached".into(),
            })
        } else {
            None
        }
    };
    macro_rules! send {
        ($event:expr) => {
            if let Err(exit) = emit(events, $event, control, deadline).await {
                return killed(exit, peak_rss_mb);
            }
        };
    }
    loop {
        tokio::select! {
            biased;
            () = control.notify.notified() => {
                if control.is_cancelled() {
                    return killed(JobExit::Cancelled, peak_rss_mb);
                }
            }
            () = tokio::time::sleep_until(deadline) => return killed(JobExit::Timeout, peak_rss_mb),
            frame = worker.frames.recv() => match frame {
                None => {
                    // Drain what the dying process printed.
                    while let Ok(line) = worker.stderr.try_recv() {
                        if let Some(event) = log_event(LogLevel::Error, &line) {
                            send!(event);
                        }
                    }
                    tracing::warn!(pool = %inner.name, job = job.id.0, code = ?worker.exit_code(), "SQuant worker crashed");
                    return killed(JobExit::WorkerCrashed, peak_rss_mb);
                }
                Some(Err(e)) => {
                    let kind = match e {
                        SQuantError::JsonAnalyticalPayloadForbidden { .. } => "JsonAnalyticalPayloadForbidden",
                        _ => "ProtocolViolation",
                    };
                    return killed(JobExit::Error { kind: kind.into(), message: e.to_string() }, peak_rss_mb);
                }
                Some(Ok((msg, blob))) => match msg {
                    WorkerMsg::Progress { job_id, pct, message } if job_id == job.id.0 => {
                        let event = JobEvent::Progress {
                            pct: pct.min(100),
                            message: truncate_utf8(redact_line(&message, &secrets), MAX_PROGRESS_MESSAGE_BYTES),
                        };
                        if last_progress.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) {
                            last_progress = Some(Instant::now());
                            pending_progress = None;
                            send!(event);
                        } else {
                            pending_progress = Some(event);
                        }
                    }
                    WorkerMsg::Log { job_id, level, line } if job_id == job.id.0 => {
                        if let Some(event) = log_event(LogLevel::parse(&level), &line) {
                            send!(event);
                        }
                    }
                    WorkerMsg::Output { job_id, id, batch } if job_id == job.id.0 => {
                        output_events += 1;
                        if output_events > MAX_OUTPUTS {
                            return killed(JobExit::Error {
                                kind: "OutputLimit".into(),
                                message: format!("job published more than {MAX_OUTPUTS} outputs"),
                            }, peak_rss_mb);
                        }
                        // A worker may only publish regions of its own private scope (B4).
                        if region_path(&batch.region_id).is_err()
                            || !batch.region_id.starts_with(&scope_prefix)
                        {
                            return killed(JobExit::Error {
                                kind: "ProtocolViolation".into(),
                                message: "output region outside the worker's scope".into(),
                            }, peak_rss_mb);
                        }
                        if batch.byte_len == 0 || batch.byte_len > max_region_bytes {
                            return killed(JobExit::Error {
                                kind: "OutputLimit".into(),
                                message: format!("output region larger than {max_region_bytes} bytes"),
                            }, peak_rss_mb);
                        }
                        if let Some(event) = pending_progress.take() {
                            last_progress = Some(Instant::now());
                            send!(event);
                        }
                        send!(JobEvent::Output { id, batch });
                    }
                    WorkerMsg::HostCall { job_id, call_id, nonce, service, method, inputs } => {
                        if inputs.iter().any(|d| !d.region_id.starts_with(&scope_prefix) || d.byte_len > max_region_bytes) {
                            return killed(JobExit::Error {
                                kind: "ProtocolViolation".into(),
                                message: "host-call input outside the worker's scope".into(),
                            }, peak_rss_mb);
                        }
                        let mut call = std::pin::pin!(host_call(
                            inner, job, job_id, &nonce, &service, &method, blob, inputs, &mut reply_guards,
                        ));
                        let reply = loop {
                            tokio::select! {
                                biased;
                                () = control.notify.notified() => {
                                    if control.is_cancelled() {
                                        return killed(JobExit::Cancelled, peak_rss_mb);
                                    }
                                }
                                () = tokio::time::sleep_until(deadline) => return killed(JobExit::Timeout, peak_rss_mb),
                                reply = &mut call => break reply,
                            }
                        };
                        let msg = HostMsg::HostReply {
                            call_id,
                            ok: reply.error_kind.is_none(),
                            error_kind: reply.error_kind,
                            message: reply.message,
                            outputs: reply.outputs,
                        };
                        if worker.send(&msg, &reply.payload).await.is_err() {
                            return killed(JobExit::WorkerCrashed, peak_rss_mb);
                        }
                    }
                    WorkerMsg::Done { job_id, status, error_kind, message, peak_rss_mb: peak, threads_leaked } if job_id == job.id.0 => {
                        while let Ok(line) = worker.stderr.try_recv() {
                            if let Some(event) = log_event(LogLevel::Warn, &line) {
                                send!(event);
                            }
                        }
                        if let Some(event) = pending_progress.take() {
                            send!(event);
                        }
                        let peak_rss_mb = peak.max(peak_rss_mb);
                        // Only a clean job hands its worker on: an errored job may have left
                        // corrupted module state, and threads it started would keep running
                        // inside the next job (review nit).
                        return match status.as_str() {
                            "ok" => Outcome { exit: JobExit::Ok, peak_rss_mb, reusable: !threads_leaked },
                            "memory" => killed(JobExit::MemoryExceeded, peak_rss_mb),
                            _ => Outcome {
                                exit: JobExit::Error {
                                    kind: error_kind.unwrap_or_else(|| "Error".into()),
                                    message: redact_line(&message.unwrap_or_default(), &secrets),
                                },
                                peak_rss_mb,
                                reusable: false,
                            },
                        };
                    }
                    _ => {}
                }
            },
            line = worker.stderr.recv(), if stderr_open => match line {
                Some(line) => {
                    if let Some(event) = log_event(LogLevel::Warn, &line) {
                        send!(event);
                    }
                }
                None => stderr_open = false,
            },
            _ = rss_tick.tick() => {
                if pending_progress.is_some() && last_progress.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) {
                    last_progress = Some(Instant::now());
                    if let Some(event) = pending_progress.take() {
                        send!(event);
                    }
                }
                if let Some(rss) = worker.rss_mb() {
                    peak_rss_mb = peak_rss_mb.max(rss);
                    if rss > ram_limit_mb {
                        return killed(JobExit::MemoryExceeded, peak_rss_mb);
                    }
                }
            }
        }
    }
}

/// Owned reply to one host call.
struct Reply {
    error_kind: Option<&'static str>,
    message: Option<String>,
    outputs: Vec<ShmBatchDescriptor>,
    payload: Vec<u8>,
}

impl Reply {
    fn error(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            error_kind: Some(kind),
            message: Some(message.into()),
            outputs: Vec::new(),
            payload: Vec::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn host_call(
    inner: &Arc<PoolInner>,
    job: &PreparedJob,
    job_id: u64,
    nonce: &str,
    service: &str,
    method: &str,
    payload: Vec<u8>,
    inputs: Vec<ShmBatchDescriptor>,
    reply_guards: &mut Vec<ShmBatch>,
) -> Reply {
    if job_id != job.id.0 || !job.nonce.matches(nonce) {
        tracing::warn!(
            pool = %inner.name,
            job = job.id.0,
            service = %service,
            nonce = "[REDACTED]",
            "host call rejected: invalid capability nonce"
        );
        return Reply::error("capability", SQuantError::InvalidCapability.to_string());
    }
    if !job.host_services.contains(service) {
        return Reply::error(
            "denied",
            SQuantError::HostServiceDenied(service.to_owned()).to_string(),
        );
    }
    if let Err(e) = json_guard::check_control_payload(&payload, MAX_HOST_PAYLOAD_BYTES, false) {
        return Reply::error("payload", e.to_string());
    }
    let Some(handler) = inner.services.get(service) else {
        return Reply::error(
            "not_found",
            SQuantError::HostServiceNotFound(service.to_owned()).to_string(),
        );
    };
    let decoded = tokio::task::spawn_blocking(move || {
        inputs
            .iter()
            .map(|d| shm_bridge::read_batch(d).map(AnalyticalBatch::new))
            .collect::<Result<Vec<_>, _>>()
    })
    .await;
    let batches = match decoded {
        Ok(Ok(batches)) => batches,
        Ok(Err(e)) => return Reply::error("payload", e.to_string()),
        Err(e) => return Reply::error("failed", e.to_string()),
    };
    let ctx = HostCallContext {
        job_id: job.id,
        project_id: job.project_id.clone(),
        as_of_ceiling: job.as_of_ceiling,
    };
    let reply = match handler.call(ctx, method, payload, batches).await {
        Ok(reply) => reply,
        Err(e) => return Reply::error("failed", redact_line(&e.to_string(), &[])),
    };
    if let Err(e) = json_guard::check_control_payload(&reply.payload, MAX_HOST_PAYLOAD_BYTES, false)
    {
        return Reply::error("payload", e.to_string());
    }
    let outputs = reply.outputs;
    let written = tokio::task::spawn_blocking(move || {
        outputs
            .iter()
            .map(|b| shm_bridge::write_batch(b.record_batch()))
            .collect::<Result<Vec<_>, _>>()
    })
    .await;
    match written {
        Ok(Ok(guards)) => {
            let descriptors = guards.iter().map(|g| g.descriptor().clone()).collect();
            reply_guards.extend(guards);
            Reply {
                error_kind: None,
                message: None,
                outputs: descriptors,
                payload: reply.payload,
            }
        }
        Ok(Err(e)) => Reply::error("failed", e.to_string()),
        Err(e) => Reply::error("failed", e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::valid_dotted;

    #[test]
    fn dotted_identifiers() {
        assert!(valid_dotted("squant._runtime.builtins"));
        assert!(valid_dotted("noop"));
        assert!(!valid_dotted("os;rm"));
        assert!(!valid_dotted("a..b"));
        assert!(!valid_dotted("1abc"));
    }
}

/// Linux: whether this host process is a child subreaper (`PR_GET_CHILD_SUBREAPER`, §4.1).
#[cfg(target_os = "linux")]
#[doc(hidden)]
#[must_use]
pub fn host_is_child_subreaper() -> bool {
    crate::sys::unix::host_is_child_subreaper()
}
