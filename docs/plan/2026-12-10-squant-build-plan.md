# SQuant build plan (2026-12-10)

Owner goal: build SQuant with all its functions, screens, connectors and services. Executed as batches SQ-1..SQ-7, one implementing agent each (fast process), reusing the closed SQuant branches (#82, #83, #88 r3).

## Fixed architecture decisions (all SQuant batches)
1. **Process model.** `sentinel-host` links `crates/sentinel-squant` and supervises every Python process (workers, jupyter_server, kernels). The desktop (Tauri/WebView) never spawns Python and never imports providers (S1). `sentinel-squant` depends only on `sentinel-core` (S1); anything that needs storage/providers lives in `sentinel-host` and is passed to sentinel-squant through traits/callbacks.
2. **Python env.** `uv` 0.13.13 (installed on the machine) with Python 3.12. Envs live under `<data_root>/squant/envs/<profile>` built from `python/squant/pyproject.toml` + `uv.lock` (committed). Profiles: `core` (numpy, pandas, polars, pyarrow, duckdb, scipy, statsmodels, scikit-learn, plotly) and `notebook` (core + jupyter_server, jupyterlab 4, ipykernel, ipywidgets, voila, bqplot, ipydatagrid, jupytext). No GPL/AGPL/LGPL packages (S6); `jupyterlab-lsp`/`python-lsp-server` never. Marimo is dropped (ADR-0002).
3. **Lean sandbox (accepted by owner as personal use).** Every user-code process: `env_clear` + allowlist, no secrets/keys in env or files it can read, network egress blocked by a PEP 578 audit hook unless the project enables it, Windows Job Object memory/CPU/process-count ceilings, per-job scratch dir, working dir inside the project. Skip: HMAC-tagged policy records, compileall/interpreter manifests, .pth start-up integrity checks, advisory gates, AppContainer. `unsafe` only in `src/sys/**`.
4. **Data path.** Python never calls vendors. It asks the host over the worker channel (length-prefixed frames on stdio or a named pipe) for data; the host serves it from storage/providers through the SAME code paths the desktop uses (`fetch_dataset_arrow`, OHLCV, company/fundamentals, macro PIT, market boards…), enforcing `as_of` (D3, no look-ahead), and returns **Arrow IPC** for anything tabular (S3/D4; never JSON for >1,000 rows). Shared memory is optional; Arrow IPC bytes over the pipe or a temp file are acceptable.
5. **Host ops.** New SHP1 control ops are `squant.*` (e.g. `squant.job.run`, `squant.job.status`, `squant.job.cancel`, `squant.env.status`, `squant.env.provision`, `squant.query.run`, `squant.catalog.fields`, `squant.project.*`, `squant.studio.*`, `squant.app.*`). Follow the existing pattern for new ops: `ControlOp::ALL` + seen count, RBAC arms, both op test lists in `crates/sentinel-core/src/shp1.rs`; additive only. The `Squant` client role already exists (`ClientRole::Squant`).
6. **Desktop code** lives under `apps/desktop/src/widgets/squant/**` (and `apps/desktop/src/widgets/qnt/` already exists for the QNT back-tester — keep the back-tester as a tab/tool inside the new Studio, don't delete it). Typed IPC client under `apps/desktop/src/ipc/squant/**`. UI v2 look (tokens in `tokens.css`, `ui/Tag.ts`, JetBrains Mono); don't polish.
7. **Reuse the closed branches** (code already written and reviewed several rounds against these specs; rebase/port what fits, slim what is over-engineered):
   - `origin/feat/spec-0009-squant-python-worker-pool` (PR #83): uv provisioning, pool, shm bridge, jobs, dot_widgets, python/squant SDK.
   - `origin/feat/spec-0015-m1-query-compiler` (PR #82): SQQ lexer/parser/typeck/planner/sqlgen, field catalog, function registry (pure Rust, no I/O).
   - `origin/feat/spec-0016-m1-studio-ui-r3` (PR #88 round 3): Studio UI, Help Center, SQQ Builder/Reference, sample apps, renderers (demo client) under `apps/desktop/src/widgets/squant/**`.
   Use `git show origin/<branch>:<path>` / `git checkout origin/<branch> -- <paths>` to bring files in; never merge those branches wholesale and never push to them.
8. **Honesty.** Results show real data or an explicit empty/error state. Demo data only if badged "Demo data". Personal-use sources only when enabled, labelled.
9. **Tests.** Rust tests must not need the network or a real uv env by default: gate real-Python integration tests behind an env var (e.g. `SENTINEL_SQUANT_PYTHON_TESTS=1`) and run them yourself once locally with literal output in the PR; keep fast unit tests with fakes. Python tests via `uv run pytest` in `python/squant`.

## Batches (order; later batches build on merged earlier ones)
- SQ-1 Runtime + SDK core + WIDGETS (SPEC-0009, SPEC-0015 SDK part)
- SQ-2 SQQ compiler + host execution + SQQ screens (SPEC-0015)
- SQ-3 Studio: embedded JupyterLab per project, kernels, projects, QNT Studio screen, Help Center (SPEC-0016, ADR-0002)
- SQ-4 Analytics libraries (SPEC-0017)
- SQ-5 Apps: dot-apps, Voilà notebook apps, publish/versions, gallery/Launchpad, scheduling (SPEC-0016 app publishing)
- SQ-6 AI assistant (SPEC-0018) over sentinel-llm
- SQ-7 MATRIX + KPI_EXT document extraction (SPEC-0013)

## Status

| Batch | Branch | State |
|---|---|---|
| SQ-1 | feat/squant-runtime | in progress |
| SQ-2 | feat/squant-sqq | in progress |
| SQ-3 | feat/squant-studio | planned (after SQ-1, SQ-2) |
| SQ-4 | feat/squant-analytics | planned (after SQ-1) |
| SQ-5 | feat/squant-apps | planned (after SQ-3) |
| SQ-6 | feat/squant-assistant | planned (after SQ-3) |
| SQ-7 | feat/squant-extraction | planned |
