# SPEC-0016: SQuant Studio — `QNT` Notebook Workspace, Local Git Projects, Notebook→App Publishing (`WIDGETS` / `.CMD`), Scheduling & Export Bundles

- **Spec ID:** `SPEC-0016`
- **Status:** `Draft`
- **Execution Wave:** `Wave 6 (Parallel — SPEC-0013 ∥ SPEC-0016 ∥ SPEC-0017 ∥ SPEC-0018)`
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context)`
- **Depends On:** `SPEC-0005`, `SPEC-0006`, `SPEC-0008`, `SPEC-0009`, `SPEC-0015`
- **Target Subsystem(s):** `crates/sentinel-squant/src/studio`, `python/squant` (`studio`, `apps`), `apps/desktop/src/squant` (Studio, gallery, dot-app host)
- **Branch / Worktree Convention:** `feat/spec-0016-squant-studio-and-app-publishing`
- **Architectural References:** `docs/architecture/02-engineering-governance-and-ui.md` §7 (Marimo vs Jupyter, `.CMD` widgets), `crates/sentinel-squant/AGENTS.md` §5, `apps/desktop/AGENTS.md`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 6 branch. This Spec MUST NOT edit `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`, `python/squant/{pyproject.toml,uv.lock}`, `apps/desktop/src-tauri/**`, `apps/desktop/src/registry/**` or `apps/desktop/package.json` — all were pre-wired by `SPEC-0015`. If a missing hook is discovered, stop and record it in handoff `open_risks` for an Architect amendment.

---

## 1. Goal

Turn the SQuant runtime into a complete local-first research workspace: the **`QNT`** command opens **SQuant Studio** (project browser, embedded token-authenticated Marimo editor, run console, environment manager, history), every project is a **local git repository**, any notebook or module can be **published as a versioned terminal app** invoked by a dot-command (`.NAME`) and listed by **`WIDGETS`**, apps and notebooks can be **scheduled**, and projects/apps are **shared through signed, hash-verified export bundles** (no cloud). Published apps render inside Sentinel's tiling shell through the SPEC-0005 plug-in contracts (`WIDGET_REGISTRATIONS`, `WidgetMountContext`) with no user HTML/JS ever executing in the main WebView for native apps, and with origin-isolated sandboxed iframes for notebook apps. Measurable end state: `QNT` and `WIDGETS` promoted to `Implemented`, publish→render of a fixture app under the §5 budgets, and a reproducible export→import round trip.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. Parallel Wave 6 boundaries: `SPEC-0013` (`crates/sentinel-extract/**`, `python/sentinel_extract/**`), `SPEC-0017` (`…/analytics/**`, `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**`), `SPEC-0018` (`…/assistant/**`, `python/squant/src/squant/ai/**`). All are disjoint from the list below.

### Authorized Paths (Closed List)
- `crates/sentinel-squant/src/studio/**`
- `crates/sentinel-squant/tests/studio_*.rs`, `crates/sentinel-squant/tests/fixtures/studio/**`
- `crates/sentinel-squant/benches/studio_bench.rs` *(replaces the SPEC-0015 stub)*
- `python/squant/src/squant/studio/**` *(incl. `templates/**` starter notebooks)*
- `python/squant/src/squant/apps/**`
- `python/squant/tests/studio/**`
- `apps/desktop/src/squant/index.ts`
- `apps/desktop/src/squant/studio/**`
- `apps/desktop/src/squant/apps/**`
- `apps/desktop/src/squant/shared/**` *(Studio UI primitives; read-only for other Specs)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY)
- `apps/desktop/src/squant/analytics/**`, `crates/sentinel-squant/src/analytics/**` — `SPEC-0017`
- `apps/desktop/src/squant/assistant/**`, `crates/sentinel-squant/src/assistant/**` — `SPEC-0018`
- `apps/desktop/src/squant/ipc/**`, `crates/sentinel-squant/src/{query,catalog,control}/**` — `SPEC-0015` (consume only)

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`
- SPEC-0009 runtime files (`crates/sentinel-squant/src/{pool,uv_env,jobs,host_services,egress,shm_bridge,marimo,dot_widgets,scratch}.rs`, `python/squant/src/squant/_runtime/**`, `python/squant/src/squant/widgets.py`)
- `python/squant/{pyproject.toml,uv.lock,license-allowlist.toml}`, `python/squant/src/squant/__init__.py`
- `apps/desktop/src-tauri/**`, `apps/desktop/src/{ipc,registry,shell,command-bar,styles,telemetry,widgets}/**`, `apps/desktop/src/main.*`, `apps/desktop/package.json`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.*`, `docs/history.jsonl`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Cloud hosting, multi-user servers, remote git (`push`/`pull`/`fetch`/clone over network), app stores. Sharing is file-based only.
- A Jupyter server or kernel. `.ipynb` is supported by conversion only (§4.3); rationale: the AGENTS-mandated primary engine is Marimo, a second server adds RAM, a `pyzmq`/kernel attack surface and noisy JSON diffs, while conversion covers the import/export need.
- Query language, field catalog (`SPEC-0015`); backtesting, portfolio/risk, chart renderers for `Scatter`/`Heatmap`/`Histogram`/`BoxPlot`, `PORT`/`PRTU` (`SPEC-0017`); AI assistant (`SPEC-0018`; this Spec only provides the `StudioExtension` host of §4.8).
- Promoting command statuses in `sentinel-core` (Architect cross-cutting edit after merge).
- OS-level background services: schedules run only while Sentinel is running.

---

## 4. Contracts & Types

Rules **S1** (no new crate edges), **S2**, **S3/D4** (outputs > 1,000 rows only via `squant_arrow`), **S5** (no secrets in projects, bundles or logs), **D3** (every run has an explicit `as_of`), **D5** (freshness + provenance on every app panel) apply. All Rust ops are registered through the frozen `studio::register(router, pool, cfg)` (SPEC-0015 §4.2).

### 4.1 Projects (`src/studio/project.rs`)

- A project is `<projects_root>/<project_id>/` (`project_id` = 26-char ULID, canonicalized; symlinks escaping `projects_root` are rejected) containing:
  ```
  squant.toml          # manifest (below)
  notebooks/*.py       # Marimo notebooks
  apps/<NAME>/app.py   # dot-app modules (optional extra modules alongside)
  queries/*.sqq  universes/*.sqq
  requirements.in  requirements.lock   # optional overlay (hash-pinned)
  outputs/             # run outputs (git-ignored)
  .squant/             # local state (git-ignored)
  ```
- `squant.toml`:
  ```toml
  [project]   id = "01J…"  name = "…"  created_at = "2026-…Z"  profile = "numpy2"  layers = ["data", "viz", "analytics"]
  [limits]    max_ram_mb = 512  timeout_ms = 120000          # clamped to pool maxima
  [network]   policy = "denied"                               # or: allow = [{ host = "api.example.com", port = 443 }]
  [as_of]     default = "now"                                 # or a fixed RFC 3339 instant
  [[schedule]] …                                              # §4.6
  ```
- Unknown top-level tables (e.g. `[assistant]`, owned by `SPEC-0018`) MUST be preserved verbatim on rewrite and otherwise ignored.
- **Host-service allowlist (every job and Marimo session this Spec launches):** `{"query", "catalog"}` ∪ `{"backtest"}` (always; inert if SPEC-0017 is absent) ∪ `{"llm"}` **only if** `[assistant] sdk_enabled = true`. `as_of_ceiling` = the run's explicit `as_of` (Rule **D3**).
- Ops: `studio.project.{list,create,open,rename,delete_to_trash,settings_get,settings_set}`, `studio.notebook.{list,create_from_template,read,write,rename}`. `write` is atomic (temp + rename), requires the caller's `base_sha256` to match the on-disk file (else `EditConflict`) and returns the new hash.
- **Environment manager:** `studio.env.{status,set_layers,add_package,remove_package,lock,provision}`. `lock` runs `uv pip compile --generate-hashes requirements.in -o requirements.lock` host-side (explicit user action; the only package-index access), `provision` calls SPEC-0009 `UvProvisioner` with the overlay; license warnings are persisted in `squant.toml` `[env.license_warnings]` and shown as amber badges.

### 4.2 Local Versioning (`src/studio/vcs.rs`)

```rust
pub trait ProjectVcs: Send + Sync {
    fn init(&self, root: &std::path::Path) -> Result<(), SQuantError>;
    fn status(&self, root: &std::path::Path) -> Result<Vec<FileStatus>, SQuantError>;
    fn commit(&self, root: &std::path::Path, message: &str, author: &Author) -> Result<CommitId, SQuantError>;
    fn log(&self, root: &std::path::Path, limit: usize) -> Result<Vec<CommitInfo>, SQuantError>;
    fn diff(&self, root: &std::path::Path, from: &CommitId, to: Option<&CommitId>) -> Result<Vec<FileDiff>, SQuantError>; // text, <= 2 MiB
    fn restore(&self, root: &std::path::Path, commit: &CommitId, paths: &[std::path::PathBuf]) -> Result<(), SQuantError>;
    fn tag(&self, root: &std::path::Path, name: &str, commit: &CommitId) -> Result<(), SQuantError>;
}
```

- Implementation `GixVcs` over `gix` (pre-declared by SPEC-0015, no network features). If the SPEC-0015 handoff recorded `gix` as `cargo deny`-blocked, implement `SnapshotVcs` instead: content-addressed snapshots under `.squant/snapshots/` with the same trait and tests. No network operation exists in either implementation.
- Publishing tags commits `app/<NAME>/v<semver>`; `.gitignore` always contains `outputs/`, `.squant/`, `*.lock.tmp`.

### 4.3 Notebooks & `QNT` Studio (`src/studio/notebooks.rs`, `apps/desktop/src/squant/studio/**`)

- `studio.marimo.open { project_id, notebook }` launches SPEC-0009 `MarimoLaunch { mode: Edit, watch: true, network: <project policy>, limits: <project limits> }` and returns a session handle; the UI resolves the token URL through `studio.marimo.url { session_id }` immediately before setting the iframe `src` and never stores or logs it.
- Embedding: `<iframe sandbox="allow-scripts allow-same-origin allow-forms allow-downloads" referrerpolicy="no-referrer">` pointing at `http://127.0.0.1:<port>` (cross-origin to the Tauri origin, so `allow-same-origin` grants no access to Sentinel's DOM or IPC); no `allow-popups`, no `allow-top-navigation`. Allowed by SPEC-0015's CSP `frame-src`.
- `.ipynb` compatibility: `studio.notebook.import_ipynb` converts with `marimo convert` and `studio.notebook.export_ipynb` with `marimo export ipynb`, both executed as SPEC-0009 jobs (`NetworkPolicy::Denied`, no host services). Import never executes notebook code.
- Studio layout (single `QNT` panel, keyboard-first): left — project tree + history; centre — Marimo editor; right rail — tabs (Run console, Publish, Schedules, Environment, plus `StudioExtension` tabs of §4.8); top — project `as_of` selector (Rule **D3**), env status badge, network-policy badge.
- Starter templates (`python/squant/src/squant/studio/templates/`): `screen.py`, `timeseries.py`, `fundamentals_pit.py`, `dot_app.py`, each using `sq.query` with an explicit `as_of`.

### 4.4 Notebook → App Publishing (`src/studio/publish.rs`, `python/squant/src/squant/apps/`)

Two app kinds, both invoked as `.NAME` (SPEC-0009 §4.11 naming) and listed by `WIDGETS`:

| Kind | Source | Render path | User code location |
|---|---|---|---|
| `dot` (native) | module with `@sq.widget(...)` (from a notebook cell export or `apps/<NAME>/app.py`) | worker job → Arrow outputs → Sentinel-native renderers (Perspective, Lightweight Charts, SPEC-0017 renderers) + auto-generated control bar from `ParamSpec` | worker only; zero user HTML/JS in the WebView |
| `notebook` | Marimo notebook snapshot | SPEC-0009 `MarimoLaunch { mode: Run }` (code hidden, read-only app view) in the sandboxed iframe of §4.3 | worker / Marimo kernel only |

Python: `sq.app.publish(source: str, *, name: str, kind: Literal["dot","notebook"], version: str, title: str | None = None, notes: str = "") -> AppRef` (calls op `studio.app.publish`). Pipeline (each step deterministic, all-or-nothing):

1. **Lint** (Python `ast`, no execution): app code MUST NOT import `socket`, `subprocess`, `ctypes`, `multiprocessing`, `sqlite3`, or call `duckdb.connect`, read `os.environ`/`SENTINEL_*`; violations block `dot` publishing unless `allow_unverified=True`, which records `pit = "unverified"` in the manifest and renders a permanent amber `UNVERIFIED` badge. Notebook apps get the same lint as warnings.
2. **Dry run** in a fresh worker (`JobPriority::Batch`, project limits, `seed = 0`, default params, `as_of_ceiling` = project default) capturing each output's Arrow schema fingerprint and `squant.query_hash` set.
3. **Snapshot** into `<squant_home>/registry/apps/<NAME>/<version>/` (immutable, read-only file attributes): copied sources + `squant-app.toml` + `MANIFEST.sha256` (SHA-256 per file, sorted) + optional ed25519 signature.
4. **Tag** the project commit (`app/<NAME>/v<version>`; dirty working tree → commit prompt or `DirtyProject` error).
5. **Register** atomically in `<squant_home>/registry/index.toml`; the active version is pinned; `studio.app.{list,describe,set_active,rollback,unpublish}` manage it. Re-publishing an existing `name@version` with different content fails `VersionConflict`.

`squant-app.toml`:
```toml
[app]      name = "VOLARB"  title = "…"  version = "1.2.0"  kind = "dot"  entry = "app.py"  project_id = "01J…"  commit = "<sha>"  published_at = "…Z"  origin = "local"  # | "imported"
[runtime]  profile = "numpy2"  layers = ["data","viz"]  env_fingerprint = "<hex>"  overlay_lock_sha256 = "<hex>"
[limits]   max_ram_mb = 512  timeout_ms = 30000
[network]  policy = "denied"
[data]     datasets = ["raw_ohlcv","corporate_actions"]  pit = "guaranteed"   # | "unverified"
[widget]   spec_json = "<DotWidgetSpec JSON>"  output_schema_fingerprints = { main = "<hex>" }
[signature] alg = "ed25519"  public_key = "<hex>"  value = "<hex>"           # optional
```

### 4.5 Terminal Integration — `QNT`, `WIDGETS`, `.NAME` (`apps/desktop/src/squant/index.ts`, `apps/**`)

- `index.ts` exports `WIDGET_REGISTRATIONS` with codes `['QNT']` (Studio), `['WIDGETS']` (gallery), `['.*']` (dot-app host), merged with `import.meta.glob('./*/registration.ts', { eager: true })` exports named `SQUANT_REGISTRATIONS` (used by `SPEC-0017` for `PORT`/`PRTU`). Discovery by the shell uses SPEC-0015's bootstrap hook.
- **Dot-app host:** reads `ctx.invokedCode` (`.VOLARB`) and `ctx.modifier` (`key=value` pairs, validated against `ParamSpec`), calls `studio.app.describe`, renders the auto-generated control bar (tokens only; `tabular-nums` numerics; FIGI params resolve through `ctx.canonicalFigi`/ticker-group sync; `AsOf` param defaults to project `as_of`), runs `studio.app.run` (`JobPriority::Interactive`) and fetches each output with `squant_arrow("studio.app.output", { run_id, output_id })`.
- **Renderer contract (frozen; `apps/desktop/src/squant/apps/contracts.ts`):**
  ```ts
  export type OutputKind = 'Table' | 'TimeSeries' | 'Scatter' | 'Heatmap' | 'Histogram' | 'BoxPlot' | 'Kpi' | 'Text';
  export interface OutputRendererHandle { update(arrow: ArrayBuffer): void; setVisible(visible: boolean): void; dispose(): void }
  export interface OutputRenderer { readonly kind: OutputKind; render(container: HTMLElement, arrow: ArrayBuffer, options: Readonly<Record<string, unknown>>): OutputRendererHandle }
  ```
  This Spec implements `Table` (FINOS Perspective in a dedicated worker under `apps/desktop/src/squant/apps/workers/`, created lazily, terminated on unmount), `TimeSeries` (Lightweight Charts), `Kpi`, `Text` (rendered with `textContent` only — never `innerHTML`). Other kinds are discovered from `import.meta.glob('../analytics/renderers.ts', { eager: true })` export `OUTPUT_RENDERERS: readonly OutputRenderer[]`; when absent the panel shows "renderer unavailable" with the data row count.
- **Freshness & provenance (Rule D5):** each app panel reports `onFreshnessChange` from output metadata: historical fixed `as_of` → `*`; otherwise age of `squant.max_known_at` mapped through the shell's `A`/`L`/`S` thresholds. A provenance footer shows app `name@version`, commit, `env_fingerprint` prefix, `query_hash` prefixes and `as_of`; clicking it opens `sq.explain` text.
- **`WIDGETS` gallery:** Perspective-backed list of registered apps (name, title, version, kind, PIT badge, signature state, origin, last run, schedule), actions: open, set active version, rollback, export, unpublish.
- `setVisible(false)` pauses refresh timers and render loops; `unmount()` cancels in-flight runs (`JobHandle::cancel`) and disposes renderers.

### 4.6 Scheduling (`src/studio/scheduler.rs`)

```toml
[[schedule]]
id = "eod-screen"            # ^[a-z0-9-]{1,32}$
cron = "0 22 * * 1-5"        # croner syntax, 5 fields
tz = "America/Sao_Paulo"     # IANA, evaluated with jiff (bundled tzdb)
target = { app = "VOLARB", params = { figi = "FIGI:BBG000B9XRY4" } }   # | { notebook = "notebooks/x.py" } | { query = "queries/screen.sqq" }
as_of = "trigger"            # run as_of = trigger instant (default) | fixed RFC 3339
catch_up = "skip"            # | "run_once" (one run for any missed window since last success)
max_runtime_ms = 600000
retain_runs = 30
```

- In-process scheduler with an injectable `Clock` trait; dispatches `JobPriority::Scheduled` jobs (max 1 concurrent scheduled job by default); state in `<squant_home>/scheduler/state.json` (atomic writes). Runs only while Sentinel runs; on start, applies `catch_up`.
- Outputs: workers write Arrow/Parquet to their scratch `artifacts/`; the host moves them to `<project>/outputs/runs/<schedule_id>/<UTC run ts>/` with a `run.json` (status, `JobExit`, wall time, peak RSS, `data_fingerprint`, `query_hash`es). Oldest runs beyond `retain_runs` are deleted.
- Events on `squant_events`: `studio.schedule.due`, `studio.job.started|progress|log|finished`. Open dot-app panels with `RefreshPolicy::IntervalSeconds(n ≥ 60)` re-run via the same scheduler (panel-scoped, cancelled on unmount).

### 4.7 Sharing — Export / Import Bundles (`src/studio/bundle.rs`)

- Formats: `.sqapp` (one published app version) and `.sqproj` (whole project at a commit). Zip (`deflate`), entries: `bundle.toml` (format `squant.bundle.v1`, kind, created_at, author display name), payload files, `MANIFEST.sha256`, optional `SIGNATURE.ed25519` over the manifest bytes.
- Signing key: ed25519 generated locally on first use at `<squant_home>/keys/signing.ed25519` (user-only permissions; never exported, never logged); trusted public keys in `<squant_home>/keys/trusted.toml`.
- **Export** excludes `outputs/`, `.squant/`, `.git/` (`.sqproj` includes a fresh single-commit history), and refuses files matching secret patterns (`.env*`, `*.pem`, `*.key`, `id_*`, and content regexes for common API-key shapes) unless the user explicitly deselects them; BYOK secrets are never part of any bundle by construction.
- **Import** (no code executes): reject absolute paths, `..`, symlinks, device files; limits ≤ 50 MB compressed, ≤ 200 MB uncompressed, ≤ 2,000 entries, per-entry compression ratio ≤ 100; verify every hash; verify signature (states: `trusted`, `unknown signer`, `unsigned`, `invalid` → reject); then present a permissions review (network allowlist, layers, overlay packages + license warnings, limits, `pit` state). Only after approval is the app installed (`origin = "imported"`) or the project created.

### 4.8 Studio Extension Host (frozen for `SPEC-0018`, `apps/desktop/src/squant/studio/extensions.ts`)

```ts
export interface NotebookEditProposal {
  readonly notebookPath: string;     // project-relative .py
  readonly baseSha256: string;       // hash the proposal was computed against
  readonly newSource: string;
  readonly summary: string;
  readonly runAfterApply: boolean;
}
export interface StudioContext {
  readonly client: SquantClient;
  readonly projectId: string;
  readonly activeNotebook: string | undefined;
  readNotebook(path: string): Promise<{ source: string; sha256: string }>; // host asks the user once per notebook per session
  proposeEdit(p: NotebookEditProposal): Promise<'applied' | 'rejected' | 'conflict'>; // host shows a diff and requires explicit approval
  onActiveNotebookChange(cb: (path: string | undefined) => void): () => void;
}
export interface StudioExtension {
  readonly id: string; readonly title: string;
  mount(container: HTMLElement, ctx: StudioContext): { unmount(): void; setVisible(visible: boolean): void };
}
```

- Discovered via `import.meta.glob('../*/studio-extension.ts', { eager: true })` export `STUDIO_EXTENSIONS`. Approval gates (read and write) are enforced by this host, not by extensions; an applied edit is written through `studio.notebook.write` (base-hash checked), auto-committed as `assistant: <summary>` when the user enables "commit AI edits", and picked up by Marimo `watch`.

### 4.9 Security Summary

Workers: SPEC-0009 sandbox (env-cleared, `NetworkPolicy` from project/app manifest, default `Denied`), resource limits clamped to pool maxima, read-only production data, per-project/app scratch (`squant_scratch/<project_id>` and `squant_scratch/app-<NAME>`). WebView: no user code for `dot` apps; origin-isolated sandboxed iframes for Marimo; tokens never persisted. Bundles: integrity + optional signatures + zip hardening + permission review. Secrets: never in projects, manifests, bundles, logs or worker environments.

---

## 5. Performance & RAM Budget

- **`QNT` open** (project list rendered, no Marimo): **< 150 ms**. **Marimo edit session ready** (iframe first paint, env provisioned): **cold < 3.0 s p95**, **re-open of a live session < 300 ms**.
- **Publish** of a fixture `dot` app (1 MB project, trivial dry run): **< 2.0 s p95** end-to-end; snapshot hashing of a 50 MB project **< 1.5 s**.
- **Notebook-to-app render time:** `dot` app param submit → first paint on a warm worker: **p95 < 300 ms** for a 10,000-row `Table`, **p95 < 500 ms** for a 100,000-point `TimeSeries`; `notebook` app (Marimo run) first content **< 2.5 s cold / < 800 ms warm**.
- **Scheduler:** tick overhead **< 1 ms**; dispatch within **≤ 2 s** of the due instant (injected-clock test asserts exact due computation).
- **Bundles:** export or import-validate a 50 MB bundle **< 2.0 s**.
- **RAM:** Studio UI (excluding iframes) **< 40 MB** WebView heap growth; each Marimo session (server + kernel, fixture notebook) **< 350 MB RSS**; dot-app Perspective worker **≤ 140 MB** and released on unmount; at most 4 Marimo sessions (SPEC-0009).
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant studio
cargo bench -p sentinel-squant --bench studio_bench
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/studio
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/squant').rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and '__tests__' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\bconsole\.log\s*\(|\.innerHTML\s*=', p.read_text(encoding='utf-8'))]; assert not bad, f'SQUANT_UI_HYGIENE:{bad}'; print('SQUANT_UI_HYGIENE_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0`; `cargo deny check` passes with the unchanged `deny.toml`.
- [ ] Project tests: create/open/rename/trash; path-escape attempts (`../`, absolute, symlink to outside) are rejected; `notebook.write` with a stale `base_sha256` returns `EditConflict` and leaves the file untouched.
- [ ] VCS tests (`GixVcs` or, if recorded as blocked, `SnapshotVcs`): init → commit → modify → diff → restore → log → tag, fully offline; no code path performs network I/O (asserted by building without any network feature and by a test that the implementation exposes no remote API).
- [ ] Marimo integration test: `studio.marimo.open` yields a session bound to `127.0.0.1`; the token URL is absent from logs, `Debug` output and persisted state; the iframe element carries exactly the §4.3 `sandbox` tokens.
- [ ] `.ipynb` import/export round trip of a fixture notebook preserves cell sources; import of a notebook containing `import socket; socket.create_connection(...)` executes nothing.
- [ ] Publish pipeline test: lint blocks a `dot` app calling `duckdb.connect` (and allows it only with `allow_unverified=True`, producing `pit = "unverified"` and the `UNVERIFIED` badge); dry run captures schema fingerprints; snapshot files are read-only and match `MANIFEST.sha256`; the project commit is tagged; re-publishing `name@version` with changed content fails `VersionConflict`; rollback switches the active version.
- [ ] Terminal integration tests (vitest + mock `SquantClient`): typing `.VOLARB figi=FIGI:BBG000B9XRY4` mounts the dot-app host through the `".*"` registration, renders the generated control bar, runs, and renders `Table`/`TimeSeries`/`Kpi`/`Text`; unknown kinds show "renderer unavailable"; `Text` never uses `innerHTML`; `unmount()` cancels the run and disposes the Perspective worker (no leak across 20 mount/unmount cycles).
- [ ] Freshness test: fixed historical `as_of` → `*`; `as_of = now` with `max_known_at` 30 s old → `A`; 10 min → `L`; stale beyond threshold → `S`; provenance footer lists `name@version`, commit and `query_hash`.
- [ ] Scheduler tests with an injected clock: cron + IANA tz across a DST transition computes the exact due instants; `skip` vs `run_once` catch-up; `retain_runs` pruning; `run.json` contents; at most one concurrent scheduled job.
- [ ] Bundle tests: export excludes `outputs/`, `.squant/` and a planted `.env`; import rejects zip-slip, symlink, oversized, high-ratio (bomb) and tampered-hash fixtures; signature states `trusted`/`unknown signer`/`unsigned` are reported and `invalid` is rejected; nothing executes before approval; an exported then imported app renders byte-identical outputs for the same params and `as_of`.
- [ ] `StudioExtension` host test: a fixture extension's `readNotebook` triggers exactly one approval prompt per notebook per session; `proposeEdit` with an outdated `baseSha256` returns `conflict`; a rejected proposal leaves the file untouched; an approved one is written and visible to Marimo `watch`.
- [ ] §5 budgets met on fixtures; benchmark output recorded.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks across `.await` in production Rust; hygiene scan (no hex colors, no `console.log`, no `innerHTML =`) passes for `apps/desktop/src/squant/**`.
- [ ] `QNT` and `WIDGETS` are reported for promotion to `Implemented` in the handoff (status edit itself is an Architect cross-cutting change in `sentinel-core`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
