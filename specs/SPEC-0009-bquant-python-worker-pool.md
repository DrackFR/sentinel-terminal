# SPEC-0009: Sentinel BQuant — Persistent `uv` Python Worker Pool, Zero-Copy Arrow IPC Shared Memory, Marimo & `as_of_date` Enforcement

- **Spec ID:** `SPEC-0009`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Codex`
- **Model Routing (Reviewer):** `Claude Opus`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`
- **Target Subsystem(s):** `crates/sentinel-bquant`
- **Branch / Worktree Convention:** `feat/spec-0009-bquant-python-worker-pool`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-bquant/AGENTS.md`

---

## 1. Goal

Implement **Sentinel BQuant** inside `crates/sentinel-bquant`: a Rust-supervised **persistent Python worker pool** provisioned via **`uv`** (eliminating 0.5–1.5 s cold starts while isolating Python crashes outside the host/UI process), read-only zero-copy access to immutable Parquet and DuckDB files plus a **shared-memory Apache Arrow IPC** bridge transferring 100,000 OHLCV bars in `< 8.33 ms`, local loopback **Marimo** reactive notebook integration + `.CMD` widget execution, mandatory **`as_of_date`** enforcement in the `sentinel_bq` Python SDK, and strict per-worker **CPU, RAM, timeout, and credential hygiene** controls.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0008` (`apps/desktop/src/widgets/**`) and `SPEC-0010` (`crates/sentinel-providers/src/global/**`); touching any file outside this closed list is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-bquant/Cargo.toml`
- `crates/sentinel-bquant/src/**`
- `crates/sentinel-bquant/python/**` *(Python package `sentinel_bq`, persistent worker daemon, `pyproject.toml`, Marimo starter template, `.CMD` widget runner, pytest suite)*
- `crates/sentinel-bquant/tests/**`
- `crates/sentinel-bquant/benches/**`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-bquant/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `apps/desktop/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 4 branch.

---

## 3. Out of Scope

- Embedding CPython in-process via PyO3 inside the Rust host or Tauri UI process (**strictly forbidden** by `crates/sentinel-bquant/AGENTS.md` §1 — segfaults/GIL contention must never crash Sentinel).
- Importing `sentinel-providers`, `tauri`, or HTTP client crates into `crates/sentinel-bquant` (Rule **S1**).
- Granting write access to production DuckDB or immutable Parquet files from Python workers (all experimental writes are confined strictly to `bquant_scratch`).
- Desktop UI widget views (`QNT` iframe chrome or `WIDGETS` control-bar UI inside `apps/desktop/**`).
- Remote cloud cluster execution or JupyterLite WASM runtimes.

---

## 4. Contracts & Types

`sentinel-bquant` MUST depend ONLY on `sentinel-core` within the Cargo workspace (verified by `python3 tools/check_deps.py`), enforce Rules **S1–S6** & **D3–D4**, and maintain strict process & credential isolation.

### 4.1 `uv` Environment Provisioner & Persistent Worker Pool (`src/uv_env.rs`, `src/pool.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VenvProfile {
    Numpy2Default, // venv-numpy2 (modern Arrow/DuckDB/Marimo stack)
    Numpy1Legacy,  // venv-numpy1 (optional legacy quant libraries e.g. vectorbt)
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
- **Credential Hygiene (Rule S5):** Spawns every worker with `Command::env_clear()` plus a minimal explicit allowlist (`PATH`, `VIRTUAL_ENV`, `SENTINEL_READONLY_DUCKDB`, `SENTINEL_PARQUET_ROOT`, `SENTINEL_SCRATCH_DIR`, and explicitly session-authorized tokens only). Never logs injected credentials or uncontrolled host env vars.

### 4.2 Zero-Copy Shared-Memory Apache Arrow IPC Bridge (`src/shm_bridge.rs`, `python/sentinel_bq/ipc.py` — Rules S3, D4)

- Rust writes `arrow_array::RecordBatch` into a cross-platform memory-mapped shared region (or binary named-pipe/Unix-socket Arrow IPC stream fallback) and sends only a compact descriptor (`ShmBatchDescriptor { region_id, byte_len, schema_fingerprint }`) over the control channel.
- Python worker maps the shared region zero-copy via `pyarrow.ipc.open_stream` / `memory_map` and returns computed Arrow IPC batches through the same binary channel.
- **Hard Anti-JSON Rule:** Any batch exceeding **1,000 rows** MUST travel exclusively via Arrow IPC shared memory/binary stream; JSON serialization over `stdout` is rejected with `BQuantError::JsonAnalyticalPayloadForbidden`.

### 4.3 Read-Only Storage Access & `sentinel_bq` Python SDK (`python/sentinel_bq/`)

- Production DuckDB databases MUST be opened with `duckdb.connect(path, read_only=True)` and immutable Parquet partitions read directly via Arrow/DuckDB/DataFusion.
- Experimental tables, intermediate features, and backtest artifacts MUST write strictly inside the isolated `bquant_scratch` directory/database.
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
  - Calling `bq.macro(...)` without `as_of_date` (or with `None`) MUST raise `TypeError` / `ValueError`.
  - Calling `bq.prices(...)` without explicit `as_of_date` OR without one of `"raw" | "split_adjusted" | "total_return"` MUST raise `TypeError` / `ValueError`.
  - Both accessors filter strictly by `known_at <= as_of_date`, matching `SPEC-0003`'s ALFRED anti-look-ahead guarantee.

### 4.4 Local Marimo Integration & Declarative `.CMD` Widget Runner (`src/marimo.rs`, `src/dot_widgets.rs`)

- **Marimo Loopback Manager (`QNT`):** Launches and supervises a local loopback-only (`127.0.0.1:<ephemeral_port>`) Marimo process inside the `uv` environment with a per-session random auth token (never bound to `0.0.0.0`), managing clean `.py` reactive notebooks (deterministic DAG, clean Git diffs) and graceful shutdown on Drop.
- **Declarative `.CMD` Widget Runner (`WIDGETS`):** Discovers and executes registered dot-command scripts (e.g., `.VOLARB`, `.SMFT_KPI`) inside the persistent worker pool, returning an Arrow IPC `RecordBatch` plus declarative parameter schema (`DotWidgetSpec`) ready for FINOS Perspective / Lightweight Charts rendering.

---

## 5. Performance & RAM Budget

- **Warm persistent worker ping / dispatch latency:** **< 5.0 ms** p95 (eliminating 500–1,500 ms ephemeral cold start).
- **100,000 OHLCV bars (6×8 bytes/row, ~4.58 MB Arrow IPC) Rust ↔ Python shared-memory round-trip:** **hard ceiling < 8.33 ms** (design target **~1.83 ms**; benchmarked in `crates/sentinel-bquant/benches/arrow_shm_bench.rs`).
- **Worker RAM budget:** Default hard limit `512 MB` configurable (target idle+loaded footprint `~220 MB` within Sentinel's 1,500 MB desktop RAM budget).
- **Runaway job termination:** Infinite-loop / memory-bomb test script MUST be killed cleanly within `timeout + 250 ms` while leaving the worker pool healthy for subsequent jobs.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-bquant
cargo bench -p sentinel-bquant --no-run
cargo deny check
python3 tools/check_deps.py
python3 -m pytest crates/sentinel-bquant/python/tests
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0` confirming `sentinel-bquant` depends ONLY on `sentinel-core` (zero `sentinel-providers`, `tauri`, HTTP clients, or in-process `pyo3` host embedding).
- [ ] Integration test proves persistent `uv`-managed worker pool executes sequential jobs with warm dispatch `< 5 ms` p95 and automatically recovers from a simulated worker crash/SIGKILL without crashing Rust.
- [ ] Shared-memory Arrow IPC benchmark + test proves 100,000 OHLCV bars transfer Rust ↔ Python with exact numeric equality in **< 8.33 ms** (zero JSON fallback above 1,000 rows).
- [ ] Read-only enforcement test proves a Python worker attempting to `INSERT`/`UPDATE` the production DuckDB fixture fails deterministically, while writes to `bquant_scratch` succeed.
- [ ] Python & Rust contract tests prove `bq.macro(...)` and `bq.prices(...)` reject missing `as_of_date` or missing `adjustment` mode, and never leak future ALFRED CPI vintages (`known_at > as_of_date`).
- [ ] Resource/security tests prove: (a) infinite-loop script is terminated within `timeout + 250 ms`, (b) unmanaged sensitive host environment variables (e.g., `AWS_SECRET_ACCESS_KEY`, `SENTINEL_UNMANAGED_SECRET`) are stripped via `env_clear()` and invisible inside workers, and (c) Marimo binds strictly to `127.0.0.1` with session token auth.
- [ ] `.CMD` widget runner executes a sample declarative dot-widget and returns a valid Arrow IPC `RecordBatch`.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` in production Rust code (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
