# SPEC-0009: Sentinel SQuant — Persistent `uv` Python Worker Pool, Zero-Copy Arrow IPC Shared Memory, Jupyter Server Supervisor & Kernel Broker, `as_of_date` Enforcement

- **Spec ID:** `SPEC-0009`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — 3 Agents)` for **M1**; **M2** is a separate PR on this Spec (§2, §8)
- **Model Routing (Implementer):** `Codex`
- **Model Routing (Reviewer):** `Claude Opus`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0011` *(crate directory move `sentinel-bquant` → `sentinel-squant`)*; **M2 only:** M1 merged *(A2)*
- **Target Subsystem(s):** `crates/sentinel-squant`, `python/squant`
- **Branch / Worktree Convention:** `feat/spec-0009-squant-python-worker-pool` (M1), `feat/spec-0009-m2-jupyter-runtime` (M2)
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-squant/AGENTS.md`, `docs/adr/ADR-0002-squant-jupyter-notebook-engine.md`, `docs/research/2026-12-08-jupyter-embedding-design.md`

> **Amendment A1 (2026-12-07, Architect — human-owner decision: BQuant → SQuant rename):**
> - **Rename (binding, human owner):** our quantitative module is **Sentinel SQuant**. Every reference to our former "Sentinel BQuant" module is renamed: crate `crates/sentinel-bquant` → `crates/sentinel-squant` (the directory move itself is executed by `SPEC-0011`, Wave 3), scratch store `bquant_scratch` → `squant_scratch`, error type `BQuantError` → `SQuantError`, Python API `bq.*` → `sq.*` (`sq.macro(...)`, `sq.prices(...)`). Mentions of Bloomberg's own product in `docs/architecture/**` are unaffected; no Bloomberg names, logos, trade dress or query-language names are used for our features.
> - **Python package (path rename):** the Python package formerly specified as `crates/sentinel-bquant/python/sentinel_bq` is the single SQuant Python distribution **`squant`** at **`python/squant/`** (src layout `python/squant/src/squant/`, imported as `import squant as sq`). One package, one location, shared by `SPEC-0015`–`SPEC-0018`, and aligned with the top-level `python/` convention used by `SPEC-0013` (`python/sentinel_extract/**`). Content, contracts and acceptance criteria are otherwise unchanged.
> - **Role:** SPEC-0009 remains the **runtime foundation** of the complete SQuant system defined by `SPEC-0015` (SDK & SQQ), `SPEC-0016` (Studio & App Publishing), `SPEC-0017` (Analytics Libraries) and `SPEC-0018` (AI Assistant). Those Specs consume — and MUST NOT re-implement — the worker pool, shared-memory bridge, read-only storage access, scratch isolation, Jupyter server supervisor and kernel broker *(A2; was "Marimo supervisor")* and `as_of_date` contract defined here.
> - **Foundation contract additions (A1, precise hooks consumed by SPEC-0013 and SPEC-0015+):** layered environment provisioning API incl. external uv projects (§4.5, SPEC-0013 R1), job API incl. dedicated pools and Rust-side batch reads (§4.6, SPEC-0013 R2/R3), host-service reverse calls (§4.7), per-job network egress policy (§4.8), notebook-engine launch/session contract (§4.9, *replaced by A2*), per-project scratch store with quota (§4.10), frozen `DotWidgetSpec` shape (§4.11). They live inside this Spec's boundary and add acceptance criteria marked *(A1)* in §7. No existing criterion is relaxed.
>
> **Amendment A2 (2026-12-08, Architect — human-owner decisions of 2026-12-08: Jupyter embedded, Marimo dropped, language named "SQQ"; owner sign-off on licence exceptions, Studio RAM budget and code font; Tech Lead governance items).** Recorded in `docs/adr/ADR-0002-squant-jupyter-notebook-engine.md`. The body is edited in place; every changed passage is marked *(A2)*.
> - **Notebook engine (binding, owner: "Jupyter will be embedded").** SQuant's notebook engine is **JupyterLab 4.x** served by **one Rust-supervised loopback `jupyter_server`** (token auth) per role, embedded by SPEC-0016 in a sandboxed cross-origin iframe. **Rust starts every kernel**: a thin Python `KernelProvisioner` (`squant-broker`) forwards spawn/poll/signal/kill to the Rust **`KernelBroker`**, so `ipykernel` runs with exactly this Spec's worker sandbox (`env_clear` allowlist, audit hooks, Job Object, `SQUANT_HOST_CHANNEL` nonce). **Voilà** serves notebook apps. `.ipynb` (nbformat ≥ 4.5) is canonical, paired with jupytext `py:percent`. **Marimo is dropped entirely** — no Marimo dependency, server, file format, conversion path or template remains in any SQuant Spec. §4.4 and §4.9 are replaced; §1, §4.1, §4.5, §4.6, §4.8, §4.11, §5, §6, §7 are amended.
> - **Language name (binding, owner).** The SQuant query language is **SQQ** (SQuant Query); files `.sqq`; Python `sq.query(...)`. The `%%sqq` cell magic (§4.9.6) uses this name.
> - **Owner sign-off received 2026-12-08 (binding, no longer proposals):** (a) reviewed licence exceptions **`certifi` (MPL-2.0), `fqdn` (MPL-2.0), `elkjs` (EPL-2.0, compiled into the JupyterLab core bundle)** — same treatment as the existing libzmq MPL-2.0 exception: exact version pins, written justification, used unmodified; **`dompurify` taken under Apache-2.0**; `python-lsp-server` / `jupyterlab-lsp` stay **excluded** (LGPL `docstring-to-markdown`) (§4.12). (b) A **separate Studio RAM budget of 600 MB** for one open Studio session (server + one kernel + JupyterLab frontend), measured separately from the unchanged 1,500 MB terminal budget (§5). (c) **One self-hosted OFL monospace font, code surfaces only** (notebook cells, SQQ editor, tracebacks/code output, code blocks); everything else stays Inter (consumed by SPEC-0016's theme extension; the `apps/desktop/AGENTS.md` §2 wording is in ADR-0002).
> - **Milestones (§8, new).** **M1** = runtime core (uv provisioner, pool, jobs incl. `JobKind::Notebook`, shm bridge, host services, egress, scratch, dot-widget runner, `squant` package core) — startable now (`uv` 0.13.13 is installed on the dev machine). **M2** = Jupyter (`JupyterManager`, `KernelBroker`, provisioner package, server config hardening, lab-extension build pipeline, Jupyter-layer licence audit). M2 starts after M1 merges and has a spike checklist (§8.3) that MUST be resolved with recorded evidence before M2 is accepted.
> - **Contract changes.** `JobKind::NotebookScript` → `JobKind::Notebook { notebook, save_executed }` (§4.6). `MarimoLaunch`/`MarimoSession`/`MarimoManager` → `JupyterLaunch`/`JupyterSession`/`JupyterManager` + `KernelBroker` + `KernelPolicyResolver` (§4.9). `NetworkPolicy::Denied` is the default for every job and every Jupyter kernel (§4.8). New audit-hook profiles deny process creation in the server and (by default) in kernels (§4.8). `DotWidgetSpec` gains additive, defaulted layout fields and four `OutputKind`s (`Bar`, `Line`, `Radar`, `Choropleth`) needed by SPEC-0016's sample apps (§4.11). New `SQuantError` variants: `JupyterUnavailable`, `TooManySessions`, `KernelOutsideProject`, `BrokerAuthFailed`, `PairDesync`.
> - **Acceptance criteria.** The Marimo criteria are replaced by equivalent or stricter Jupyter criteria (§7, marked *(A2)*); the Marimo clause "(c)" of the resource/security criterion moves to the M2 Jupyter criterion unchanged in substance (loopback bind + token auth). No other criterion is relaxed. Residual risks introduced by Jupyter (Windows interrupt, loopback ZMQ ports guarded only by the connection key, audit-hook bypass by native code) are stated with mitigations in §4.9.8.
> - **Lockfile hygiene (Tech Lead, binding; replaces the A1 hygiene note).** `Cargo.lock` **is committed in the same PR** as the dependency change, limited to the packages this Spec adds (and their transitive dependencies); the `git diff --stat Cargo.lock` and the list of added packages are pasted in the PR body. `python/squant/uv.lock` and `python/squant/js/package-lock.json` follow the same rule. `docs/progress.*` are still never committed from this branch.

---

## 1. Goal

Implement **Sentinel SQuant**'s runtime foundation inside `crates/sentinel-squant` and `python/squant`: a Rust-supervised **persistent Python worker pool** provisioned via **`uv`** (eliminating 0.5–1.5 s cold starts while isolating Python crashes outside the host/UI process), read-only zero-copy access to immutable Parquet and DuckDB files plus a **shared-memory Apache Arrow IPC** bridge transferring 100,000 OHLCV bars in `< 8.33 ms`, *(A2)* a Rust-supervised loopback **Jupyter server** (JupyterLab for Studio, Voilà for notebook apps) whose **kernels are spawned only by a Rust kernel broker** inside the same worker sandbox, headless `.ipynb` execution and `.CMD` widget execution, mandatory **`as_of_date`** enforcement in the `squant` Python SDK (`import squant as sq`), and strict per-worker **CPU, RAM, timeout, network-egress, process-creation and credential hygiene** controls — exposed through stable provisioning, job, host-service and Jupyter APIs that the SQuant system Specs (`SPEC-0015`–`SPEC-0018`) build upon.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. M1 executes in parallel with `SPEC-0008` (`apps/desktop/src/widgets/**`) and `SPEC-0010` (`crates/sentinel-providers/src/global/**`); touching any file outside the active milestone's closed list is a blocking violation.

**Disjointness with the other SQuant Specs (A2).** The following paths are NEVER created or modified by this Spec, in any milestone: `crates/sentinel-squant/src/{query,catalog,control}/**` and `python/squant/src/squant/{query,universe,fields,entities}/**` (`SPEC-0015`); `crates/sentinel-squant/src/studio/**`, `python/squant/src/squant/{studio,apps,ui}/**`, `python/squant/js/packages/**` (`SPEC-0016`); `crates/sentinel-squant/src/analytics/**`, `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**` (`SPEC-0017`); `crates/sentinel-squant/src/assistant/**`, `python/squant/src/squant/ai/**` (`SPEC-0018`); and the matching `tests/**` sub-trees of those Specs.

### Authorized Paths — Milestone M1 (Closed List)
- `crates/sentinel-squant/Cargo.toml`
- `crates/sentinel-squant/src/**` *(except `src/jupyter/**` (M2) and the paths reserved above)*
- `crates/sentinel-squant/tests/**`, `crates/sentinel-squant/benches/**` *(except `tests/jupyter_*.rs`, `tests/fixtures/jupyter/**`, `benches/jupyter_bench.rs` (M2) and other Specs' files)*
- `python/squant/**` *(Python package `squant` under `python/squant/src/squant/`, persistent worker daemon `squant._runtime`, headless notebook executor `squant._runtime.notebook_job`, `pyproject.toml`, `uv.lock`, `.python-version`, `.gitignore`, `.CMD` widget runner, `sitecustomize` egress/process guard, license-audit script, `license-allowlist.toml`, pytest suite under `python/squant/tests/`; except `src/squant/_runtime/jupyter/**`, `share/**`, `js/**` (M2) and the paths reserved above)*
- `Cargo.lock` *(A2: narrow — only the packages added by this milestone; diff shown in the PR body)*

### Authorized Paths — Milestone M2 (Closed List; separate PR after M1 merges)
- `crates/sentinel-squant/src/jupyter/**` *(new: `mod.rs`, `manager.rs`, `broker.rs`, `kernelspec.rs`, `server_config.rs`, `secret_url.rs`, `policy.rs`)*
- `crates/sentinel-squant/src/lib.rs`, `crates/sentinel-squant/src/error.rs` *(narrow: `pub mod jupyter;` and the five new `SQuantError` variants)*
- `crates/sentinel-squant/src/egress.rs`, `crates/sentinel-squant/src/pool.rs` *(narrow: expose the spawn/bootstrap primitives the broker reuses; no behaviour change for jobs)*
- `crates/sentinel-squant/Cargo.toml` *(narrow: new dependencies of M2 and the `jupyter_bench` `[[bench]]` entry)*
- `crates/sentinel-squant/tests/jupyter_*.rs`, `crates/sentinel-squant/tests/fixtures/jupyter/**`, `crates/sentinel-squant/benches/jupyter_bench.rs`
- `python/squant/src/squant/_runtime/jupyter/**` *(new: `__init__.py`, `server.py`, `provisioner.py`, `broker_client.py`, `kernel.py`, `magics.py`)*
- `python/squant/src/squant/_runtime/sitecustomize.py`, `python/squant/src/squant/_runtime/license_audit.py` *(narrow: `server`/`kernel` hook profiles; npm `third-party-licenses.json` parsing)*
- `python/squant/share/jupyter/etc/**` *(new: `jupyter_server_config.d/squant.json`, `labconfig/page_config.json`, Voilà config)*
- `python/squant/js/package.json`, `python/squant/js/package-lock.json`, `python/squant/js/tsconfig.base.json`, `python/squant/js/scripts/**`, `python/squant/js/fixtures/**` *(new: the lab-extension **build pipeline**, its pre-declared npm dependencies (§4.9.7) and one fixture extension; the extension **sources** under `js/packages/**` belong to SPEC-0016 M3)*
- `python/squant/pyproject.toml`, `python/squant/uv.lock`, `python/squant/license-allowlist.toml`, `python/squant/.gitignore` *(narrow: the `jupyter` layer, the `jupyter_client.kernel_provisioners` entry point, the wheel shared-data mapping, the four approved reviewed exceptions, ignore of the lab-extension build output. Serialization rule: if a `SPEC-0015` branch that edits the same three files is open, the second branch to merge rebases; the files are never edited concurrently)*
- `python/squant/tests/jupyter/**`
- `Cargo.lock` *(narrow, as in M1)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-squant/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `deny.toml`, `rust-toolchain.toml` *(A2: `Cargo.lock` moved to the narrow authorized entries above)*
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `apps/desktop/**`, `tools/**`
- `python/**` except `python/squant/**`; inside `python/squant/**` the paths reserved for SPEC-0015–0018 above
- `docs/architecture/**`, `docs/adr/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Parallel Worktree Hygiene (A2):** commit `Cargo.lock`, `python/squant/uv.lock` and `python/squant/js/package-lock.json` in the same PR as the dependency change, limited to the packages this Spec adds, with the lock diff in the PR body. Never commit `docs/progress.*` from this branch.

---

## 3. Out of Scope

- Embedding CPython in-process via PyO3 inside the Rust host or Tauri UI process (**strictly forbidden** by `crates/sentinel-squant/AGENTS.md` §1 — segfaults/GIL contention must never crash Sentinel).
- Importing `sentinel-providers`, `tauri`, or HTTP client crates into `crates/sentinel-squant` (Rule **S1**).
- Granting write access to production DuckDB or immutable Parquet files from Python workers (all experimental writes are confined strictly to `squant_scratch`).
- Desktop UI widget views (`QNT` iframe chrome, notebook bridge, `WIDGETS` control-bar UI inside `apps/desktop/**`) and the four Sentinel JupyterLab extension **sources** (theme, bridge, SQQ, app) — `SPEC-0016`. *(A2)*
- The SQQ language, field catalog, function registry and universe engine (`SPEC-0015`); projects, app publishing, scheduling and the project-manifest parser behind `KernelPolicyResolver` (`SPEC-0016`); backtesting/portfolio/risk libraries (`SPEC-0017`); AI assistant and LLM broker (`SPEC-0018`). This Spec only provides the hooks in §4.5–§4.11 they call.
- Remote cloud cluster execution, JupyterLite WASM runtimes, JupyterHub, real-time collaboration (`jupyter-collaboration`), and any language server (`jupyterlab-lsp`, `python-lsp-server` — excluded by Rule S6, §4.12). *(A2)*
- **Marimo**, in any form (dependency, server, file format, conversion or import path). *(A2, owner decision)*
- A native (non-JupyterLab) notebook client or a Rust ZMQ kernel client (ADR-0002 options (b)/(c)); the broker and `sentinel.bridge.v1` are the seams that keep them possible later. *(A2)*

---

## 4. Contracts & Types

`sentinel-squant` MUST depend ONLY on `sentinel-core` within the Cargo workspace (verified by `python3 tools/check_deps.py`), enforce Rules **S1–S6** & **D3–D4**, and maintain strict process & credential isolation.

### 4.1 `uv` Environment Provisioner & Persistent Worker Pool (`src/uv_env.rs`, `src/pool.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VenvProfile {
    Numpy2Default, // venv-numpy2 (modern Arrow/DuckDB/Jupyter stack) (A2)
    Numpy1Legacy,  // venv-numpy1 (optional legacy quant libraries; every library MUST still pass the §4.5 license gate)
}

#[derive(Debug, Clone)]
pub struct WorkerResourceLimits {
    pub max_ram_mb: u64,          // Default: 512 MB (nominal target ~220 MB)
    pub max_cpu_percent: u8,      // Configurable CPU ceiling
    pub execution_timeout_ms: u64,// Hard per-job timeout with forced kill (not applied to interactive kernels, §4.9.3)
    pub max_workers: usize,       // Default: 1..=3 persistent warm workers
}
```

- Uses `uv` CLI to manage isolated layered virtual environments without polluting system Python.
- Maintains warm persistent worker processes communicating over framed binary control IPC; automatically detects worker crashes/segfaults, recycles shared memory segments, and respawns a clean replacement worker without impacting host stability.
- **Resource & Timeout Enforcement:** Applies OS-level memory/CPU ceilings (Windows Job Objects / Unix `setrlimit` & process-group kill) and hard Tokio watchdog timeout killing runaway jobs within `+250 ms` of deadline.
- **Credential Hygiene (Rule S5):** Spawns every worker with `Command::env_clear()` plus a minimal explicit allowlist (`PATH`, `VIRTUAL_ENV`, `SENTINEL_READONLY_DUCKDB`, `SENTINEL_PARQUET_ROOT`, `SENTINEL_SCRATCH_DIR`, `SQUANT_EGRESS_POLICY`, and explicitly session-authorized tokens only). Never logs injected credentials or uncontrolled host env vars. BYOK vault secrets are NEVER injected as environment variables; user code reaches credentialed services only through scoped host services (§4.7).
- *(A2)* **Reusable spawn primitive.** The env-cleared, hook-bootstrapped, Job-Object-confined spawn used for workers is factored as one crate-internal function (`pool::spawn_sandboxed(SandboxSpawn) -> Result<SandboxChild, SQuantError>`) and reused unchanged by the kernel broker (§4.9.4). There is exactly one sandbox implementation, in Rust.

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
  - *(A1)* Both accessors additionally reject `as_of_date` later than the running job's `as_of_ceiling` (§4.6) with `ValueError("as_of_date beyond job ceiling")`. *(A2)* The same rule applies inside Jupyter kernels, whose ceiling is `SQUANT_AS_OF_CEILING` set by the broker (§4.9.4).

### 4.4 Notebook Engine & Declarative `.CMD` Widget Runner (`src/jupyter/**`, `src/dot_widgets.rs`) *(A2: replaces "Local Marimo Integration")*

- **Jupyter loopback supervisor (`QNT`):** `JupyterManager` (§4.9) launches and supervises one `jupyter_server` per role on `127.0.0.1:<ephemeral_port>` with a per-start 256-bit token (never bound to `0.0.0.0`), serving JupyterLab (Studio role) or standalone Voilà (Apps role), with graceful shutdown on `Drop`. Kernels are spawned exclusively by the Rust `KernelBroker` (§4.9.4). Notebooks are `.ipynb` (nbformat ≥ 4.5, stable cell ids) paired with jupytext `py:percent` twins for clean Git diffs and AI review (pairing and commit filters are implemented by SPEC-0016).
- **Headless notebook execution:** `JobKind::Notebook` (§4.6) executes an `.ipynb` inside a pool worker without any server or kernel (schedules, assistant runs, publish dry runs).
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

- Each fingerprint materializes into `<squant_home>/envs/<profile>-<first 16 hex of fingerprint>/` via `UV_PROJECT_ENVIRONMENT` + `uv sync --project <python/squant | External.dir> --frozen --no-dev --extra <layer>…`; environments are immutable once `Ready` and shared by every job, Jupyter server and kernel that names the same fingerprint. *(A2)*
- Provisioning runs ONLY in the Rust host (never inside a worker, server or kernel); package-index access happens only here, on explicit user action or first run, and `offline = true` MUST succeed from a pre-populated uv cache/wheelhouse.
- **License gate (Rule S6):** after install, `python -m squant._runtime.license_audit --env <path> --allowlist python/squant/license-allowlist.toml` (stdlib `importlib.metadata` + scan of `*.dist-info/licenses/**` and bundled-library notices) MUST report zero GPL/AGPL/LGPL packages among `core` and every pre-installed layer, else provisioning fails with `SQuantError::LicenseViolation { package, license }` and the env is deleted. Overlay packages chosen by the user produce `ProvisionEvent::LicenseWarning` instead (user's choice, recorded in the project manifest by `SPEC-0016`).
- *(A2)* **Bundled-npm audit.** The gate additionally parses every `share/jupyter/**/third-party-licenses.json` (and `package.json` `license` fields of prebuilt lab extensions) in the env against the same allowlist. Only the reviewed npm exceptions of §4.12.2 may appear; any other copyleft identifier (GPL/AGPL/LGPL/EPL/MPL/CDDL/SSPL) fails provisioning with `LicenseViolation`. A dual-licensed package passes only through its recorded election (e.g. `dompurify` → Apache-2.0).
- *(A2)* **Pre-installed layers owned by this Spec:** `core` (M1) and **`jupyter`** (M2: JupyterLab, jupyter_server, ipykernel, ipywidgets, jupytext, Voilà, nbformat, nbclient, debugpy — exact list and licences in §4.12.1).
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
    /// (A2, replaces `NotebookScript`) Headless `.ipynb` execution in a pool worker — no server, no kernel,
    /// no ZMQ. Code cells run in order in an in-process `IPython.core.interactiveshell.InteractiveShell`;
    /// the first cell tagged `parameters` is followed by an injected cell built from `args_json`
    /// (papermill semantics); markdown and raw cells are skipped; a cell error stops execution and yields
    /// `JobExit::Error { kind: "CellError", message: "<cell id>: <exception>" }`. When `save_executed`,
    /// the executed notebook (outputs included) is written to the job's scratch `artifacts/`.
    /// Widgets do not render headless (their constructors run; display is a no-op).
    Notebook { notebook: std::path::PathBuf, save_executed: bool }, // relative `.ipynb`, MUST stay inside project_root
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
- Python side: `squant._runtime.job.context()` exposes `job_id`, `as_of_ceiling`, `project_root`, `progress(pct, msg)` and `emit(output_id, table)`; `emit` of > 1,000 rows MUST use Arrow shared memory (§4.2). *(A2)* Inside `JobKind::Notebook` the same `context()` is available to cell code, so a notebook can `emit` outputs and report progress.
- Workers are reused across jobs only when the next job names the same `EnvFingerprint`; module state is reset between jobs of different projects (fresh worker if the job's `project_root` differs from the worker's last project). *(A2)* A `Notebook` job always runs in a fresh `InteractiveShell` namespace.
- *(A2)* `JobKind::Notebook` needs only `nbformat` and `ipython`, which M1 adds to the `core` layer (both BSD-3-Clause, §4.12.1), so headless notebooks work without the `jupyter` layer.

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
- *(A2)* Jupyter kernels reach the same host services through a per-kernel channel (§4.9.4); `HostCallContext.job_id` then carries the kernel's synthetic `JobId` (high bit set, never reused) and `project_id` is the project resolved by the broker. The `jupyter_server` process itself has **no** host channel and no host services.

### 4.8 *(A1)* Per-Job Network Egress Policy (`src/egress.rs`, `python/squant/src/squant/_runtime/sitecustomize.py`)

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkPolicy {
    Denied,                  // default for every job and every Jupyter kernel (A2)
    AllowList(Vec<EgressRule>), // explicit, per project (set by SPEC-0016 project manifest)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressRule { pub host: String /* exact host or `*.suffix`, no IP ranges */, pub port: u16 }

/// (A2) Which audit-hook profile `sitecustomize` installs (env `SQUANT_HOOK_PROFILE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookProfile {
    Worker,                         // jobs: egress rules only (unchanged A1 behaviour)
    Server,                         // jupyter_server / Voilà: loopback-only sockets + ALL process creation denied
    Kernel { allow_subprocess: bool }, // ipykernel: egress rules + process creation denied unless the project opts in
}
```

- Enforcement (defense in depth): (1) `env_clear()` removes proxy variables; (2) the env's `sitecustomize` installs a PEP 578 audit hook **before any user code** that rejects `socket.connect`, `socket.connect_ex`, `socket.sendto`, `socket.getaddrinfo` and `socket.bind` on non-loopback addresses unless the target matches the frozen `SQUANT_EGRESS_POLICY`; audit hooks cannot be removed from Python; (3) on Linux, when unprivileged user namespaces are available and the policy is `Denied`, workers start in a fresh network namespace.
- *(A2)* **Jupyter processes.** The `jupyter_server` (Studio and Apps roles) and every kernel run with `NetworkPolicy::Denied` unless the kernel's project policy says otherwise (the server is always `Denied`). Both may `bind` only `127.0.0.1` (HTTP/WebSocket for the server, ZMQ channels for kernels). The `Server` profile additionally rejects the audit events `subprocess.Popen`, `os.system`, `os.exec`, `os.spawn`, `os.posix_spawn`, `os.startfile` and `os.fork` (the server never needs to create processes: kernels are spawned by Rust, §4.9.4). The `Kernel` profile rejects the same events unless `allow_subprocess = true` (a per-project opt-in owned and badged by SPEC-0016). Every denial raises `PermissionError` in Python and is logged host-side (event name only).
- Residual risk (documented, accepted): native extensions issuing raw syscalls can bypass (2) and the process-creation hook on Windows/macOS — including libzmq, which opens its loopback sockets natively by design; this is why BYOK secrets are never present in workers, kernels or the server (§4.1, §4.7, §4.9.8).

### 4.9 *(A2)* Jupyter Server Supervisor & Kernel Broker (`src/jupyter/**`, `python/squant/src/squant/_runtime/jupyter/**`) — *replaces the A1 "Marimo Launch & Session Contract"*

#### 4.9.1 Process topology

```
Tauri host (Rust)
 ├─ JupyterManager ──spawns──▶ jupyter_server role=Studio (127.0.0.1:<ephemeral>, root_dir=<projects_root>, JupyterLab + Voilà preview)
 │      env_clear + Job Object (server cap) + HookProfile::Server
 │      ▲ named pipe \\.\pipe\squant-broker-<random> / UDS (provisioner RPC, nonce-authenticated)
 ├─ KernelBroker ──spawns──▶ ipykernel per notebook (pool::spawn_sandboxed, own Job Object,
 │                            SQUANT_HOST_CHANNEL + per-kernel nonce, project NetworkPolicy, HookProfile::Kernel)
 ├─ JupyterManager ──spawns (on demand)──▶ jupyter_server role=Apps (standalone Voilà, root=<squant_home>/registry/apps, no Lab)
 └─ WebView ── SPEC-0016 sandboxed <iframe> pointing at a SecretUrl
```

One server per role per Sentinel instance; kernels are per notebook (JupyterLab default) and shared-capped across roles. The project — and with it the network policy, limits, host-service allowlist, `as_of` ceiling and subprocess opt-in — is resolved **by Rust** from the kernel's canonicalized `cwd` through `KernelPolicyResolver`; the frontend never supplies it.

#### 4.9.2 Rust contract (`src/jupyter/{mod,manager,broker,kernelspec,server_config,secret_url,policy}.rs`)

```rust
/// URL carrying a 256-bit token; `Debug`/`Display` print "[REDACTED]"; never serialized, logged or persisted.
pub struct SecretUrl(/* private */ String);
impl SecretUrl {
    pub fn expose(&self) -> &str;          // the only accessor; call sites are reviewed
    pub fn origin(&self) -> String;        // "http://127.0.0.1:<port>" (no token) — safe to log
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JupyterServerRole { Studio, Apps } // Lab + Voilà-preview rooted at projects_root | standalone Voilà rooted at registry/apps

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JupyterView {
    Lab { path: Option<std::path::PathBuf> },        // root-relative notebook to open (Studio role)
    VoilaPreview { notebook: std::path::PathBuf },   // Studio role
    App { name: String, version: String },           // Apps role, immutable registry snapshot
}

#[derive(Debug, Clone)]
pub struct JupyterHostConfig {
    pub squant_home: std::path::PathBuf,             // <squant_home>/jupyter/{config,data,runtime} live here
    pub projects_root: std::path::PathBuf,
    pub app_registry_root: std::path::PathBuf,       // <squant_home>/registry/apps
    pub frame_ancestors: Vec<String>,                // "http://tauri.localhost", "tauri://localhost" (+ "http://localhost:1420" in dev builds only)
    pub max_kernels: u8,                             // default 4, shared across roles, hard max 8
    pub kernel_idle_cull: std::time::Duration,       // default 30 min
    pub studio_idle_shutdown: std::time::Duration,   // default 15 min without a live Studio session
    pub apps_idle_shutdown: std::time::Duration,     // default 10 min
    pub server_limits: WorkerResourceLimits,         // default max_ram_mb = 300, 1 process (the server spawns nothing)
}

#[derive(Debug, Clone)]
pub struct JupyterLaunch {
    pub role: JupyterServerRole,
    pub view: JupyterView,                           // MUST match the role
    pub env: EnvFingerprint,                         // MUST contain the `jupyter` layer, else `JupyterUnavailable`
}

/// One view handle (one iframe). Servers are reference-counted by live sessions.
pub struct JupyterSession {
    pub session_id: u64,
    pub server_id: u64,
    pub role: JupyterServerRole,
    pub port: u16,
    pub url: SecretUrl,                              // view URL incl. token; fresh per launch
}

#[derive(Debug, Clone)]
pub struct JupyterSessionInfo { pub session_id: u64, pub server_id: u64, pub role: JupyterServerRole, pub port: u16, pub view: JupyterView }

/// Kernelspec written by Rust into <squant_home>/jupyter/data/kernels/<name>/kernel.json.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KernelSpecRef { pub name: String }        // ^squant-(numpy2|numpy1)-[0-9a-f]{16}$

#[derive(Debug, Clone)]
pub struct KernelInfo {
    pub kernel_id: String,                           // Jupyter kernel UUID
    pub pid: u32,
    pub role: JupyterServerRole,
    pub project_id: String,                          // or "app:<NAME>@<version>" for the Apps role
    pub spec: KernelSpecRef,
    pub network: NetworkPolicy,
    pub started_at: jiff::Timestamp,
    pub rss_mb: u64,
}

/// Resolved by Rust from a canonical kernel cwd. Implemented by SPEC-0016 over `squant.toml` / `squant-app.toml`;
/// this Spec ships `DenyAllResolver` (default: every spawn denied) and test fixtures.
#[derive(Debug, Clone)]
pub struct KernelPolicy {
    pub project_id: String,
    pub network: NetworkPolicy,
    pub limits: WorkerResourceLimits,                // clamped to the pool maxima by the broker
    pub host_services: std::collections::BTreeSet<String>,
    pub as_of_ceiling: jiff::Timestamp,
    pub allow_subprocess: bool,
}
pub trait KernelPolicyResolver: Send + Sync + 'static {
    /// `cwd` is already canonicalized and inside `projects_root` or `app_registry_root`; `None` => spawn denied.
    fn resolve(&self, role: JupyterServerRole, cwd: &std::path::Path) -> Result<Option<KernelPolicy>, SQuantError>;
}

impl JupyterManager {
    pub fn new(cfg: JupyterHostConfig, pool: &WorkerPool, policy: std::sync::Arc<dyn KernelPolicyResolver>) -> Result<Self, SQuantError>;
    /// Starts the role's server if needed (idempotent per role), waits for `/api/status`, returns a fresh view session.
    pub async fn launch(&self, launch: JupyterLaunch) -> Result<JupyterSession, SQuantError>;
    /// Releases one view. The server stops after its role's idle shutdown once no session is live.
    pub async fn stop(&self, session_id: u64) -> Result<(), SQuantError>;
    pub fn sessions(&self) -> Vec<JupyterSessionInfo>;
    /// Stops the role's server immediately: kills its kernels, deletes their connection files, frees the port.
    pub async fn stop_server(&self, role: JupyterServerRole) -> Result<(), SQuantError>;
    pub fn kernels(&self) -> Vec<KernelInfo>;
    pub async fn interrupt_kernel(&self, kernel_id: &str) -> Result<(), SQuantError>; // SetEvent on Windows, SIGINT on Unix
    pub async fn kill_kernel(&self, kernel_id: &str) -> Result<(), SQuantError>;
    /// Writes one broker-backed kernelspec per installed env containing the `jupyter` layer; removes stale ones.
    pub async fn sync_kernelspecs(&self, installed: &[(VenvProfile, EnvFingerprint)]) -> Result<Vec<KernelSpecRef>, SQuantError>;
}

/// Wire protocol on \\.\pipe\squant-broker-<random> (UDS `<squant_home>/jupyter/runtime/broker-<random>.sock`, mode 0600, on Unix):
/// u32-LE length-prefixed JSON control frames (<= 64 KiB). First client frame = the 256-bit server nonce (hex);
/// a wrong nonce closes the pipe and logs `BrokerAuthFailed`. Only the server's provisioner speaks it.
pub enum BrokerRequest {
    Spawn { kernel_id: String, kernel_name: String, cwd: std::path::PathBuf, connection_file: std::path::PathBuf },
    Poll { kernel_id: String },
    Wait { kernel_id: String },
    Signal { kernel_id: String, signal: KernelSignal },
    Kill { kernel_id: String },
}
pub enum KernelSignal { Interrupt, Terminate }
pub enum BrokerReply { Spawned { pid: u32 }, Status { exit_code: Option<i32> }, Ok, Denied { reason: String } }

pub struct KernelBroker { /* owned by JupyterManager; one per Sentinel instance, shared by both roles */ }
impl KernelBroker {
    pub async fn spawn(&self, role: JupyterServerRole, req: BrokerRequest) -> Result<BrokerReply, SQuantError>;
}

// New SQuantError variants (A2): JupyterUnavailable, TooManySessions, KernelOutsideProject, BrokerAuthFailed, PairDesync
// (`PairDesync` is raised by SPEC-0016's VCS; declared here so the error enum stays single-owner).
```

- At most **`max_kernels` = 4** concurrent kernels (configurable, hard max 8) across both roles; the fifth `Spawn` is refused with `TooManySessions` (JupyterLab shows "kernel failed to start"). At most one server per role; at most 8 live view sessions.
- `stop`/`stop_server`/`Drop` terminate kernels before the server, delete connection files and release ports; a crashed server is restarted on the next `launch` (its kernels are killed first, never orphaned: Job Object `KILL_ON_JOB_CLOSE`).

#### 4.9.3 `jupyter_server` hardening (`python/squant/share/jupyter/etc/jupyter/jupyter_server_config.d/squant.json` + per-launch values from Rust)

Static settings ship in the wheel; per-launch values (port, root dir, frame ancestors, allowed kernelspecs, parent origins) are written by Rust to `<squant_home>/jupyter/runtime/server-<id>/launch.json` (user-only ACL, deleted on stop) and passed with `--config`; the token is passed **only** in the server's environment (`JUPYTER_TOKEN`), never on argv or disk.

| Setting | Value | Why |
|---|---|---|
| `ServerApp.ip` / `port` / `port_retries` | `127.0.0.1` / chosen by Rust / `0` | Loopback only; Rust probes `/api/status` with the token. |
| `IdentityProvider.token` (via `JUPYTER_TOKEN`) | 256-bit random, per server start | `ServerApp.token` is deprecated in favour of `IdentityProvider.token`. |
| `ServerApp.allow_remote_access` / `local_hostnames` | `False` / `["127.0.0.1"]` | Host-header check against DNS rebinding. |
| `ServerApp.allow_unauthenticated_access` | `False` | Every endpoint requires auth. |
| `ServerApp.disable_check_xsrf` | **`False`** (never changed) | Token-authenticated requests already skip XSRF; the common `disable_check_xsrf=True` iframe recipe is forbidden. |
| `ServerApp.terminals_enabled` | `False`; `jupyter_server_terminals` jpserver extension disabled | No terminals. The real guard is the broker + `HookProfile::Server`. |
| `ServerApp.jpserver_extensions` | enable only `jupyterlab`, `jupyterlab_jupytext`, `voila` (Studio: preview), `squant_jupyter`; set `jupyter_lsp`, `jupyter_server_terminals`, `notebook_shim`, `jupyter_server_fileid`, `jupyter_server_ydoc` to `False` | Lean server (≈ 92 MB, 2.1 s start measured vs ≈ 100 MB, 5.1 s all-on). |
| `LabApp.extension_manager` | `"readonly"` | No package installs from the UI (no pip, no PyPI). |
| `LabApp.news_url` / `LabApp.check_for_updates_class` | `None` / `jupyterlab.handlers.announcements.NeverCheckForUpdate` | No outbound feed or update checks. |
| `KernelSpecManager.ensure_native_kernel` / `allowed_kernelspecs` | `False` / the set returned by `sync_kernelspecs` | Only broker-backed kernelspecs are visible. |
| `KernelProvisionerFactory.default_provisioner_name` | `"squant-broker"` | A stray kernelspec without metadata still goes through the broker. |
| `ContentsManager.allow_hidden` / `FileContentsManager.delete_to_trash` | `False` / `True` | Hides `.git/`, `.squant/`; matches `studio.project.delete_to_trash`. |
| `MappingKernelManager.cull_idle_timeout` / `cull_interval` / `cull_connected` | `1800` / `60` / `False` | Returns RAM from abandoned kernels. |
| `ServerApp.tornado_settings.headers["Content-Security-Policy"]` | `frame-ancestors <JupyterHostConfig.frame_ancestors>; default-src 'self'; connect-src 'self' ws://127.0.0.1:<port>; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline' ['unsafe-eval' only if spike S-M2-4 proves it necessary]; font-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'` | Allows embedding only by Sentinel's own origins; `default-src`/`connect-src 'self'` enforce **no CDN at runtime** (blocks widget-manager unpkg fallbacks and Voilà's cdnjs MathJax default). |
| `etc/jupyter/labconfig/page_config.json` | `{"appendToken": "true", "disabledExtensions": {…}, "sentinelParentOrigins": [<frame_ancestors>]}` | WebSocket token without relying on cross-site cookies; disabled plugins: extension manager, terminal, announcements, hub, logo, help links, about dialog, theme menu (exact IDs = spike S-M2-11; this file is owned here, SPEC-0016 M3's branding scan verifies it and reports missing IDs as errata). |
| Voilà (both roles) | `strip_sources=True`, `show_tracebacks=False`, `file_allowlist` = app snapshot files only, local MathJax, `preheat_kernel` = 1 on the Apps role | Code-hidden apps; no CDN. |
| Server environment | `env_clear()` + `JUPYTER_CONFIG_DIR`, `JUPYTER_DATA_DIR`, `JUPYTER_RUNTIME_DIR`, `JUPYTER_PATH` (all under `<squant_home>/jupyter/`), `JUPYTER_PLATFORM_DIRS=1`, `JUPYTER_TOKEN`, `SQUANT_BROKER_PIPE`, `SQUANT_BROKER_NONCE`, `SQUANT_EGRESS_POLICY=denied`, `SQUANT_HOOK_PROFILE=server` | Isolates from any user-global Jupyter config, kernelspecs and extensions. |
| Server process confinement | own Job Object: `server_limits.max_ram_mb` (300), `ACTIVE_PROCESS` limit 1, `KILL_ON_JOB_CLOSE` | The server cannot create processes even through native code paths that bypass the audit hook. |

Launch: `{env}/python[.exe] -m squant._runtime.jupyter.server --role studio|apps --config <launch.json>` — a thin wrapper that asserts the hook profile is active, sets `WindowsSelectorEventLoopPolicy` on Windows, then calls `LabApp.launch_instance()` (Studio) or `Voila.launch_instance()` (Apps). The base interpreter is spawned directly (not the venv `Scripts\*.exe` shim, which costs ≈ 12 MB per process).

#### 4.9.4 Kernel broker (`src/jupyter/broker.rs`, `python/squant/src/squant/_runtime/jupyter/{provisioner,broker_client,kernel}.py`)

- **Provisioner (`SquantBrokerProvisioner(KernelProvisionerBase)`, entry point `jupyter_client.kernel_provisioners: squant-broker`).** `pre_launch` calls `super().pre_launch()` (ports, connection info, HMAC key), forces `ip = "127.0.0.1"`, `transport = "tcp"`, then **drops** the `env` jupyter_client built and sends only `{kernel_id, kernel_name, cwd, connection_file}`. `launch_kernel(cmd)` sends `Spawn`; `poll`/`wait`/`send_signal`/`kill`/`terminate` are broker RPCs; `get_provisioner_info` persists only `kernel_id`. The provisioner holds no process handle and cannot spawn.
- **Broker steps for `Spawn`:**
  1. Verify the request arrived on an authenticated pipe of the role's server; canonicalize `cwd`; it MUST lie inside `projects_root` (Studio) or `app_registry_root` (Apps), else `Denied` + `KernelOutsideProject`.
  2. `KernelPolicyResolver::resolve(role, cwd)`; `None` → `Denied`. Clamp `limits` to the pool maxima.
  3. Enforce `max_kernels` → `TooManySessions`.
  4. Read the connection file; reject unless `ip == "127.0.0.1"`, `transport == "tcp"`, `signature_scheme == "hmac-sha256"` and the key is ≥ 256 bits. The runtime dir `<squant_home>/jupyter/runtime/` has a user-only ACL (0700 on Unix).
  5. **Ignore `cmd` and the kernelspec argv on disk**; rebuild argv from the kernelspec Rust wrote: `[<env python>, -m, squant._runtime.jupyter.kernel, -f, <connection_file>]` — a tampered `kernel.json` cannot inject a command.
  6. Spawn through `pool::spawn_sandboxed` with the §4.1 env allowlist plus `SQUANT_HOST_CHANNEL` + a fresh 256-bit nonce, `SQUANT_AS_OF_CEILING`, `SQUANT_EGRESS_POLICY` (project policy), `SQUANT_HOOK_PROFILE=kernel` (+ `allow_subprocess`), `JPY_PARENT_PID` (inheritable handle to the broker process) and, on Windows, `JPY_INTERRUPT_EVENT` (inheritable Win32 event created by the broker).
  7. Assign a new Job Object: `KILL_ON_JOB_CLOSE`, `JOB_OBJECT_LIMIT_PROCESS_MEMORY` = `limits.max_ram_mb`, CPU rate = `max_cpu_percent`, `ACTIVE_PROCESS` = 1 unless `allow_subprocess` (then 16).
  8. Run an RSS watchdog; on breach the kernel is killed (`MemoryExceeded` logged; JupyterLab shows "kernel died", restartable).
- **Kernel entry (`squant._runtime.jupyter.kernel`)** asserts the `sitecustomize` hooks are active (re-installs them idempotently if `-I` mode skipped `sitecustomize`, spike S-M2-5), installs the magics of §4.9.6, connects `SQUANT_HOST_CHANNEL`, then calls `IPKernelApp.launch_instance()`. `sq.*` APIs (host services, shared-memory Arrow, `as_of` ceiling, scratch) behave identically in kernels and jobs.
- **Limits.** Interactive kernels obey RAM/CPU limits, idle culling (30 min) and the RSS watchdog; `execution_timeout_ms` does not apply to interactive kernels (a long cell is legitimate) — it still applies unchanged to every job, including `JobKind::Notebook`.
- **Generated `kernel.json`** (by `sync_kernelspecs`): `{"argv": [...§step 5...], "display_name": "Python 3 (sandboxed)", "language": "python", "interrupt_mode": "signal", "env": {}, "metadata": {"kernel_provisioner": {"provisioner_name": "squant-broker", "config": {"env_fingerprint": "<64 hex>"}}, "debugger": true}}`. When more than one env is installed the display name gains a suffix ` · <profile> · <fp8>`.

#### 4.9.5 Windows specifics

- **Interrupt.** `ipykernel` 7.x does not support message-mode interrupt on Windows, so kernelspecs use `"interrupt_mode": "signal"`; the broker implements `Signal { Interrupt }` as `SetEvent(JPY_INTERRUPT_EVENT)`, which ipykernel's parent poller turns into `KeyboardInterrupt`. `Terminate` → Job Object termination.
- **ZMQ transport** is TCP on 127.0.0.1 (the ipc transport is unavailable on Windows); the guard against other local processes is the HMAC-SHA256 key in the user-only connection file, deleted on kernel exit.
- **Event loop.** The server wrapper sets `WindowsSelectorEventLoopPolicy` (pyzmq's Proactor warning).

#### 4.9.6 In-kernel guards and magics (`python/squant/src/squant/_runtime/jupyter/magics.py`)

- `%pip`, `%conda`, `%mamba`, `%uv` and `%sq install` are replaced by an error that points to Studio → Environment (SPEC-0016 `studio.env.*`); packages come only from §4.5.
- `!cmd`, `%sx`, `%%bash`, `%%script`, `%%cmd`, `%%powershell` are denied unless the project opts in (`allow_subprocess`), in addition to the audit hook.
- **`%%sqq [as_of=<RFC 3339>] [adjust=<mode>] [-> <var>]`** cell magic: compiles and runs the cell body as SQQ through host service `query` (SPEC-0015); `as_of` is mandatory (in the magic line or the SQQ text, Rule D3); the result is an Arrow-backed table bound to `<var>` (default `_sqq`) and displayed. The magic name is fixed by owner decision 2.

#### 4.9.7 Lab-extension build pipeline (`python/squant/js/{package.json,package-lock.json,tsconfig.base.json,scripts/**,fixtures/**}`)

- npm workspace with `"workspaces": ["packages/*", "fixtures/*"]`; Node is a **build-time-only** dependency (CI and dev machines), never shipped. Extensions are built as **prebuilt (federated) lab extensions** with the JupyterLab extension builder matching the pinned JupyterLab (exact tool/package names recorded by spike S-M2-7) and copied into the wheel's `share/jupyter/labextensions/@sentinel/<name>/` by `scripts/build-labextensions.mjs`; there is no `jupyter lab build` at runtime. The build output is git-ignored and produced in CI.
- **Pre-declared devDependencies** (exact pins matching the pinned JupyterLab 4.x minor): `@jupyterlab/application`, `@jupyterlab/apputils`, `@jupyterlab/notebook`, `@jupyterlab/docregistry`, `@jupyterlab/settingregistry`, `@jupyterlab/ui-components`, `@jupyterlab/builder`, `@lumino/widgets`, `@lumino/signaling`, `@lumino/coreutils`, `typescript`, `@fontsource-variable/inter` (OFL-1.1) and the approved code font `@fontsource/jetbrains-mono` (OFL-1.1, owner decision (c); exact pin, licence re-checked in the PR). SPEC-0016 M3 adds packages under `js/packages/**` that use **only** these dependencies; a missing dependency is an Architect amendment, not an edit by SPEC-0016.
- `scripts/third-party-licenses.mjs` writes `third-party-licenses.json` for every built extension; the §4.5 gate audits it.
- `fixtures/hello-ext/` is a minimal extension proving the pipeline (built, installed into a provisioned env, listed as enabled by `jupyter labextension list` run inside a job).

#### 4.9.8 Security properties kept, and residual risks introduced by Jupyter

| SPEC-0009 property | Status under Jupyter | Residual risk & mitigation |
|---|---|---|
| Single sandbox implementation (env allowlist, hooks, Job Object, nonce) | **Kept**: kernels spawn only through `pool::spawn_sandboxed`; the server cannot spawn (hook + `ACTIVE_PROCESS` = 1). | — |
| Loopback-only, token-authenticated notebook server | **Kept**: `127.0.0.1`, 256-bit token, host check, XSRF on, CSP `frame-ancestors` limited to Sentinel origins. | Token reaches the WebView only as a `SecretUrl` fetched immediately before `iframe.src` (SPEC-0016). |
| Kernel channels | **New surface**: ZMQ TCP ports on 127.0.0.1 are reachable by any local process. | Guarded only by the 256-bit HMAC key in a user-only connection file deleted on exit. A same-user process that reads the file can run code in the kernel — equivalent to that user running Python directly; no secrets are in kernels. Accepted. |
| Hard interrupt | **Weakened on Windows**: message-mode interrupt unsupported by ipykernel. | Signal mode via the broker's inheritable event (`SetEvent`); test requires `KeyboardInterrupt` within 1 s; fallback is kill + restart from Lab. |
| Audit-hook egress & process-creation denial | **Kept with the existing residual**: native code (incl. libzmq) bypasses PEP 578 hooks on Windows/macOS. | No secrets in server/kernels/workers; Job Object `ACTIVE_PROCESS` limits block native process creation in the server and (default) kernels; Linux network namespace for `Denied` kernels where available. |
| No package installs from user code | **Kept**: `extension_manager = readonly`, `%pip`-family magics replaced, non-loopback sockets denied. | — |
| `as_of` ceiling, read-only data, scratch | **Kept** identically in kernels (`SQUANT_AS_OF_CEILING`, same SDK). | — |
| Tauri IPC unreachable from user code | **Kept in principle** (cross-origin iframe, no `remote` capability). | Verified by SPEC-0016 M3 spike S-M3-3 on WebView2. |

### 4.10 *(A1)* Per-Project Scratch Store (`src/scratch.rs`, `python/squant/src/squant/scratch.py`)

- Layout: `<squant_scratch>/<project_id or "_session">/scratch.duckdb` + `artifacts/`; default quota **2,048 MB** per project (configurable); exceeding it fails the write with `SQuantError::ScratchQuotaExceeded` → Python `OSError`.
- `sq.scratch()` returns a read-write DuckDB connection to the scratch DB with the production DuckDB attached as `prod` via `ATTACH … (READ_ONLY)`; any write against `prod` fails deterministically. *(A2)* Kernels of the same project share that project's scratch store with its jobs.

### 4.11 *(A1)* Frozen `DotWidgetSpec` (`src/dot_widgets.rs`, `python/squant/src/squant/widgets.py`)

```rust
pub struct DotWidgetSpec {
    pub name: String,            // `^[A-Z][A-Z0-9_]{1,15}$`, invoked as `.NAME`
    pub title: String,
    pub params: Vec<ParamSpec>,
    pub outputs: Vec<OutputSpec>,
    pub refresh: RefreshPolicy,
    pub run_label: Option<String>, // (A2) control-bar run button label, <= 12 chars (e.g. "GO", "Refresh"); default "Run"
}
pub struct ParamSpec {
    pub id: String, pub label: String, pub kind: ParamKind, pub default_json: Option<String>, pub required: bool,
    pub group: Option<String>,   // (A2) accordion section title in the control bar; None = top row
}
pub enum ParamKind {
    Text { max_len: u16 }, Number { min: Option<f64>, max: Option<f64>, step: Option<f64> },
    Integer { min: Option<i64>, max: Option<i64> }, Bool, Date, Timestamp,
    Enum { choices: Vec<String> }, Figi, Universe, AsOf,
}
pub struct OutputSpec {
    pub id: String, pub kind: OutputKind,
    pub title: Option<String>,        // (A2)
    pub tab: Option<String>,          // (A2) outputs sharing a tab label render in one function tab; None = main view
    pub select_param: Option<String>, // (A2) a row/cell/point click sets this param (row key) and re-runs the app
}
pub enum OutputKind { Table, TimeSeries, Scatter, Heatmap, Histogram, BoxPlot, Kpi, Text, Bar, Line, Radar, Choropleth } // (A2) last four added
pub enum RefreshPolicy { Manual, OnParamChange, IntervalSeconds(u32) /* >= 60 */ }
```

- Python declaration: `@sq.widget(name="VOLARB", title=..., params=[...], outputs=[...], refresh=..., run_label=None)`; the runner validates parameters against the spec BEFORE dispatching user code and serializes the spec to JSON (control-plane, never rows).
- *(A2)* The new fields are optional with serde defaults, so a spec serialized without them deserializes unchanged. `select_param` MUST name a declared param. `Bar` = categorical bars (grouped/stacked, optionally signed), `Line` = numeric-x lines (e.g. KDE curves), `Radar` = ≤ 12 axes × ≤ 8 series, `Choropleth` = ISO-3166 alpha-3 keyed values. Renderers for these four belong to SPEC-0016; `Scatter`/`Heatmap`/`Histogram`/`BoxPlot` stay SPEC-0017's.

### 4.12 *(A2)* Jupyter-Layer Licence Audit (Rule S6)

Resolved 2026-12-08 on Windows (CPython 3.12.10) from PyPI; metadata read via `importlib.metadata`, bundled npm licences read from every `share/jupyter/**/third-party-licenses.json` (23 files). Versions are the resolver's picks; `uv.lock` pins them exactly and the gate re-audits the resolved env.

#### 4.12.1 Python packages

| Package | Version | Layer | Licence | Note |
|---|---|---|---|---|
| `nbformat` | 5.11.1 | core (M1) | BSD-3-Clause | headless `JobKind::Notebook`; → `fastjsonschema`, `jupyter_core`, `traitlets` (BSD/MIT) |
| `ipython` | 9.19.1 | core (M1) | BSD-3-Clause | headless `InteractiveShell`; → `prompt_toolkit`, `jedi` 0.20.2 (MIT), `parso` 0.8.8 (MIT), `pygments` (BSD-2), `stack_data`, `decorator`, `matplotlib-inline` (BSD-3) |
| `jupyterlab` | 4.6.7 | jupyter | BSD-3-Clause | requires `jupyter-server>=2.19`, `jupyter-builder` (build-time), `jupyter-lsp` (installed, **disabled**), `httpx`, `ipykernel!=6.30.0` |
| `jupyter_server` | 2.21.1 | jupyter | BSD-3-Clause | hard-depends on `terminado` (BSD-2) and `jupyter_server_terminals` (BSD-3): installed, disabled |
| `jupyterlab_server` | 2.29.0 | jupyter | BSD-3-Clause | → `babel` BSD-3, `json5` Apache-2.0, `requests` Apache-2.0 → **`certifi` MPL-2.0 ⚠ (approved exception)** |
| `jupyter_client` | 8.10.0 | jupyter | BSD-3-Clause | provisioner API |
| `jupyter_core` | 5.9.1 | jupyter | BSD-3-Clause | |
| `ipykernel` | 7.4.0 | jupyter | BSD-3-Clause | → `debugpy` 1.8.22 MIT, `psutil` BSD-3, `comm` BSD-3, `nest-asyncio2` BSD |
| `pyzmq` | 27.3.0 | jupyter | BSD-3-Clause | **libzmq statically linked** (`_zmq.pyd`); wheel ships `LICENSE.zeromq.txt` (**MPL-2.0 ⚠, existing exception, re-attributed from marimo to ipykernel**), `LICENSE.libsodium.txt` (ISC), `LICENSE.tornado.txt` |
| `tornado` | 6.6.2 | jupyter | Apache-2.0 | |
| `jupyter-events` | 0.12.1 | jupyter | BSD-3-Clause | → `jsonschema[format-nongpl]` → **`fqdn` 1.6.0 MPL-2.0 ⚠ (approved exception)**, `isoduration` ISC, `arrow` Apache-2.0, `rfc3339-validator`/`rfc3986-validator` MIT, `rfc3987-syntax` MIT → `lark` MIT, `uri-template` MIT, `webcolors` BSD-3, `jsonpointer` BSD-3; `python-json-logger` BSD-2 |
| `httpx` / `httpcore` / `anyio` / `h11` | 0.29.0 / 1.0.9 / 4.16.0 / 0.16.0 | jupyter | BSD-3 / BSD-3 / MIT / MIT | `httpx` → `certifi` ⚠ |
| `nbclient` / `nbconvert` | 0.11.0 / 7.17.2 | jupyter | BSD-3-Clause ×2 | → `bleach` 6.4.0 Apache-2.0, `tinycss2` BSD-3, `webencodings` BSD, `mistune` 3.4.0 BSD-3, `pandocfilters` 1.5.1 BSD-3, `beautifulsoup4` 4.15.0 MIT → `soupsieve` MIT, `defusedxml` PSF-2.0, `jupyterlab_pygments` BSD-3. No `docutils`, no `text-unidecode` |
| `ipywidgets` / `widgetsnbextension` / `jupyterlab_widgets` | 8.1.9 / 4.0.16 / 3.0.17 | jupyter | BSD-3-Clause | |
| `voila` | 0.5.13 | jupyter | BSD-3-Clause | → `websockets` BSD-3; `mathjax_url` overridden to the local copy |
| `jupytext` | 1.19.8 | jupyter | MIT | → `markdown-it-py`, `mdit-py-plugins`, `mdurl`, `pyyaml` (MIT); ships the `jupyterlab-jupytext` lab extension |
| `debugpy` | 1.8.22 | jupyter | MIT | Lab debugger, offline |
| `argon2-cffi` (+bindings), `cffi`, `pycparser` | 25.1.0, 26.2.0, 2.1.1, 3.12 | jupyter | MIT, MIT, MIT-0, BSD-3 | |
| `send2trash`, `prometheus_client`, `websocket-client`, `async-lru`, `traitlets`, `platformdirs`, `packaging`, `jinja2`, `markupsafe`, `attrs`, `referencing`, `rpds-py`, `jsonschema-specifications`, `json5`, `typing_extensions` | resolver pins | jupyter | BSD-3, Apache-2.0 AND BSD-2, Apache-2.0, MIT, BSD-3, MIT, Apache-2.0 OR BSD-2, BSD-3, BSD-3, MIT, MIT, MIT, MIT, Apache-2.0, PSF-2.0 | |
| `pywinpty` | 3.1.2 | jupyter (Windows) | MIT | terminado backend, installed, unused |
| `bqplot` / `bqscales` | 0.13.1 / 0.3.7 | viz (SPEC-0015/0017 layer) | Apache-2.0 | → `traittypes` BSD; listed here because its lab extension is audited by this gate |
| `ipydatagrid` | 1.4.0 | viz (SPEC-0015/0017 layer) | BSD-3-Clause | → `py2vega` BSD-3 → `gast` BSD-3 |
| `plotly` / `anywidget` | 7.2.0 / 0.11.0 | viz (SPEC-0015/0017 layer) | MIT / MIT | → `narwhals` MIT, `psygnal` BSD-3 |

**Excluded (MUST NOT be resolvable from `uv.lock`):** `python-lsp-server` 1.15.0 and `jupyterlab-lsp` 5.3.0 (**blocker**: → `docstring-to-markdown` 0.17, LGPL-2.1-or-later; also pulls `black` → `pathspec` MPL-2.0 and `ujson` BSD-3 AND TCL); `jupyter-collaboration` 5.0.4 + `jupyter-server-ydoc` + `pycrdt` + `sqlite-anyio` (licence-clean, out of scope); **`marimo`** and its `docutils` exception (dropped). Completion and inspection come from ipykernel + jedi.

#### 4.12.2 Bundled npm (prebuilt JupyterLab, widget and jupytext extensions)

| Licence | Count | Treatment |
|---|---|---|
| MIT | 434 | allowed (incl. CodeMirror 6 `@codemirror/*`, `@lezer/*`; `khroma` record says UNKNOWN, text is MIT → allowlist entry with the verified text hash) |
| BSD-3-Clause | 377 | allowed (`@jupyterlab/*`, `@lumino/*`, `@jupyter-widgets/*`, `@jupyter/ydoc`) |
| ISC | 72 | allowed |
| BSD-2-Clause | 22 | allowed |
| Apache-2.0 | 16 | allowed |
| `(MPL-2.0 OR Apache-2.0)` | 2 | `dompurify` 3.4.17 — **Apache-2.0 elected** (owner decision (a)) |
| `(CC-BY-4.0 AND OFL-1.1 AND MIT)` | 2 | `@fortawesome/fontawesome-free` 5.15.4 — allowlist entry; attribution notice shipped in the app's third-party notices |
| **EPL-2.0** | 2 | **`elkjs` 0.9.3** inside the JupyterLab core `static/` bundle — **approved reviewed exception** (owner decision (a)): unmodified, exact pin, source location recorded |
| Public Domain | 1 | `jsonify` (only in `jupyter-collaboration`, excluded with it) |

Our own lab extensions (SPEC-0016 M3) add only MIT/BSD/ISC/Apache-2.0/OFL-1.1 dependencies; `@jupyterlab/*` peers are provided by the host bundle.

#### 4.12.3 Reviewed exceptions in `license-allowlist.toml` (all owner-approved; each entry carries an exact version pin, the SPDX id, the unmodified-use statement and a one-paragraph justification)

| Entry | Licence | Ecosystem | Justification (summary) |
|---|---|---|---|
| `libzmq` (bundled in `pyzmq` 27.3.0) | MPL-2.0 | Python wheel | File-level copyleft; unmodified; kernel transport (carried over, re-attributed to ipykernel) |
| `certifi` 2026.x (exact pin) | MPL-2.0 | Python | CA bundle data file; unmodified; unavoidable via `requests`/`httpx` |
| `fqdn` 1.6.0 | MPL-2.0 | Python | Unmodified; unavoidable via `jsonschema[format-nongpl]` in `jupyter-events` |
| `elkjs` 0.9.3 | EPL-2.0 | npm (JupyterLab core bundle) | Weak copyleft; unmodified; compiled into Lab core static assets |
| `dompurify` 3.4.17 | MPL-2.0 OR Apache-2.0 → **Apache-2.0** | npm | Dual licence, election recorded |
| `@fortawesome/fontawesome-free` 5.15.4 | CC-BY-4.0 AND OFL-1.1 AND MIT | npm | Attribution notice required and shipped |

### 4.13 *(A2)* No Rust dependency for the Jupyter protocol

M2 adds no Jupyter/ZMQ Rust crate: the broker speaks only its own pipe protocol and spawns processes. Windows primitives (Job Objects, events, named pipes) come from `windows-sys` (MIT OR Apache-2.0) and `tokio`'s named-pipe support, added in M1 for the worker pool. Future Rust kernel clients (`jupyter-protocol` BSD-3, `zeromq` MIT) are out of scope (ADR-0002 option (c)).

---

## 5. Performance & RAM Budget

- **Warm persistent worker ping / dispatch latency:** **< 5.0 ms** p95 (eliminating 500–1,500 ms ephemeral cold start).
- **100,000 OHLCV bars (6×8 bytes/row, ~4.58 MB Arrow IPC) Rust ↔ Python shared-memory round-trip:** **hard ceiling < 8.33 ms** (design target **~1.83 ms**; benchmarked in `crates/sentinel-squant/benches/arrow_shm_bench.rs`).
- **Worker RAM budget:** Default hard limit `512 MB` configurable (target idle+loaded footprint `~220 MB` within Sentinel's 1,500 MB desktop RAM budget).
- **Runaway job termination:** Infinite-loop / memory-bomb test script MUST be killed cleanly within `timeout + 250 ms` while leaving the worker pool healthy for subsequent jobs.
- *(A1)* **Cold worker spawn** (env already provisioned → `import squant, pyarrow, duckdb` ready): **< 1,500 ms** p95. **Job submit → `Started` (warm):** **< 10 ms** p95. **Host-service round trip** (empty payload, no inputs): **< 1.0 ms** p95. **Egress audit-hook overhead** per allowed loopback `connect`: **< 50 µs**.
- *(A1)* **Offline provisioning** of the `core` layer from a warm uv cache: **< 15 s** on the CI runner.
- *(A2)* **Headless `JobKind::Notebook`** of a 10-cell fixture notebook (no heavy imports) on a warm worker: **< 500 ms** p95 submit → `Finished`.
- *(A2, M2)* **Jupyter server cold start** (env provisioned → `/api/status` OK, lean extensions): **< 3.0 s** p95. **Kernel ready** (broker `Spawn` → `kernel_info_reply`): **< 2.0 s** p95. **Broker spawn RPC overhead** (excluding Python start): **< 50 ms** p95. **Interrupt** of `while True: pass` → `KeyboardInterrupt`: **< 1.0 s**. **Offline provisioning** of the `jupyter` layer from a warm uv cache: **< 45 s** on the CI runner.
- *(A2, M2, owner decision (b))* **Studio RAM budget — 600 MB, measured separately from the unchanged 1,500 MB terminal budget** (`apps/desktop/AGENTS.md` §4 scenario of 12 panels @ 500 tps without `QNT`). One open Studio session = server + one kernel + JupyterLab frontend:

  | Component | Sub-budget (RSS) | Measured basis (2026-12-08, Win11) | Measured by |
  |---|---|---|---|
  | `jupyter_server` (Studio role, lean extensions, ≥ 1 kernel attached) | **≤ 130 MB** | 92 MB idle, 96–101 MB with a kernel | SPEC-0009 M2 |
  | First kernel, fixture workload (`import pandas, numpy, ipywidgets, plotly, bqplot, ipydatagrid` + 100k×6 float frame) | **≤ 150 MB** (idle ≤ 80 MB) | 59.5 MB idle, 107 MB loaded | SPEC-0009 M2 |
  | JupyterLab frontend (cross-site iframe renderer process in WebView2) | **≤ 300 MB** | estimate 150–300 MB (spike S-M3-1) | SPEC-0016 M3 |
  | Headroom (broker pipes, Voilà preview handler, transient) | 20 MB | — | — |
  | **Studio session total** | **≤ 600 MB** | | SPEC-0016 M3 (end-to-end) |

  **Each additional kernel** (same fixture workload) may cost **≤ 150 MB RSS** and is added on top of the 600 MB, so with the cap of 4 kernels a Studio session never exceeds **1,050 MB**. The per-kernel Job Object cap (`max_ram_mb`, default 512 MB) remains the hard safety limit for user workloads; the 150 MB figure is the budget for the fixture workload. The Apps role (Voilà, no Lab frontend) gets **≤ 110 MB** server + **≤ 150 MB** per app kernel, counted per open notebook-app panel and outside the Studio budget.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
# M1 and M2
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant
cargo bench -p sentinel-squant --no-run
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen
uv run --project python/squant --frozen python -m pytest python/squant/tests
uv run --project python/squant --frozen python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml
git diff --stat origin/main -- Cargo.lock python/squant/uv.lock python/squant/js/package-lock.json   # pasted in the PR body (A2)
# M2 only
uv sync --project python/squant --frozen --extra jupyter
uv run --project python/squant --frozen --extra jupyter python -m pytest python/squant/tests/jupyter
npm --prefix python/squant/js ci
npm --prefix python/squant/js run build
uv run --project python/squant --frozen --extra jupyter python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml --npm
cargo test -p sentinel-squant jupyter
cargo bench -p sentinel-squant --bench jupyter_bench
# always last
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

**M1**
- [ ] `python3 tools/check_deps.py` exits `0` confirming `sentinel-squant` depends ONLY on `sentinel-core` (zero `sentinel-providers`, `tauri`, HTTP clients, or in-process `pyo3` host embedding).
- [ ] Integration test proves persistent `uv`-managed worker pool executes sequential jobs with warm dispatch `< 5 ms` p95 and automatically recovers from a simulated worker crash/SIGKILL without crashing Rust.
- [ ] Shared-memory Arrow IPC benchmark + test proves 100,000 OHLCV bars transfer Rust ↔ Python with exact numeric equality in **< 8.33 ms** (zero JSON fallback above 1,000 rows).
- [ ] Read-only enforcement test proves a Python worker attempting to `INSERT`/`UPDATE` the production DuckDB fixture fails deterministically, while writes to `squant_scratch` succeed.
- [ ] Python & Rust contract tests prove `sq.macro(...)` and `sq.prices(...)` reject missing `as_of_date` or missing `adjustment` mode, and never leak future ALFRED CPI vintages (`known_at > as_of_date`).
- [ ] Resource/security tests prove: (a) infinite-loop script is terminated within `timeout + 250 ms`, and (b) unmanaged sensitive host environment variables (e.g., `AWS_SECRET_ACCESS_KEY`, `SENTINEL_UNMANAGED_SECRET`) are stripped via `env_clear()` and invisible inside workers. *(A2: the former clause (c), loopback bind + token auth of the notebook server, is now the first M2 criterion, unchanged in substance.)*
- [ ] `.CMD` widget runner executes a sample declarative dot-widget and returns a valid Arrow IPC `RecordBatch`.
- [ ] *(A1)* Provisioning test (offline, fixture project with zero third-party deps) returns a stable `EnvFingerprint` (identical across two runs; different when a layer or the overlay lock changes), and the license gate rejects a fixture env containing a synthetic `GPL-3.0` dist-info in a pre-installed layer with `SQuantError::LicenseViolation`, while the same package in an overlay yields only `LicenseWarning`; a fixture `PythonProject::External` (path-depending on `squant`) provisions with its own allowlist and a distinct fingerprint.
- [ ] *(A1)* Job API test proves `submit`/`next_event`/`cancel` semantics and all `JobExit` variants (`Ok`, `Error`, `Timeout`, `MemoryExceeded`, `Cancelled`, `WorkerCrashed`); `Interactive` jobs dispatch before queued `Batch` jobs; `sq.prices(..., as_of_date=ceiling + 1 day)` raises inside a job with that ceiling; the same `seed` yields bit-identical `numpy.random` output across two runs; a second pool built with `WorkerPool::new` honours its own maxima and `idle_shutdown`; `read_batch` decodes a 100,000-row `Output` with exact equality.
- [ ] *(A2, replaces the `NotebookScript` coverage)* `JobKind::Notebook` test: a fixture `.ipynb` with a `parameters`-tagged cell runs headless with overrides from `args_json`; `context().emit` from a cell produces a 100,000-row `Output` via shared memory; a raising cell yields `JobExit::Error { kind: "CellError", .. }` naming the cell id; `save_executed` writes the executed notebook to scratch `artifacts/`; `timeout + 250 ms` kill applies; a path escaping `project_root` is rejected; no server, kernel or ZMQ socket is created (asserted via the egress hook in log mode).
- [ ] *(A1)* Host-service test proves an allowlisted service round-trips payload + a 100,000-row Arrow input via shared memory, a non-allowlisted call raises `PermissionError`, a forged capability nonce is rejected, and duplicate registration fails with `HostServiceAlreadyRegistered`.
- [ ] *(A1)* Egress test (no real network needed): under `NetworkPolicy::Denied`, `socket.create_connection(("203.0.113.10", 80))` and `socket.getaddrinfo("example.invalid", 443)` raise `PermissionError` before any packet is sent; under `AllowList([127.0.0.1:<mock port>])` a loopback mock server is reachable while any other target is still denied; removing the audit hook from user code is impossible (`sys.addaudithook` cannot unregister).
- [ ] *(A2)* Hook-profile test: under `HookProfile::Server` and `HookProfile::Kernel { allow_subprocess: false }`, `subprocess.run(["python", "-c", "0"])`, `os.system("echo")` and `os.startfile`/`os.posix_spawn` (where available) raise `PermissionError`; under `Kernel { allow_subprocess: true }` the subprocess runs; under `Worker` behaviour is unchanged from A1.
- [ ] *(A1)* Scratch test proves quota enforcement (`ScratchQuotaExceeded` past a 1 MB test quota) and that `ATTACH … (READ_ONLY)` production writes fail via `sq.scratch()`.
- [ ] *(A1)* `DotWidgetSpec` round-trips Python decorator → JSON → Rust struct losslessly, and invalid names (`.volarb`, `.TOO_LONG_NAME_12345`) or out-of-range parameters are rejected before user code runs. *(A2)* A spec JSON without the A2 fields deserializes with defaults; `select_param` naming an undeclared param and `run_label` > 12 chars are rejected; the four new `OutputKind`s round-trip.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` in production Rust code (`cargo clippy -- -D warnings` exits `0`).
- [ ] *(A2)* `Cargo.lock` / `uv.lock` diffs contain only packages introduced by this milestone's declared dependencies (and their transitive dependencies); the diff stat and package list are in the PR body.

**M2** *(A2; replaces the A1 Marimo criterion with stricter Jupyter criteria)*
- [ ] `JupyterManager::launch` starts a Studio-role server and an Apps-role server bound to `127.0.0.1` only (a connect to the machine's non-loopback address on the port fails); every REST/WebSocket endpoint returns 403 without the token; `Debug`/`Display` of `JupyterSession` and `SecretUrl` print `[REDACTED]`; the token never appears in logs, argv (`/proc` / process command line), `launch.json` or any persisted file; `stop` of the last session followed by the idle shutdown (test: 0 s) releases the port.
- [ ] Kernel cap: a fifth concurrent kernel (any role mix) is refused with `TooManySessions`; after one kernel is killed a new one starts.
- [ ] Broker integrity: a kernelspec without `kernel_provisioner` metadata is still launched through `squant-broker`; a kernel whose `cwd` lies outside `projects_root`/`app_registry_root` is refused (`KernelOutsideProject`); a tampered `kernel.json` argv (`["cmd", "/c", "calc"]`) is ignored and the broker's argv is used; a connection file with `ip = "0.0.0.0"` is refused; a provisioner presenting a wrong broker nonce is disconnected and `BrokerAuthFailed` is logged; `DenyAllResolver` refuses every spawn.
- [ ] Kernel sandbox parity: inside a broker-spawned kernel, `AWS_SECRET_ACCESS_KEY`/`SENTINEL_UNMANAGED_SECRET` set in the host are absent; `socket.create_connection(("203.0.113.10", 80))` raises `PermissionError` under `Denied`; an allowlisted host service succeeds and a non-allowlisted one raises `PermissionError` through `SQUANT_HOST_CHANNEL`; `sq.prices(..., as_of_date=ceiling + 1 day)` raises; `%pip install x` and `!dir` print the Studio-environment guidance and execute nothing.
- [ ] Server confinement: inside the server process (test hook endpoint of `squant_jupyter`, test builds only) `subprocess.Popen` raises `PermissionError`; GET `/terminals`, `/api/terminals` and `/lab/api/extensions` (install) return 404/403; with the egress hook in log mode, starting the server and opening Lab produces **zero** non-loopback connection attempts (news/update checks off).
- [ ] Windows interrupt: interrupting `while True: pass` through `interrupt_kernel` (and through Lab's interrupt button, which goes via the provisioner) raises `KeyboardInterrupt` within 1 s and the kernel stays alive (Windows CI runner; Unix: SIGINT path).
- [ ] Job Object memory kill: a kernel allocating past its `max_ram_mb` is killed, `kernels()` no longer lists it, connection files are deleted, and the server stays healthy.
- [ ] Headless parity: the same fixture notebook produces identical text outputs through `JobKind::Notebook` and through a broker kernel driven by `nbclient` (inside a test job).
- [ ] `%%sqq` magic: against a mock `query` host service, a cell without `as_of` raises `ValueError` (E301 surfaced), with `as_of` it binds an Arrow-backed table to the named variable.
- [ ] Lab-extension pipeline: `npm --prefix python/squant/js run build` builds `fixtures/hello-ext`, the provisioned env lists it as enabled, `third-party-licenses.json` is produced, and Node is absent from the provisioned env.
- [ ] Licence gate on the fully resolved `jupyter` + `viz` env: zero GPL/AGPL/LGPL; the only ⚠ entries are the six reviewed exceptions of §4.12.3, each at its pinned version; `python-lsp-server`, `jupyterlab-lsp`, `docstring-to-markdown`, `jupyter-collaboration` and `marimo` are not resolvable from `uv.lock`; a fixture lab extension declaring `GPL-3.0` fails the npm audit.
- [ ] §5 M2 budgets met (server cold start, kernel ready, broker RPC, interrupt, server ≤ 130 MB, first kernel ≤ 150 MB fixture / ≤ 80 MB idle, additional kernel ≤ 150 MB); `jupyter_bench` output recorded.
- [ ] Every M2 spike item of §8.3 is closed with recorded evidence (test name or literal output in the handoff and PR body).

**Both milestones**
- [ ] All commands in Section 6 applicable to the milestone exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside the milestone's closed list in Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. *(A2)* Milestones, Dependencies & Spike Checklist

### 8.1 Milestones

| Milestone | Deliverables | Depends on | Can start |
|---|---|---|---|
| **M1 — runtime core** | §4.1 pool + `spawn_sandboxed`, §4.2 shm bridge, §4.3 SDK core, §4.5 provisioner + Python/npm-capable licence gate, §4.6 jobs incl. `JobKind::Notebook`, §4.7 host services, §4.8 egress + hook profiles, §4.10 scratch, §4.11 dot-widget runner, `squant` package core (`_runtime`, `widgets.py`, `scratch.py`, `macro`/`prices`), `core` layer | SPEC-0001/0002/0003/0011 (merged); `uv` on the dev machine (0.13.13 installed) | **Now** |
| **M2 — Jupyter** | §4.9 `JupyterManager`, `KernelBroker`, `KernelPolicyResolver` + `DenyAllResolver`, kernelspecs, provisioner package, server/Voilà config hardening, magics, §4.9.7 lab-extension build pipeline, §4.12 Jupyter-layer licence audit, `jupyter` layer | M1 merged; owner licence exceptions (a) — **granted 2026-12-08** | After M1 merges |

Downstream: SPEC-0016 M2 needs M1 (+ SPEC-0015); SPEC-0016 M3 needs M2; SPEC-0018's Rust track needs M1.

### 8.2 Acceptance per milestone

M1 is accepted when every "M1" and "Both milestones" criterion of §7 passes; M2 when every "M2" and "Both milestones" criterion passes **and** §8.3 is closed. A milestone's PR contains only its own closed list (§2).

### 8.3 M2 spike checklist (each item MUST be resolved with recorded evidence — a named test or literal output in the handoff and PR body — before M2 is accepted; a negative result triggers an Architect amendment, never a silent workaround)

| ID | Unverified item (research §13) | Resolution required |
|---|---|---|
| S-M2-1 | Behaviour of `jupyter_server`, JupyterLab, Voilà and ipykernel under the subprocess-denying `Server`/`Kernel` hooks (e.g. `jupyter_server/_sysinfo.py` git probe must tolerate denial) | Test suite green with hooks on; list of denied call sites and their handling |
| S-M2-2 | Which common libraries spawn subprocesses on import or first use (`matplotlib` font cache, `joblib`/`loky`, `psutil`, `debugpy`) | Enumerated list with outcome; documented guidance or `allow_subprocess` requirement |
| S-M2-3 | Windows interrupt-event inheritance through `pool::spawn_sandboxed` (handle inheritance with `env_clear` and Job Objects) | Interrupt test green on the Windows runner |
| S-M2-4 | Minimal CSP accepted by JupyterLab 4.6 and Voilà (is `'unsafe-eval'` needed?) | Final CSP string recorded; `'unsafe-eval'` included only with evidence |
| S-M2-5 | `sitecustomize` loading under `python -I` and in the kernel entry | Test proving hooks are active in server, kernel and worker |
| S-M2-6 | Lean-server RSS/start with the exact extension set and Voilà preview enabled | `jupyter_bench` numbers vs §5 |
| S-M2-7 | Exact name/version of the JupyterLab extension builder matching the pinned Lab and its licence | Recorded pins + licence lines |
| S-M2-8 | Upload dates/yanked state of the pinned PyPI and npm releases | `uv.lock`/`package-lock.json` pins recorded with dates |
| S-M2-9 | Licence of `jupyter-zmq-client` (only relevant to a future option (c)) | Informational note; no dependency added |
| S-M2-10 | Whether Voilà can render jupytext text notebooks | Recorded result; `.ipynb` stays canonical either way |
| S-M2-11 | Exact core plugin IDs to disable in `page_config.json` for the pinned JupyterLab (logo, help links, about, announcements, extension manager, terminal, hub, theme menu) | Recorded list; Lab loads with them disabled (consumed by SPEC-0016 M3's branding scan) |
