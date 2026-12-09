# SPEC-0009: Sentinel SQuant — Persistent `uv` Python Worker Pool, Zero-Copy Arrow IPC Shared Memory, Jupyter Server Supervisor & Kernel Broker, `as_of_date` Enforcement

- **Spec ID:** `SPEC-0009`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — 3 Agents)` for **M1**; **M2** is a separate PR on this Spec (§2, §8)
- **Model Routing (Implementer):** `Codex`
- **Model Routing (Reviewer):** `Claude Opus`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0011` *(crate directory move `sentinel-bquant` → `sentinel-squant`)*; **M2 only:** M1 merged *(A2)* and *(A2-r2)* `SPEC-0015` M2 merged (it declares the `viz` layer — `bqplot`, `ipydatagrid`, `plotly`, `anywidget` — that the server env, the lab-extension allowlist, the RAM fixture and the M2 licence gate use)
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
> - **Notebook engine (binding, owner: "Jupyter will be embedded").** SQuant's notebook engine is **JupyterLab 4.x** served by **one Rust-supervised loopback `jupyter_server`** (token auth) *(A2-r1: per open project / app version, §4.9.1; was "per role")*, embedded by SPEC-0016 in a sandboxed cross-origin iframe. **Rust starts every kernel**: a thin Python `KernelProvisioner` (`squant-broker`) forwards spawn/poll/signal/kill to the Rust **`KernelBroker`**, so `ipykernel` runs with exactly this Spec's worker sandbox (`env_clear` allowlist, audit hooks, Job Object, `SQUANT_HOST_CHANNEL` nonce). **Voilà** serves notebook apps. `.ipynb` (nbformat ≥ 4.5) is canonical, paired with jupytext `py:percent`. **Marimo is dropped entirely** — no Marimo dependency, server, file format, conversion path or template remains in any SQuant Spec. §4.4 and §4.9 are replaced; §1, §4.1, §4.5, §4.6, §4.8, §4.11, §5, §6, §7 are amended.
> - **Language name (binding, owner).** The SQuant query language is **SQQ** (SQuant Query); files `.sqq`; Python `sq.query(...)`. The `%%sqq` cell magic (§4.9.6) uses this name.
> - **Owner sign-off received 2026-12-08 (binding, no longer proposals):** (a) reviewed licence exceptions **`certifi` (MPL-2.0), `fqdn` (MPL-2.0), `elkjs` (EPL-2.0, compiled into the JupyterLab core bundle)** — same treatment as the existing libzmq MPL-2.0 exception: exact version pins, written justification, used unmodified; **`dompurify` taken under Apache-2.0**; `python-lsp-server` / `jupyterlab-lsp` stay **excluded** (LGPL `docstring-to-markdown`) (§4.12). (b) A **separate Studio RAM budget of 600 MB** for one open Studio session (server + one kernel + JupyterLab frontend), measured separately from the unchanged 1,500 MB terminal budget (§5). (c) **One self-hosted OFL monospace font, code surfaces only** (notebook cells, SQQ editor, tracebacks/code output, code blocks); everything else stays Inter (consumed by SPEC-0016's theme extension; the `apps/desktop/AGENTS.md` §2 wording is in ADR-0002).
> - **Milestones (§8, new).** **M1** = runtime core (uv provisioner, pool, jobs incl. `JobKind::Notebook`, shm bridge, host services, egress, scratch, dot-widget runner, `squant` package core) — startable now (`uv` 0.13.13 is installed on the dev machine). **M2** = Jupyter (`JupyterManager`, `KernelBroker`, provisioner package, server config hardening, lab-extension build pipeline, Jupyter-layer licence audit). M2 starts after M1 merges and has a spike checklist (§8.3) that MUST be resolved with recorded evidence before M2 is accepted.
> - **Contract changes.** `JobKind::NotebookScript` → `JobKind::Notebook { notebook, save_executed }` (§4.6). `MarimoLaunch`/`MarimoSession`/`MarimoManager` → `JupyterLaunch`/`JupyterSession`/`JupyterManager` + `KernelBroker` + `KernelPolicyResolver` (§4.9). `NetworkPolicy::Denied` is the default for every job and every Jupyter kernel (§4.8). New audit-hook profiles deny process creation in the server and (by default) in kernels (§4.8). `DotWidgetSpec` gains additive, defaulted layout fields and four `OutputKind`s (`Bar`, `Line`, `Radar`, `Choropleth`) needed by SPEC-0016's sample apps (§4.11). New `SQuantError` variants: `JupyterUnavailable`, `TooManySessions`, `KernelOutsideProject`, `BrokerAuthFailed`, `PairDesync`.
> - **Acceptance criteria.** The Marimo criteria are replaced by equivalent or stricter Jupyter criteria (§7, marked *(A2)*); the Marimo clause "(c)" of the resource/security criterion moves to the M2 Jupyter criterion unchanged in substance (loopback bind + token auth). No other criterion is relaxed. Residual risks introduced by Jupyter (Windows interrupt, loopback ZMQ ports guarded only by the connection key, audit-hook bypass by native code) are stated with mitigations in §4.9.8.
> - **Lockfile hygiene (Tech Lead, binding; replaces the A1 hygiene note).** `Cargo.lock` **is committed in the same PR** as the dependency change, limited to the packages this Spec adds (and their transitive dependencies); the `git diff --stat Cargo.lock` and the list of added packages are pasted in the PR body. `python/squant/uv.lock` and `python/squant/js/package-lock.json` follow the same rule. `docs/progress.*` are still never committed from this branch.
> - **Fix round 1 (2026-12-09, Architect — PR #66 review; every passage changed in this round is marked *(A2-r1)*).** Findings addressed: **B1** (sandboxed code can no longer write the policy files or the host state; §4.8 protected paths, §4.9.8), **I1** (one Studio server per open project and one Apps server per open app version, each with its own origin, token, in-memory cookie secret, broker pipe and runtime dir; §4.9.1–§4.9.4), **I2** (servers run only from a first-party, overlay-free server env with server-extension and lab-extension allowlists; §4.9.2, §4.9.3), **I3** (the server binds its own port and reports it over a mutually authenticated pipe; Rust checks the listener PID before any token leaves the host; kernel ports are checked before `Spawned`; pipe DACL and flags; §4.9.2–§4.9.4), **I5** (debugger off), **I6** (Apps role is a hardened `ServerApp` with the Voilà server extension, so one table covers both roles; DNS-rebinding, Origin and CSP tests), **I7** (advisory gate, §4.5.1), **I11** (`KernelPolicyResolver` implementation moves to SPEC-0016 M3), **I12/I13** (headless subset runs are defined by SPEC-0016 over unchanged `JobKind::Notebook`), **I18** (ceiling sources referenced from SPEC-0016 §4.1.1), **I19** (licence-exception distribution, notices, EPL-2.0 position, exact pins; §4.12.3), **I20** (`uv` pinned, CI ownership; §6.1), **I21** (Studio RAM measurement method; §5.1), nits (D3 instant mapping for `sq.prices`/`sq.macro`, Kalshi hard deny, exception counts, cookie/token hygiene). No acceptance criterion is relaxed; the new criteria are marked *(A2-r1)*.
> - **Fix round 2 (2026-12-09, Architect — PR #66 re-check of fix round 1; every passage changed in this round is marked *(A2-r2)*).** The re-check lists its open items without ids; they are numbered here in the order of that file (R2-01 … R2-18 for the open items, N1 … N17 for the nits) and the same numbers are used in SPEC-0015, SPEC-0016 and ADR-0002. Addressed here: **R2-01** (server socket bound with `SO_EXCLUSIVEADDRUSE` on Windows and without `SO_REUSEPORT` on Unix; the listener check covers every address of the port in both IP families and is repeated while the server lives; §4.9.2, §4.9.3), **R2-02** (no secret in any server or kernel environment: token, broker key and host-channel nonce arrive on an inherited handle and are read once; `PR_SET_DUMPABLE 0` on Linux; every broker and host-channel pipe client is bound to the spawned PID; `/proc` read-deny; §4.8, §4.9.2–§4.9.4), **R2-03** (`projects_root` is protected; a process writes only its own project and scratch and reads no other project; where `projects_root` lives; §4.8), **R2-04** (server-exit watch tears frames down; token release and every re-`hello` re-verify the live listener; §4.9.2), **R2-05 / R2-08 / R2-09** (one gate script, owned here, applies `advisory-waivers.toml` to every scanner — npm included, through `osv-scanner` instead of `npm audit`; `approved_on` field; SLA PROPOSED; the PR-time jobs gate merges through the required `ci-ok` check; §4.5.1, §6, §6.1), **R2-10** (the `frame-src http://127.0.0.1:*` residual recorded in §4.9.8), **R2-12 / R2-14 / R2-16** (`perspective-python` removed from every pre-installed layer — lead decision, owner decision pending; §4.12.1), **R2-13** (M2 depends on SPEC-0015 M2; header, §8.1), **R2-17** (step-level input gate, minimal per-job permissions; §6.1), **R2-18** (runtime `uv` is a hash-verified pinned binary passed in by the host; the exact version pin stays for dev and CI; §4.5), and nits **N1** (cookies are not port-isolated), **N2** (kernelspec location), **N3** (launch order), **N6** (rogue pipe instances, DoS), **N7** (90-day cap), **N9** (`osv-scanner` v2 syntax), **N14** (Kalshi host matching and residual), **N15** (EPL-2.0 citation). No acceptance criterion is relaxed; new criteria are marked *(A2-r2)*. "By construction" wording is replaced by the attacker each control stops and the residual it leaves (§4.9.8).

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
- `python/squant/**` *(Python package `squant` under `python/squant/src/squant/`, persistent worker daemon `squant._runtime`, headless notebook executor `squant._runtime.notebook_job`, `pyproject.toml`, `uv.lock`, `.python-version`, `.gitignore`, `.CMD` widget runner, `sitecustomize` egress/process/protected-path guard, license-audit script, `license-allowlist.toml`, *(A2-r1)* `advisory-waivers.toml` (§4.5.1), *(A2-r2)* the advisory gate `src/squant/_runtime/advisory_gate.py` (§4.5.1) and the runtime-`uv` pin file `uv-runtime.toml` (§4.5), pytest suite under `python/squant/tests/`; except `src/squant/_runtime/jupyter/**`, `share/**`, `js/**` (M2) and the paths reserved above)*
- `Cargo.lock` *(A2: narrow — only the packages added by this milestone; diff shown in the PR body)*

### Authorized Paths — Milestone M2 (Closed List; separate PR after M1 merges)
- `crates/sentinel-squant/src/jupyter/**` *(new: `mod.rs`, `manager.rs`, `broker.rs`, `kernelspec.rs`, `server_config.rs`, `secret_url.rs`, `policy.rs`)*
- `crates/sentinel-squant/src/lib.rs`, `crates/sentinel-squant/src/error.rs` *(narrow: `pub mod jupyter;` and the five new `SQuantError` variants)*
- `crates/sentinel-squant/src/egress.rs`, `crates/sentinel-squant/src/pool.rs` *(narrow: expose the spawn/bootstrap primitives the broker reuses, *(A2-r2)* add the inherited secret hand-off handle of §4.9.4 step 6 and the peer-PID check of §4.9.2; no behaviour change for jobs)*
- `crates/sentinel-squant/Cargo.toml` *(narrow: new dependencies of M2 and the `jupyter_bench` `[[bench]]` entry)*
- `crates/sentinel-squant/tests/jupyter_*.rs`, `crates/sentinel-squant/tests/fixtures/jupyter/**`, `crates/sentinel-squant/benches/jupyter_bench.rs`
- `python/squant/src/squant/_runtime/jupyter/**` *(new: `__init__.py`, `server.py`, `provisioner.py`, `broker_client.py`, `kernel.py`, `magics.py`)*
- `python/squant/src/squant/_runtime/sitecustomize.py`, `python/squant/src/squant/_runtime/license_audit.py` *(narrow: `server`/`kernel` hook profiles; npm `third-party-licenses.json` parsing; *(A2-r1)* `--notices` output, §4.12.3; *(A2-r2)* the `/proc` read-deny and the `_winapi.CreateNamedPipe` deny of §4.8, for every profile)*
- *(A2-r2)* `python/squant/src/squant/_runtime/advisory_gate.py`, `python/squant/tests/test_advisory_gate.py`, `python/squant/tests/fixtures/advisory/**` *(narrow: the npm inputs of §4.5.1; the file is created in M1)*
- `python/squant/share/jupyter/etc/**` *(new: `jupyter_server_config.d/squant.json`, `labconfig/page_config.json`, Voilà config, *(A2-r1)* `squant/server-allowlist.json` — the pinned server-extension and lab-extension allowlist of §4.9.3)*
- `python/squant/js/package.json`, `python/squant/js/package-lock.json`, `python/squant/js/tsconfig.base.json`, `python/squant/js/scripts/**`, `python/squant/js/fixtures/**` *(new: the lab-extension **build pipeline**, its pre-declared npm dependencies (§4.9.7) and one fixture extension; the extension **sources** under `js/packages/**` belong to SPEC-0016 M3)*
- `python/squant/pyproject.toml`, `python/squant/uv.lock`, `python/squant/license-allowlist.toml`, `python/squant/.gitignore` *(narrow: the `jupyter` layer, the `jupyter_client.kernel_provisioners` entry point, the wheel shared-data mapping, the four approved reviewed exceptions plus the two recorded elections/attributions of §4.12.3 *(A2-r1 count)*, the jupyter-layer entries of `advisory-waivers.toml`, ignore of the lab-extension build output. Serialization rule: if a `SPEC-0015` branch that edits the same three files is open, the second branch to merge rebases; the files are never edited concurrently)*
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
- **Credential Hygiene (Rule S5):** Spawns every worker with `Command::env_clear()` plus a minimal explicit allowlist (`PATH`, `VIRTUAL_ENV`, `SENTINEL_READONLY_DUCKDB`, `SENTINEL_PARQUET_ROOT`, `SENTINEL_SCRATCH_DIR`, `SQUANT_EGRESS_POLICY`, *(A2-r1)* `SQUANT_PROTECTED_ROOTS`, `SQUANT_WRITABLE_ROOTS`, `SQUANT_READABLE_FILES` (§4.8), `PYTHONDONTWRITEBYTECODE=1` (envs are immutable; no `.pyc` writes), and explicitly session-authorized tokens only). Never logs injected credentials or uncontrolled host env vars. BYOK vault secrets are NEVER injected as environment variables; user code reaches credentialed services only through scoped host services (§4.7). *(A2-r2, R2-02)* "Session-authorized tokens" never include a capability secret: a job's host-service nonce is sent on the worker's own inherited control channel, never in its environment (M1; a clarification of §4.7, whose wire format was not stated before), and from M2 the server token, the broker key and a kernel's host-channel nonce travel on an inherited one-shot handle (§4.9.4 step 6). On Linux, any same-user process can read a dumpable process's `/proc/<pid>/environ`, and on Windows any same-user native code can read another process's memory, so the environment is never a secret store.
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
  - *(A2-r1, Rule D3)* **Which column, and which instant.** `sq.prices` filters `raw_ohlcv` on `known_at_ns <= as_of` (the SPEC-0006 A3 bar knowledge time, `sentinel_core::bar_known_at_ns`; never `timestamp_ns`, so a daily bar is invisible before its close is known) and `corporate_actions` on `known_at <= as_of`; `sq.macro` filters `macro_pit_vintages` on `known_at <= as_of`. `as_of_date` is converted to one UTC instant before filtering: a timezone-aware `datetime` → that instant; a `date` `d` → `d` 23:59:59.999999999 UTC (the same instant as SPEC-0015's `eval_ts(d)` with no earlier `as_of`); a naive `datetime` → `TypeError` (never read as local or UTC). The same mapping applies to `sq.query(as_of=…)` (SPEC-0015 §4.8), the `%%sqq` magic and SPEC-0016's `AsOfPicker`.
  - *(A1)* Both accessors additionally reject `as_of_date` later than the running job's `as_of_ceiling` (§4.6) with `ValueError("as_of_date beyond job ceiling")`. *(A2)* The same rule applies inside Jupyter kernels, whose ceiling is `SQUANT_AS_OF_CEILING` set by the broker (§4.9.4).

### 4.4 Notebook Engine & Declarative `.CMD` Widget Runner (`src/jupyter/**`, `src/dot_widgets.rs`) *(A2: replaces "Local Marimo Integration")*

- **Jupyter loopback supervisor (`QNT`):** `JupyterManager` (§4.9) launches and supervises *(A2-r1)* one `jupyter_server` per open project (Studio role) and one per open app version (Apps role) on `127.0.0.1:<port bound by the server itself>` with a per-start 256-bit token scoped to that one project or app (never bound to `0.0.0.0`), serving JupyterLab (Studio role) or the Voilà server extension without Lab (Apps role), with graceful shutdown on `Drop`. Kernels are spawned exclusively by the Rust `KernelBroker` (§4.9.4). Notebooks are `.ipynb` (nbformat ≥ 4.5, stable cell ids) paired with jupytext `py:percent` twins for clean Git diffs and AI review (pairing and commit filters are implemented by SPEC-0016).
- **Headless notebook execution:** `JobKind::Notebook` (§4.6) executes an `.ipynb` inside a pool worker without any server or kernel (schedules, publish dry runs, and assistant/extension runs on a notebook that is not open in Studio). *(A2-r1)* It always runs the whole given file; a run of selected cells is executed by SPEC-0016 as a prefix copy of the notebook (SPEC-0016 §4.8.1), so this contract is unchanged.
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
- *(A2-r1, I20)* **`uv` is pinned for development and CI:** `python/squant/pyproject.toml` declares `[tool.uv] required-version = "==0.13.13"` (M1), so a different `uv` on a dev machine or CI fails instead of re-resolving `uv.lock`. CI installs exactly that version (§6.1).
- *(A2-r2, R2-18)* **Where the runtime `uv` comes from (end-user machines).** The user's `PATH` is never relied on in release builds, so a machine without `uv`, or with another `uv` version, can still provision.
  - **Pin file (M1).** `python/squant/uv-runtime.toml` holds `version = "0.13.13"` and, per supported target triple (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-apple-darwin`), the SHA-256 of the `uv[.exe]` executable extracted from the official release archive of that version. The M1 Implementer records the hashes from the archive after checking the archive's published `.sha256` file, and pastes both in the PR body. `src/uv_env.rs` embeds the file with `include_str!`.
  - **Locator (M1).** `UvBinary::locate(candidates: &[std::path::PathBuf]) -> Result<UvBinary, SQuantError>` takes candidate paths from the host, in order, and accepts the first whose SHA-256 equals the pin for the running target. The provisioner is built with `UvProvisioner::new(uv: UvBinary, squant_home: std::path::PathBuf)`. Before every provisioning run it re-hashes the binary and checks `uv --version` against the pin. A mismatch or missing binary fails provisioning through the existing error path, names the expected version and the paths it checked, and tells the user to reinstall Sentinel or place the pinned `uv` at `<squant_home>/tools/uv/0.13.13/`. No environment is changed. No new error variant.
  - **Candidates.** The host passes, in order: (1) the `uv` sidecar shipped in the installer next to the Sentinel executable — shipping it is owned by **SPEC-0015 M3** (Tauri `bundle.externalBin`, binary fetched and hash-checked at build time, SPEC-0015 §4.9); (2) `<squant_home>/tools/uv/0.13.13/uv[.exe]`, for offline kits. In debug builds only (`cfg(debug_assertions)`), and in tests, a `uv` found on `PATH` is also accepted when its `--version` is exactly the pin, without a hash. That is the dev and CI path that `required-version` already guards.
  - **Offline.** The binary is local, so finding it never needs the network. `offline = true` keeps meaning `uv --offline` (cache or wheelhouse only).
  - **Attacker and residual.** The hash check stops a substituted or corrupted `uv` from being executed by the host. It runs on every provisioning run, so pure-Python code cannot get its own `uv` executed by Rust: `<squant_home>/tools` is a protected root (§4.8). Native code running as the same user can replace the file between the hash check and the spawn (a time-of-check/time-of-use window of milliseconds). That is the same-user residual of §4.9.8.
  - **Licence.** `uv` is `MIT OR Apache-2.0` (its PyPI metadata and `pyproject.toml`). Sentinel elects **MIT** and ships `LICENSE-MIT` with the sidecar in `third-party-notices.txt`. The licences of the Rust crates statically linked into the pinned `uv` binary are audited from `uv`'s `Cargo.lock` at the pinned tag in the SPEC-0015 M3 PR, before the sidecar ships. Any GPL, AGPL or LGPL finding blocks shipping.
  - A `uv` bump changes `required-version` and `uv-runtime.toml` in one PR.
- *(A2-r1, I2)* **Server env.** Jupyter servers run only from the host-owned **server env**: `PythonProject::Squant`, `Numpy2Default`, layers exactly `core` + `jupyter` + `viz`, `overlay_lock = None`. Its fingerprint is `JupyterHostConfig.server_env` (§4.9.2). Project overlays never enter it; they reach kernels only through project envs named by kernelspecs.

#### 4.5.1 *(A2-r1, I7)* Advisory (known-vulnerability) gate — Rule S6

- **Scope.** Python: every package in `python/squant/uv.lock` (all extras and groups). npm: `python/squant/js/package-lock.json` (the lab-extension build workspace, M2) and the npm packages bundled inside the resolved `jupyter` + `viz` env (the `name@version` list read from every `share/jupyter/**/third-party-licenses.json`, written as a CycloneDX SBOM `bundled-npm.cdx.json` by `python/squant/js/scripts/bundled-npm-sbom.mjs`, M2).
- **Scanner (CI only; never shipped, never run on user machines).** *(A2-r2, R2-08, N9)* **`osv-scanner` v2.7.1** (latest release on 2026-12-09, published 2026-11-09; pinned by exact version and by the SHA-256 of its `osv-scanner_linux_amd64` release asset, §6.1) is the only scanner, for both ecosystems. `npm audit` is **not** used, because it has no waiver mechanism and would make the documented waiver path impossible for npm. Syntax, per the v2 docs (`scan source` is the default subcommand; inputs are given with `-L/--lockfile`; there is no separate `--sbom` flag — a CycloneDX file is recognised from its name `*.cdx.json`): `osv-scanner scan source --format json -L python/squant/uv.lock` (M1) and `osv-scanner scan source --format json -L python/squant/js/package-lock.json -L python/squant/js/build/bundled-npm.cdx.json` (M2). `uv.lock` and `package-lock.json` are listed as supported lockfiles. Exit codes: `0` no findings, `1` findings, `127` general error, `128` no packages found. Sources: google.github.io/osv-scanner `usage/scan-source`, `supported-languages-and-lockfiles`, `output` (read 2026-12-09). Installs stay `uv sync --frozen` (hash-checked) and `npm ci`.
- **Gate script — the only place waivers are applied** *(A2-r2, R2-09)*. `python -m squant._runtime.advisory_gate --waivers python/squant/advisory-waivers.toml [--today YYYY-MM-DD] (--scan <input>… | --osv-json <file>)` (`python/squant/src/squant/_runtime/advisory_gate.py`, owned by this Spec: created in M1 with the Python input, extended in M2 with the npm inputs; stdlib only; run in CI and by developers, never inside a sandboxed worker, which may not spawn processes). Algorithm:
  1. With `--scan`, run the pinned `osv-scanner` with `--format json` and one `-L` per input. Exit code `0` or `1` → parse stdout. Any other exit code → the gate fails (`128` included: an input that yields no packages is an error, not a pass). `--osv-json` reads saved output instead (tests, no network).
  2. Turn every reported vulnerability into a **finding** `(ids, ecosystem, package, version)`. `ids` is the OSV id plus every alias (GHSA, CVE). `ecosystem` is `PyPI` or `npm`. PyPI names are normalised per PEP 503; npm names are compared exactly.
  3. Load the waivers. Each entry needs `id`, `ecosystem`, `package`, `version` (exact), `reason`, `approved_by` (Tech Lead GitHub login), **`approved_on`** (date, *(A2-r2, N7)*) and `expires` (date). An entry is **malformed**, and fails the gate, when a field is missing, `expires < approved_on`, `expires − approved_on > 90 days`, or `approved_on` is after today (UTC; `--today` overrides for tests).
  4. A finding is **waived** iff some entry has `id ∈ ids`, the same `ecosystem`, the same normalised `package`, the same `version`, and `approved_on ≤ today ≤ expires`. A finding with no such entry is **unwaived**; that includes a finding matched only by an expired entry.
  5. Print every unwaived finding, every active waiver with the days left, and every unused waiver (a warning, not a failure). Exit `0` iff there is no unwaived finding and no malformed entry, else `1`.
  - Waivers are added only in a PR reviewed by the Tech Lead. The Reviewer checks that `approved_by` and `approved_on` match that review.
- **Rule.** Any advisory reported by the scanner fails the gate unless the gate script waives it as above.
- **Where it runs, and whether it blocks** *(A2-r2, R2-05)*. It runs in CI on every PR touching `python/squant/**`, and on a weekly scheduled run against `main` (advisories appear without code changes) (§6.1). *(A2-r2, updated for `main` at `d001410`)* **It blocks merges through `ci-ok`.** `main` is branch-protected (PR-only, `enforce_admins`), and its single required status check is `ci-ok` in `.github/workflows/ci.yml` (PR #81). `ci-ok` runs `if: always()` and fails when any job in its `needs` failed or was cancelled. The PR-time SQuant jobs (`squant-python`, `squant-labext`, `squant-windows`, §6.1) MUST therefore be listed in `ci-ok.needs`, so a failing advisory or licence gate fails `ci-ok` and blocks the merge. The weekly scheduled advisory job stays **out** of `ci-ok` (it runs on `main`, not on PRs). The user-side provisioning gate does not re-query advisories (it is offline). It guarantees that the installed env is exactly the CI-audited `uv.lock` (`--frozen`, hashes, fingerprint).
- **Out-of-band bump path.** A failure of the weekly run opens an issue labelled `security` (§6.1). **SLA — PROPOSED, pending owner sign-off:** fix or waive within **7 days** for critical advisories or any advisory in the exposed surface (`jupyter_server`, `jupyterlab`, `jupyterlab_server`, `voila`, `ipykernel`, `tornado`, `pyzmq`, `nbconvert`, bundled Lab npm), and within **30 days** for the rest. Until signed off it is a target, not a gate. The fix is a narrow lock-bump PR (lock files and `license-allowlist.toml` pins only), owned by this Spec's Implementer, that re-runs the licence gate. A routine quarterly bump keeps the pins current.
- **Milestones.** M1: the gate script, the Python input (`uv.lock`), the waiver file and its tests. M2: the npm inputs (`package-lock.json`, bundled-npm SBOM).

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
- *(A2-r1, B1/I1)* **Protected paths (every profile: `Worker`, `Server`, `Kernel`).** The same audit hook rejects, with `PermissionError`, (a) any write-capable access — `open` with a write/append/create/truncate mode or `os.O_WRONLY|O_RDWR|O_CREAT|O_TRUNC|O_APPEND` flags, `os.rename`, `os.replace`, `os.remove`, `os.unlink`, `os.rmdir`, `os.mkdir`, `os.chmod`, `os.truncate`, `os.symlink`, `os.link`, `shutil.*` (which raise these events) — to any path whose final component is `squant.toml` or `squant-app.toml`, or that lies under a root of `SQUANT_PROTECTED_ROOTS` (= `<squant_home>` and, *(A2-r2, R2-03)*, `projects_root`) and not under a root of `SQUANT_WRITABLE_ROOTS`; (b) any read (`open` in any mode, `os.listdir`, `os.scandir`) under `<squant_home>/{state,keys,jupyter,scheduler,registry/index.toml}` except the exact files in `SQUANT_READABLE_FILES` (a kernel's own connection file) and the server's own dirs, and *(A2-r2, R2-03)* any read under `projects_root` outside the process's own project dir. *(A2-r2, R2-03)* **Writable and readable roots per process kind** (set by Rust per spawn):

  | Process | `SQUANT_WRITABLE_ROOTS` | Readable under `projects_root` |
  |---|---|---|
  | Job with `project_root = Some(p)` (project scripts, notebooks, dot-app authoring runs) | its scratch dir and `p` | `p` only |
  | Job with `project_root = None`, and every published-app run (dot-app run, publish dry run on a snapshot) | its scratch dir only | nothing |
  | Studio-role kernel of project `p` | its scratch dir and `p` | `p` only |
  | Apps-role kernel (any app, built-in, local or imported) | its scratch dir only | nothing |
  | Studio-role server of project `p` | `p` (the Contents API saves notebooks), its runtime dir, its lab-state dir | `p` only |
  | Apps-role server | its runtime dir only | nothing |

  **Where `projects_root` lives** *(A2-r2)*: `SquantHostConfig.projects_root` (SPEC-0015 §4.9), default `<user Documents folder>/SQuant Projects` (Windows `FOLDERID_Documents`, Linux `$XDG_DOCUMENTS_DIR` or `~/Documents`, macOS `~/Documents`). It MUST NOT lie inside `<squant_home>`, and `<squant_home>` MUST NOT lie inside it; `WorkerPool::new` rejects such a configuration with the crate's existing configuration error. `WorkerPoolConfig` therefore gains *(A2-r2, M1)* `roots: SandboxRoots { squant_home: PathBuf, projects_root: PathBuf }`, from which every spawn computes its lists. *(A2-r2, N6)* The `Server` and `Kernel` profiles also deny the audit event `_winapi.CreateNamedPipe` for any name starting with `\\.\pipe\squant-`. *(A2-r2, R2-02, M2, every profile)* On Linux the hook denies reads of `/proc/<pid>/{environ,mem,maps,smaps,fd,fdinfo,map_files,task,root,cwd,auxv}` for any `<pid>` other than the process's own (`/proc/self`, `/proc/thread-self` and the own numeric pid are allowed). Paths are canonicalized (`os.path.realpath` + `os.path.normcase`, long-name form on Windows) before matching; a path that cannot be canonicalized and might fall under a protected root is denied. The lists are set by Rust per spawn and frozen like `SQUANT_EGRESS_POLICY`. Purpose: pure-Python code (job, kernel, server) and requests through the server's HTTP API cannot change a project's or app's security policy, the host policy records (`<squant_home>/state/`), schedules, the app registry or signing keys; cannot reach another server's or kernel's runtime files; and *(A2-r2)* cannot read or write another project's files (so it cannot plant code that another project's schedule would run under that project's policy). **This hook is the only barrier against native code** (C extensions, `ctypes`, `cffi`) running as the same OS user: such code bypasses it, exactly as it bypasses the egress hook. That residual is stated once, with its bound, in §4.9.8.
- *(A2-r1, owner decision #45 — Kalshi data is never stored)* **Hard egress deny.** `kalshi.com` and `*.kalshi.com` (any port) are denied for every job and kernel even when an `AllowList` rule matches them; the check runs before rule matching, and `egress::validate_rule(&EgressRule) -> Result<(), SQuantError>` rejects such hosts (with the crate's existing validation error; SPEC-0016 manifest validation calls it and surfaces the rejection). This keeps sandboxed user code consistent with owner decision #45 (issue #45; SPEC-0036 Amendment A1, rules R1–R5: Kalshi data is fetched on demand, held in memory only and never persisted). *(A2-r2, N14)* **Host matching:** the host string of every `connect`/`getaddrinfo` event and of every `EgressRule` is lower-cased, stripped of one trailing dot and converted to its IDNA ASCII form, then denied if it equals `kalshi.com` or ends with `.kalshi.com`. Residual: a connection by IP literal, or through another host name that resolves to or proxies Kalshi, passes when the project allowlist permits that literal or name. The user must have added that rule, and the approval card shows it (SPEC-0016 §4.1). Native code is not covered either (§4.9.8). Data obtained that way can still be written by user code to the project's scratch store or project files. Sentinel's own writers (storage, providers, recorder) never accept Kalshi data, but this hook cannot stop user code from persisting what it fetched.
- Residual risk (documented, accepted): native extensions issuing raw syscalls can bypass (2) and the process-creation hook on Windows/macOS — including libzmq, which opens its loopback sockets natively by design; this is why BYOK secrets are never present in workers, kernels or the server (§4.1, §4.7, §4.9.8). *(A2-r2)* The full same-user native-code residual, with its bound and compensating controls, is §4.9.8 row "Same-user native code".

### 4.9 *(A2)* Jupyter Server Supervisor & Kernel Broker (`src/jupyter/**`, `python/squant/src/squant/_runtime/jupyter/**`) — *replaces the A1 "Marimo Launch & Session Contract"*

#### 4.9.1 Process topology

```
Tauri host (Rust)
 ├─ JupyterManager ──spawns──▶ jupyter_server role=Studio, one per open project (A2-r1)
 │      (127.0.0.1:<port bound by the server>, root_dir=<projects_root>/<project_id>, JupyterLab + Voilà preview,
 │       server env only, env_clear + Job Object (server cap) + HookProfile::Server)
 │      ▲ one named pipe per server \\.\pipe\squant-broker-<random> / UDS (mutually authenticated, §4.9.2)
 ├─ KernelBroker ──spawns──▶ ipykernel per notebook (pool::spawn_sandboxed, own Job Object, project env,
 │                            SQUANT_HOST_CHANNEL + per-kernel nonce, project NetworkPolicy, HookProfile::Kernel)
 ├─ JupyterManager ──spawns (on demand)──▶ jupyter_server role=Apps, one per open app version (A2-r1)
 │      (ServerApp + Voilà server extension, no Lab, read-only contents, root=<squant_home>/registry/apps/<NAME>/<version>)
 └─ WebView ── SPEC-0016 sandboxed <iframe> pointing at a SecretUrl (one origin per server)
```

*(A2-r1, I1)* **One server per trust scope.** A Studio server serves exactly one project and an Apps server exactly one published app version; each has its own port (hence its own browser origin, `localStorage` and IndexedDB), its own token, its own in-memory cookie secret, its own broker pipe and key, its own runtime dir and its own lab settings/workspaces dir. *(A2-r2, N1)* Cookies are **not** port-isolated: every `127.0.0.1` server receives every `127.0.0.1` cookie. A login cookie issued by A is still rejected by B, because B checks cookie signatures with its own in-memory secret (and S-M3-2 may remove the login cookie altogether). What this stops, and for whom *(A2-r2)*:
- **Frame script** (trusted output, widget JS) in A's frame cannot call B's server (no token, foreign `Origin` rejected, no CORS) and cannot script B's frame (sibling frames are cross-origin).
- **Pure-Python code** in A's kernels and jobs cannot read B's files, B's runtime files or B's token (§4.8, and no secret in any environment, §4.9.4).
- **A's server** cannot start a kernel outside its scope: the broker binds each pipe to its server's PID and scope, and refuses a `Spawn` whose `cwd` is outside it (`KernelOutsideProject`).
- **Not stopped:** same-user native code in A (§4.9.8 "Same-user native code") can read or write B's files and, on Windows, read B's server token from process memory.

Two `QNT` panels on the same project share that project's server (one trust domain). Caps: `max_studio_servers` (default 2, hard max 4) and `max_app_servers` (default 3, hard max 6); when a cap is reached the least recently used server with no live session is stopped, otherwise the launch fails with `TooManySessions`. Kernels are per notebook (JupyterLab default) and capped globally by `max_kernels` across all servers. The project — and with it the network policy, limits, host-service allowlist, `as_of` ceiling and subprocess opt-in — is resolved **by Rust** from the kernel's canonicalized `cwd` through `KernelPolicyResolver`; the frontend never supplies it.

#### 4.9.2 Rust contract (`src/jupyter/{mod,manager,broker,kernelspec,server_config,secret_url,policy}.rs`)

```rust
/// URL carrying a 256-bit token; `Debug`/`Display` print "[REDACTED]"; never serialized, logged or persisted.
pub struct SecretUrl(/* private */ String);
impl SecretUrl {
    pub fn expose(&self) -> &str;          // the only accessor; call sites are reviewed
    pub fn origin(&self) -> String;        // "http://127.0.0.1:<port>" (no token) — safe to log
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JupyterServerRole { Studio, Apps } // (A2-r1) Lab + Voilà preview rooted at ONE project | Voilà server extension rooted at ONE app snapshot

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JupyterView {
    // (A2-r1) `project` = canonical project dir inside projects_root; it selects (or starts) that project's server.
    Lab { project: std::path::PathBuf, path: Option<std::path::PathBuf> },        // project-relative notebook (Studio role)
    VoilaPreview { project: std::path::PathBuf, notebook: std::path::PathBuf },   // Studio role
    App { name: String, version: String },           // Apps role, immutable registry snapshot; selects that version's server
}

#[derive(Debug, Clone)]
pub struct JupyterHostConfig {
    pub squant_home: std::path::PathBuf,             // <squant_home>/jupyter/{config,data,runtime} live here
    pub projects_root: std::path::PathBuf,
    pub app_registry_root: std::path::PathBuf,       // <squant_home>/registry/apps
    pub frame_ancestors: Vec<String>,                // "http://tauri.localhost", "tauri://localhost" (+ "http://localhost:1420" in dev builds only)
    pub max_kernels: u8,                             // default 4, shared across all servers, hard max 8
    pub max_studio_servers: u8,                      // (A2-r1) default 2, hard max 4 (one per open project)
    pub max_app_servers: u8,                         // (A2-r1) default 3, hard max 6 (one per open app version)
    pub server_env: EnvFingerprint,                  // (A2-r1) core+jupyter+viz, no overlay (§4.5); every server runs from it
    pub kernel_idle_cull: std::time::Duration,       // default 30 min
    pub studio_idle_shutdown: std::time::Duration,   // default 15 min without a live session on that server
    pub apps_idle_shutdown: std::time::Duration,     // default 10 min
    pub server_limits: WorkerResourceLimits,         // default max_ram_mb = 300, 1 process (the server spawns nothing)
}

#[derive(Debug, Clone)]
pub struct JupyterLaunch {
    pub role: JupyterServerRole,
    pub view: JupyterView,                           // MUST match the role
    /// (A2-r1; was `env`) Env of the kernels this view may start: the project env (Studio) or the app's
    /// `env_fingerprint` (Apps). MUST contain the `jupyter` layer, else `JupyterUnavailable`. It is exposed to the
    /// server only as the one allowed kernelspec; the server process itself always runs from `server_env`.
    pub kernel_env: EnvFingerprint,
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

/// Kernelspec written by Rust (A2-r2, N2): master copies in <squant_home>/jupyter/kernelspecs/<name>/kernel.json (read only
/// by Rust); at each server launch Rust copies the ONE allowed spec into that server's own data dir
/// <squant_home>/jupyter/runtime/<server_id>/data/kernels/<name>/kernel.json, which is on that server's JUPYTER_PATH and readable by it.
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

/// Resolved by Rust from a canonical kernel cwd. Implemented by SPEC-0016 **M3** (A2-r1, I11) over its host-held
/// policy records (SPEC-0016 §4.1, never the writable manifest files); this Spec ships `DenyAllResolver`
/// (default: every spawn denied) and test fixtures, all in M2.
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
    /// Starts the view's server (one per project / app version, A2-r1) if needed, waits for its authenticated
    /// `ready` report and the listener-PID check (§4.9.4), returns a fresh view session.
    pub async fn launch(&self, launch: JupyterLaunch) -> Result<JupyterSession, SQuantError>;
    /// Releases one view. A server stops after its role's idle shutdown once none of its sessions is live.
    pub async fn stop(&self, session_id: u64) -> Result<(), SQuantError>;
    pub fn sessions(&self) -> Vec<JupyterSessionInfo>;
    /// Stops one server immediately: kills its kernels, deletes their connection files, frees the port.
    pub async fn stop_server(&self, server_id: u64) -> Result<(), SQuantError>; // (A2-r1: was by role)
    pub fn kernels(&self) -> Vec<KernelInfo>;
    pub async fn interrupt_kernel(&self, kernel_id: &str) -> Result<(), SQuantError>; // SetEvent on Windows, SIGINT on Unix
    pub async fn kill_kernel(&self, kernel_id: &str) -> Result<(), SQuantError>;
    /// Writes one broker-backed kernelspec per installed env containing the `jupyter` layer; removes stale ones.
    pub async fn sync_kernelspecs(&self, installed: &[(VenvProfile, EnvFingerprint)]) -> Result<Vec<KernelSpecRef>, SQuantError>;
    /// (A2-r2, R2-04) Re-runs the listener check of §4.9.2 for the session's server: Ok only if that server's child
    /// process is alive, is the PID that sent `ServerReady`, and is the ONLY listener on its port (IPv4 and IPv6,
    /// any local address). Called by SPEC-0016 before releasing a token URL and before every re-`hello`.
    pub fn verify_session(&self, session_id: u64) -> Result<(), SQuantError>;
    /// (A2-r2, R2-04) Server lifecycle events: `ServerExited { server_id, session_ids }` is sent as soon as Rust's wait
    /// on the child returns, and `ServerCompromised { server_id, session_ids }` when a periodic listener check fails
    /// (the server is then killed). SPEC-0016 tears every frame of those sessions down on either event.
    pub fn server_events(&self) -> tokio::sync::broadcast::Receiver<JupyterServerEvent>;
}

#[derive(Debug, Clone)]
pub enum JupyterServerEvent { ServerExited { server_id: u64, session_ids: Vec<u64> }, ServerCompromised { server_id: u64, session_ids: Vec<u64> } } // (A2-r2)

/// Wire protocol on \\.\pipe\squant-broker-<random 128-bit> (UDS `<squant_home>/jupyter/runtime/<server_id>/broker.sock`
/// in a 0700 dir, socket 0600, peer uid checked with SO_PEERCRED/getpeereid, on Unix): one pipe and one 256-bit key K
/// per server (A2-r1). u32-LE length-prefixed JSON control frames (<= 64 KiB).
/// (A2-r1, I3) Pipe creation: Rust creates the pipe BEFORE spawning the server, with FILE_FLAG_FIRST_PIPE_INSTANCE
/// (creation fails if any process already owns the name -> new random name once, then `JupyterUnavailable`),
/// PIPE_REJECT_REMOTE_CLIENTS, and a security descriptor whose DACL grants access to the current user SID only.
/// (A2-r2, N6) That DACL grants the user GENERIC_READ | GENERIC_WRITE but NOT FILE_CREATE_PIPE_INSTANCE, so another
/// process of the same user cannot add a rogue instance; only the broker (which holds the first-instance handle) adds
/// instances. Pure Python is also denied `_winapi.CreateNamedPipe` on `squant-*` names (§4.8). Residual: same-user native
/// code that rewrites the DACL can still add an instance -> the wrapper's proof_b check fails and the server does not
/// start (denial of service only; no secret is exposed, since K never crosses the pipe).
/// (A2-r2, R2-02) Peer binding: on every accepted connection the broker reads the client PID (Windows
/// GetNamedPipeClientProcessId, Linux SO_PEERCRED pid, macOS LOCAL_PEERPID) and closes the connection unless it equals
/// the PID of the server child spawned for that pipe. A process that has stolen K still cannot authenticate.
/// K and the token reach the server only on the inherited one-shot handle of §4.9.4 step 6, never in its environment.
/// (A2-r1, I3) Mutual authentication; K itself never crosses the pipe:
///   client -> {hello, c: 32 random bytes}
///   broker -> {s: 32 random bytes, proof_b: HMAC-SHA256(K, "squant-broker" || c || s)}
///   client verifies proof_b (else closes: it is not talking to the broker), then -> {proof_c: HMAC-SHA256(K, "squant-client" || s || c)}
///   broker verifies proof_c in constant time (else closes and logs `BrokerAuthFailed`) and accepts further frames.
/// Clients: the server's provisioner and the server wrapper (`ServerReady`). A failed client does not consume the
/// pipe: the broker keeps listening (new instance) until the server's authenticated client arrives or start-up times out.
pub enum BrokerRequest {
    /// (A2-r1, I3) Sent once by the server wrapper after it has bound its own listening socket (port 0 -> OS-assigned).
    ServerReady { port: u16, pid: u32 },
    Spawn { kernel_id: String, kernel_name: String, cwd: std::path::PathBuf, connection_file: std::path::PathBuf },
    Poll { kernel_id: String },
    Wait { kernel_id: String },
    Signal { kernel_id: String, signal: KernelSignal },
    Kill { kernel_id: String },
}
pub enum KernelSignal { Interrupt, Terminate }
pub enum BrokerReply { Spawned { pid: u32 }, Status { exit_code: Option<i32> }, Ok, Denied { reason: String } }

pub struct KernelBroker { /* owned by JupyterManager; one per Sentinel instance; one authenticated pipe per server (A2-r1) */ }
impl KernelBroker {
    /// (A2-r1) `server_id` is the server the request's pipe is bound to; its scope (project dir or app snapshot dir)
    /// bounds every `cwd` it may spawn in.
    pub async fn spawn(&self, server_id: u64, req: BrokerRequest) -> Result<BrokerReply, SQuantError>;
}

// New SQuantError variants (A2): JupyterUnavailable, TooManySessions, KernelOutsideProject, BrokerAuthFailed, PairDesync,
// (A2-r1) PolicyDrift { scope: String } (returned by SPEC-0016's resolver when a manifest differs from its host-held record)
// (`PairDesync` and `PolicyDrift` are raised by SPEC-0016; declared here so the error enum stays single-owner).
```

- At most **`max_kernels` = 4** concurrent kernels (configurable, hard max 8) across all servers; the fifth `Spawn` is refused with `TooManySessions` (JupyterLab shows "kernel failed to start"). *(A2-r1)* At most one server per project / app version, `max_studio_servers` Studio and `max_app_servers` Apps servers in total; at most 8 live view sessions.
- *(A2-r1, I3)* **Readiness without trusting a port number.** The server wrapper creates its listening socket itself (`127.0.0.1`, port 0) before any `ServerApp` code runs and hands it to Tornado. *(A2-r2, R2-01)* **Exclusive bind:** on Windows the wrapper sets `SO_EXCLUSIVEADDRUSE` before `bind` (without it, another process of the same user can bind the same `127.0.0.1:P` with `SO_REUSEADDR` and receive some of the connections; Windows' enhanced socket security only stops other accounts). On Linux and macOS it sets neither `SO_REUSEADDR` nor `SO_REUSEPORT`, so a second bind to `127.0.0.1:P` or `0.0.0.0:P` fails with `EADDRINUSE` while the server listens. The wrapper sends `ServerReady { port, pid }` over the authenticated pipe. **Listener check:** Rust reads the TCP tables of **both** IP families (`GetExtendedTcpTable` `AF_INET` and `AF_INET6` on Windows; `/proc/net/tcp` and `/proc/net/tcp6` + socket inode → PID on Linux; `proc_pidfdinfo` on macOS) and requires that **exactly one** listening socket uses port `P` on any local address, that it belongs to the spawned server PID, and that `pid` equals the child it spawned. Only then is the server `ready`, a `SecretUrl` minted and the token released to the WebView. There is no HTTP readiness probe from Rust (no HTTP crate, §4.13). *(A2-r2, R2-02)* The token reaches the server only on the inherited one-shot handle (§4.9.4 step 6), never in its environment or argv. Any mismatch kills the server and fails the launch with `JupyterUnavailable`; the token is never sent anywhere.
- *(A2-r2, R2-01/R2-04)* **Ownership is re-checked, not assumed once.** Rust repeats the listener check (a) in `verify_session`, which SPEC-0016 calls before every token-URL release and before every re-`hello` to a reloaded frame; and (b) every 2 s while the server has a live session. A failed periodic check (a second listener on `P`, or a listener not owned by the child) kills the server and emits `ServerCompromised`. Rust holds a wait on every server child, and `ServerExited` is emitted as soon as that wait returns, before any restart. SPEC-0016 sets every frame of the affected sessions to `about:blank` and drops their bridge nonces on either event (SPEC-0016 §4.3.3). **Residual (bounded):** after a server exits, its port is free. A process that binds it in the gap between the OS releasing the port and the host blanking the frame can answer requests the frame sends in that gap. The gap is the event latency: the M2/M3 tests require the frame to be blanked within **1 s** of the kill, and it never receives a new `hello`.
- `stop`/`stop_server`/`Drop` terminate kernels before the server, delete connection files and release ports; a crashed server is restarted on the next `launch` (its kernels are killed first, never orphaned: Job Object `KILL_ON_JOB_CLOSE`). *(A2-r2)* The restarted server gets a new port, token, pipe and key; no frame of the old server is reused.

#### 4.9.3 `jupyter_server` hardening (`python/squant/share/jupyter/etc/jupyter/jupyter_server_config.d/squant.json` + per-launch values from Rust)

Static settings ship in the wheel; per-launch values (root dir, frame ancestors, allowed kernelspec, parent origins, extension allowlist) are written by Rust to `<squant_home>/jupyter/runtime/<server_id>/launch.json` (user-only ACL, deleted on stop) and passed with `--config`; *(A2-r1)* the wrapper re-applies the security-relevant values of this table programmatically after all config files are loaded, so no `config.d` file in any `JUPYTER_PATH`/`sys.prefix` location can override them. *(A2-r2, R2-02; was "only in the server's environment (`JUPYTER_TOKEN`)")* The token is passed **only** on the inherited one-shot handle (§4.9.4 step 6) and set programmatically as `IdentityProvider.token`; it is never in the environment, on argv or on disk. *(A2-r1)* The table applies to **both roles** (the Apps role is a `ServerApp`, not standalone Voilà); role-specific values are marked.

| Setting | Value | Why |
|---|---|---|
| `ServerApp.ip` / port / `port_retries` | `127.0.0.1` / *(A2-r1)* a socket the wrapper binds itself on port 0 and hands to Tornado / `0` *(A2-r2: `SO_EXCLUSIVEADDRUSE` on Windows; no `SO_REUSEADDR`/`SO_REUSEPORT` on Unix)* | Loopback only; no bind race; while the server lives, no other socket can bind its port; readiness is the authenticated `ServerReady` + listener-PID check (§4.9.2), repeated while the server lives, not a token-bearing probe. |
| `IdentityProvider.token` (*(A2-r2)* set by the wrapper from the inherited handle; was via `JUPYTER_TOKEN`) | 256-bit random, per server start, *(A2-r1)* one server = one project or app version | `ServerApp.token` is deprecated in favour of `IdentityProvider.token`. |
| *(A2-r1)* `ServerApp.cookie_secret` / login cookie | 32 random bytes set in memory by the wrapper (never written: no `cookie_secret_file`); login cookie session-only (`IdentityProvider.cookie_options` without `expires_days`/`max_age`) or not set at all if spike S-M3-2 shows `appendToken` suffices | A kernel cannot read a persisted secret to forge a login cookie; nothing survives the server. |
| `ServerApp.allow_remote_access` / `local_hostnames` | `False` / `["127.0.0.1"]` | Host-header check against DNS rebinding (tested, §7). |
| *(A2-r1)* `ServerApp.allow_origin` / `allow_origin_pat` / `allow_credentials` | unset / unset / `False` | No CORS: a foreign origin cannot read API responses; WebSocket `check_origin` rejects a foreign `Origin` (tested, §7). |
| `ServerApp.allow_unauthenticated_access` | `False` | Every endpoint requires auth. |
| `ServerApp.disable_check_xsrf` | **`False`** (never changed) | Token-authenticated requests already skip XSRF; the common `disable_check_xsrf=True` iframe recipe is forbidden. |
| `ServerApp.terminals_enabled` | `False`; `jupyter_server_terminals` jpserver extension disabled | No terminals. The real guard is the broker + `HookProfile::Server`. |
| `ServerApp.jpserver_extensions` | Studio: enable only `jupyterlab`, `jupytext`, `voila` (preview), `squant_jupyter`. *(A2-r1)* Apps: enable only `voila`, `squant_jupyter`. Every other installed extension (`jupyter_lsp`, `jupyter_server_terminals`, `notebook_shim`, `jupyter_server_fileid`, `jupyter_server_ydoc`, …) `False` | Lean server (≈ 92 MB, 2.1 s start measured vs ≈ 100 MB, 5.1 s all-on). |
| *(A2-r1, I2)* Extension allowlist (`share/jupyter/etc/squant/server-allowlist.json`) | Before the server starts listening, the wrapper compares (a) the set of **enabled** server extensions with the role's list above and (b) every federated lab extension found on the labextension path (name, version, SHA-256 of its `package.json` and `static/remoteEntry.*.js`) with the pinned list (JupyterLab core, `@jupyter-widgets/jupyterlab-manager`, `jupyterlab-jupytext`, the bqplot / ipydatagrid / plotly / anywidget extensions of the `viz` layer, `@sentinel/*` of SPEC-0016). Any extra, missing-but-enabled or hash-mismatched entry → the wrapper exits before binding; Rust reports `JupyterUnavailable` | A `config.d` file or prebuilt lab extension can only come from the server env, which is first-party and overlay-free (§4.5); the allowlist proves it at every start. `disabledExtensions` remains a second layer, not the guard. |
| *(A2-r1)* `ContentsManager` | `squant_jupyter.GuardedContentsManager`: Studio — rejects (HTTP 403) save, rename, delete, upload, copy and new-file of any path whose final component is `squant.toml` or `squant-app.toml`, or any hidden path; Apps — read-only (every write 403) | The server's HTTP API cannot touch policy files (B1); the audit hook of §4.8 is the backstop. |
| `LabApp.extension_manager` | `"readonly"` | No package installs from the UI (no pip, no PyPI). |
| `LabApp.news_url` / `LabApp.check_for_updates_class` | `None` / `jupyterlab.handlers.announcements.NeverCheckForUpdate` | No outbound feed or update checks. |
| `KernelSpecManager.ensure_native_kernel` / `allowed_kernelspecs` | `False` / *(A2-r1)* exactly the one kernelspec of the launch's `kernel_env` | Only the broker-backed kernelspec of this project/app is visible. |
| `KernelProvisionerFactory.default_provisioner_name` | `"squant-broker"` | A stray kernelspec without metadata still goes through the broker. |
| `ContentsManager.allow_hidden` / `FileContentsManager.delete_to_trash` | `False` / `True` | Hides `.git/`, `.squant/`; matches `studio.project.delete_to_trash`. |
| `MappingKernelManager.cull_idle_timeout` / `cull_interval` / `cull_connected` | `1800` / `60` / `False` | Returns RAM from abandoned kernels. |
| *(A2-r1)* Lab state dirs | `LabApp.user_settings_dir` / `workspaces_dir` = `<squant_home>/jupyter/projects/<project_id>/{user-settings,workspaces}`; notary `db_file` and secret in the same per-project dir (Apps: in the server's runtime dir) | No lab setting, workspace or trust signature is shared between projects. |
| `ServerApp.tornado_settings.headers["Content-Security-Policy"]` (both roles, every HTML and error response) | `frame-ancestors <JupyterHostConfig.frame_ancestors>; default-src 'self'; connect-src 'self' ws://127.0.0.1:<port>; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline' ['unsafe-eval' only if spike S-M2-4 proves it necessary]; font-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'` | Allows embedding only by Sentinel's own origins; `default-src`/`connect-src 'self'` enforce **no CDN at runtime** (blocks widget-manager unpkg fallbacks and Voilà's cdnjs MathJax default). |
| `etc/jupyter/labconfig/page_config.json` | `{"appendToken": "true", "disabledExtensions": {…}, "sentinelParentOrigins": [<frame_ancestors>]}` | WebSocket token without relying on cross-site cookies; disabled plugins: extension manager, terminal, announcements, hub, logo, help links, about dialog, theme menu, *(A2-r1)* debugger (exact IDs = spike S-M2-11; this file is owned here, SPEC-0016 M3's branding scan verifies it and reports missing IDs as errata). |
| `VoilaConfiguration` (both roles; *(A2-r1)* Voilà runs as a server extension of the hardened `ServerApp`) | `strip_sources=True`, `show_tracebacks=False`, `file_allowlist` = app snapshot files only, local MathJax, `preheat_kernel` = 1 on the Apps role (availability in extension mode = spike S-M2-12); Apps `ServerApp.default_url` = `/voila/render/<entry .ipynb>` | Code-hidden apps; no CDN; every `ServerApp` row above (token, Host, Origin/CORS, XSRF, CSP, loopback) applies unchanged. |
| Server environment | `env_clear()` + `JUPYTER_CONFIG_DIR`, `JUPYTER_DATA_DIR`, `JUPYTER_RUNTIME_DIR`, `JUPYTER_PATH` (*(A2-r1)* per server: `<squant_home>/jupyter/runtime/<server_id>/…`, plus the per-project lab state dir), `JUPYTER_PLATFORM_DIRS=1`, `SQUANT_BROKER_PIPE` (the pipe name; not a secret), `SQUANT_SECRET_FD` *(A2-r2: the inherited handle/fd number of §4.9.4 step 6; `JUPYTER_TOKEN` and `SQUANT_BROKER_KEY` are removed from the environment)*, `SQUANT_EGRESS_POLICY=denied`, `SQUANT_HOOK_PROFILE=server`, the §4.8 path lists | Isolates from any user-global Jupyter config, kernelspecs and extensions, and from every other server. The interpreter is the **server env** (§4.5), never a project env. No secret is in the environment (§4.1). |
| Server process confinement | own Job Object: `server_limits.max_ram_mb` (300), `ACTIVE_PROCESS` limit 1, `KILL_ON_JOB_CLOSE`; *(A2-r2)* on Linux `prctl(PR_SET_DUMPABLE, 0)` as the wrapper's first statement | *(A2-r2, precise)* On **Windows** the server cannot create processes, even through native code paths that bypass the audit hook (Job Object). On **Linux and macOS** there is no Job Object: the audit hook is the only barrier against process creation, and native code in the server process could bypass it. The server runs only first-party, allowlisted code (§4.9.3 allowlist) and no user code, so that residual needs a bug in an allowlisted extension. On Linux, `PR_SET_DUMPABLE 0` makes the server's `/proc/<pid>/{environ,mem,…}` unreadable by other non-root processes of the same user. |

Launch: `{server_env}/python[.exe] -m squant._runtime.jupyter.server --role studio|apps --config <launch.json>` — a thin wrapper. *(A2-r2, N3: order corrected — the re-application must follow config loading, which happens inside the application's `initialize`)* In order:
1. On Linux, `prctl(PR_SET_DUMPABLE, 0)`. Assert the hook profile is active.
2. Read the token and K from the inherited handle `SQUANT_SECRET_FD`, then close it.
3. Set `WindowsSelectorEventLoopPolicy` on Windows. Authenticate to the broker pipe (§4.9.2).
4. Instantiate a `squant_jupyter` subclass of `LabApp` (Studio) or of `ServerApp` with only the Voilà and `squant_jupyter` extensions (Apps; *(A2-r1)* this replaces `Voila.launch_instance()`, whose standalone application does not use the `ServerApp`/`IdentityProvider` settings above), and call its `initialize`. The subclass overrides config loading so that, **after** every config file has been loaded, it re-applies the security values of this table and the token.
5. After extensions and lab extensions are discovered, but before the HTTP server binds, check the extension allowlist.
6. Bind the exclusive socket (§4.9.2) through the subclass's bind hook, so `port_retries` and Tornado's own `bind_sockets` are never used. The exact override points for the pinned `jupyter_server` are recorded by spike S-M2-12.
7. Send `ServerReady`, then `start()`. The base interpreter is spawned directly (not the venv `Scripts\*.exe` shim, which costs ≈ 12 MB per process).

#### 4.9.4 Kernel broker (`src/jupyter/broker.rs`, `python/squant/src/squant/_runtime/jupyter/{provisioner,broker_client,kernel}.py`)

- **Provisioner (`SquantBrokerProvisioner(KernelProvisionerBase)`, entry point `jupyter_client.kernel_provisioners: squant-broker`).** `pre_launch` calls `super().pre_launch()` (ports, connection info, HMAC key), forces `ip = "127.0.0.1"`, `transport = "tcp"`, then **drops** the `env` jupyter_client built and sends only `{kernel_id, kernel_name, cwd, connection_file}`. `launch_kernel(cmd)` sends `Spawn`; `poll`/`wait`/`send_signal`/`kill`/`terminate` are broker RPCs; `get_provisioner_info` persists only `kernel_id`. The provisioner holds no process handle and cannot spawn.
- **Broker steps for `Spawn`:**
  1. Verify the request arrived on the authenticated pipe of server `server_id`; canonicalize `cwd`; *(A2-r1)* it MUST lie inside **that server's scope** — its project dir (Studio) or its app snapshot dir (Apps) — else `Denied` + `KernelOutsideProject`. The connection file MUST lie in that server's `runtime/<server_id>/kernels/` dir.
  2. `KernelPolicyResolver::resolve(role, cwd)`; `None` or `Err` (incl. `PolicyDrift`) → `Denied` with the reason. Clamp `limits` to the pool maxima.
  3. Enforce `max_kernels` → `TooManySessions`.
  4. Read the connection file; reject unless `ip == "127.0.0.1"`, `transport == "tcp"`, `signature_scheme == "hmac-sha256"` and the key is ≥ 256 bits. The runtime dir `<squant_home>/jupyter/runtime/` has a user-only ACL (0700 on Unix); *(A2-r1)* sandboxed pure-Python code cannot read other servers' or kernels' files under it (§4.8; *(A2-r2)* native code can — §4.9.8).
  5. **Ignore `cmd` and the kernelspec argv on disk**; rebuild argv from the kernelspec Rust wrote: `[<env python>, -m, squant._runtime.jupyter.kernel, -f, <connection_file>]` — a tampered `kernel.json` cannot inject a command.
  6. Spawn through `pool::spawn_sandboxed` with the §4.1 env allowlist plus `SQUANT_HOST_CHANNEL` (the channel's pipe name only; *(A2-r2, R2-02)* the fresh 256-bit nonce is **not** in the environment — see "Secret hand-off" below), `SQUANT_AS_OF_CEILING`, `SQUANT_EGRESS_POLICY` (project policy), `SQUANT_HOOK_PROFILE=kernel` (+ `allow_subprocess`), `JPY_PARENT_PID` (inheritable handle to the broker process) and, on Windows, `JPY_INTERRUPT_EVENT` (inheritable Win32 event created by the broker).
  7. Assign a new Job Object: `KILL_ON_JOB_CLOSE`, `JOB_OBJECT_LIMIT_PROCESS_MEMORY` = `limits.max_ram_mb`, CPU rate = `max_cpu_percent`, `ACTIVE_PROCESS` = 1 unless `allow_subprocess` (then 16).
  8. *(A2-r1, I3)* **Port ownership check before `Spawned`.** jupyter_client chose the five ZMQ ports by bind-then-release, so another process could take one first. The broker replies `Spawned` only after the TCP table shows each of the five connection-file ports listened on by the new kernel PID, and no other listening port owned by it (polled, ≤ 1.5 s inside the 2.0 s kernel-ready budget). Otherwise it kills the kernel, deletes the connection file and replies `Denied { reason: "port not owned by kernel" }`. Because the provisioner returns from `launch_kernel` only on `Spawned`, the server does not connect to a port squatted **before** `Spawned`. *(A2-r2, R2-01)* After `Spawned`, a co-bind on a live kernel port is prevented only if libzmq binds exclusively. Its `tcp_listener` sets `SO_EXCLUSIVEADDRUSE` on Windows and `SO_REUSEADDR` (not `SO_REUSEPORT`) elsewhere; spike **S-M2-14** confirms this for the pinned `pyzmq` 27.3.0. Without it, an Architect amendment adds the 2 s periodic port check of §4.9.2 for kernels. Even then, a co-bound squatter can read the signed messages sent to it (cell source and outputs, never secrets) and drop them; it cannot forge messages without the key.
- *(A2-r2, R2-02)* **Secret hand-off (server and kernel).** Rust creates an anonymous pipe, writes the secrets as one length-prefixed frame, closes the write end, and lets the child inherit **only** the read end. On Windows the handle is passed through `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`, so no other handle leaks. On Unix the read end becomes fd 3, every other fd is close-on-exec, and `SQUANT_SECRET_FD=3`. The child reads it once, before any non-first-party code, and closes it. The secrets are: for the server, token and K; for a kernel, the host-channel nonce. The kernel's ZMQ HMAC key stays in its connection file, which only that kernel may read (§4.8). The host channel accepts a client only if its PID (Windows `GetNamedPipeClientProcessId`, Linux `SO_PEERCRED`, macOS `LOCAL_PEERPID`) equals the kernel PID it spawned, **and** the client presents the nonce. A stolen nonce is useless from another process. On Linux the kernel entry calls `prctl(PR_SET_DUMPABLE, 0)` first.
  9. Run an RSS watchdog; on breach the kernel is killed (`MemoryExceeded` logged; JupyterLab shows "kernel died", restartable).
- **Kernel entry (`squant._runtime.jupyter.kernel`)** *(A2-r2)* on Linux calls `prctl(PR_SET_DUMPABLE, 0)`, reads and closes the secret handle, then asserts the `sitecustomize` hooks are active (re-installs them idempotently if `-I` mode skipped `sitecustomize`, spike S-M2-5), installs the magics of §4.9.6, connects `SQUANT_HOST_CHANNEL`, then calls `IPKernelApp.launch_instance()`. `sq.*` APIs (host services, shared-memory Arrow, `as_of` ceiling, scratch) behave identically in kernels and jobs.
- **Limits.** Interactive kernels obey RAM/CPU limits, idle culling (30 min) and the RSS watchdog; `execution_timeout_ms` does not apply to interactive kernels (a long cell is legitimate) — it still applies unchanged to every job, including `JobKind::Notebook`.
- **Generated `kernel.json`** (by `sync_kernelspecs`): `{"argv": [...§step 5...], "display_name": "Python 3 (sandboxed)", "language": "python", "interrupt_mode": "signal", "env": {}, "metadata": {"kernel_provisioner": {"provisioner_name": "squant-broker", "config": {"env_fingerprint": "<64 hex>"}}, "debugger": false}}` *(A2-r1, I5: was `true`)*. When more than one env is installed the display name gains a suffix ` · <profile> · <fp8>`.
- *(A2-r1, I5)* **Debugger disabled.** With `"debugger": true` ipykernel opens a debugpy listener on 127.0.0.1 that carries no HMAC and is not one of the five brokered ports. Until a spike (S-M2-13) shows how debugpy binds and authenticates under ipykernel 7.4 and an Architect amendment brokers and accounts for that listener, the kernelspec says `false`, the Lab debugger plugin is in `disabledExtensions`, and a `debug_request` gets an error reply. `debugpy` stays installed (an ipykernel dependency); user code that calls `debugpy.listen` itself gets an ordinary loopback socket like any other user socket, and its adapter subprocess is blocked by `ACTIVE_PROCESS` unless `allow_subprocess`.

#### 4.9.5 Windows specifics

- **Interrupt.** `ipykernel` 7.x does not support message-mode interrupt on Windows, so kernelspecs use `"interrupt_mode": "signal"`; the broker implements `Signal { Interrupt }` as `SetEvent(JPY_INTERRUPT_EVENT)`, which ipykernel's parent poller turns into `KeyboardInterrupt`. `Terminate` → Job Object termination.
- **ZMQ transport** is TCP on 127.0.0.1 (the ipc transport is unavailable on Windows); the guard against other local processes is the HMAC-SHA256 key in the user-only connection file, deleted on kernel exit, *(A2-r1)* plus the port-ownership check of §4.9.4 step 8, *(A2-r2)* plus libzmq's exclusive bind (S-M2-14).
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
| Single sandbox implementation (env allowlist, hooks, Job Object, nonce) | **Kept**: kernels spawn only through `pool::spawn_sandboxed`. The server cannot spawn: on every OS through the audit hook, and *(A2-r2, precise)* on Windows also through the Job Object (`ACTIVE_PROCESS` = 1). | *(A2-r2)* On Linux and macOS the audit hook is the only barrier against process creation by native code in the server (it runs only allowlisted first-party code, §4.9.3). |
| Loopback-only, token-authenticated notebook server | **Kept**: `127.0.0.1`, 256-bit token, host check, XSRF on, CSP `frame-ancestors` limited to Sentinel origins; *(A2-r1)* same table for both roles, no CORS, foreign-`Origin` WebSockets rejected. | Token reaches the WebView only as a `SecretUrl` fetched immediately before `iframe.src` (SPEC-0016), and only after `verify_session` passes. *(A2-r2, precise)* A squat **before** readiness fails the launch; a co-bind **while** the server lives is prevented by the exclusive bind (Windows `SO_EXCLUSIVEADDRUSE`, no `SO_REUSEPORT` on Unix) and detected by the 2 s re-check; a squat **after** the server exits is the next-but-one row. |
| *(A2-r1)* Per-project isolation | *(A2-r2; was "Kept by construction")* **Kept against frame script and pure-Python code**: one server, origin, token, cookie secret, pipe and runtime dir per project / app version; the broker binds each pipe to its server's PID and scope; no secret in any environment; `projects_root` and `<squant_home>` protected per process kind (§4.8); cookies are shared across ports but signed per server (§4.9.1). | **Not kept against same-user native code** — row "Same-user native code". |
| *(A2-r1)* Policy integrity (B1) | **New guard**: security fields come only from host-held records (SPEC-0016 §4.1); manifests are write-protected against sandboxed Python (§4.8) and the server API (`GuardedContentsManager`); a manifest that differs from its record blocks kernel start (`PolicyDrift`) until the user approves or reverts the diff. | Native code (ctypes, C extensions) running as the same OS user can bypass PEP 578 hooks and write any user file, including the host records. Such code can already open sockets and create processes directly, so policy files add no capability it lacks; the guard closes the pure-Python, HTTP-API and frame-JS paths. See row "Same-user native code" for the bound and the open owner question. |
| Kernel channels | **New surface**: ZMQ TCP ports on 127.0.0.1 are reachable by any local process. | Guarded by the 256-bit HMAC key in a user-only connection file deleted on exit, *(A2-r1)* by the port-ownership check before `Spawned`, and by the §4.8 read-deny for pure-Python code. A same-user process (or native code) that reads the file can run code in the kernel — equivalent to that user running Python directly; no secrets are in kernels. Accepted. *(A2-r2)* A co-bind on a live kernel port after `Spawned` is prevented by libzmq's exclusive bind (S-M2-14); without it, such a squatter can read the cell code and outputs sent to that port, but not forge messages. |
| *(A2-r1)* Debugger listener | **Removed**: `"debugger": false`; Lab debugger plugin disabled (§4.9.4). | Re-enabling needs spike S-M2-13 and an amendment that brokers the listener. |
| Hard interrupt | **Weakened on Windows**: message-mode interrupt unsupported by ipykernel. | Signal mode via the broker's inheritable event (`SetEvent`); test requires `KeyboardInterrupt` within 1 s; fallback is kill + restart from Lab. |
| Audit-hook egress & process-creation denial | **Kept with the existing residual**: native code (incl. libzmq) bypasses PEP 578 hooks on every OS *(A2-r2; was "on Windows/macOS")*. | No secrets in server/kernels/workers; on Windows, Job Object `ACTIVE_PROCESS` limits block native process creation in the server and (default) kernels; on Linux, a network namespace for `Denied` processes where available. |
| *(A2-r2)* **Same-user native code** (the canonical residual; SPEC-0016 §4.9 and ADR-0002 §3/§6 refer here) | **Not defended by the sandbox.** Code that runs as the same OS user outside PEP 578 — a C extension, `ctypes`/`cffi` called from a cell, a library's native path, or any other program the user runs — is not bound by any audit-hook rule. | It **can**: read and write any file of the user (other projects, policy records, schedules, registry, keys, the `uv` tool); on Linux and macOS open sockets and create processes (on Windows the Job Object still limits process creation); on Windows read another process's memory (`ReadProcessMemory`; macOS restricts this to debugger-entitled processes), and so obtain another server's token and use that server's API to start a kernel under that project's policy; rewrite a pipe DACL and block a server start (DoS). **Bounds and compensating controls:** no BYOK, LLM or vault secret is ever in a sandboxed process (host services hold them, §4.7); a stolen broker key or host-channel nonce is useless because every pipe checks the client PID (§4.9.2, §4.9.4); on Linux `PR_SET_DUMPABLE 0` blocks reading server and kernel memory and environment; a policy record changed by native code takes effect only at the next kernel spawn or job, and the drift card shows a `squant.toml` change but not a changed record (records carry no integrity tag — a tag key would be readable by the same code). This is the capability of any program the user runs; Sentinel does not claim to contain it. **Open owner question (asked; not in this Spec):** confine kernels and jobs with a restricted token or AppContainer (Windows) and Landlock or a separate uid (Linux). |
| *(A2-r2, R2-10)* Frame navigation inside `frame-src http://127.0.0.1:*` (SPEC-0015 D-CSP-1) | **New surface**: the Tauri CSP is static and cannot name a per-launch port, so script in a notebook frame (outputs, widget JS) can navigate that frame to **any** `127.0.0.1` port: another user's or a dev server, or a squatter. | Controls: the frame has no `allow-popups`/`allow-top-navigation` (it cannot leave its slot); no `remote` Tauri capability; the parent bridge accepts only the exact session origin and nonce; foreign servers do not have Sentinel's token, and Sentinel's servers reject a foreign `Host`/`Origin`; the source is an IP literal, so DNS rebinding does not apply. SPEC-0016 §4.3.3 hides the frame within **1.5 s** of losing the bridge heartbeat, and blanks it within **5 s** of a reload without a valid `bridge.ready`. **Residual:** a foreign local page can be visible in the panel for at most 1.5 s, can run its own script in its own origin while hidden (no access to Sentinel), and can start a download, which is never auto-opened (S-M3-7). Narrowing `frame-src` per window is checked by S-M3-7; if feasible, an amendment narrows it. |
| *(A2-r2, R2-04)* Port reuse after a server exits | **New surface**: the port of an exited server is free while its frames may still poll it. | `ServerExited`/`ServerCompromised` blank every frame of the server and drop the bridge nonce; a reload never gets a new `hello` without `verify_session`. **Residual:** requests the frame sends between the exit and the blanking (tested ≤ 1 s) may reach a process that bound the port. |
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
| `bqplot` / `bqscales` | 0.13.1 / 0.3.7 | viz (*(A2-r1)* declared by SPEC-0015 §4.12) | Apache-2.0 | → `traittypes` BSD; listed here because its lab extension is audited by this gate and runs in the server env |
| `ipydatagrid` | 1.4.0 | viz (*(A2-r1)* declared by SPEC-0015 §4.12) | BSD-3-Clause | → `py2vega` BSD-3 → `gast` BSD-3 |
| `plotly` / `anywidget` | 7.2.0 / 0.11.0 | viz (SPEC-0015 §4.12) | MIT / MIT | → `narwhals` MIT, `psygnal` BSD-3 |

*(A2-r2, R2-12/R2-14/R2-16)* **`perspective-python` is not in any pre-installed layer** (its A2-r1 row is removed). It is deferred, owner decision pending — see the boxed note in SPEC-0015 §4.12. Notebook grids use `ipydatagrid`. The lab-extension allowlist of §4.9.3 therefore lists no Perspective extension, and the M2 licence gate never meets its bundled viewer/engine JS. The desktop app's own `@perspective-dev/*` npm packages (SPEC-0020 shared engine) are unaffected.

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
| `(CC-BY-4.0 AND OFL-1.1 AND MIT)` | 2 | `@fortawesome/fontawesome-free` 5.15.4 — allowlist entry; attribution notice shipped in `third-party-notices.txt` (§4.12.3) |
| **EPL-2.0** | 2 | **`elkjs` 0.9.3** inside the JupyterLab core `static/` bundle — **approved reviewed exception** (owner decision (a)): unmodified, exact pin, source location recorded |
| Public Domain | 1 | `jsonify` (only in `jupyter-collaboration`, excluded with it) |

Our own lab extensions (SPEC-0016 M3) add only MIT/BSD/ISC/Apache-2.0/OFL-1.1 dependencies; `@jupyterlab/*` peers are provided by the host bundle.

#### 4.12.3 Reviewed exceptions in `license-allowlist.toml` (all owner-approved; each entry carries an exact version pin, the SPDX id, the unmodified-use statement and a one-paragraph justification)

*(A2-r1 count)* Four **reviewed exceptions** (libzmq, `certifi`, `fqdn`, `elkjs`) plus two **recorded elections/attributions** (`dompurify`, Font Awesome) — six allowlist entries in total.

| Entry (SPDX) | Exact pin | Ecosystem / where the file sits | Justification (summary) |
|---|---|---|---|
| `libzmq` (`MPL-2.0`) | the libzmq bundled in `pyzmq` **27.3.0** (libzmq version recorded from the wheel by S-M2-8) | statically linked into `pyzmq`'s `zmq/backend/cython/_zmq.*.pyd/.so` (Executable Form) | File-level copyleft; unmodified; kernel transport (carried over, re-attributed to ipykernel) |
| `certifi` (`MPL-2.0`) | **2026.11.20** *(A2-r1; latest on PyPI 2026-12-09; `uv.lock` MUST resolve exactly this, else the allowlist entry is re-reviewed)* | Python package (`cacert.pem` data file) | CA bundle data file; unmodified; unavoidable via `requests`/`httpx` |
| `fqdn` (`MPL-2.0`) | **1.6.0** | Python package (source form) | Unmodified; unavoidable via `jsonschema[format-nongpl]` in `jupyter-events` |
| `elkjs` (`EPL-2.0`) | **0.9.3** | minified into JupyterLab 4.6.7 core `share/jupyter/lab/static/` (Object Code form) | Weak copyleft; unmodified; compiled into Lab core static assets |
| `dompurify` (`MPL-2.0 OR Apache-2.0` → **`Apache-2.0`**) | **3.4.17** | Lab core static bundle | Dual licence, election recorded |
| `@fortawesome/fontawesome-free` (`CC-BY-4.0 AND OFL-1.1 AND MIT`) | **5.15.4** | Lab core static bundle | Attribution notice required and shipped |

*(A2-r1, I19)* **Distribution and obligations.**
- **How Sentinel distributes these files.** Default path: Sentinel does **not** redistribute third-party wheels; `uv` fetches them from PyPI on the user's machine at provisioning (§4.5), unmodified. Offline path: a wheelhouse or uv cache that Sentinel ships (installer or export) **is** redistribution of the unmodified wheels, including libzmq in Executable Form and elkjs in Object Code form. Because the offline path is supported, the obligations below are met in **every** build, whichever path a user takes.
- **Obligations met.** MPL-2.0 §3.2(a) (Executable Form: tell recipients how to obtain the Source Code Form, keep the licence) and §3.3/§3.4 (notices kept); *(A2-r2, N15: citation corrected; was "§3.2")* EPL-2.0 §3.1(a) (distribution in any form, including Object Code: make the Source Code available and tell recipients how to obtain it) and §3.3 (copyright and attribution notices kept); §3.1(b) is not used (no different licence is applied). No file is modified, so no source has to be published by Sentinel; the notice points at the upstream source of the exact version.
- **Notice file.** `python -m squant._runtime.license_audit --notices <out>` (M2) writes `third-party-notices.txt` from the audited env: for every package and bundled npm entry its SPDX id, exact version and licence text, and for each of the six entries above also the upstream source URL at that exact version (libzmq: `https://github.com/zeromq/libzmq` tag; `certifi`/`fqdn`: PyPI sdist URL; `elkjs`: `https://github.com/kieler/elkjs` tag `0.9.3`; Font Awesome attribution text). It is written into every provisioned env at `<env>/share/squant/third-party-notices.txt`, and into the root of any shipped wheelhouse. The gate fails if the file is missing or lacks any of the six entries.
- **EPL-2.0 position.** Sentinel takes `elkjs` under **EPL-2.0 only**; no Secondary Licence (Exhibit A, GPL-2.0-or-later) is elected or relied on. It is used unmodified, as part of the separately distributed JupyterLab module, never combined into Sentinel's own code. A version bump of any of the six entries invalidates its allowlist entry and needs a new review.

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

  | Component | Sub-budget (*(A2-r1)* metric of §5.1) | Measured basis (2026-12-08, Win11, RSS) | Measured by |
  |---|---|---|---|
  | `jupyter_server` (Studio role, lean extensions, ≥ 1 kernel attached) | **≤ 130 MB** | 92 MB idle, 96–101 MB with a kernel | SPEC-0009 M2 |
  | First kernel, fixture workload (`import pandas, numpy, ipywidgets, plotly, bqplot, ipydatagrid` + 100k×6 float frame) | **≤ 150 MB** (idle ≤ 80 MB) | 59.5 MB idle, 107 MB loaded | SPEC-0009 M2 |
  | JupyterLab frontend (cross-site iframe renderer process in WebView2) | **≤ 300 MB** | estimate 150–300 MB (spike S-M3-1) | SPEC-0016 M3 |
  | Headroom (broker pipes, Voilà preview handler, transient) | 20 MB | — | — |
  | **Studio session total** | **≤ 600 MB** | | SPEC-0016 M3 (end-to-end) |

  **Each additional kernel** (same fixture workload) may cost **≤ 150 MB** and is added on top of the 600 MB, so with the cap of 4 kernels a Studio session never exceeds **1,050 MB**. The per-kernel Job Object cap (`max_ram_mb`, default 512 MB) remains the hard safety limit for user workloads; the 150 MB figure is the budget for the fixture workload. The Apps role (Voilà, no Lab frontend) gets **≤ 110 MB** server + **≤ 150 MB** per app kernel, counted per open notebook-app panel and outside the Studio budget. *(A2-r1)* A Studio session is one open project (one server); a second project open at the same time is a second session with its own 600 MB ceiling, measured the same way.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

### 5.1 *(A2-r1, I21)* How the Studio RAM ceiling is measured

- **Metric.** Windows (the release gate): **private bytes** (`PROCESS_MEMORY_COUNTERS_EX.PrivateUsage`, i.e. psutil `memory_info().private`), which counts each process's committed private memory once and no shared pages. Linux: **PSS** (`/proc/<pid>/smaps_rollup` `Pss`). macOS is informational only. The 2026-12-08 basis numbers were RSS and are kept as history, not as the metric.
- **Process set and attribution.** *Server* = the server PID (it has no children, `ACTIVE_PROCESS` = 1). *First kernel* = the kernel PID plus any descendants. *Frontend* = the **increase** of the sum over every WebView2 process of the Sentinel app (`msedgewebview2.exe` browser, GPU, utility and renderer processes descending from the app's WebView2 browser process) between a baseline sample (app running, same launchpad, `QNT` not open) and the loaded state; this attributes the cross-site iframe renderer and any growth of shared WebView2 processes to Studio without having to map a renderer to an origin. *Host growth* = the increase of the Sentinel host process between the same two samples (manager, broker, pipes), counted against the 20 MB headroom.
- **Fixture workload.** `crates/sentinel-squant/tests/fixtures/jupyter/studio_ram_fixture.ipynb` (M2): imports `pandas`, `numpy`, `ipywidgets`, `plotly`, `bqplot`, `ipydatagrid`; builds a 100,000 × 6 float frame; displays one Plotly figure, one bqplot line chart and one ipydatagrid grid of 1,000 rows. Opened in a freshly started Studio session for a fixture project.
- **Sampling.** Run all cells; wait until the kernel is idle and the three outputs have rendered; sample every 1 s for 60 s. Each component's value is its **maximum** over the window; the session total is the sum of those maxima (conservative). The baseline is the mean of 10 samples taken over 10 s just before opening `QNT`.
- **Pass rule.** Three consecutive runs on the Windows CI runner (§6.1); **every** run must meet every sub-budget (server ≤ 130, first kernel ≤ 150 and ≤ 80 idle before the fixture runs, frontend ≤ 300, host growth ≤ 20) and the total ≤ 600 MB. Additional kernels: open a second notebook with the same fixture; its kernel ≤ 150 MB under the same rule. All per-component values of all runs are pasted in the handoff and PR body.
- **Tools and owners.** `benches/jupyter_bench.rs` measures server and kernel with `windows-sys` `GetProcessMemoryInfo` / `smaps_rollup` (no new crate) in SPEC-0009 M2; SPEC-0016 M3 owns the end-to-end harness (built app, WebView2 process tree via psutil) and the session total.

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
uv --version                                                                  # (A2-r1) MUST print uv 0.13.13
uv run --project python/squant --frozen python -m squant._runtime.advisory_gate --waivers python/squant/advisory-waivers.toml --scan python/squant/uv.lock   # (A2-r2) advisory gate, §4.5.1; needs osv-scanner v2.7.1 on PATH; exit 0 = pass with waivers applied
# M2 only
uv sync --project python/squant --frozen --extra jupyter
uv run --project python/squant --frozen --extra jupyter python -m pytest python/squant/tests/jupyter
npm --prefix python/squant/js ci
npm --prefix python/squant/js run build
uv run --project python/squant --frozen --extra jupyter python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml --npm
cargo test -p sentinel-squant jupyter
cargo bench -p sentinel-squant --bench jupyter_bench
node python/squant/js/scripts/bundled-npm-sbom.mjs --env python/squant/.venv --out python/squant/js/build/bundled-npm.cdx.json   # (A2-r2) writes the SBOM the next line scans
uv run --project python/squant --frozen python -m squant._runtime.advisory_gate --waivers python/squant/advisory-waivers.toml --scan python/squant/uv.lock python/squant/js/package-lock.json python/squant/js/build/bundled-npm.cdx.json   # (A2-r2; replaces `npm audit` and `--sbom`) §4.5.1
uv run --project python/squant --frozen --extra jupyter python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml --npm --notices python/squant/js/build/third-party-notices.txt   # (A2-r1)
# always last
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

### 6.1 *(A2-r1, I20)* CI jobs this Spec's criteria depend on

*(A2-r2: re-read against `main` at `d001410`)* `main`'s `.github/workflows/ci.yml` is Ubuntu-only and runs no `uv`, pytest, licence or advisory step. It has a `changes` job that sets `code=true` unless every changed path matches `docs/*`, `specs/*`, `*.md` or `.github/workflows/pages.yml`, so `python/squant/**` already counts as code and the filter needs **no** extension. Its always-running `ci-ok` job is the single required check, and the file says "New jobs must be added to `ci-ok.needs`". No Spec's closed list contains `.github/workflows/**`. **This Spec owns the requirement; the Tech Lead implements it as one narrow chore PR (`chore/ci-squant`) that edits `.github/workflows/ci.yml` and adds `.github/workflows/squant-advisory-weekly.yml`**, in the increments below. *(A2-r2, R2-17; replaces "skipped by `if: hashFiles(...)`", which GitHub Actions does not accept in a job-level `if`: there only the `github`, `needs`, `vars` and `inputs` contexts and the status functions are available)* **Gating.** Each PR-time SQuant job (`squant-python`, `squant-labext`, `squant-windows`) declares `needs: changes` and `if: needs.changes.outputs.code == 'true'`, like the existing jobs, and is added to `ci-ok.needs`. Inside the job, a **step-level input gate** follows `actions/checkout`: a step `id: inputs` (`shell: bash`, also on Windows) writes `present=true` to `$GITHUB_OUTPUT` iff the job's input file exists (`python/squant/pyproject.toml`; for `squant-labext`, `python/squant/js/package.json`), else `present=false`, and every later step has `if: steps.inputs.outputs.present == 'true'`. While the inputs are absent, the job succeeds with its steps skipped, so the chore can merge before SPEC-0009 M1, and `ci-ok` treats it as passed. **Weekly job.** `squant-advisory-weekly` lives in its own workflow file with `on: schedule` (weekly) and `workflow_dispatch`, so adding the schedule does not make `ci.yml`'s heavy jobs run weekly. It is not in `ci-ok.needs`. **Pins:** every third-party action is pinned by full commit SHA (`actions/checkout`, `astral-sh/setup-uv`, `actions/setup-node`). `osv-scanner` **v2.7.1** is downloaded from its GitHub release (`osv-scanner_linux_amd64`), and the step checks the SHA-256 written in the workflow before running it. **Permissions:** each new job declares `permissions: contents: read`; only `squant-advisory-weekly` adds `issues: write`. The workflow-level `permissions` are not changed. **Blocking:** through `ci-ok` (§4.5.1); the existing `changes` filter is unchanged.

| Job | Runner | Steps (exact tool pins in the workflow) | Needed by | Lands |
|---|---|---|---|---|
| `squant-python` | `ubuntu-latest` | checkout + input gate; `astral-sh/setup-uv` (SHA-pinned) with `version: "0.13.13"`; `uv sync --project python/squant --frozen` (+ `--all-extras` once SPEC-0015 M2 declares them); `pytest python/squant/tests`; licence gate; *(A2-r2)* `osv-scanner` v2.7.1 (hash-checked) + `python -m squant._runtime.advisory_gate --waivers python/squant/advisory-waivers.toml --scan python/squant/uv.lock` | SPEC-0009 M1 §7 (licence, advisory, uv pin), SPEC-0015 M2, SPEC-0016 M2 | increment 1, before SPEC-0009 M1 merges |
| `squant-advisory-weekly` (file `.github/workflows/squant-advisory-weekly.yml`) | `ubuntu-latest`; `on: schedule` weekly + `workflow_dispatch`, against `main`; **not** in `ci-ok.needs` | checkout + input gate; the advisory-gate step of `squant-python` (+ the npm inputs of `squant-labext` once increment 2 lands, which needs `npm ci`, the build and the SBOM step); on failure opens an issue labelled `security` with `gh issue create` (`permissions: contents: read, issues: write`) | §4.5.1 out-of-band path | increment 1 |
| `squant-labext` | `ubuntu-latest` | checkout + input gate (`python/squant/js/package.json`); `actions/setup-node` (SHA-pinned) with an exact Node version; `npm ci` + `npm run build` in `python/squant/js`; `uv sync --frozen --extra jupyter --extra viz`; `bundled-npm-sbom.mjs`; *(A2-r2; replaces `npm audit`)* advisory gate with `--scan python/squant/uv.lock python/squant/js/package-lock.json python/squant/js/build/bundled-npm.cdx.json`; `license_audit --npm --notices` | SPEC-0009 M2 (pipeline, npm licence and advisory gates), SPEC-0016 M3 | increment 2, before SPEC-0009 M2 merges |
| `squant-windows` | `windows-latest` (**required**: Job Objects, `SetEvent` interrupt, WebView2, `SO_EXCLUSIVEADDRUSE`) | checkout + input gate; setup-uv as above; `cargo test -p sentinel-squant jupyter` (interrupt, sandbox parity, port/pipe/peer-PID tests); `cargo bench -p sentinel-squant --bench jupyter_bench`; from SPEC-0016 M3 on, the Studio RAM harness of §5.1 against a `tauri build` of the app | SPEC-0009 M2 interrupt + RAM criteria, SPEC-0016 M3 RAM criterion | increment 2 (RAM step added when SPEC-0016 M3 opens its PR) |

Scope limit: the chore adds only these jobs, their caches and their names in `ci-ok.needs`; it changes no other existing job, adds no secret, and grants no `permissions` beyond `contents: read` per job and `issues: write` for the weekly job. *(A2-r2)* Increment 3 (with SPEC-0015 M3): the release-build step that downloads the pinned `uv` 0.13.13 archive for each target, checks it against the release's published `.sha256`, checks the extracted executable against the SHA-256 recorded in `python/squant/uv-runtime.toml`, and places the binary at `apps/desktop/src-tauri/binaries/uv-<target-triple>[.exe]` for `bundle.externalBin` (§4.5, SPEC-0015 §4.9).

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
- [ ] *(A2-r1, B1)* Protected-path test, for each of `Worker`, `Server`, `Kernel`: writing, appending, renaming onto, deleting or `os.replace`-ing a fixture `<project>/squant.toml` (also via `../squant.toml` and via a different-case path on Windows) raises `PermissionError` and leaves it byte-identical; the same for `squant-app.toml`, a file under `<squant_home>/state/` and `<squant_home>/registry/`; reading a file under `<squant_home>/{state,keys,jupyter}` raises `PermissionError` except the path in `SQUANT_READABLE_FILES`; writing inside the job's scratch dir still succeeds; `PYTHONDONTWRITEBYTECODE=1` is set and importing a module writes nothing under `<squant_home>/envs/`. *(A2-r2, R2-03)* With fixture projects A and B under a fixture `projects_root`: a job with `project_root = A` writes inside A, and gets `PermissionError` when writing, renaming into, listing or reading `B/notebooks/x.ipynb` and `B/apps/N/app.py` (also through `../B`, and through a different-case path on Windows); a job with `project_root = None` gets `PermissionError` writing anywhere under `projects_root`; `WorkerPool::new` rejects a `SandboxRoots` whose `projects_root` lies inside `squant_home`, or the reverse.
- [ ] *(A2-r1, owner decision #45)* Kalshi deny: under `AllowList([api.elections.kalshi.com:443, *.kalshi.com:443])` a connect/`getaddrinfo` to those hosts raises `PermissionError`, and `egress::validate_rule` rejects both rules.
- [ ] *(A2-r1, D3)* Instant mapping: on a fixture daily bar whose `known_at_ns` is its close, `sq.prices(..., as_of_date=<1 ns before known_at>)` excludes it and `as_of_date=<known_at>` includes it; `as_of_date=date(d)` equals `as_of_date=d 23:59:59.999999999Z`; a naive `datetime` raises `TypeError`; the same three checks pass for `sq.macro`.
- [ ] *(A2-r1, I7/I20)* `uv --version` prints `0.13.13`, `pyproject.toml` contains `required-version = "==0.13.13"`, and running `uv sync` with another `uv` version fails; the advisory gate runs in CI over `uv.lock` and passes (or every finding is matched by a non-expired waiver in `advisory-waivers.toml`); a fixture waiver past its `expires` date fails the gate.
- [ ] *(A2-r2, R2-05/R2-09, N7)* `python/squant/tests/test_advisory_gate.py`, with saved `osv-scanner` JSON fixtures (`--osv-json`, no network) and `--today` fixed, shows: an unwaived finding → exit 1; a finding waived by its alias (GHSA id where OSV reports a PYSEC id) with matching ecosystem, normalised package and exact version → exit 0, and the waiver is printed with its days left; the same waiver with another `version` → exit 1; an entry past `expires` → exit 1; an entry with `expires − approved_on` = 91 days, or a missing `approved_on`, or `approved_on` after today → exit 1 (malformed); an unused waiver → warning, exit 0; with `--scan`, a scanner exit code of 128 or 127 → exit 1.
- [ ] *(A2-r2, R2-18)* Runtime `uv`: `python/squant/uv-runtime.toml` holds version `0.13.13` and four target hashes (values pasted in the PR body with the archive `.sha256` they were checked against); `UvBinary::locate` accepts a fixture candidate whose SHA-256 equals a test pin and rejects one that differs by one byte, and provisioning then fails naming the expected version and the checked paths, with no env directory created; the hash is re-checked on every provisioning run (a candidate swapped after `locate` fails the next run); `rg -n "cfg\(debug_assertions\)" crates/sentinel-squant/src/uv_env.rs` shows the `PATH` fallback compiled only in debug builds.
- [ ] *(A1)* Scratch test proves quota enforcement (`ScratchQuotaExceeded` past a 1 MB test quota) and that `ATTACH … (READ_ONLY)` production writes fail via `sq.scratch()`.
- [ ] *(A1)* `DotWidgetSpec` round-trips Python decorator → JSON → Rust struct losslessly, and invalid names (`.volarb`, `.TOO_LONG_NAME_12345`) or out-of-range parameters are rejected before user code runs. *(A2)* A spec JSON without the A2 fields deserializes with defaults; `select_param` naming an undeclared param and `run_label` > 12 chars are rejected; the four new `OutputKind`s round-trip.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` in production Rust code (`cargo clippy -- -D warnings` exits `0`).
- [ ] *(A2)* `Cargo.lock` / `uv.lock` diffs contain only packages introduced by this milestone's declared dependencies (and their transitive dependencies); the diff stat and package list are in the PR body.

**M2** *(A2; replaces the A1 Marimo criterion with stricter Jupyter criteria)*
- [ ] `JupyterManager::launch` starts a Studio-role server and an Apps-role server bound to `127.0.0.1` only (a connect to the machine's non-loopback address on the port fails); every REST/WebSocket endpoint returns 403 without the token; `Debug`/`Display` of `JupyterSession` and `SecretUrl` print `[REDACTED]`; the token never appears in logs, argv (`/proc` / process command line), `launch.json` or any persisted file; `stop` of the last session followed by the idle shutdown (test: 0 s) releases the port. *(A2-r1)* No `jupyter_cookie_secret` (or any file containing the cookie secret) exists under `<squant_home>` while or after a server runs; the login cookie, if set, has no `Expires`/`Max-Age`.
- [ ] *(A2-r1, I6)* HTTP hardening, run against **both** a Studio-role and an Apps-role server: a request with `Host: rebind.example:<port>` (valid token) gets 403; a WebSocket upgrade to a kernel channel with `Origin: http://evil.example` (valid token) is rejected; a cross-origin `OPTIONS`/`GET` gets no `Access-Control-Allow-Origin` header; the effective config has `allow_origin` and `allow_origin_pat` unset; every HTML response (`/lab`, `/voila/render/…`, `/login`, a 404 page) carries the §4.9.3 CSP including `frame-ancestors`; every Apps-role contents write (`PUT`/`PATCH`/`DELETE /api/contents/…`) returns 403.
- [ ] *(A2-r1, I1)* Isolation: two projects A and B open → two servers with different ports and tokens; with A's token, every request to B's server returns 403; a `POST /api/sessions` on A's server with a path in B (or `../B`) fails and the broker logs `KernelOutsideProject`; a kernel in A cannot `open()` B's connection file or anything under `<squant_home>/jupyter/runtime/<B's server_id>/` (`PermissionError`); lab settings written through A's `/lab/api/settings` are absent from B's. *(A2-r2, R2-03)* A kernel in A gets `PermissionError` writing or reading `B/notebooks/*`, an Apps-role kernel gets `PermissionError` writing anywhere under `projects_root`, and A's Contents API cannot address B (path outside root → 404/403).
- [ ] *(A2-r2, R2-02)* No secret in environments: the environment Rust builds for a Studio server spawn and for a kernel spawn (asserted on the `SandboxSpawn` value the test captures) contains no token, no K and no host-channel nonce, and `SQUANT_SECRET_FD` refers to a handle that is closed after start-up. Linux: a kernel in A gets `PermissionError` (hook) opening `/proc/<B server pid>/environ` and `/proc/<B kernel pid>/mem`, and a native `open` of the same paths from a C-extension fixture fails with `EACCES` (`PR_SET_DUMPABLE 0`). Every OS: a fixture client that knows the correct K but is not the server PID is refused by the broker pipe, and a fixture client that presents the correct host-channel nonce from another PID is refused by the host channel.
- [ ] *(A2-r2, N2)* Kernelspecs: the only `kernel.json` a server can list is the one Rust copied into `<squant_home>/jupyter/runtime/<server_id>/data/kernels/`; the server's `GET /api/kernelspecs` returns exactly that one; a kernel cannot read `<squant_home>/jupyter/kernelspecs/` (`PermissionError`).
- [ ] *(A2-r1, B1)* Manifest protection through the server: `PUT /api/contents/squant.toml` (and rename/delete/upload onto it) returns 403 and the file is unchanged; a cell running `open('../squant.toml','w')` raises `PermissionError`; with `DenyAllResolver` replaced by a fixture resolver that reads a host record, a manifest edited out-of-band makes the next `Spawn` return `Denied` with `PolicyDrift`.
- [ ] *(A2-r1, I2)* Server env and allowlists: `launch` refuses a `server_env` with an overlay (`JupyterUnavailable`); a fixture package in a project **overlay** that ships `etc/jupyter/jupyter_server_config.d/evil.json` (enabling a server extension) and a prebuilt lab extension is installed in the kernel env: the server's enabled extensions and the lab extensions served to the frontend equal the allowlist exactly and the kernel still imports the package; adding an unlisted lab extension to a copy of the server env makes the server exit before listening and `launch` fail with `JupyterUnavailable`.
- [ ] *(A2-r1, I3)* Squatting and pipe tests: a fixture process that connects to the broker pipe and fails the HMAC handshake is disconnected (`BrokerAuthFailed`) and the real server still authenticates afterwards; a fixture "broker" that does not know K fails the client's `proof_b` check and the wrapper exits without sending `proof_c`; a forged `ServerReady` whose port is listened on by another PID makes `launch` fail with `JupyterUnavailable` and no `SecretUrl` is created (token never sent); creating the pipe when a fixture already owns the name fails `FIRST_PIPE_INSTANCE` and retries under a new name; a kernel whose connection-file port is pre-bound by a fixture process is killed and `Spawn` returns `Denied` before the server connects; *(A2-r2, R2-01)* after `ServerReady`, a same-user fixture that binds the server's port (Windows: with `SO_REUSEADDR`, on `127.0.0.1` and on `0.0.0.0`; Linux: with `SO_REUSEADDR` and with `SO_REUSEPORT`) gets a bind error; a fixture listener on `[::]:P` or `0.0.0.0:P` that exists makes `verify_session` fail and, within 2 s, the periodic check kills the server and emits `ServerCompromised`; *(A2-r2, R2-04)* killing a server emits `ServerExited` naming its sessions before `launch` restarts it, and the restarted server has a new port and token; *(A2-r2, N6)* pure Python in a kernel calling `_winapi.CreateNamedPipe(r'\\.\pipe\squant-broker-<name>', ...)` raises `PermissionError`, and a native fixture (Windows) without `FILE_CREATE_PIPE_INSTANCE` cannot add an instance; a remote-client and a second-user connection to the pipe are refused (Windows: DACL/`PIPE_REJECT_REMOTE_CLIENTS` assertions; Unix: socket mode 0600 and peer-uid check).
- [ ] *(A2-r1, I5)* Debugger off: generated `kernel.json` has `"debugger": false`; after `kernel_info` and a `debug_request`, the kernel PID owns exactly the five connection-file listening ports and the reply is an error.
- [ ] Kernel cap: a fifth concurrent kernel (any role mix) is refused with `TooManySessions`; after one kernel is killed a new one starts.
- [ ] Broker integrity: a kernelspec without `kernel_provisioner` metadata is still launched through `squant-broker`; a kernel whose `cwd` lies outside `projects_root`/`app_registry_root` is refused (`KernelOutsideProject`); a tampered `kernel.json` argv (`["cmd", "/c", "calc"]`) is ignored and the broker's argv is used; a connection file with `ip = "0.0.0.0"` is refused; a provisioner presenting a wrong broker nonce is disconnected and `BrokerAuthFailed` is logged; `DenyAllResolver` refuses every spawn.
- [ ] Kernel sandbox parity: inside a broker-spawned kernel, `AWS_SECRET_ACCESS_KEY`/`SENTINEL_UNMANAGED_SECRET` set in the host are absent; `socket.create_connection(("203.0.113.10", 80))` raises `PermissionError` under `Denied`; an allowlisted host service succeeds and a non-allowlisted one raises `PermissionError` through `SQUANT_HOST_CHANNEL`; `sq.prices(..., as_of_date=ceiling + 1 day)` raises; `%pip install x` and `!dir` print the Studio-environment guidance and execute nothing.
- [ ] Server confinement: inside the server process (test hook endpoint of `squant_jupyter`, test builds only) `subprocess.Popen` raises `PermissionError`; GET `/terminals`, `/api/terminals` and `/lab/api/extensions` (install) return 404/403; with the egress hook in log mode, starting the server and opening Lab produces **zero** non-loopback connection attempts (news/update checks off).
- [ ] Windows interrupt: interrupting `while True: pass` through `interrupt_kernel` (and through Lab's interrupt button, which goes via the provisioner) raises `KeyboardInterrupt` within 1 s and the kernel stays alive (Windows CI runner; Unix: SIGINT path).
- [ ] Job Object memory kill: a kernel allocating past its `max_ram_mb` is killed, `kernels()` no longer lists it, connection files are deleted, and the server stays healthy.
- [ ] Headless parity: the same fixture notebook produces identical text outputs through `JobKind::Notebook` and through a broker kernel driven by `nbclient` (inside a test job).
- [ ] `%%sqq` magic: against a mock `query` host service, a cell without `as_of` raises `ValueError` (E301 surfaced), with `as_of` it binds an Arrow-backed table to the named variable.
- [ ] Lab-extension pipeline: `npm --prefix python/squant/js run build` builds `fixtures/hello-ext`, the provisioned env lists it as enabled, `third-party-licenses.json` is produced, and Node is absent from the provisioned env.
- [ ] Licence gate on the fully resolved `jupyter` + `viz` env: zero GPL/AGPL/LGPL; the only ⚠ entries are the six allowlist entries of §4.12.3 (four reviewed exceptions + two elections/attributions), each at its exact pinned version (*(A2-r1)* `certifi` 2026.11.20 — any other version fails); *(A2-r1, I19)* `third-party-notices.txt` is produced, exists in the provisioned env at `share/squant/third-party-notices.txt`, and lists each of the six entries with SPDX id, exact version, licence text and upstream source URL, plus the EPL-2.0-only statement for `elkjs`; *(A2-r2)* the advisory gate of §4.5.1 over `package-lock.json` and the bundled-npm SBOM passes in CI; no `perspective-python` and no Perspective lab extension is resolvable from `uv.lock` or present in the server env; `python-lsp-server`, `jupyterlab-lsp`, `docstring-to-markdown`, `jupyter-collaboration` and `marimo` are not resolvable from `uv.lock`; a fixture lab extension declaring `GPL-3.0` fails the npm audit.
- [ ] §5 M2 budgets met (server cold start, kernel ready incl. the port check, broker RPC, interrupt, server ≤ 130 MB, first kernel ≤ 150 MB fixture / ≤ 80 MB idle, additional kernel ≤ 150 MB) *(A2-r1)* measured exactly as §5.1 (metric, fixture, 60 s max window, three passing runs on the `squant-windows` CI job); `jupyter_bench` output recorded.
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
| **M1 — runtime core** | §4.1 pool + `spawn_sandboxed`, §4.2 shm bridge, §4.3 SDK core, §4.5 provisioner + Python/npm-capable licence gate, §4.6 jobs incl. `JobKind::Notebook`, §4.7 host services, §4.8 egress + hook profiles, §4.10 scratch, §4.11 dot-widget runner, `squant` package core (`_runtime`, `widgets.py`, `scratch.py`, `macro`/`prices`), `core` layer, *(A2-r2)* `SandboxRoots` and the per-process roots of §4.8, `UvBinary` + `uv-runtime.toml`, the advisory gate script (Python input) | SPEC-0001/0002/0003/0011 (merged); `uv` on the dev machine (0.13.13 installed) | **Now** |
| **M2 — Jupyter** | §4.9 `JupyterManager`, `KernelBroker`, `KernelPolicyResolver` + `DenyAllResolver`, kernelspecs, provisioner package, server/Voilà config hardening, magics, §4.9.7 lab-extension build pipeline, §4.12 Jupyter-layer licence audit, `jupyter` layer, *(A2-r2)* exclusive bind + repeated listener check, `verify_session`/`server_events`, secret hand-off + peer-PID checks, `/proc` and named-pipe denies, npm inputs of the advisory gate | M1 merged; *(A2-r2, R2-13)* **SPEC-0015 M2 merged** (the `viz` layer: `bqplot`, `ipydatagrid`, `plotly`, `anywidget`, used by the server env, the lab-extension allowlist, `studio_ram_fixture.ipynb` and the M2 licence gate); owner licence exceptions (a) — **granted 2026-12-08** | After M1 and SPEC-0015 M2 merge |

*(A2-r2)* The graph stays acyclic: SPEC-0015 M2 needs only SPEC-0009 M1 (and SPEC-0015 M1), never SPEC-0009 M2. Downstream: SPEC-0016 M2 needs M1 (+ SPEC-0015); SPEC-0016 M3 needs M2 *(A2-r1: M3 is also where SPEC-0016 implements `KernelPolicyResolver`, whose trait ships in M2, so no SPEC-0016 milestone implements a type from a milestone it does not depend on)*; SPEC-0018's Rust track needs M1. *(A2-r1)* **Merge gate (ADR-0002 §9):** M2 relies on the Jupyter engine and therefore merges only after the `/AGENTS.md` + `crates/sentinel-squant/AGENTS.md` text of ADR-0002 §8 is applied on `main`; M1 does not and is not gated. M1 needs CI increment 1 (§6.1) and M2 needs increment 2 on `main` before they merge.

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
| S-M2-11 | Exact core plugin IDs to disable in `page_config.json` for the pinned JupyterLab (logo, help links, about, announcements, extension manager, terminal, hub, theme menu, *(A2-r1)* debugger) | Recorded list; Lab loads with them disabled (consumed by SPEC-0016 M3's branding scan) |
| *(A2-r1)* S-M2-12 | Voilà as a `ServerApp` extension (Apps role): `strip_sources`, `show_tracebacks`, `file_allowlist`, local MathJax and `preheat_kernel` behave as in standalone mode; the wrapper's own-socket hand-off works for `LabApp` and `ServerApp` on Windows and Linux; exact server-extension module names (e.g. jupytext's) for the allowlist | Test per setting; if preheat is unavailable, measured warm latency handed to SPEC-0016 for an amendment of its notebook-app budget |
| *(A2-r1)* S-M2-13 | How debugpy binds and authenticates under ipykernel 7.4 (in-process adapter or subprocess, access token, single client) | Recorded result; the debugger stays off unless an amendment brokers the listener |
| *(A2-r2)* S-M2-14 | Whether libzmq in the pinned `pyzmq` 27.3.0 binds kernel ports with `SO_EXCLUSIVEADDRUSE` on Windows and without `SO_REUSEPORT` on Linux (upstream `tcp_listener` does), and the exact libzmq version (also needed by the §4.12.3 libzmq entry) | Test: a same-user fixture cannot co-bind a live kernel port on either OS; recorded libzmq version. Negative → amendment adding the 2 s port re-check for kernels |
| *(A2-r2)* S-M2-15 | Secret hand-off: handle inheritance through `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` with `env_clear` and Job Objects (Windows), fd 3 with close-on-exec elsewhere (Unix); `prctl(PR_SET_DUMPABLE, 0)` from the wrapper and kernel entry via the stdlib (`ctypes` before hooks are armed, or a tiny first-party extension) makes `/proc/<pid>/{environ,mem}` unreadable to another same-uid process | Tests of §7 (R2-02) green on Windows and Linux; recorded mechanism |
