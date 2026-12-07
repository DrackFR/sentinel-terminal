# SPEC-0009: Sentinel SQuant — Persistent `uv` Python Worker Pool, Zero-Copy Arrow IPC Shared Memory, Marimo & `as_of_date` Enforcement

- **Spec ID:** `SPEC-0009`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Codex`
- **Model Routing (Reviewer):** `Claude Opus`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0011` *(crate directory move `sentinel-bquant` → `sentinel-squant`)*
- **Target Subsystem(s):** `crates/sentinel-squant`, `python/squant`
- **Branch / Worktree Convention:** `feat/spec-0009-squant-python-worker-pool`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-squant/AGENTS.md`

> **Amendment A1 (2026-12-07, Architect — human-owner decision: BQuant → SQuant rename):**
> - **Rename (binding, human owner):** our quantitative module is **Sentinel SQuant**. Every reference to our former "Sentinel BQuant" module is renamed: crate `crates/sentinel-bquant` → `crates/sentinel-squant` (the directory move itself is executed by `SPEC-0011`, Wave 3), scratch store `bquant_scratch` → `squant_scratch`, error type `BQuantError` → `SQuantError`, Python API `bq.*` → `sq.*` (`sq.macro(...)`, `sq.prices(...)`). Mentions of Bloomberg's own product in `docs/architecture/**` are unaffected; no Bloomberg names, logos, trade dress or query-language names are used for our features.
> - **Python package (path rename):** the Python package formerly specified as `crates/sentinel-bquant/python/sentinel_bq` is the single SQuant Python distribution **`squant`** at **`python/squant/`** (src layout `python/squant/src/squant/`, imported as `import squant as sq`). One package, one location, shared by `SPEC-0015`–`SPEC-0018`, and aligned with the top-level `python/` convention used by `SPEC-0013` (`python/sentinel_extract/**`). Content, contracts and acceptance criteria are otherwise unchanged.
> - **Role:** SPEC-0009 remains the **runtime foundation** of the complete SQuant system defined by `SPEC-0015` (SDK & SQuant Query), `SPEC-0016` (Studio & App Publishing), `SPEC-0017` (Analytics Libraries) and `SPEC-0018` (AI Assistant). Those Specs consume — and MUST NOT re-implement — the worker pool, shared-memory bridge, read-only storage access, scratch isolation, Marimo supervisor and `as_of_date` contract defined here.
> - **Foundation contract additions (A1, precise hooks consumed by SPEC-0013 and SPEC-0015+):** layered environment provisioning API incl. external uv projects (§4.5, SPEC-0013 R1), job API incl. dedicated pools and Rust-side batch reads (§4.6, SPEC-0013 R2/R3), host-service reverse calls (§4.7), per-job network egress policy (§4.8), Marimo launch/session contract (§4.9), per-project scratch store with quota (§4.10), frozen `DotWidgetSpec` shape (§4.11). They live inside this Spec's unchanged boundary and add acceptance criteria marked *(A1)* in §7. No existing criterion is relaxed.
>
> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock`, `docs/progress.*` inside this Wave 4 branch. `python/squant/uv.lock` IS owned and committed by this Spec (no other Wave 4 Spec touches `python/**`).

---

## 1. Goal

Implement **Sentinel SQuant**'s runtime foundation inside `crates/sentinel-squant` and `python/squant`: a Rust-supervised **persistent Python worker pool** provisioned via **`uv`** (eliminating 0.5–1.5 s cold starts while isolating Python crashes outside the host/UI process), read-only zero-copy access to immutable Parquet and DuckDB files plus a **shared-memory Apache Arrow IPC** bridge transferring 100,000 OHLCV bars in `< 8.33 ms`, local loopback **Marimo** reactive notebook integration + `.CMD` widget execution, mandatory **`as_of_date`** enforcement in the `squant` Python SDK (`import squant as sq`), and strict per-worker **CPU, RAM, timeout, network-egress and credential hygiene** controls — exposed through stable provisioning, job and host-service APIs that the SQuant system Specs (`SPEC-0015`–`SPEC-0018`) build upon.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0008` (`apps/desktop/src/widgets/**`) and `SPEC-0010` (`crates/sentinel-providers/src/global/**`); touching any file outside this closed list is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-squant/Cargo.toml`
- `crates/sentinel-squant/src/**`
- `crates/sentinel-squant/tests/**`
- `crates/sentinel-squant/benches/**`
- `python/squant/**` *(Python package `squant` under `python/squant/src/squant/`, persistent worker daemon `squant._runtime`, `pyproject.toml`, `uv.lock`, `.python-version`, Marimo starter template, `.CMD` widget runner, `sitecustomize` egress guard, license-audit script, pytest suite under `python/squant/tests/`)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-squant/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `apps/desktop/**`, `tools/**`
- `python/**` except `python/squant/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 4 branch.

---

## 3. Out of Scope

- Embedding CPython in-process via PyO3 inside the Rust host or Tauri UI process (**strictly forbidden** by `crates/sentinel-squant/AGENTS.md` §1 — segfaults/GIL contention must never crash Sentinel).
- Importing `sentinel-providers`, `tauri`, or HTTP client crates into `crates/sentinel-squant` (Rule **S1**).
- Granting write access to production DuckDB or immutable Parquet files from Python workers (all experimental writes are confined strictly to `squant_scratch`).
- Desktop UI widget views (`QNT` iframe chrome or `WIDGETS` control-bar UI inside `apps/desktop/**`) — `SPEC-0016`.
- The SQuant Query language, field catalog and universe engine (`SPEC-0015`); projects, app publishing and scheduling (`SPEC-0016`); backtesting/portfolio/risk libraries (`SPEC-0017`); AI assistant and LLM broker (`SPEC-0018`). This Spec only provides the hooks in §4.5–§4.11 they call.
- Remote cloud cluster execution or JupyterLite WASM runtimes.

---

## 4. Contracts & Types

`sentinel-squant` MUST depend ONLY on `sentinel-core` within the Cargo workspace (verified by `python3 tools/check_deps.py`), enforce Rules **S1–S6** & **D3–D4**, and maintain strict process & credential isolation.

### 4.1 `uv` Environment Provisioner & Persistent Worker Pool (`src/uv_env.rs`, `src/pool.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VenvProfile {
    Numpy2Default, // venv-numpy2 (modern Arrow/DuckDB/Marimo stack)
    Numpy1Legacy,  // venv-numpy1 (optional legacy quant libraries; every library MUST still pass the §4.5 license gate)
}

#[derive(Debug, Clone)]
pub struct WorkerResourceLimits {
    pub max_ram_mb: u64,          // Default: 512 MB (nominal target ~220 MB)
    pub max_cpu_percent: u8,      // Configurable CPU ceiling
    pub execution_timeout_ms: u64,// Hard per-job timeout with forced kill
    pub max_workers: usize,       // Default: 1..=3 persistent warm workers
}
```

- Uses `uv` CLI to manage isolated layered virtual environments without polluting system Python.
- Maintains warm persistent worker processes communicating over framed binary control IPC; automatically detects worker crashes/segfaults, recycles shared memory segments, and respawns a clean replacement worker without impacting host stability.
- **Resource & Timeout Enforcement:** Applies OS-level memory/CPU ceilings (Windows Job Objects / Unix `setrlimit` & process-group kill) and hard Tokio watchdog timeout killing runaway jobs within `+250 ms` of deadline.
- **Credential Hygiene (Rule S5):** Spawns every worker with `Command::env_clear()` plus a minimal explicit allowlist (`PATH`, `VIRTUAL_ENV`, `SENTINEL_READONLY_DUCKDB`, `SENTINEL_PARQUET_ROOT`, `SENTINEL_SCRATCH_DIR`, `SQUANT_EGRESS_POLICY`, and explicitly session-authorized tokens only). Never logs injected credentials or uncontrolled host env vars. BYOK vault secrets are NEVER injected as environment variables; user code reaches credentialed services only through scoped host services (§4.7).

### 4.2 Zero-Copy Shared-Memory Apache Arrow IPC Bridge (`src/shm_bridge.rs`, `python/squant/src/squant/_runtime/ipc.py` — Rules S3, D4)

- Rust writes `arrow_array::RecordBatch` into a cross-platform memory-mapped shared region (or binary named-pipe/Unix-socket Arrow IPC stream fallback) and sends only a compact descriptor (`ShmBatchDescriptor { region_id, byte_len, schema_fingerprint }`) over the control channel.
- Python worker maps the shared region zero-copy via `pyarrow.ipc.open_stream` / `memory_map` and returns computed Arrow IPC batches through the same binary channel.
- **Hard Anti-JSON Rule:** Any batch exceeding **1,000 rows** MUST travel exclusively via Arrow IPC shared memory/binary stream; JSON serialization over `stdout` is rejected with `SQuantError::JsonAnalyticalPayloadForbidden`.

### 4.3 Read-Only Storage Access & `squant` Python SDK (`python/squant/src/squant/`)

- Production DuckDB databases MUST be opened with `duckdb.connect(path, read_only=True)` and immutable Parquet partitions read directly via Arrow/DuckDB/DataFusion.
- Experimental tables, intermediate features, and backtest artifacts MUST write strictly inside the isolated `squant_scratch` directory/database (§4.10).
- **Mandatory Point-in-Time (`as_of_date`) Contract (Rule D3):**
  ```python
  def macro(
      series_id: str,
      *,
      as_of_date: date | datetime,
      include_preliminary: bool = False,
  ) -> pa.Table: ...

  def prices(
      figi: str,
      *,
      as_of_date: date | datetime,
      adjustment: Literal["raw", "split_adjusted", "total_return"],
      start_date: date | None = None,
      end_date: date | None = None,
  ) -> pa.Table: ...
  ```
  - Calling `sq.macro(...)` without `as_of_date` (or with `None`) MUST raise `TypeError` / `ValueError`.
  - Calling `sq.prices(...)` without explicit `as_of_date` OR without one of `"raw" | "split_adjusted" | "total_return"` MUST raise `TypeError` / `ValueError`.
  - Both accessors filter strictly by `known_at <= as_of_date`, matching `SPEC-0003`'s ALFRED anti-look-ahead guarantee.
  - *(A1)* Both accessors additionally reject `as_of_date` later than the running job's `as_of_ceiling` (§4.6) with `ValueError("as_of_date beyond job ceiling")`.

### 4.4 Local Marimo Integration & Declarative `.CMD` Widget Runner (`src/marimo.rs`, `src/dot_widgets.rs`)

- **Marimo Loopback Manager (`QNT`):** Launches and supervises a local loopback-only (`127.0.0.1:<ephemeral_port>`) Marimo process inside the `uv` environment with a per-session random auth token (never bound to `0.0.0.0`), managing clean `.py` reactive notebooks (deterministic DAG, clean Git diffs) and graceful shutdown on Drop.
- **Declarative `.CMD` Widget Runner (`WIDGETS`):** Discovers and executes registered dot-command scripts (e.g., `.VOLARB`, `.SMFT_KPI`) inside the persistent worker pool, returning an Arrow IPC `RecordBatch` plus declarative parameter schema (`DotWidgetSpec`, frozen in §4.11) ready for FINOS Perspective / Lightweight Charts rendering.

### 4.5 *(A1)* Layered Environment Provisioning & License Gate (`src/uv_env.rs`, `python/squant/src/squant/_runtime/license_audit.py`)

```rust
/// Names an optional-dependency group of `python/squant/pyproject.toml`; `core` = base deps.
/// Validated: `^[a-z][a-z0-9_]{0,31}$` and present in the embedded group list.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvLayer(String);

/// Which uv project to provision (SPEC-0013 R1). External projects depend on `squant` by path
/// (`../squant`) so `squant._runtime` exists in their env; fingerprint + license gate apply unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PythonProject {
    Squant,                                                   // python/squant
    External { id: String /* ^[a-z][a-z0-9_]{0,31}$ */, dir: std::path::PathBuf, allowlist: std::path::PathBuf },
}

#[derive(Debug, Clone)]
pub struct ProvisionRequest {
    pub project: PythonProject,
    pub profile: VenvProfile,
    pub layers: std::collections::BTreeSet<EnvLayer>,
    /// Hash-pinned project overlay (`requirements.lock` produced by `uv pip compile --generate-hashes`).
    pub overlay_lock: Option<std::path::PathBuf>,
    /// `true` => `uv --offline` (local cache / wheelhouse only).
    pub offline: bool,
}

/// SHA-256 over: project id ‖ uv.lock bytes ‖ profile ‖ sorted layers ‖ overlay lock bytes ‖ Python version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnvFingerprint(pub [u8; 32]);

#[derive(Debug, Clone)]
pub enum ProvisionEvent {
    Resolving,
    Downloading { done_bytes: u64, total_bytes: Option<u64> },
    Installing,
    LicenseWarning { package: String, license: String }, // overlay packages only
    Ready(EnvFingerprint),
}

impl UvProvisioner {
    pub async fn provision(
        &self,
        req: ProvisionRequest,
        progress: tokio::sync::mpsc::Sender<ProvisionEvent>,
    ) -> Result<EnvFingerprint, SQuantError>;
    pub fn installed(&self) -> Result<Vec<(VenvProfile, EnvFingerprint)>, SQuantError>;
}
```

- Each fingerprint materializes into `<squant_home>/envs/<profile>-<first 16 hex of fingerprint>/` via `UV_PROJECT_ENVIRONMENT` + `uv sync --project <python/squant | External.dir> --frozen --no-dev --extra <layer>…`; environments are immutable once `Ready` and shared by every job/Marimo session that names the same fingerprint.
- Provisioning runs ONLY in the Rust host (never inside a worker); package-index access happens only here, on explicit user action or first run, and `offline = true` MUST succeed from a pre-populated uv cache/wheelhouse.
- **License gate (Rule S6):** after install, `python -m squant._runtime.license_audit --env <path> --allowlist python/squant/license-allowlist.toml` (stdlib `importlib.metadata` + scan of `*.dist-info/licenses/**` and bundled-library notices) MUST report zero GPL/AGPL/LGPL packages among `core` and every pre-installed layer, else provisioning fails with `SQuantError::LicenseViolation { package, license }` and the env is deleted. Overlay packages chosen by the user produce `ProvisionEvent::LicenseWarning` instead (user's choice, recorded in the project manifest by `SPEC-0016`).
- Downstream Specs add layers ONLY by adding optional-dependency groups to `python/squant/pyproject.toml` in their own wave; the provisioner itself needs no code change.

### 4.6 *(A1)* Job API (`src/jobs.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

#[derive(Debug, Clone)]
pub enum JobKind {
    Script { entry: std::path::PathBuf },                // relative to project_root
    Callable { module: String, function: String },       // importable from the env / project
    DotWidget { name: String },                          // §4.11
    NotebookScript { notebook: std::path::PathBuf },     // Marimo `.py` executed as a script (no server)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JobPriority { Interactive, Scheduled, Batch } // dispatch order, FIFO within a class

#[derive(Debug, Clone)]
pub struct JobSpec {
    pub kind: JobKind,
    pub project_root: Option<std::path::PathBuf>,        // cwd; MUST canonicalize inside the SQuant projects root
    pub env: EnvFingerprint,
    pub args_json: Vec<u8>,                              // control payload, <= 64 KiB, never analytical rows
    pub inputs: Vec<ShmBatchDescriptor>,
    pub as_of_ceiling: jiff::Timestamp,                  // D3: no sq.* call may read knowledge after this instant
    pub limits: Option<WorkerResourceLimits>,            // clamped to the pool maxima, never above
    pub network: NetworkPolicy,                          // §4.8
    pub host_services: std::collections::BTreeSet<String>, // §4.7 allowlist
    pub priority: JobPriority,
    pub seed: Option<u64>,                               // seeds `random`, `numpy.random` for reproducible runs
}

#[derive(Debug, Clone)]
pub enum JobEvent {
    Started { worker_pid: u32 },
    Progress { pct: u8, message: String },
    Log { level: LogLevel, line: String },               // stdout/stderr, secret-redacted, <= 4 KiB/line
    Output { id: String, batch: ShmBatchDescriptor },
    Finished { exit: JobExit, wall_ms: u64, peak_rss_mb: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobExit { Ok, Error { kind: String, message: String }, Timeout, MemoryExceeded, Cancelled, WorkerCrashed }

impl WorkerPool {
    pub async fn submit(&self, spec: JobSpec) -> Result<JobHandle, SQuantError>;
}
impl JobHandle {
    pub fn id(&self) -> JobId;
    pub async fn next_event(&mut self) -> Option<JobEvent>;
    pub async fn cancel(&self) -> Result<(), SQuantError>;
}
```

- **Dedicated pools (SPEC-0013 R2):** `WorkerPool::new(config: WorkerPoolConfig) -> Result<WorkerPool, SQuantError>` with `WorkerPoolConfig { name: String, maxima: WorkerResourceLimits, idle_shutdown: std::time::Duration, env: EnvFingerprint }` lets a consumer crate run its own pool (e.g. `max_workers = 1`, `max_ram_mb = 4_608`, `idle_shutdown = 60 s`) without raising the 512 MB default of SQuant's interactive pool; every pool obeys the same isolation rules and the host-wide worker cap.
- **Rust-side batch read (SPEC-0013 R3):** `sentinel_squant::shm_bridge::read_batch(desc: &ShmBatchDescriptor) -> Result<arrow_array::RecordBatch, SQuantError>` decodes a `JobEvent::Output` for consumer crates; the region is released when the returned batch's buffers drop.
- Python side: `squant._runtime.job.context()` exposes `job_id`, `as_of_ceiling`, `project_root`, `progress(pct, msg)` and `emit(output_id, table)`; `emit` of > 1,000 rows MUST use Arrow shared memory (§4.2).
- Workers are reused across jobs only when the next job names the same `EnvFingerprint`; module state is reset between jobs of different projects (fresh worker if the job's `project_root` differs from the worker's last project).

### 4.7 *(A1)* Host-Service Reverse Calls (`src/host_services.rs`, `python/squant/src/squant/_runtime/host.py`)

```rust
pub struct HostCallContext {
    pub job_id: JobId,
    pub project_id: Option<String>,
    pub as_of_ceiling: jiff::Timestamp,
}

pub struct HostCallReply {
    pub payload: Vec<u8>,                          // control JSON, <= 1 MiB
    pub outputs: Vec<sentinel_core::AnalyticalBatch>, // returned via shared memory
}

pub type HostFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Result<HostCallReply, SQuantError>> + Send>>;

pub trait HostService: Send + Sync + 'static {
    /// Stable service name: `^[a-z][a-z0-9_.]{0,31}$` (e.g. `query`, `catalog`, `backtest`, `llm`).
    fn name(&self) -> &'static str;
    fn call(&self, ctx: HostCallContext, method: &str, payload: Vec<u8>, inputs: Vec<sentinel_core::AnalyticalBatch>) -> HostFuture;
}

impl WorkerPool {
    /// Duplicate names fail with `SQuantError::HostServiceAlreadyRegistered`.
    pub fn register_host_service(&self, service: std::sync::Arc<dyn HostService>) -> Result<(), SQuantError>;
}
```

- Python: `squant._runtime.host.call(service: str, method: str, payload: bytes, inputs: Sequence[pa.RecordBatch] = ()) -> tuple[bytes, list[pa.Table]]`, multiplexed on the existing control channel (no sockets).
- A call to a service absent from the running job's `JobSpec.host_services` fails with `SQuantError::HostServiceDenied` → Python `PermissionError`. Each job receives an unguessable 256-bit capability nonce bound to its `JobId`; calls with a stale/foreign nonce are rejected and the attempt is logged (nonce redacted).
- Host services are the ONLY path by which user code reaches credentialed resources (LLM gateway, watchlists, BYOK-backed services): secrets stay in the host; workers never receive keys.

### 4.8 *(A1)* Per-Job Network Egress Policy (`src/egress.rs`, `python/squant/src/squant/_runtime/sitecustomize.py`)

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkPolicy {
    Denied,                  // default for every job and Marimo kernel
    AllowList(Vec<EgressRule>), // explicit, per project (set by SPEC-0016 project manifest)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressRule { pub host: String /* exact host or `*.suffix`, no IP ranges */, pub port: u16 }
```

- Enforcement (defense in depth): (1) `env_clear()` removes proxy variables; (2) the env's `sitecustomize` installs a PEP 578 audit hook **before any user code** that rejects `socket.connect`, `socket.connect_ex`, `socket.sendto`, `socket.getaddrinfo` and `socket.bind` on non-loopback addresses unless the target matches the frozen `SQUANT_EGRESS_POLICY`; audit hooks cannot be removed from Python; (3) on Linux, when unprivileged user namespaces are available and the policy is `Denied`, workers start in a fresh network namespace. Marimo servers may `bind` only `127.0.0.1`.
- Residual risk (documented, accepted): native extensions issuing raw syscalls can bypass (2) on Windows/macOS; this is why BYOK secrets are never present in workers (§4.1, §4.7).

### 4.9 *(A1)* Marimo Launch & Session Contract (`src/marimo.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarimoMode { Edit, Run } // `marimo edit` (QNT) vs read-only app view `marimo run` (published apps)

#[derive(Debug, Clone)]
pub struct MarimoLaunch {
    pub project_root: std::path::PathBuf,
    pub notebook: std::path::PathBuf,    // relative `.py`, MUST stay inside project_root
    pub mode: MarimoMode,
    pub watch: bool,                     // reload when the file changes on disk (assistant/AI edits, git checkout)
    pub env: EnvFingerprint,
    pub network: NetworkPolicy,
    pub limits: WorkerResourceLimits,
    pub host_services: std::collections::BTreeSet<String>, // §4.7 allowlist for code running in the kernel
    pub as_of_ceiling: jiff::Timestamp,                     // §4.6 semantics apply to notebook code too
}

pub struct MarimoSession {
    pub session_id: u64,
    pub port: u16,
    pub url: SecretUrl, // `http://127.0.0.1:<port>/?access_token=…`; Debug/Display print "[REDACTED]"
}

impl MarimoManager {
    pub async fn launch(&self, launch: MarimoLaunch) -> Result<MarimoSession, SQuantError>;
    pub async fn stop(&self, session_id: u64) -> Result<(), SQuantError>;
    pub fn sessions(&self) -> Vec<(u64, MarimoMode, std::path::PathBuf)>;
}
```

- **Runtime parity:** Marimo server and kernel processes start with the same bootstrap as pool workers (`env_clear()` allowlist, egress audit hook, read-only data paths, scratch). The kernel reaches the host through a per-session local channel named by `SQUANT_HOST_CHANNEL` (named pipe / Unix domain socket, never TCP) authenticated by a per-session 256-bit nonce, so `sq.*` APIs (including host services and shared-memory Arrow) behave identically in notebooks and jobs.
- At most **4** concurrent Marimo sessions (configurable); each counts against the RAM ceiling. Marimo's built-in package installation and any outbound AI features are disabled via the session's Marimo config (packages come only from §4.5).

### 4.10 *(A1)* Per-Project Scratch Store (`src/scratch.rs`, `python/squant/src/squant/scratch.py`)

- Layout: `<squant_scratch>/<project_id or "_session">/scratch.duckdb` + `artifacts/`; default quota **2,048 MB** per project (configurable); exceeding it fails the write with `SQuantError::ScratchQuotaExceeded` → Python `OSError`.
- `sq.scratch()` returns a read-write DuckDB connection to the scratch DB with the production DuckDB attached as `prod` via `ATTACH … (READ_ONLY)`; any write against `prod` fails deterministically.

### 4.11 *(A1)* Frozen `DotWidgetSpec` (`src/dot_widgets.rs`, `python/squant/src/squant/widgets.py`)

```rust
pub struct DotWidgetSpec {
    pub name: String,            // `^[A-Z][A-Z0-9_]{1,15}$`, invoked as `.NAME`
    pub title: String,
    pub params: Vec<ParamSpec>,
    pub outputs: Vec<OutputSpec>,
    pub refresh: RefreshPolicy,
}
pub struct ParamSpec { pub id: String, pub label: String, pub kind: ParamKind, pub default_json: Option<String>, pub required: bool }
pub enum ParamKind {
    Text { max_len: u16 }, Number { min: Option<f64>, max: Option<f64>, step: Option<f64> },
    Integer { min: Option<i64>, max: Option<i64> }, Bool, Date, Timestamp,
    Enum { choices: Vec<String> }, Figi, Universe, AsOf,
}
pub struct OutputSpec { pub id: String, pub kind: OutputKind }
pub enum OutputKind { Table, TimeSeries, Scatter, Heatmap, Histogram, BoxPlot, Kpi, Text }
pub enum RefreshPolicy { Manual, OnParamChange, IntervalSeconds(u32) /* >= 60 */ }
```

- Python declaration: `@sq.widget(name="VOLARB", title=..., params=[...], outputs=[...], refresh=...)`; the runner validates parameters against the spec BEFORE dispatching user code and serializes the spec to JSON (control-plane, never rows).

---

## 5. Performance & RAM Budget

- **Warm persistent worker ping / dispatch latency:** **< 5.0 ms** p95 (eliminating 500–1,500 ms ephemeral cold start).
- **100,000 OHLCV bars (6×8 bytes/row, ~4.58 MB Arrow IPC) Rust ↔ Python shared-memory round-trip:** **hard ceiling < 8.33 ms** (design target **~1.83 ms**; benchmarked in `crates/sentinel-squant/benches/arrow_shm_bench.rs`).
- **Worker RAM budget:** Default hard limit `512 MB` configurable (target idle+loaded footprint `~220 MB` within Sentinel's 1,500 MB desktop RAM budget).
- **Runaway job termination:** Infinite-loop / memory-bomb test script MUST be killed cleanly within `timeout + 250 ms` while leaving the worker pool healthy for subsequent jobs.
- *(A1)* **Cold worker spawn** (env already provisioned → `import squant, pyarrow, duckdb` ready): **< 1,500 ms** p95. **Job submit → `Started` (warm):** **< 10 ms** p95. **Host-service round trip** (empty payload, no inputs): **< 1.0 ms** p95. **Egress audit-hook overhead** per allowed loopback `connect`: **< 50 µs**.
- *(A1)* **Offline provisioning** of the `core` layer from a warm uv cache: **< 15 s** on the CI runner.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant
cargo bench -p sentinel-squant --no-run
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen
uv run --project python/squant --frozen python -m pytest python/squant/tests
uv run --project python/squant --frozen python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0` confirming `sentinel-squant` depends ONLY on `sentinel-core` (zero `sentinel-providers`, `tauri`, HTTP clients, or in-process `pyo3` host embedding).
- [ ] Integration test proves persistent `uv`-managed worker pool executes sequential jobs with warm dispatch `< 5 ms` p95 and automatically recovers from a simulated worker crash/SIGKILL without crashing Rust.
- [ ] Shared-memory Arrow IPC benchmark + test proves 100,000 OHLCV bars transfer Rust ↔ Python with exact numeric equality in **< 8.33 ms** (zero JSON fallback above 1,000 rows).
- [ ] Read-only enforcement test proves a Python worker attempting to `INSERT`/`UPDATE` the production DuckDB fixture fails deterministically, while writes to `squant_scratch` succeed.
- [ ] Python & Rust contract tests prove `sq.macro(...)` and `sq.prices(...)` reject missing `as_of_date` or missing `adjustment` mode, and never leak future ALFRED CPI vintages (`known_at > as_of_date`).
- [ ] Resource/security tests prove: (a) infinite-loop script is terminated within `timeout + 250 ms`, (b) unmanaged sensitive host environment variables (e.g., `AWS_SECRET_ACCESS_KEY`, `SENTINEL_UNMANAGED_SECRET`) are stripped via `env_clear()` and invisible inside workers, and (c) Marimo binds strictly to `127.0.0.1` with session token auth.
- [ ] `.CMD` widget runner executes a sample declarative dot-widget and returns a valid Arrow IPC `RecordBatch`.
- [ ] *(A1)* Provisioning test (offline, fixture project with zero third-party deps) returns a stable `EnvFingerprint` (identical across two runs; different when a layer or the overlay lock changes), and the license gate rejects a fixture env containing a synthetic `GPL-3.0` dist-info in a pre-installed layer with `SQuantError::LicenseViolation`, while the same package in an overlay yields only `LicenseWarning`; a fixture `PythonProject::External` (path-depending on `squant`) provisions with its own allowlist and a distinct fingerprint.
- [ ] *(A1)* Job API test proves `submit`/`next_event`/`cancel` semantics and all `JobExit` variants (`Ok`, `Error`, `Timeout`, `MemoryExceeded`, `Cancelled`, `WorkerCrashed`); `Interactive` jobs dispatch before queued `Batch` jobs; `sq.prices(..., as_of_date=ceiling + 1 day)` raises inside a job with that ceiling; the same `seed` yields bit-identical `numpy.random` output across two runs; a second pool built with `WorkerPool::new` honours its own maxima and `idle_shutdown`; `read_batch` decodes a 100,000-row `Output` with exact equality.
- [ ] *(A1)* Host-service test proves an allowlisted service round-trips payload + a 100,000-row Arrow input via shared memory, a non-allowlisted call raises `PermissionError`, a forged capability nonce is rejected, and duplicate registration fails with `HostServiceAlreadyRegistered`.
- [ ] *(A1)* Egress test (no real network needed): under `NetworkPolicy::Denied`, `socket.create_connection(("203.0.113.10", 80))` and `socket.getaddrinfo("example.invalid", 443)` raise `PermissionError` before any packet is sent; under `AllowList([127.0.0.1:<mock port>])` a loopback mock server is reachable while any other target is still denied; removing the audit hook from user code is impossible (`sys.addaudithook` cannot unregister).
- [ ] *(A1)* `MarimoManager::launch` test starts `Edit` and `Run` sessions bound to `127.0.0.1` with token auth, `Debug` of `MarimoSession` prints `[REDACTED]` for the URL token, a fifth concurrent session is refused, `stop` releases the port, and notebook code in the kernel can call an allowlisted host service (and is denied a non-allowlisted one) through `SQUANT_HOST_CHANNEL`.
- [ ] *(A1)* Scratch test proves quota enforcement (`ScratchQuotaExceeded` past a 1 MB test quota) and that `ATTACH … (READ_ONLY)` production writes fail via `sq.scratch()`.
- [ ] *(A1)* `DotWidgetSpec` round-trips Python decorator → JSON → Rust struct losslessly, and invalid names (`.volarb`, `.TOO_LONG_NAME_12345`) or out-of-range parameters are rejected before user code runs.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` in production Rust code (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
