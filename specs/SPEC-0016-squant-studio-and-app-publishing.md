# SPEC-0016: SQuant Studio — `QNT` Notebook Workspace (JupyterLab), Help Center & Featured Workflows, SQQ Builder/Reference, Sample Apps, Local Git Projects, Notebook→App Publishing (`WIDGETS` / `.NAME`), Scheduling & Export Bundles

- **Spec ID:** `SPEC-0016`
- **Status:** `Draft`
- **Execution Wave:** `Wave 6 (Parallel — SPEC-0013 ∥ SPEC-0016 ∥ SPEC-0017 ∥ SPEC-0018)` for M2/M3; *(A1)* **M1 is wave-independent and may start now** (§8)
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context)`
- **Depends On:** *(A1, per milestone, §8)* **M1:** `SPEC-0020` M1 (UI kit + Panel Host API, merged) and npm packages already on `main` only. **M2:** `SPEC-0009` M1, `SPEC-0015` M2 (Rust/Python hooks) and M3 (typed client, `.*` fallback), *(A1-r1)* `SPEC-0020` M2 (shared Perspective engine `acquirePerspective()`). **M3:** `SPEC-0009` M2, *(A1-r1)* the applied ADR-0002 §8 `AGENTS.md` text and the signed-off Studio CSP delta (SPEC-0015 §4.9). `SPEC-0005`/`SPEC-0006` contracts are consumed unchanged; `SPEC-0008` is **not** a dependency.
- **Target Subsystem(s):** `crates/sentinel-squant/src/studio`, `python/squant` (`studio`, `apps`, `ui`, lab-extension sources `js/packages`), `apps/desktop/src/widgets/squant` (Studio, Help Center, Featured gallery, SQQ Builder/Reference, dot-app host, sample apps) *(A1 paths)*
- **Branch / Worktree Convention:** `feat/spec-0016-m1-studio-ui`, `feat/spec-0016-m2-studio-core`, `feat/spec-0016-m3-notebook-engine`
- **Architectural References:** `docs/adr/ADR-0002-squant-jupyter-notebook-engine.md`, `docs/research/2026-12-08-jupyter-embedding-design.md`, `docs/research/2026-12-08-bquant-feature-inventory.md` (§1, §3–§6, §8), `crates/sentinel-squant/AGENTS.md` §5, `apps/desktop/AGENTS.md`, `docs/design/ui-2.0/DESIGN.md`

> **Amendment A1 (2026-12-08, Architect — human-owner decisions of 2026-12-08; Tech Lead governance items).** Recorded in ADR-0002. The body is edited in place; changed or new passages are marked *(A1)*.
> - **Notebook engine (binding, owner: "Jupyter will be embedded").** Studio embeds **JupyterLab 4.x** from one Rust-supervised loopback server (SPEC-0009 §4.9) in a sandboxed cross-origin iframe, themed to UI 2.0 by small prebuilt first-party lab extensions; kernels are spawned only by SPEC-0009's Rust broker; **Voilà** renders `notebook` apps while native `.NAME` dot-apps stay the primary app path; `.ipynb` is canonical and paired with jupytext `py:percent`; outputs are stripped on commit. **Marimo is dropped entirely** (no editor, conversion, template or test remains). `jupyterlab-lsp` / `python-lsp-server` MUST NOT ship.
> - **Language name (binding, owner).** **SQQ** (SQuant Query), `.sqq`, `sq.query(...)`. The notebook-toolbar button and the Studio panel are the **SQQ Editor**; the guided composer is the **SQQ Builder**; the docked docs are the **SQQ Reference**.
> - **Replicate the reference surface (binding, owner: "build these screens based on the information, and build based on the screenshots too").** New screens and features, in Sentinel's own design system (UI 2.0 tokens; no third-party branding, names or trade dress in UI text, file names, demo data or comments; demo data deterministic and labeled "Demo data"): Studio IDE (§4.3), SQQ Builder and SQQ Reference (§4.10), Help Center as a `QNT` function tab (§4.11 — no new registry command), Featured workflows gallery (§4.12), seven sample apps shipped as templates (§4.13), the `sq.ui` widget library and the minimal `sq.viz` interface the samples need (§4.14). Present/app mode, publishing, `WIDGETS`, scheduling and signed bundles keep their design, re-based on Jupyter (§4.4–§4.7).
> - **Paths (Tech Lead; matches SPEC-0015 A1's downstream path map).** `apps/desktop/src/squant/**` → `apps/desktop/src/widgets/squant/**` (pack discovered by the existing `../widgets/*/index.ts` glob); the typed client is `apps/desktop/src/ipc/squant/**` (SPEC-0015). Because `src/widgets/**` is exempt from `static-invariants.test.ts`, this Spec carries its own pack-hygiene test (§7).
> - **Owner sign-off received 2026-12-08 (binding):** (a) licence exceptions `certifi`, `fqdn`, `elkjs`, carried libzmq, `dompurify` under Apache-2.0 (audited by SPEC-0009 §4.12); (b) a **separate 600 MB Studio RAM budget** (§5); (c) **one self-hosted OFL monospace font for code surfaces only** (notebook cells, SQQ Editor/Builder text, tracebacks/code output, code blocks) — consumed here through a `--font-code` token that falls back to `--font-ui` until the token exists (ADR-0002 lists the `apps/desktop/AGENTS.md` wording, the SPEC-0020 token errata and the narrow npm chore).
> - **Contract changes.** `NotebookEditProposal` becomes cell operations + `baseRevision` (§4.8); `StudioContext` gains `readSelection`, `runCells`, `openSqqEditor`, `lastRunError`; the `sentinel.bridge.v1` postMessage protocol is specified (§4.8.3). `studio.marimo.*` ops are removed; `studio.lab.*` and `studio.notebook.apply_ops` are added. The renderer contract gains `Bar`, `Line`, `Radar`, `Choropleth` (implemented here; SPEC-0009 A2 §4.11) and `DotWidgetSpec` layout fields (`run_label`, `group`, `tab`, `select_param`). `squant-app.toml` gains `origin = "builtin"` for the shipped samples.
> - **Milestones (§8, new).** **M1** Studio UI shell + Help Center + Featured gallery + SQQ Builder/Reference + dot-app host + sample-app screens against a seeded demo client — no dependency on SPEC-0008/0009/0015 code; verifiable by vitest and the existing guarded Playwright `?demo=1` capture. **M2** Rust studio module (projects, VCS, publish, scheduler, bundles, examples, *(A1-r1)* host-held policy records; the kernel-policy resolver moved to M3) — needs SPEC-0009 M1 + SPEC-0015 (*(A1-r1)* + SPEC-0020 M2). **M3** live JupyterLab embedding, *(A1-r1)* `ManifestPolicyResolver`, bridge, lab extensions, Voilà apps, `sq.ui`, notebook templates — needs SPEC-0009 M2. A spike checklist (§8.3) gates M3 acceptance.
> - **Acceptance criteria.** Marimo-specific criteria are replaced by equivalent or stricter Jupyter criteria; the Studio-ready budget stays **< 3.0 s cold** (now measured to JupyterLab first paint, with kernel readiness budgeted separately by SPEC-0009); the per-session RSS ceiling is replaced by the stricter owner-approved sub-budgets. No other criterion is relaxed.
> - **Lockfile hygiene (Tech Lead, binding).** This Spec adds no Rust, Python or npm dependency (all pre-declared by SPEC-0015 §4.2/§4.12 and SPEC-0009 §4.9.7). If a lockfile nevertheless changes, it is committed in the same PR limited to the added packages, with the diff in the PR body; a missing dependency is an Architect amendment, not a local edit.
> - **Fix round 1 (2026-12-09, Architect — PR #66 review; changed passages are marked *(A1-r1)*).** Findings addressed: **B1** (security fields live in host-held policy records, changed only through a native approval card with a diff; drift blocks kernels and runs; §4.1), **I1/I2** (one notebook server per open project / app version, overlay-free server env; §4.3.3), **I4** (iframe `allow` is `clipboard-write` only), **I8** (`studio::register` is the only constructor of the notebook manager), **I11** (`ManifestPolicyResolver`, kernel status and `studio.lab.*` move to M3), **I12/I13** (selected-cell runs execute a prefix copy headless when the notebook is closed, live kernel when open; every run approval-gated; §4.8.1), **I14** (PR #64 / SPEC-0020 A3: no pack-owned Perspective worker; M1 `Table` uses the UI-kit `DataTable` with a 1,000-row cap, M2+ uses the shared engine; §4.5), **I15/I16** (`.OSCBT` `security_detail`, `.TECHA` SMA params), **I18** (one `as_of_ceiling` source per run kind, §4.1.1), **I21** (RAM measured per SPEC-0009 §5.1), nits (token removed from the frame URL, frame→parent messages untrusted, mandatory exact-origin navigation guard). The Studio iframe CSP delta is proposed in SPEC-0015 §4.9 on top of SPEC-0020 A4. No criterion is relaxed.
>
> **Parallel Worktree Hygiene:** Do NOT commit `docs/progress.*` inside this branch. This Spec MUST NOT edit `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`, `python/squant/{pyproject.toml,uv.lock,license-allowlist.toml}`, `python/squant/js/{package.json,package-lock.json,tsconfig.base.json,scripts/**}`, `apps/desktop/src-tauri/**`, `apps/desktop/src/registry/**`, `apps/desktop/src/ipc/**` or `apps/desktop/package.json` — all are pre-wired by `SPEC-0009`/`SPEC-0015`. If a missing hook is discovered, stop and record it in handoff `open_risks` for an Architect amendment.

---

## 1. Goal

Turn the SQuant runtime into a complete local-first research workspace with the breadth of a professional quant platform: the **`QNT`** command opens **SQuant Studio** (project library, embedded token-authenticated **JupyterLab** notebook editor with a sandboxed kernel, SQQ Editor/Builder and SQQ Reference, run console, environment manager, `as_of` selector) plus a **Help Center** (Examples / User Guide / Reference / Learn) and a **Featured workflows** gallery as `QNT` function tabs *(A1)*; every project is a **local git repository**; any notebook or module can be **published as a versioned terminal app** invoked by a dot-command (`.NAME`) and listed by **`WIDGETS`**; seven **sample apps** ship as templates and built-in apps *(A1)*; apps and notebooks can be **scheduled**; projects/apps are **shared through signed, hash-verified export bundles** (no cloud). Published apps render inside Sentinel's launchpad through the SPEC-0005 plug-in contracts (`WIDGET_REGISTRATIONS`, `WidgetMountContext`) with no user HTML/JS ever executing in the main WebView for native apps, and with origin-isolated sandboxed iframes for notebooks and notebook apps. Measurable end state: `QNT` and `WIDGETS` promoted to `Implemented`, every M1 screen captured from `?demo=1`, publish→render of a fixture app under the §5 budgets, a reproducible export→import round trip, and a Studio session inside the 600 MB budget.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths of the active milestone inside an isolated Git Worktree. Parallel boundaries: `SPEC-0013` (`crates/sentinel-extract/**`, `python/sentinel_extract/**`), `SPEC-0015` (`crates/sentinel-squant/src/{query,catalog,control}/**`, `apps/desktop/src/ipc/squant/**`, `apps/desktop/src-tauri/src/squant/**`, `apps/desktop/src/registry/bootstrap.ts`), `SPEC-0017` (`…/analytics/**`, `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**`, `apps/desktop/src/widgets/squant/analytics/**`), `SPEC-0018` (`…/assistant/**`, `python/squant/src/squant/ai/**`, `apps/desktop/src/widgets/squant/assistant/**`), `SPEC-0009` (all other `crates/sentinel-squant/src/**`, `python/squant/src/squant/_runtime/**`, `python/squant/share/**`, `python/squant/js/` outside `packages/`). All are disjoint from the lists below.

### Authorized Paths — Milestone M1 (Closed List) *(A1)*
- `apps/desktop/src/widgets/squant/index.ts` *(pack entry: `WIDGET_REGISTRATIONS`)*
- `apps/desktop/src/widgets/squant/studio/**` *(Studio shell, extension host `extensions.ts`, demo notebook preview; M3 adds `notebook-frame.ts`, `bridge.ts`)*
- `apps/desktop/src/widgets/squant/help/**` *(Help Center, bundled User Guide articles)*
- `apps/desktop/src/widgets/squant/featured/**`
- `apps/desktop/src/widgets/squant/sqq/**` *(SQQ Builder, SQQ Reference, SQQ syntax mode)*
- `apps/desktop/src/widgets/squant/apps/**` *(dot-app host, `contracts.ts`, renderers `Table`/`TimeSeries`/`Kpi`/`Text`/`Bar`/`Line`/`Radar`/`Choropleth`, sample-app layouts, `WIDGETS` gallery; *(A1-r1)* no `workers/` directory — this pack starts no worker)*
- `apps/desktop/src/widgets/squant/shared/**` *(Studio UI primitives, DTOs, client selection, markdown renderer, approval cards; read-only for other Specs)*
- `apps/desktop/src/widgets/squant/demo/**` *(seeded demo client and fixtures)*
- `apps/desktop/src/widgets/squant/__tests__/**`
- `docs/screenshots/squant/spec-0016/**` *(PNG captures only)*

### Authorized Paths — Milestone M2 (Closed List) *(A1)*
- every M1 path *(wiring to the real client; removal of the client shim)*
- `crates/sentinel-squant/src/studio/**`
- `crates/sentinel-squant/tests/studio_*.rs`, `crates/sentinel-squant/tests/fixtures/studio/**`
- `crates/sentinel-squant/benches/studio_bench.rs` *(replaces the SPEC-0015 stub)*
- `python/squant/src/squant/studio/**` *(incl. `templates/**`)*
- `python/squant/src/squant/apps/**` *(incl. `sq.app`, sample dot-apps, seeded demo generators)*
- `python/squant/tests/studio/**`

### Authorized Paths — Milestone M3 (Closed List) *(A1)*
- every M2 path
- `python/squant/src/squant/ui/**`, `python/squant/tests/ui/**`
- `python/squant/js/packages/**` *(sources of `@sentinel/lab-theme-ui2`, `@sentinel/lab-bridge`, `@sentinel/lab-sqq`, `@sentinel/lab-app`, using only the dependencies pre-declared by SPEC-0009 §4.9.7)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY)
- `apps/desktop/src/widgets/squant/analytics/**`, `crates/sentinel-squant/src/analytics/**`, `python/squant/src/squant/viz/**` — `SPEC-0017`
- `apps/desktop/src/widgets/squant/assistant/**`, `crates/sentinel-squant/src/assistant/**`, `python/squant/src/squant/ai/**` — `SPEC-0018`
- `apps/desktop/src/ipc/squant/**`, `crates/sentinel-squant/src/{query,catalog,control}/**` — `SPEC-0015` (consume only)
- `crates/sentinel-squant/src/jupyter/**`, `python/squant/src/squant/_runtime/**`, `python/squant/share/**` — `SPEC-0009` (consume only)

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `deny.toml`, `rust-toolchain.toml`, `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`; `Cargo.lock` except as stated in the A1 lockfile rule
- SPEC-0009 runtime files (`crates/sentinel-squant/src/{pool,uv_env,jobs,host_services,egress,shm_bridge,dot_widgets,scratch}.rs`, `src/jupyter/**`, `python/squant/src/squant/_runtime/**`, `python/squant/src/squant/widgets.py`, `python/squant/share/**`)
- `python/squant/{pyproject.toml,uv.lock,license-allowlist.toml}`, `python/squant/src/squant/__init__.py`, `python/squant/js/{package.json,package-lock.json,tsconfig.base.json,scripts/**,fixtures/**}`
- `apps/desktop/src-tauri/**`, `apps/desktop/src/{ipc,registry,shell,command-bar,styles,telemetry,ui}/**`, `apps/desktop/src/main.*`, `apps/desktop/package.json`, `apps/desktop/e2e/**`, `apps/desktop/src/__tests__/**`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `tools/**`
- `docs/architecture/**`, `docs/adr/**`, `docs/design/**`, `docs/progress.*`, `docs/history.jsonl`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Cloud hosting, multi-user servers, remote git (`push`/`pull`/`fetch`/clone over network), app stores. Sharing is file-based only.
- *(A1)* Marimo in any form; any language server (`jupyterlab-lsp`, `python-lsp-server`); real-time collaboration; JupyterLab terminals; the JupyterLab extension manager; package installation from notebooks (Studio → Environment is the only path). The former exclusion "a Jupyter server or kernel" is **removed** (owner decision).
- The notebook server, kernel broker, provisioner, server hardening and the lab-extension **build pipeline** (`SPEC-0009` §4.9); this Spec writes the extension **sources** and implements `KernelPolicyResolver`.
- SQQ language, field catalog, function registry (`SPEC-0015`); backtesting, portfolio/risk, chart renderers for `Scatter`/`Heatmap`/`Histogram`/`BoxPlot`, the `sq.viz` library, `PORT`/`PRTU` (`SPEC-0017`/`SPEC-0024`); AI assistant (`SPEC-0018`; this Spec only provides the `StudioExtension` host of §4.8).
- Promoting command statuses in `sentinel-core` (Architect cross-cutting edit after merge). *(A1)* No new registry command: the Help Center and Featured gallery are `QNT` function tabs.
- OS-level background services: schedules run only while Sentinel is running.
- *(A1)* Real data for the sample apps where the catalog has no dataset yet (bond spreads, earnings events, estimates): those apps run on labeled demo data until a writer/catalog Spec exists (§4.13).

---

## 4. Contracts & Types

Rules **S1** (no new crate edges; the main document opens no socket — the loopback notebook server is reached only from the sandboxed iframe, ADR-0002), **S2**, **S3/D4** (outputs > 1,000 rows only via `squant_arrow`), **S5** (no secrets in projects, bundles, logs, telemetry or DOM persistence), **D3** (every run has an explicit `as_of`), **D5** (freshness + provenance on every app panel; demo data labeled) apply. All Rust ops are registered through the frozen `studio::register(router, pool, cfg)` (SPEC-0015 §4.2). *(A1)* **Naming rule for desktop and lab-extension sources:** UI text, file names, demo data and comments never name third-party products; the embedded engine is "Notebook"/"SQuant Studio", app mode is "App view"/"Present". Upstream API identifiers required in `python/squant/**` (package imports, entry-point groups, config keys) are exempt.

### 4.1 Projects (`src/studio/project.rs`) — M2

- A project is `<projects_root>/<project_id>/` (`project_id` = 26-char ULID, canonicalized; symlinks escaping `projects_root` are rejected) containing *(A1 layout)*:
  ```
  squant.toml          # manifest (below)
  jupytext.toml        # formats = "ipynb,py:percent"  (A1)
  notebooks/*.ipynb    # canonical notebooks, nbformat >= 4.5 with cell ids (A1)
  notebooks/*.py       # paired py:percent twins (A1; written by jupytext, M3)
  apps/<NAME>/app.py   # dot-app modules (optional extra modules alongside)
  queries/*.sqq  universes/*.sqq
  requirements.in  requirements.lock   # optional overlay (hash-pinned)
  outputs/             # run outputs (git-ignored)
  .squant/             # local state (git-ignored)
  .ipynb_checkpoints/  # (A1) git-ignored
  ```
- `squant.toml`:
  ```toml
  [project]   id = "01J…"  name = "…"  created_at = "2026-…Z"  profile = "numpy2"  layers = ["data", "viz", "analytics", "jupyter"]
  [limits]    max_ram_mb = 512  timeout_ms = 120000          # clamped to pool maxima
  [network]   policy = "denied"                               # or: allow = [{ host = "api.example.com", port = 443 }]
  [as_of]     default = "now"                                 # or a fixed RFC 3339 instant
  [jupyter]   allow_subprocess = false                        # (A1) kernel process-creation opt-in; amber badge when true
  [[schedule]] …                                              # §4.6
  ```
- Unknown top-level tables (e.g. `[assistant]`, owned by `SPEC-0018`) MUST be preserved verbatim on rewrite and otherwise ignored.
- *(A1-r1, B1)* **Security fields are host-owned.** The **security fields** are `[network]`, `[limits]`, `[as_of]`, `[jupyter]` and `[assistant] sdk_enabled` / `allow_data_samples` / `max_tokens_per_turn` / `max_tokens_per_day`. Their authoritative value is the project's **policy record** `<squant_home>/state/policy/<project_id>.toml`, written atomically only by Rust (`src/studio/policy_store.rs`, M2), outside `projects_root` (so outside every notebook server's root) and under the protected paths of SPEC-0009 §4.8 (no sandboxed Python can read or write it). `squant.toml` keeps a mirror of these tables for Git history and export; it is never read for policy. Rules:
  - The record is created by `studio.project.create` (most-restrictive defaults: `denied`, `allow_subprocess = false`, `sdk_enabled = false`, `allow_data_samples = false`, `as_of = "now"`), by an approved bundle import (§4.7) and by `create_from_example`.
  - `studio.project.settings_set` that changes any security field shows a **Sentinel-native approval card** (outside any iframe) with a field-level before/after diff and the effect ("kernels of this project will restart"); only an approval writes the record and then the mirror. A widening change (more hosts, subprocess on, `sdk_enabled`/`allow_data_samples` on, higher limits) is badged amber in the card. Non-security fields (name, schedules) need no card. The Studio `as_of` selector is itself the user's approval for `[as_of]` (no second card).
  - **Drift.** Before every kernel spawn and every job this Spec builds for a project, the security tables of `squant.toml` are compared with the record. If they differ (external editor, `git restore`, a native-code write), the spawn/run is refused with `SQuantError::PolicyDrift { scope }` and Studio shows a card "Project settings changed outside Studio" with the diff: **Approve** (record ← file, kernels restart) or **Revert** (file mirror ← record). Nothing runs under an unapproved value.
  - Every `JobSpec` and `KernelPolicy` this Spec builds takes `network`, `limits`, host services, `as_of_ceiling` and `allow_subprocess` **only from the record** (or, for apps, from the registry record of §4.4).
  - `crate::studio::policy_store::PolicyStore` exposes a read-only `record(project_id)` accessor (after the drift check), which SPEC-0018's `ProjectPolicyPort` adapter uses for the `[assistant]` fields.
- **Host-service allowlist (every job and kernel this Spec launches):** `{"query", "catalog"}` ∪ `{"backtest"}` (always; inert if SPEC-0017 is absent) ∪ `{"llm"}` **only if** the record's `[assistant] sdk_enabled = true`. `as_of_ceiling`: *(A1-r1)* exactly one source per run kind, §4.1.1.
- *(A1)* **`ManifestPolicyResolver`** (`src/studio/policy.rs`, *(A1-r1, I11)* **M3**, because it implements SPEC-0009 M2's `KernelPolicyResolver`) implements SPEC-0009's `KernelPolicyResolver`: for the Studio role it maps a canonical cwd to the enclosing project and builds `KernelPolicy` from the project's **policy record** (`network`, `limits`, host-service allowlist above, `as_of` ceiling per §4.1.1, `[jupyter] allow_subprocess`), after the drift check; for the Apps role it maps a cwd inside `<squant_home>/registry/apps/<NAME>/<version>/` to that version's registry record (§4.4; `allow_subprocess` always `false`). A cwd matching neither yields `None`.

#### 4.1.1 *(A1-r1, I18)* Single source of `as_of_ceiling` per run kind (Rule D3)

| Run kind | Who sets it | From what | When it is fixed | On change |
|---|---|---|---|---|
| Interactive Studio kernel | `ManifestPolicyResolver` (M3) | project record `[as_of]`: fixed instant → that instant; `"now"` → the resolver's clock at `Spawn` | at kernel spawn, for the kernel's life (`SQUANT_AS_OF_CEILING`) | selector change updates the record; Studio asks to restart the project's kernels; a running kernel keeps its ceiling until restarted |
| Apps-role (Voilà) kernel | `ManifestPolicyResolver` (M3) | `squant-app.toml` `[as_of] default`, copied from the project record at publish and hash-pinned in the registry record: fixed instant → that; `"now"` → clock at `Spawn` | at kernel spawn | only by publishing a new version |
| Dot-app run (`studio.app.run`) | `publish.rs`/run op (M2) | the run's `AsOf` param (default: app `[as_of]`; `"now"` → dispatch instant), clamped to never exceed the dispatch instant | at dispatch | next run |
| Scheduled run (app, notebook, query) | scheduler (M2) | schedule `as_of`: `"trigger"` → trigger instant; fixed RFC 3339 → that | at dispatch | next run |
| Publish dry run | `publish.rs` (M2) | project record `[as_of]` (`"now"` → dispatch instant) | at dispatch | — |
| Assistant/extension run, notebook open | live kernel | the live kernel's existing ceiling (nothing new is set) | already fixed | — |
| Assistant/extension run, notebook closed (`runCells` headless, §4.8.1) | `runCells` host path (M2) | project record `[as_of]` read **at the moment the user approves the run** (`"now"` → that approval instant) | at approval | next run |
| Utility jobs (`import_ipynb`, jupytext re-sync, template copy) | the op itself | `1970-01-01T00:00:00Z` (no data may be read) | at dispatch | — |

No other code path sets a ceiling; a `JobSpec` built anywhere else in this Spec is a bug (code-review rule + the tests of §7).
- Ops: `studio.project.{list,create,open,rename,delete_to_trash,settings_get,settings_set,tree}`, `studio.notebook.{list,create_from_template,read,apply_ops,rename,import_ipynb}` *(A1: file-level `write` replaced by `apply_ops`)*. `read` returns a `NotebookSnapshot` (§4.8) computed host-side from the file; `apply_ops` (notebook not open in the live editor) requires the caller's `base_revision` to equal the revision of the on-disk file (else `EditConflict`, file untouched), applies the cell ops, writes the `.ipynb` atomically (temp + rename, nbformat JSON: sorted keys, 1-space indent, trailing newline) and, from M3, re-syncs the `.py` twin through a SPEC-0009 job running jupytext; it returns the new revision. `import_ipynb` copies a file into `notebooks/`, validates and upgrades it to nbformat 4.5 with cell ids in a SPEC-0009 job (`NetworkPolicy::Denied`, no host services) and never executes cells.
- **Environment manager:** `studio.env.{status,set_layers,add_package,remove_package,lock,provision}`. `lock` runs `uv pip compile --generate-hashes requirements.in -o requirements.lock` host-side (explicit user action; the only package-index access), `provision` calls SPEC-0009 `UvProvisioner` with the overlay; license warnings are persisted in `squant.toml` `[env.license_warnings]` and shown as amber badges. *(A1)* `status` also reports the installed kernelspec (`Python 3 (sandboxed)`), live kernels with RSS (`JupyterManager::kernels`) and offers interrupt/kill (`studio.lab.{interrupt,kill}`) — *(A1-r1, I11)* these kernel fields and ops are **M3**; in M2 `status` returns `kernels: []`.
- *(A1)* **Examples:** `studio.examples.{list,get}` read `python/squant/src/squant/studio/templates/<example_id>/example.toml`; `studio.project.create_from_example { example_id, target: "new" | { project_id } }` copies the template's files into a new project (or into `examples/<example_id>/` of an existing one) host-side, executing nothing, and returns the project id and opened paths.
- *(A1)* **Queries:** `studio.query.{list,read,save}` read/write `queries/*.sqq` and `universes/*.sqq` (UTF-8, ≤ 16 KiB, compiled with `query.compile` before saving; a failing compile is saved only with explicit "save with errors").

### 4.2 Local Versioning (`src/studio/vcs.rs`) — M2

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
- Publishing tags commits `app/<NAME>/v<semver>`; `.gitignore` always contains `outputs/`, `.squant/`, `*.lock.tmp`, *(A1)* `.ipynb_checkpoints/`.
- *(A1)* **Output stripping (clean filter).** `commit` writes the stripped form of every staged `.ipynb` as the blob — code-cell `outputs = []`, `execution_count = null`, notebook `metadata.widgets` removed, cell ids kept — while the working-tree file keeps its outputs; `status` treats output-only differences as clean. `restore` writes the stripped form.
- *(A1)* **Pair check (M3, when `jupytext.toml` exists).** `commit` verifies that the cell sources of each `.py` twin equal those of its `.ipynb` and refuses a desynced pair with `SQuantError::PairDesync { path }` (offering "re-sync" via jupytext). `diff` shown in Studio and given to the assistant uses the `.py` twins.

### 4.3 Notebooks & `QNT` Studio (`src/studio/notebooks.rs`, `apps/desktop/src/widgets/squant/studio/**`) *(A1: rewritten for the embedded notebook engine and the reference screens)*

#### 4.3.1 `QNT` panel and function tabs (M1)

`QNT` is one launchpad panel whose function-tab row (Panel Host API `setFunctionTabs`) carries **Studio** (`studio`), **Help Center** (`help`, §4.11) and **Featured** (`featured`, §4.12); the active tab is restored from `PanelHost.initialFunctionTab`. Studio's own toolbar buttons `[data-sq-action="open-help"]` and `[data-sq-action="open-featured"]` call `setActiveFunctionTab`. The panel calls `setHelp` (short Studio help), `setBusy` during project/kernel start, and `setDemoData(true)` whenever the demo client is in use (§4.15).

#### 4.3.2 Studio tab layout (M1 shell; M3 live engine)

- **Toolbar** (UI kit `PanelToolbar`, 28px): project selector · New notebook · **SQQ Editor** (`[data-sq-action="open-sqq-builder"]`, opens the SQQ Builder in the right rail, §4.10) · Run all / Interrupt / Restart kernel (M3, via bridge commands) · **kernel status chip** "Python 3 (sandboxed) · Idle | Busy | Starting | Disconnected | Dead" (5px dot: accent+glow for busy, muted for idle, `--warn` for starting/disconnected, `--down` for dead) · environment badge (`numpy2 · <fp8> · n layers`; amber when license warnings exist) · network badge (`Network: denied` | `Network: n hosts`) · subprocess badge (only when `allow_subprocess = true`, amber) · **`as_of` selector** (`Now` or a fixed UTC instant via a date-time picker; Rule D3) · **Present** toggle (§4.4) · **Publish…**.
- **Left rail — Project Library** (UI kit `TreeNav`, resizable 180–360px): projects (open, rename, trash, new from example) → folders `notebooks/`, `apps/`, `queries/`, `universes/`, `outputs/` → files; a **History** section (last 50 commits from `ProjectVcs::log`; click → diff view in the centre, `.py` twins for notebooks).
- **Centre — notebook area.** **M1:** notebook tabs (UI kit `Tabs`) showing a **read-only preview** of demo notebooks (cells rendered as text in `var(--font-code, var(--font-ui))`, markdown through the shared safe renderer, outputs as text summaries) with a Statement "Live notebooks arrive with the embedded notebook engine." **M3:** exactly **one** notebook-engine iframe per `QNT` panel (§4.3.3); notebooks open as tabs inside it; the M1 tab strip is hidden; clicking a file in the Project Library posts `notebook.open` over the bridge.
- **Right rail** (UI kit `Tabs`, resizable 260–520px): **Run console** (job/schedule/publish events from `studio.job.*`: level filter, timestamps, tracebacks in the code font, copy button, 5,000-line ring buffer) · **SQQ Builder** · **SQQ Reference** · **Environment** (§4.1) · **Publish** (§4.4) · **Schedules** (§4.6) · plus `StudioExtension` tabs (§4.8, e.g. Assistant).
- Everything is keyboard-reachable (`Tab` order toolbar → library → centre → rail; `Ctrl+Shift+E` focuses the SQQ Builder). Fixed chrome heights and density follow `apps/desktop/AGENTS.md` §2.

#### 4.3.3 Embedding the notebook engine (M3)

- `studio.lab.open { project_id, notebook? }` → SPEC-0009 `JupyterManager::launch(JupyterLaunch { role: Studio, view: Lab { project: <project dir>, path }, kernel_env: <project env> })` *(A1-r1: one server per open project, run from SPEC-0009's overlay-free server env; the project env and its overlay reach only the kernel)*; returns `{ session_id, origin, port }` (no token). `studio.lab.url { session_id }` returns the token URL **immediately before** the UI sets `iframe.src`; it is never stored, logged, put in telemetry, panel persistence or history. `studio.lab.{stop,kernels,interrupt,kill}` wrap the manager. *(A1-r1, I8)* `studio::register` is the **only** code that constructs the `JupyterManager` (lazily, on the first `studio.lab.*` op) with `ManifestPolicyResolver` and a `JupyterHostConfig` derived from `SquantHostConfig` (`frame_ancestors` = `http://tauri.localhost`, `tauri://localhost`, plus `http://localhost:1420` only in debug builds); the desktop host (SPEC-0015) constructs only `WorkerPool` and the router. Switching the `QNT` panel to another project stops this session and opens one on that project's server.
- *(A1-r1)* After the frame has loaded, `@sentinel/lab-bridge` removes `?token=…` from the frame's URL with `history.replaceState` (the token stays only in page memory and page-config), so it is absent from the frame's history and session-restore data.
- **Element** (created by `widgets/squant/studio/notebook-frame.ts`; attributes are exact):
  ```html
  <iframe class="sq-notebook-frame" title="SQuant Studio notebook"
          sandbox="allow-scripts allow-same-origin allow-forms allow-downloads"
          allow="clipboard-write"
          referrerpolicy="no-referrer" loading="eager"></iframe>
  ```
  *(A1-r1, I4)* `clipboard-read` is **not** delegated: frame script (outputs, widget JS) must not read the system clipboard, where users often hold API keys. Ctrl+V paste works through paste events and needs no permission. Re-adding it requires spike evidence and a host-side WebView2 permission handler that prompts every time (Architect amendment).
  `allow-same-origin` is required (the editor uses `localStorage`/IndexedDB) and grants nothing over Sentinel because the frame origin (`http://127.0.0.1:<port>`) is cross-site to the Tauri origin. No `allow-popups`, `allow-top-navigation`, `allow-popups-to-escape-sandbox`. `allow-modals` is added **only if** spike S-M3-6 proves it is needed (recorded; then the exact list above gains it and the test is updated in the same PR).
- The frame origin is derived with `new URL(url).origin` from the returned URL; no URL literal exists in desktop sources. Tauri capabilities list no `remote` URL (SPEC-0015/0026); the main document's `connect-src` is unchanged; *(A1-r1)* the only CSP change is the `frame-src http://127.0.0.1:*` delta proposed in SPEC-0015 §4.9 on top of SPEC-0020 A4 (needs sign-off before M3 merges). Because a static CSP cannot name the port, the **exact-origin navigation guard** (spike S-M3-7, now required) confines each frame to its own session origin.
- `setVisible(false)` hides the iframe (never reloads it) and stops bridge polling; `unmount()` sends `studio.lab.stop { session_id }` and disposes the bridge. Re-showing a live session repaints in < 300 ms (§5).
- `.ipynb` is native; there is no conversion step and no export conversion (a notebook is exported as the `.ipynb` file itself; the `.py` twin is optional in bundles).
- Starter templates (`python/squant/src/squant/studio/templates/`): `screen`, `timeseries`, `fundamentals_pit`, `dot_app` — each an `.ipynb` + `.py` pair (M3; `.ipynb` alone in M2) using `sq.query` with an explicit `as_of` — plus the seven sample apps of §4.13.

### 4.4 Notebook → App Publishing (`src/studio/publish.rs`, `python/squant/src/squant/apps/`) — M2 (`dot`), M3 (`notebook`)

Two app kinds, both invoked as `.NAME` (SPEC-0009 §4.11 naming) and listed by `WIDGETS`:

| Kind | Source | Render path | User code location |
|---|---|---|---|
| `dot` (native, **primary**) | module with `@sq.widget(...)` (from a notebook cell export or `apps/<NAME>/app.py`) | worker job → Arrow outputs → Sentinel-native renderers (shared Perspective engine from M2 / kit `DataTable` in M1, Lightweight Charts, §4.5 renderers, SPEC-0017 renderers) + auto-generated control bar from `ParamSpec` | worker only; zero user HTML/JS in the WebView |
| `notebook` *(A1)* | `.ipynb` snapshot (outputs stripped) | SPEC-0009 `JupyterLaunch { role: Apps, view: App { name, version } }` (Voilà *(A1-r1: as a server extension of a hardened per-app-version server, SPEC-0009 §4.9.3)*: code hidden, read-only app view) in the sandboxed iframe of §4.3.3 | broker-spawned kernel only |

- *(A1)* **Present / App view.** In Studio, **Present** (`@sentinel/lab-app`) hides code cells of the active notebook by setting `jupyter.source_hidden` cell metadata and maximizing outputs; **Preview as app** opens `JupyterView::VoilaPreview` in a Lab tab. Both are authoring aids; published apps always use the Apps role.

Python: `sq.app.publish(source: str, *, name: str, kind: Literal["dot","notebook"], version: str, title: str | None = None, notes: str = "") -> AppRef` (calls op `studio.app.publish`). Pipeline (each step deterministic, all-or-nothing):

1. **Lint** (Python `ast`, no execution): app code MUST NOT import `socket`, `subprocess`, `ctypes`, `multiprocessing`, `sqlite3`, or call `duckdb.connect`, read `os.environ`/`SENTINEL_*`; violations block `dot` publishing unless `allow_unverified=True`, which records `pit = "unverified"` in the manifest and renders a permanent amber `UNVERIFIED` badge. Notebook apps get the same lint as warnings (over the concatenated code cells).
2. **Dry run** in a fresh worker (`JobPriority::Batch`, project limits, `seed = 0`, default params, `as_of_ceiling` = project default) capturing each output's Arrow schema fingerprint and `squant.query_hash` set. *(A1)* `notebook` apps dry-run headless as `JobKind::Notebook` (default `parameters`) and fail publishing on any cell error.
3. **Snapshot** into `<squant_home>/registry/apps/<NAME>/<version>/` (immutable, read-only file attributes): copied sources + `squant-app.toml` + `MANIFEST.sha256` (SHA-256 per file, sorted) + optional ed25519 signature.
4. **Tag** the project commit (`app/<NAME>/v<version>`; dirty working tree → commit prompt or `DirtyProject` error).
5. **Register** atomically in `<squant_home>/registry/index.toml`; the active version is pinned; `studio.app.{list,describe,set_active,rollback,unpublish}` manage it. Re-publishing an existing `name@version` with different content fails `VersionConflict`.

`squant-app.toml`:
```toml
[app]      name = "VOLARB"  title = "…"  version = "1.2.0"  kind = "dot"  entry = "app.py"  project_id = "01J…"  commit = "<sha>"  published_at = "…Z"  origin = "local"  # | "imported" | "builtin" (A1)
[runtime]  profile = "numpy2"  layers = ["data","viz"]  env_fingerprint = "<hex>"  overlay_lock_sha256 = "<hex>"
[limits]   max_ram_mb = 512  timeout_ms = 30000
[network]  policy = "denied"
[as_of]    default = "now"                                                     # (A1-r1) | fixed RFC 3339; copied from the project record at publish
[data]     datasets = ["raw_ohlcv","corporate_actions"]  pit = "guaranteed"   # | "unverified"
[widget]   spec_json = "<DotWidgetSpec JSON>"  output_schema_fingerprints = { main = "<hex>" }
[signature] alg = "ed25519"  public_key = "<hex>"  value = "<hex>"           # optional
```

- *(A1-r1, B1)* **Registry record.** The registry `index.toml` (under `<squant_home>/registry/`, protected per SPEC-0009 §4.8) stores for every installed version the SHA-256 of its `squant-app.toml` and `MANIFEST.sha256`. The `[network]`, `[limits]` and `[as_of]` tables of `squant-app.toml` are its security fields; they are fixed at publish (copied from the project record) or at an approved import, and every app run and Apps-role kernel spawn first re-hashes the snapshot's `squant-app.toml` and `MANIFEST.sha256` against `index.toml`; a mismatch refuses the run/spawn with `PolicyDrift` (no in-place approval: the version must be re-published or re-imported).
- *(A1)* **Built-in apps.** On first run (and after an upgrade that changes a template hash) the seven sample dot-apps of §4.13 are installed from the templates as `origin = "builtin"` snapshots (hash-verified, unsigned, version = the template version); they cannot be unpublished, only hidden in `WIDGETS`, and a user app may not take a built-in name.

### 4.5 Terminal Integration — `QNT`, `WIDGETS`, `.NAME` (`apps/desktop/src/widgets/squant/index.ts`, `…/apps/**`) *(A1 paths)*

- `index.ts` exports `WIDGET_REGISTRATIONS` with codes `['QNT']` (Studio), `['WIDGETS']` (gallery), *(A1)* the seven built-in sample codes (`.FSCORE`, `.OSCBT`, `.BONDRV`, `.EQRV`, `.ECODASH`, `.TECHA`, `.EARNMON`, each mounting the dot-app host) and `['.*']` (dot-app host for user apps, resolved through SPEC-0015 M3's `findWidget` fallback), merged with `import.meta.glob('./*/registration.ts', { eager: true })` exports named `SQUANT_REGISTRATIONS` (SPEC-0017; it MUST NOT claim `PORT`/`PRTU`). Discovery by the shell uses the existing `../widgets/*/index.ts` glob of `registry/bootstrap.ts` (no glob added).
- **Dot-app host:** reads `ctx.invokedCode` (`.VOLARB`) and `ctx.modifier` (`key=value` pairs, validated against `ParamSpec`), calls `studio.app.describe`, renders the auto-generated control bar (tokens only; `tabular-nums` numerics; FIGI params resolve through `ctx.canonicalFigi`/ticker-group sync; `AsOf` param defaults to project `as_of`), runs `studio.app.run` (`JobPriority::Interactive`) and fetches each output with `squant_arrow("studio.app.output", { run_id, output_id })`. *(A1)* Control-bar layout: ungrouped params in one row; params with `group` in a UI-kit accordion (one section per group, collapsed state persisted per panel); the run button shows `run_label` (default "Run"); while running it shows a progress bar driven by `JobEvent::Progress` with the job's message (e.g. "37/50 completed") and a Cancel action. Outputs with a `tab` render in function tabs (`setFunctionTabs`, main view first); an output with `select_param` makes rows/cells/points clickable — a click sets that param to the clicked key and re-runs (one run in flight; a newer click cancels the older run). `notebook`-kind apps mount the §4.3.3 iframe with `JupyterView::App` instead.
- **Renderer contract (frozen; `apps/desktop/src/widgets/squant/apps/contracts.ts`):**
  ```ts
  export type OutputKind = 'Table' | 'TimeSeries' | 'Scatter' | 'Heatmap' | 'Histogram' | 'BoxPlot' | 'Kpi' | 'Text'
                         | 'Bar' | 'Line' | 'Radar' | 'Choropleth';                        // (A1) last four added
  export interface OutputSelection { readonly key: string }                               // (A1) row key / cell "rowKey|colKey" / point key
  export interface OutputRendererHandle { update(arrow: ArrayBuffer): void; setVisible(visible: boolean): void; dispose(): void }
  export interface OutputRenderer {
    readonly kind: OutputKind;
    render(container: HTMLElement, arrow: ArrayBuffer, options: Readonly<Record<string, unknown>>,
           onSelect?: (s: OutputSelection) => void): OutputRendererHandle;             // (A1) optional 4th argument; existing renderers stay valid
  }
  ```
  This Spec implements `Table` *(A1-r1, I14 — SPEC-0020 A3 (merged with PR #64) makes one shared Perspective engine binding for every pack; this pack never starts its own Perspective worker)*: **M1** renders through the UI-kit `DataTable` behind the frozen `OutputRenderer` interface — rows decoded from the Arrow buffer with `apache-arrow`, at most **1,000 rows** rendered; when the output has more rows it renders the first 1,000 in the output's own order and a Statement footer "Showing first 1,000 of N rows" (plus the kit's `table row cap` telemetry); no worker, no Perspective import. **From M2** (SPEC-0020 M2 on `main`) it renders every row count through the shared engine: one `acquirePerspective()` lease per mounted `Table` output, Arrow passed unchanged to `table.update`, the lease released on `dispose()`; zero `new Worker` in pack code; if `acquirePerspective()` rejects, the output shows the deterministic statement "Grid engine unavailable · N rows" (no DOM-grid fallback, SPEC-0008 A3.4 parity). *(A1)* option `heat: { columns, scale: 'diverging' | 'sequential' }` colors cells with the `--heat-n3..p3` ramp for small matrices ≤ 50×50 (M1: kit `HeatCell`/`heatStep`; M2+: the engine's column styling through tokens), `TimeSeries` (Lightweight Charts; multiple series and an optional lower pane), `Kpi`, `Text` (rendered with `textContent` only — never `innerHTML`), and *(A1)* `Bar` (Canvas 2D, categorical, grouped/stacked, signed values use `--up`/`--down` only for sign), `Line` (Canvas 2D, numeric x, ≤ 8 series), `Radar` (Canvas 2D, ≤ 12 axes × ≤ 8 series) and `Choropleth` (Canvas 2D equirectangular world map from a bundled simplified Natural Earth 1:110m outline — public domain — ≤ 300 KB, keyed by ISO-3166 alpha-3, sequential or diverging heat ramp, click = select). All Canvas renderers read colors via the UI kit `readToken`, use `tabular-nums` axes/tooltips (UI kit `attachTooltip`), a `ResizeObserver`, pause on `setVisible(false)` and release everything on `dispose()`. Other kinds are discovered from `import.meta.glob('../analytics/renderers.ts', { eager: true })` export `OUTPUT_RENDERERS: readonly OutputRenderer[]`; when absent the panel shows "renderer unavailable" with the data row count.
- **Freshness & provenance (Rule D5):** each app panel reports `onFreshnessChange` from output metadata: historical fixed `as_of` → `*`; otherwise age of `squant.max_known_at` mapped through the shell's `A`/`L`/`S` thresholds. *(A1)* Demo outputs (schema metadata `squant.demo = "true"`) report `*` with `sourceProvider: "demo"`, call `setDemoData(true)` and show the UI-kit `DemoBadge` ("Demo data"); `notebook`-kind apps report `*`. A provenance footer shows app `name@version`, commit, `env_fingerprint` prefix, `query_hash` prefixes, `as_of` and *(A1)* "Demo data" when applicable; clicking it opens `sq.explain` text.
- **`WIDGETS` gallery:** *(A1-r1: UI-kit `DataTable`, static list, in every milestone; was "Perspective-backed")* list of registered apps (name, title, version, kind, origin incl. *(A1)* `builtin`, PIT badge, signature state, last run, schedule), actions: open, set active version, rollback, export, unpublish (hide for built-ins).
- `setVisible(false)` pauses refresh timers and render loops; `unmount()` cancels in-flight runs (`JobHandle::cancel`) and disposes renderers.

### 4.6 Scheduling (`src/studio/scheduler.rs`) — M2

```toml
[[schedule]]
id = "eod-screen"            # ^[a-z0-9-]{1,32}$
cron = "0 22 * * 1-5"        # croner syntax, 5 fields
tz = "America/Sao_Paulo"     # IANA, evaluated with jiff (bundled tzdb)
target = { app = "VOLARB", params = { figi = "FIGI:BBG000B9XRY4" } }   # | { notebook = "notebooks/x.ipynb" } (A1) | { query = "queries/screen.sqq" }
as_of = "trigger"            # run as_of = trigger instant (default) | fixed RFC 3339
catch_up = "skip"            # | "run_once" (one run for any missed window since last success)
max_runtime_ms = 600000
retain_runs = 30
```

- In-process scheduler with an injectable `Clock` trait; dispatches `JobPriority::Scheduled` jobs (max 1 concurrent scheduled job by default); state in `<squant_home>/scheduler/state.json` (atomic writes). Runs only while Sentinel runs; on start, applies `catch_up`. *(A1)* Notebook targets run as SPEC-0009 `JobKind::Notebook { save_executed: true }` (never in an interactive kernel).
- *(A1-r1)* Each run's `as_of_ceiling` follows §4.1.1 and its policy comes from the project/registry record (drift refuses the run and records `PolicyDrift` in `run.json`). Outputs: workers write Arrow/Parquet to their scratch `artifacts/`; the host moves them to `<project>/outputs/runs/<schedule_id>/<UTC run ts>/` with a `run.json` (status, `JobExit`, wall time, peak RSS, `data_fingerprint`, `query_hash`es) *(A1)* and, for notebooks, the executed `.ipynb`. Oldest runs beyond `retain_runs` are deleted.
- Events on `squant_events`: `studio.schedule.due`, `studio.job.started|progress|log|finished`. Open dot-app panels with `RefreshPolicy::IntervalSeconds(n ≥ 60)` re-run via the same scheduler (panel-scoped, cancelled on unmount).

### 4.7 Sharing — Export / Import Bundles (`src/studio/bundle.rs`) — M2

- Formats: `.sqapp` (one published app version) and `.sqproj` (whole project at a commit). Zip (`deflate`), entries: `bundle.toml` (format `squant.bundle.v1`, kind, created_at, author display name), payload files, `MANIFEST.sha256`, optional `SIGNATURE.ed25519` over the manifest bytes.
- Signing key: ed25519 generated locally on first use at `<squant_home>/keys/signing.ed25519` (user-only permissions; never exported, never logged); trusted public keys in `<squant_home>/keys/trusted.toml`.
- **Export** excludes `outputs/`, `.squant/`, `.git/`, *(A1)* `.ipynb_checkpoints/`, and writes notebooks in their stripped form (`.sqproj` includes a fresh single-commit history), and refuses files matching secret patterns (`.env*`, `*.pem`, `*.key`, `id_*`, and content regexes for common API-key shapes) unless the user explicitly deselects them; BYOK secrets are never part of any bundle by construction.
- **Import** (no code executes): reject absolute paths, `..`, symlinks, device files; limits ≤ 50 MB compressed, ≤ 200 MB uncompressed, ≤ 2,000 entries, per-entry compression ratio ≤ 100; verify every hash; verify signature (states: `trusted`, `unknown signer`, `unsigned`, `invalid` → reject); then present a permissions review (network allowlist, layers, overlay packages + license warnings, limits, `pit` state, *(A1)* `allow_subprocess`). Only after approval is the app installed (`origin = "imported"`, with its registry record) or the project created (*(A1-r1)* with a policy record equal to the reviewed values; that review is the approval of §4.1). *(A1)* Imported notebooks stay **untrusted** in the editor (HTML sanitized, no JS) until the user trusts them.

### 4.8 Studio Extension Host & Notebook Bridge (frozen for `SPEC-0018`, `apps/desktop/src/widgets/squant/studio/{extensions,bridge}.ts`) *(A1: cell-level edits)*

#### 4.8.1 Extension contract

```ts
export type CellOp =
  | { readonly kind: 'insert'; readonly index: number; readonly cellType: 'code' | 'markdown'; readonly source: string; readonly metadata?: Readonly<Record<string, unknown>> }
  | { readonly kind: 'replace'; readonly cellId: string; readonly source: string; readonly metadata?: Readonly<Record<string, unknown>> }
  | { readonly kind: 'delete'; readonly cellId: string };
export interface NotebookCellView {
  readonly id: string; readonly type: 'code' | 'markdown' | 'raw'; readonly source: string;
  readonly outputSummary?: string;                  // text only, <= 2 KiB per cell, images/HTML replaced by placeholders, secrets redacted
}
export interface NotebookSnapshot {
  readonly path: string;                            // project-relative .ipynb
  readonly revision: string;                        // §4.8.2
  readonly cells: readonly NotebookCellView[];
  readonly pyPercent: string;                       // py:percent rendering for diffs and LLM context
  readonly open: boolean;                           // true when read from the live editor model
}
export interface NotebookSelection { readonly path: string; readonly cellIds: readonly string[]; readonly text: string }
export interface NotebookEditProposal {
  readonly notebookPath: string;                    // project-relative .ipynb
  readonly baseRevision: string;                    // revision the ops were computed against
  readonly ops: readonly CellOp[];                  // 1..=50 ops
  readonly summary: string;
  readonly runAfterApply: boolean;                  // runs only the touched code cells; separate run approval
}
export type RunOutcome = 'started' | 'rejected' | 'unavailable';
export interface StudioContext {
  readonly client: SquantClient;                    // SPEC-0015 §4.10 type
  readonly projectId: string;
  readonly activeNotebook: string | undefined;
  readNotebook(path: string): Promise<NotebookSnapshot>;               // host asks the user once per notebook per session
  readSelection(): Promise<NotebookSelection | undefined>;             // same read approval as the notebook it belongs to
  proposeEdit(p: NotebookEditProposal): Promise<'applied' | 'rejected' | 'conflict'>; // host shows a cell-level diff and requires explicit approval every time
  runCells(path: string, cellIds: readonly string[]): Promise<RunOutcome>; // explicit per-run approval; live kernel when open, else JobKind::Notebook
  lastRunError(): Promise<{ readonly path: string; readonly cellId?: string; readonly traceback: string } | undefined>; // redacted, no approval (local, no data rows)
  openSqqEditor(initial?: { readonly text: string; readonly insertAt?: { readonly path: string; readonly index: number } }): void; // opens UI only, no gate
  onActiveNotebookChange(cb: (path: string | undefined) => void): () => void;
}
export interface StudioExtension {
  readonly id: string; readonly title: string;
  mount(container: HTMLElement, ctx: StudioContext): { unmount(): void; setVisible(visible: boolean): void };
}
```

- Discovered via `import.meta.glob('../*/studio-extension.ts', { eager: true })` (relative to `widgets/squant/studio/`) export `STUDIO_EXTENSIONS`.
- **Approval gates are enforced by this host, never by extensions**, and are rendered as Sentinel-native approval cards outside the iframe: **Read** (path, cell count, byte count; granted once per notebook per Studio session; reset on project switch or `QNT` unmount); **Edit** (cell-level diff per op — before/after source in the code font, insert/delete markers — every time); **Run** (cells, where — live kernel or headless job — and the project network policy; *(A1-r1)* for a headless run the card lists the **full executed prefix**, e.g. "runs cells 1–7 (requested: 3, 7)", and the `as_of` ceiling of §4.1.1; every time). A rejected card returns `rejected`/`denied` to the extension and changes nothing.
- **Apply paths.** Notebook open in the live editor → bridge `notebook.apply` (undoable with Ctrl+Z in the editor); not open → `studio.notebook.apply_ops` (§4.1). Both check `baseRevision` and return `conflict` on mismatch. In M1 the demo client applies ops to an in-memory demo notebook with the same revision rule. An applied edit is auto-committed as `assistant: <summary>` when the user enables "commit AI edits".
- **Run paths.** *(A1-r1, I12/I13 — one rule for user, extension and assistant runs; ADR-0002 §8.4 agrees)* Open in the live editor → bridge `notebook.run` executes exactly the requested cells in the **live kernel** (its ceiling and policy). Not open → **headless prefix run**: the host computes `k` = the highest index among the requested cells, writes a copy of cells `0..=k` of the on-disk notebook (code, markdown and raw cells; the `parameters` cell kept; outputs stripped) to `<project>/.squant/runs/<run_id>.ipynb` (inside `project_root`, git-ignored, deleted after the run), and submits SPEC-0009 `JobKind::Notebook { notebook: ".squant/runs/<run_id>.ipynb", save_executed: true }` (unchanged contract) with the project record's policy and the §4.1.1 ceiling. Preceding cells run too so state is reproducible; the Run card says so. The executed copy's outputs for the requested cells are returned to the caller (text summaries, redacted) and the copy is deleted; the source notebook is never modified by a headless run. Schedules and publish dry runs stay headless-only (whole notebook).

#### 4.8.2 Notebook revision

`revision = hex(SHA-256(canonical))`, where `canonical` is the UTF-8 JSON array (no whitespace, keys in this order) `[[id, cell_type, source], …]` over all cells in order, `source` being the cell source joined into one string with `\r\n` normalized to `\n`. Computed identically in the bridge extension (WebCrypto; `http://127.0.0.1` is a secure context), in the desktop demo client and in Rust (`src/studio/notebooks.rs`); a shared fixture set proves equality.

#### 4.8.3 `sentinel.bridge.v1` protocol (postMessage; desktop side `bridge.ts`, frame side `@sentinel/lab-bridge`)

- **Envelope.** Request `{ v: "sentinel.bridge.v1", nonce, id, type, payload }`; response `{ v, nonce, re: id, ok: true, result } | { v, nonce, re: id, ok: false, error: { code, message } }`; event `{ v, nonce, type, payload }` (no `id`). `id` = monotonically increasing integer per direction; messages ≤ 2 MiB; unknown `type` → error `unknown_type`; requests time out after 10 s (`timeout`).
- **Handshake.** On load the frame posts `bridge.ready {}` to `window.parent` with `targetOrigin` = each origin of page-config `sentinelParentOrigins` (written per launch by SPEC-0009); the parent replies `bridge.hello { nonce, hostVersion: 1 }` with `targetOrigin` = the exact frame origin. `nonce` = 128 random bits (`crypto.getRandomValues`), fresh per frame mount; it is never logged.
- **Checks.** Parent accepts a message only if `event.source === iframe.contentWindow && event.origin === frameOrigin && msg.v === "sentinel.bridge.v1" && msg.nonce === frameNonce` (before hello: only `bridge.ready`). Frame accepts only `event.source === window.parent && event.origin ∈ sentinelParentOrigins` and, after hello, the nonce. Both always post with an explicit `targetOrigin`, never `"*"`. Rejected messages are dropped and counted in telemetry (origin only).
- **Parent → frame requests:** `notebook.active {}` → `{ path | null }` · `notebook.read { path }` → `NotebookSnapshot` · `notebook.selection {}` → `NotebookSelection | null` · `notebook.apply { path, baseRevision, ops }` → `'applied' | 'conflict' | 'not-open'` · `notebook.run { path, cellIds }` → `'started' | 'not-open'` · `notebook.open { path }` → `'opened'` · `kernel.command { command: 'run-all' | 'interrupt' | 'restart' }` → `'ok'` · `present.set { on }` → `'ok'` · `theme.set { tokens }` → `'ok'`.
- **Frame → parent events:** `bridge.ready` · `notebook.activeChanged { path | null }` · `kernel.status { path, state: 'idle' | 'busy' | 'starting' | 'disconnected' | 'dead' }` · `sqq.openEditor { path, index }` (the frame's **SQQ Editor** toolbar button: the parent opens the SQQ Builder with insert target) · `app.publish { path }` and `app.preview { path }` (open the host Publish dialog / App view) · `ui.commandBar { key }` (`Ctrl+K`, `` ` `` or `§` pressed inside the frame: the parent opens the command palette).
- The bridge carries no approvals: the host decides before sending `notebook.read`/`notebook.selection`/`notebook.apply`/`notebook.run` on behalf of an extension. User-initiated actions in Studio chrome (e.g. Builder **Insert**) send `notebook.apply` without an approval card but with the revision check.
- *(A1-r1)* **Frame messages are untrusted input.** Origin + nonce bind a message to *the frame*, not to `@sentinel/lab-bridge`: any script in the frame (outputs, widget JS) can read the nonce and post the same messages. Therefore: every frame → parent event only *opens* host UI and never performs an action by itself (`app.publish` opens the Publish dialog, which needs a user click; `app.preview` opens the App view after a host confirmation; `sqq.openEditor` opens the Builder; `ui.commandBar` opens the palette); `notebook.read`/`notebook.selection` results are wrapped as untrusted text before they reach an extension or prompt; after `notebook.apply` reports `applied`, the host re-reads the revision (`notebook.read`) and reports `conflict` if it does not equal the revision computed from `baseRevision` + ops; `kernel.status` drives display only.

### 4.9 Security Summary

Workers and kernels: SPEC-0009 sandbox (env-cleared, `NetworkPolicy` from project/app manifest, default `Denied`, process creation denied unless the project opts in, kernels spawned only by the Rust broker), resource limits clamped to pool maxima, read-only production data, per-project/app scratch (`squant_scratch/<project_id>` and `squant_scratch/app-<NAME>`). WebView: no user code for `dot` apps; *(A1)* origin-isolated sandboxed iframes for the notebook editor and Voilà app views, reachable only from those iframes (the main document's `connect-src` is unchanged); *(A1-r1)* one origin, token and server per project / app version, so no frame can reach another project's files or kernels; security fields only from host-held records with a native diff approval; no clipboard read; token URLs never persisted, logged or placed in telemetry (and removed from the frame URL after load); postMessage bridge with origin + per-frame nonce checks, frame messages treated as untrusted, and host-side approval gates. Bundles: integrity + optional signatures + zip hardening + permission review. Secrets: never in projects, manifests, bundles, logs, worker/kernel/server environments.

### 4.10 *(A1)* SQQ Builder & SQQ Reference (`apps/desktop/src/widgets/squant/sqq/**`) — M1 (demo), M2 (live)

- **Data sources (never hard-coded):** functions from `squant_control("catalog.functions", {})` (`squant.functions.v1`, SPEC-0015 §4.5.2), fields from `catalog.fields`, datasets from `catalog.datasets`. Demo mode uses a fixture that conforms to the `squant.functions.v1` schema; once SPEC-0015 M1 is on `main`, a test checks the fixture's shape (and, if present, the generated registry JSON) for key-by-key schema equality.
- **SQQ Builder** (guided composer, right-rail tab; also opened by **SQQ Editor**): stage cards in pipeline order — **Universe** (`members`, `ids`, `screen`, `watchlist`, `saved`, `holdings`, `peers`, `all`, set operators; identifier autocomplete with canonical literals only, Rule D1), **Let**, **Where**, **Select** (field picker with per-field parameter forms generated from `FieldDef.params`; function picker grouped by namespace `ts`/`xs`/scalar/string/date with signature-driven argument forms), **Group by**, **Dates** (range, `freq`, `fill`), **As of** (mandatory; `adjust`; `pit rolling|fixed`), **Order / Limit**, **Options**, **Shape**. Typing in any argument offers registry/catalog suggestions with a `?` that opens the Reference entry. The emitted SQQ text updates live in a read-only CodeMirror 6 view with the SQQ highlighting mode (`StreamLanguage`, `@codemirror/language`) in `var(--font-code, var(--font-ui))`. Buttons: **Validate** (`query.compile`; errors show code, message and span highlight), **Run preview** (`query.run` with `limit 100` appended in preview only; Arrow → UI-kit `DataTable` ≤ 100 rows), **Save as…** (`studio.query.save`), **Insert** (M3: as a `%%sqq as_of=<as_of>` code cell at the bridge-provided insert target; M1/M2: copy to clipboard). A query without `as_of` cannot be inserted or saved (D3).
- **SQQ Reference** (right-rail tab): search box (prefix + token match over name, namespace, doc; ≤ 16 ms per keystroke over the full registry) → result list (namespace chip, name, axis, returns) → detail pane (signature, parameters table, PIT statement, gated datasets with availability state, examples). Each example has **Open in Builder** and **Copy**. A second section lists fields (`catalog.fields`) with unit, PIT semantics, adjustment sensitivity, params and docs.
- Both panels are also reachable from the Help Center **Reference** tab (§4.11).

### 4.11 *(A1)* Help Center (`QNT` function tab `help`, `apps/desktop/src/widgets/squant/help/**`) — M1 (demo), M2 (live)

- Inner tabs (UI kit `Tabs`): **Examples · User Guide · Reference · Learn**.
- **Examples:** catalogue table (UI kit `DataTable`, open-list style) with columns **Title · Asset Class · Workflow**, sortable; filter chips for asset class and workflow; search. Selecting a row fills the **detail pane**: title, description (safe markdown), asset class, workflow, required datasets with availability (`available` / `demo data only`), a live thumbnail (§4.12), and actions **Add to my projects** (dialog: "New project" or an existing project → `studio.project.create_from_example`; the Studio tab then opens the copied notebook) and **Open app** (opens the built-in `.CODE` in a new panel). Source: `studio.examples.list/get` (M2) or the demo fixture `demo/examples.json` (M1), which M2 tests prove equal (ids, titles, asset classes, workflows) to the templates' `example.toml`.
- **User Guide:** UI kit `TreeNav` of bundled articles (Vite raw imports of `help/guide/*.md`, rendered by the shared safe markdown renderer — DOM APIs and `textContent` only, a whitelist of headings, paragraphs, lists, emphasis, inline code and fenced code blocks in the code font): Getting started · Projects & environments · Notebooks · SQQ basics · SQQ Builder · Building apps · Publishing & sharing · Scheduling · Point-in-time rules (D3) · Data sources & demo data · Assistant. Articles name no third-party product.
- **Reference:** the SQQ Reference (§4.10) plus the `sq` Python API reference (module → function list with signatures and docstrings; source: a generated JSON corpus — the M1 fixture `demo/sq-api.json`, then SPEC-0015/0016 docstrings exported at build time in M2).
- **Learn:** ordered tutorials (each an example of kind `tutorial` with **Add to my projects**): First SQQ query · Point-in-time screens · Time series & adjustments · Build a dot-app · Publish and schedule.

### 4.12 *(A1)* Featured Workflows Gallery (`QNT` function tab `featured`, `apps/desktop/src/widgets/squant/featured/**`) — M1

- A responsive card grid (8px grid, 2–5 columns by panel width). Each card: **thumbnail** (a deterministic Canvas mini-render of the sample's main output from the demo fixtures — no image assets), title, one-line description, asset-class and workflow chips (`--font-chip`), "Demo data" badge when applicable, and two text links **Example | Guide** — *Example* opens the built-in dot-app (`.CODE`) in a new launchpad panel; *Guide* opens the matching User Guide article in the Help Center.
- Cards (order fixed): Factor Scoring Dashboard · Oscillator Backtest · Bond Relative Value · Equity Relative Value · Economics Dashboard · Technical Analysis · Earnings Season Factor Monitor.

### 4.13 *(A1)* Sample Apps (templates + built-in dot-apps)

Each sample ships as (a) a dot-app `apps/<NAME>/app.py` (M2, built-in, §4.4), (b) a notebook `notebook.ipynb` + `notebook.py` using `sq.ui` (M3), (c) `example.toml` (title, asset class, workflow, description, datasets, guide article), and (d) a seeded desktop demo fixture (M1). Real-data runs use SQQ; when any required dataset is unavailable and the param `data` is `auto` (default), the **whole run** uses the seeded demo generator (`squant.apps.demo`, NumPy `default_rng(20261208 + app_index)`; desktop fixtures use `demo/prng.ts` mulberry32 with the same seeds — each side deterministic on its own) and every output carries `squant.demo = "true"`; `data = real` reports "Data unavailable: <datasets>" instead. Demo securities are synthetic ("Demo Co 01…", sectors "Sector A…", synthetic FIGI-shaped ids that exist only on the demo path); countries use real ISO codes. SQQ below is illustrative; every shipped `.sqq`/query string MUST compile with `query.compile` against the all-datasets probe fixture (M2 test). Renderer owner: **16** = this Spec, **17** = SPEC-0017 (gated).

| # | App (`.CODE`, template id) | Inputs (`ParamSpec`; accordion group in *italics*) | Outputs (`OutputKind` → renderer, tab, `select_param`) | SQQ / computation | Demo-seeded |
|---|---|---|---|---|---|
| i | **Factor Scoring Dashboard** (`.FSCORE`, `factor-scoring`; Equity · Scoring) | `universe` (Universe, `members("IDX:…")`), `as_of` (AsOf), *Factor settings:* `w_value`, `w_quality`, `w_momentum`, `w_growth` (Number 0–1 step 0.05), `momentum_window` (Enum 3M/6M/12M), `sector_neutral` (Bool), `winsorize` (Bool); `security` (Figi, set by selection); `data` (Enum auto/real); `run_label = "Refresh"` | tab **Final score**: `final` Table (rank, security, sector, final, 4 sub-scores; heat on scores) → 16, `select_param = security`; tab **Quantitative score**: `quant` Table (raw factor values + z-scores) → 16, `select_param = security`; tab **Security detail**: `kpi` Kpi (final score, rank n/N, percentile) → 16, `evolution` Table (12 monthly scores) → 16, `peers` Table (security vs 5 sector peers) → 16, `radar` Radar (security vs peer median, 4 factors) → 16, `dist` Bar (20-bin score distribution, security bin highlighted) → 16 | `universe members(U) \| select value = xs.zscore(-val.pe, by = ref.sector), quality = xs.zscore(qual.roe, by = ref.sector), momentum = xs.zscore(ts.last(px.close, 5B) / ts.first(px.close, 252B) - 1, by = ref.sector), growth = xs.zscore(fa.revenue(period = LTM) / fa.revenue(period = LTM, offset = -4) - 1, by = ref.sector), sector = ref.sector \| as_of T adjust total_return`; weighting, winsorizing and history in Python | 50 demo equities × 8 sectors × 24 months |
| ii | **Oscillator Backtest** (`.OSCBT`, `oscillator-backtest`; Equity · Backtesting) — Williams %R rule | `benchmark` (Figi), `target` (Universe: one security or `members("IDX:…")`), `start`, `end` (Date), `periodicity` (Enum daily/weekly), *Rule:* `period` (Integer 5–60 slider), `entry_level` (Number −100…0 step 1, default −80), `exit_level` (Number −100…0, default −20), `trailing_stop_pct` (Number 0–30 step 0.5); *(A1-r1)* `security_detail` (Figi, set by selection; default none = first security); `data`; `run_label = "GO"` | progress "n/N completed" (JobEvent::Progress); main: `kde` Line (KDE of total / max / min return across securities) → 16, `sector_vs_bench` Bar (sector mean return vs benchmark) → 16; tab **Stock analysis**: `stock_metrics` Table (per security: initial value, ending value, max value, min value, max return, min return, annual mean, annual vol, Sharpe, trades, total return) → 16, `select_param = security_detail`, `equity_curve` TimeSeries (equity vs benchmark, %R lower pane, entry/exit markers) → 16; tab **Sector analysis**: `sector_metrics` Table (same metrics aggregated by sector) → 16 | `universe <target> \| select h = px.high, l = px.low, c = px.close, b = of("<benchmark>", px.close) \| dates <start>..<end> freq <D\|W> \| as_of T adjust split_adjusted`; %R, entries/exits, trailing stop and KDE (Gaussian, Scott bandwidth) in NumPy — no SPEC-0017 engine | 40 demo equities × 6 sectors × 5 years |
| iii | **Bond Relative Value** (`.BONDRV`, `bond-relative-value`; Fixed Income · Relative value) | `bonds` (Universe; demo: 12 bonds), `metric` (Enum: Z-spread / G-spread / OAS / I-spread), `lookback_days` (Integer 20–750), `pair` (Text, set by selection); `data` | main: `zmatrix` Table with `heat` (z-score of pairwise spread differentials, bonds × bonds) → 16, `select_param = pair`; `pair_spread` TimeSeries (both spreads) → 16; `pair_z` TimeSeries (rolling z-score of the differential, ±2 guide lines) → 16 | **Dataset-gated:** no bond-spread field exists in `squant.fields.v1`; the app is demo-only until a catalog/writer Spec adds one (then: `universe ids(…) \| select s = <spread field> \| dates -<lookback>D..0D \| as_of T`); z-scores in NumPy | 12 demo bonds × 3 years daily spreads |
| iv | **Equity Relative Value** (`.EQRV`, `equity-relative-value`; Equity · Relative value) | `index` (Universe), `metric` (Enum: P/E, P/B, EV/EBITDA), `history_years` (Integer 1–10), `security` (Figi, selection); `data` | main: `members` Table (security, sector, metric, own 5y mean, z vs own history, sector median, z vs sector; heat on z columns) → 16, `select_param = security`; `history` TimeSeries (metric vs own mean ±1σ vs sector median) → 16 | `universe members(I) \| select m = val.pe, z_own = (val.pe - ts.avg(val.pe, <N>Y)) / ts.std(val.pe, <N>Y), z_sector = xs.zscore(val.pe, by = ref.sector), sector = ref.sector \| dates -<N>Y..0D freq M \| as_of T adjust raw` | 50 demo equities × 10 years monthly |
| v | **Economics Dashboard** (`.ECODASH`, `economics-dashboard`; Macro · Monitoring) | `indicator` (Enum: GDP growth, CPI inflation, policy rate, unemployment), `as_of` (AsOf), `country` (Text ISO3, selection); `data` | main: `map` Choropleth (latest value per country) → 16, `select_param = country`; `series` TimeSeries (selected country, 10 years) → 16; `table` Table (country, latest, previous, change, `known_at`) → 16 | `sq.macro(series_id, as_of_date = T)` per series from the template's editable `countries.toml` (ISO3 → series ids; macro PIT vintages, Rule D3) | 40 countries × 10 years |
| vi | **Technical Analysis** (`.TECHA`, `technical-analysis`; Multi-asset · Charting) | `security` (Figi), `start`, `end` (Date), *Indicators:* *(A1-r1, I16: was one "Integer list", which `ParamKind` cannot express)* `sma_fast` (Integer 0–400, default 20; 0 = off), `sma_slow` (Integer 0–400, default 50; 0 = off), `bollinger` (Bool), `rsi_period` (Integer), `macd` (Bool); `data` | main: `chart` TimeSeries (OHLC + overlays; lower panes RSI/MACD) → 16; `signals` Table (date, signal, value) → 16 | `universe ids(S) \| select o = px.open, h = px.high, l = px.low, c = px.close, v = px.volume \| dates <start>..<end> \| as_of T adjust split_adjusted`; SMAs, RSI/MACD/Bollinger in NumPy | 1 demo security × 3 years daily OHLCV |
| vii | **Earnings Season Factor Monitor** (`.EARNMON`, `earnings-monitor`; Equity · Event monitoring) | `universe` (Universe), `season` (Enum quarter), `as_of` (AsOf), `security` (Figi, selection); `data` | main: `bubble` Scatter (x = EPS surprise %, y = post-report return, size = market cap, color = sector) → **17 (gated; needs a `size` channel, SPEC-0017 errata)**, `select_param = security`; `reporters` Table (security, report date, surprise, reaction, factor scores) → 16, `select_param = security`; `by_sector` Bar (median reaction by sector) → 16 | **Dataset-gated:** `est.eps` needs `estimates_pit` (no writer yet) and report dates need an events dataset; demo-only until then | 60 demo equities × 1 season |

- M1 renders (d) through the same dot-app host as M2/M3 (the demo client answers `studio.app.describe/run/output` from the fixtures); until SPEC-0017's `Scatter` with a `size` channel exists, `.EARNMON`'s bubble output shows "renderer unavailable · N rows" (accepted in M1/M2; the gated criterion closes when SPEC-0017 ships it).

### 4.14 *(A1)* `sq.ui` Widget Library (`python/squant/src/squant/ui/**`) — M3; minimal `sq.viz` interface (SPEC-0017-owned, gated)

```python
# requires the `jupyter` layer (ipywidgets) and the `viz` layer (ipydatagrid, anywidget); imported lazily as `sq.ui`
class SecurityPicker(anywidget.AnyWidget):          # autocomplete over host services (`sq.entities.resolve`, catalog); value = canonical FIGI (D1)
    def __init__(self, *, description: str = "Security", value: str | None = None,
                 asset_classes: Sequence[str] = (), max_results: int = 8, as_of: datetime | None = None): ...
class UniversePicker(anywidget.AnyWidget): ...      # members / watchlist / saved / ids; value = SQQ universe text (compiled before accept)
class DatePicker(ipywidgets.DOMWidget): ...         # value: date
class AsOfPicker(ipywidgets.DOMWidget): ...         # value: UTC datetime; default = project as_of; never later than the kernel ceiling
class DateRange(ipywidgets.DOMWidget): ...
class Select(ipywidgets.Dropdown): ...;  class Slider(ipywidgets.FloatSlider): ...;  class IntSlider(ipywidgets.IntSlider): ...
class GoButton(ipywidgets.Button):                  # default label "GO"; disabled while its callback runs; .on_run(cb)
    def on_run(self, cb: Callable[[], None]) -> None: ...
class Progress(ipywidgets.HBox):                    # .update(done: int, total: int) -> shows "done/total completed"
    def update(self, done: int, total: int) -> None: ...
class Accordion(ipywidgets.Accordion): ...          # Accordion({"Factor settings": box, ...})
class Tabs(ipywidgets.Tab): ...                     # Tabs({"Final score": grid, "Quantitative score": grid2})
class Grid(ipydatagrid.DataGrid):                   # from pyarrow.Table / pandas; .on_select(cb(row_key)); heat=columns
    def on_select(self, cb: Callable[[str], None]) -> None: ...
class StatusBar(ipywidgets.HTML): ...               # text set via textContent-safe escaping only
def demo_badge() -> ipywidgets.Widget: ...          # "Demo data"
class AppLayout(ipywidgets.GridBox):                # header row (pickers + GO), left accordion, main Tabs, footer status
    def __init__(self, *, controls: Sequence[Widget], settings: Mapping[str, Widget] | None, tabs: Mapping[str, Widget], status: StatusBar | None = None): ...
```

- Styling uses only CSS classes `sq-ui-*` styled by `@sentinel/lab-theme-ui2` through `--jp-*` variables generated from `tokens.css` (no hex in Python or widget JS); anywidget front-end modules ship inside the package (no CDN; the server CSP blocks it anyway).
- **Minimal `sq.viz` interface the notebook samples need** (owned by SPEC-0017 §4.7; listed here only as a requirement, not implemented here): `line(df, x, y)`, `bar(df, x, y, *, color=None)`, `histogram(values, *, bins=20, highlight=None)`, `kde(series: Mapping[str, Sequence[float]])`, `heatmap(matrix, *, diverging=True)`, `radar(df, axes, series)`, `choropleth(df, iso3, value)`, `scatter(df, x, y, *, size=None, color=None)`, each returning `SqChart` (`_repr_mimebundle_`, `.to_output()`). `bar`, `kde`, `radar`, `choropleth` and `scatter(size=)` are not in SPEC-0017 today (errata requested). The notebook versions of the samples use `sq.ui` + SQQ in M3; their chart cells are **gated** on SPEC-0017 shipping this interface (criterion tagged *gated* in §7). The dot-app versions are not gated (except `.EARNMON`'s bubble).

### 4.15 *(A1)* Demo Mode & Client Selection (`apps/desktop/src/widgets/squant/shared/client.ts`, `…/demo/**`) — M1

- `pickSquantClient()` returns the real client (`createSquantClient` from `../../ipc/squant`, SPEC-0015 M3) **only** when that module is present and the page is not the demo workspace (`new URLSearchParams(location.search).get("demo") !== "1"`); otherwise it returns `createDemoSquantClient(seed = 20261208)` from `demo/`. A real client that fails shows an error state; it is **never** replaced by demo data.
- Until SPEC-0015 M3 is on `main`, `shared/squant-client.ts` declares a structurally identical copy of SPEC-0015 §4.10's `SquantClient`/`SquantEvent` types (type-only) and the module lookup uses an optional `import.meta.glob('../../../ipc/squant/index.ts', { eager: true })`; M2 deletes the copy and a type test (`expectTypeOf`) pins equality with the real types.
- The demo client implements every op the M1 screens call (`studio.project.*`, `studio.notebook.{list,read,apply_ops}`, `studio.examples.*`, `studio.app.{list,describe,run,output}`, `studio.env.status`, `catalog.functions`, `catalog.fields`, `catalog.datasets`, `query.compile` (shape check + `as_of` presence, codes `E301`), `query.run` (fixture rows), events `studio.job.*`) with deterministic fixtures and simulated latency of 0 ms in tests; Arrow payloads are built with `apache-arrow`.
- Every demo surface: `host.setDemoData(true)`, `DemoBadge`, freshness `*` with `sourceProvider: "demo"`, and the Statement "Demo data — deterministic sample values, not market data." on empty selections.

### 4.16 *(A1)* Notebook-Engine Theme, Branding & Lab Extensions (`python/squant/js/packages/**`) — M3

| Package | Purpose |
|---|---|
| `@sentinel/lab-theme-ui2` | Theme plugin. A build step **generates** the `--jp-*` mapping from `apps/desktop/src/styles/tokens.css` (parity test, no hand-copied values): `--jp-layout-color0..4` ← `--bg`/`--surface`/`--surface-2`/`--surface-3`; `--jp-border-color*` ← `--line*`; `--jp-ui-font-color*`/`--jp-content-font-color*` ← text ladder; `--jp-brand-color*`, `--jp-cell-editor-active-background` ← `--accent*`; `--jp-ui-font-family` ← Inter; `--jp-code-font-family` ← the approved OFL monospace (owner decision (c)), self-hosted from `@fontsource/jetbrains-mono`; `--jp-border-radius: 2px`; `--jp-elevation-z*: none`; `sq-ui-*` widget classes. Theme locked (theme menu disabled). |
| `@sentinel/lab-bridge` | `sentinel.bridge.v1` frame side (§4.8.3) over the live `INotebookModel` and notebook commands; keyboard passthrough for the command bar; kernel-status events. |
| `@sentinel/lab-sqq` | Notebook toolbar button **SQQ Editor** (posts `sqq.openEditor`); SQQ syntax highlighting for `%%sqq` cells. |
| `@sentinel/lab-app` | Commands **Present** (hide code via `jupyter.source_hidden`), **Preview as app** (Voilà preview tab), **Publish…** (posts `app.publish`). |

- **Branding suppression (apps/desktop/AGENTS.md §2):** page-config `disabledExtensions` (file owned by SPEC-0009 §4.9.3, IDs from its spike S-M2-11) removes the logo, help-menu external links, about dialog, announcements, extension manager, terminal and theme menu; anything it cannot remove is hidden by `@sentinel/lab-theme-ui2`, and any ID still missing is reported as a SPEC-0009 errata (spike S-M3-4); the document title is "SQuant Studio"; the kernel display name is "Python 3 (sandboxed)". Residual third-party widget CSS mismatches (bqplot/ipydatagrid partially follow `--jp-*`) are recorded, not hidden.

---

## 5. Performance & RAM Budget

- **`QNT` open** (project list rendered, notebook engine not started): **< 150 ms** (M1 with the demo client; M2 with the real client). *(A1)* **Function-tab switch** (Studio ↔ Help Center ↔ Featured): **< 50 ms**. **SQQ Reference search:** **p95 < 16 ms** per keystroke over the full registry fixture. **SQQ Builder** re-emit on edit: **< 16 ms**. **Featured gallery** first paint incl. 7 thumbnails: **< 150 ms**.
- *(A1)* **Studio ready** (notebook engine cold: server not running → notebook-editor first contentful paint in the iframe, env provisioned): **cold < 3.0 s p95**, **re-show of a live session < 300 ms** (unchanged numbers from the former Marimo budget). Kernel readiness after opening a notebook is budgeted by SPEC-0009 §5 (< 2.0 s p95).
- **Publish** of a fixture `dot` app (1 MB project, trivial dry run): **< 2.0 s p95** end-to-end; snapshot hashing of a 50 MB project **< 1.5 s**.
- **Notebook-to-app render time:** `dot` app param submit → first paint on a warm worker: **p95 < 300 ms** for a 10,000-row `Table`, **p95 < 500 ms** for a 100,000-point `TimeSeries`; *(A1)* `notebook` app (App view on the Apps role, preheated kernel) first content **< 2.5 s cold / < 800 ms warm**. *(A1)* `Bar`/`Line`/`Radar` first paint **< 30 ms**, `Choropleth` **< 60 ms** (incl. outline decode, cached after first use); selection → re-run → repaint of a sample app on the demo client **< 300 ms**.
- **Scheduler:** tick overhead **< 1 ms**; dispatch within **≤ 2 s** of the due instant (injected-clock test asserts exact due computation).
- **Bundles:** export or import-validate a 50 MB bundle **< 2.0 s**.
- **RAM:** Studio UI (excluding iframes) **< 40 MB** WebView heap growth; *(A1-r1)* `Table` outputs start no worker (M1: kit `DataTable`, ≤ 1,000 rows; M2+: leases on SPEC-0020's single shared Perspective worker, whose RAM SPEC-0020 budgets; every lease released on unmount — replaces the former "dot-app Perspective worker ≤ 140 MB"); at most 4 kernels (SPEC-0009). *(A1, owner decision (b))* **Studio session ≤ 600 MB**, measured separately from the unchanged 1,500 MB terminal budget (12 panels @ 500 tps, measured without `QNT`): server ≤ 130 MB + first kernel ≤ 150 MB (fixture workload) + notebook-editor frontend renderer ≤ 300 MB + 20 MB headroom; **each additional kernel ≤ 150 MB**, so ≤ 1,050 MB with 4 kernels. (This replaces the former "each session < 350 MB RSS": server + first kernel is now ≤ 280 MB.) A `notebook`-app panel (Apps-role server ≤ 110 MB + its kernel ≤ 150 MB + App-view renderer) is measured as a separate notebook session under the same 600 MB ceiling. *(A1-r1, I21)* Every figure in this bullet is measured with SPEC-0009 §5.1 (private bytes on Windows; server, kernel, Δ WebView2 process tree and Δ host process; fixture `studio_ram_fixture.ipynb`; max over 60 s; three passing runs). A second project open at the same time is a second Studio session (its own server, SPEC-0009 §4.9.1) with its own 600 MB ceiling.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

```bash
# M1 (desktop only)
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
# guarded captures (run from apps/desktop; vite preview on 4173 must be running: npm run preview)
cd apps/desktop && SENTINEL_SHOT_FN="QNT" SENTINEL_SHOT_OUT=docs/screenshots/squant/spec-0016/01-studio.png npx playwright test e2e/shot.e2e.ts
cd apps/desktop && SENTINEL_SHOT_FN="QNT" SENTINEL_SHOT_CLICK='[data-sq-action="open-help"]' SENTINEL_SHOT_OUT=docs/screenshots/squant/spec-0016/02-help-center.png npx playwright test e2e/shot.e2e.ts
cd apps/desktop && SENTINEL_SHOT_FN="QNT" SENTINEL_SHOT_CLICK='[data-sq-action="open-featured"]' SENTINEL_SHOT_OUT=docs/screenshots/squant/spec-0016/03-featured.png npx playwright test e2e/shot.e2e.ts
cd apps/desktop && SENTINEL_SHOT_FN="QNT" SENTINEL_SHOT_CLICK='[data-sq-action="open-sqq-builder"]' SENTINEL_SHOT_OUT=docs/screenshots/squant/spec-0016/04-sqq-builder.png npx playwright test e2e/shot.e2e.ts
for app in FSCORE OSCBT BONDRV EQRV ECODASH TECHA EARNMON; do (cd apps/desktop && SENTINEL_SHOT_FN=".$app" SENTINEL_SHOT_OUT=docs/screenshots/squant/spec-0016/app-$app.png npx playwright test e2e/shot.e2e.ts); done
cd apps/desktop && SENTINEL_SHOT_FN=".FSCORE" SENTINEL_SHOT_CLICK='[data-sq-output-tab="Security detail"]' SENTINEL_SHOT_OUT=docs/screenshots/squant/spec-0016/app-FSCORE-detail.png npx playwright test e2e/shot.e2e.ts
cd apps/desktop && npx playwright test e2e/smoke-commands.e2e.ts
# M2 (adds)
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant studio
cargo bench -p sentinel-squant --bench studio_bench
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/studio
# M3 (adds)
npm --prefix python/squant/js ci && npm --prefix python/squant/js run build
uv run --project python/squant --frozen --all-extras python -m pytest python/squant/tests/ui python/squant/tests/studio -m "notebook_engine"
uv run --project python/squant --frozen --all-extras python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml --npm
# always last
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

**M1 — Studio UI against the demo client** *(A1)*
- [ ] `widgets/squant/__tests__/pack-hygiene.test.ts` passes over this Spec's pack directories (`index.ts`, `studio`, `help`, `featured`, `sqq`, `apps`, `shared`, `demo`; tests excluded): no `#hex`/`rgb(`/`hsl(` literals; no `console.log|debug|info`; no `fetch(`, `WebSocket`, `XMLHttpRequest`; no `http://`/`https://` literals; no `<table`/`createElement("table")`; no `.innerHTML =`, `insertAdjacentHTML`, `outerHTML =`, `setAttribute("style"`, `.style.cssText`; every CSS `font-family` is `var(--font-display|--font-ui|--font-chip)` or exactly `var(--font-code, var(--font-ui))`; every `font-size` is a `var(--fs-*)`; radii are tokens; no `monospace`, `JetBrains`, `Jupyter`, `JupyterLab`, `Voila`/`Voilà` or other third-party product names in source text, file names or demo data.
- [ ] Registration tests: the pack exports `WIDGET_REGISTRATIONS` claiming `QNT`, `WIDGETS`, the seven sample codes and `.*`; `buildRegistry` (fixture module map with `../widgets/squant/index.ts`) finds them; no code collides with another pack; the existing `smoke-commands.test.ts` and every pre-existing `src/__tests__/**` pass unchanged with the pack present.
- [ ] `QNT` tests: function tabs `studio`/`help`/`featured` are set through the Panel Host API, restored from `initialFunctionTab`, and switch in < 50 ms; the Studio tab renders toolbar (project selector, SQQ Editor, kernel status chip text "Python 3 (sandboxed) · Idle" on the demo client, env/network badges, `as_of` selector, Present, Publish), Project Library tree, demo notebook tabs and the right rail; `setDemoData(true)` is called and the "Demo data" badge is visible.
- [ ] Help Center tests: Examples lists the seven samples plus tutorials with columns Title / Asset Class / Workflow, filters and search narrow it, selecting a row fills the detail pane, **Add to my projects** calls `studio.project.create_from_example` with the chosen target and switches to Studio with the copied notebook open; User Guide renders every bundled article through the safe renderer (a fixture containing `<script>` renders as text); Reference and Learn render from fixtures.
- [ ] Featured tests: seven cards in the fixed order with deterministic thumbnails (identical canvas pixel hashes across two renders), chips and **Example | Guide** links; *Example* opens the built-in `.CODE` panel, *Guide* opens the article.
- [ ] SQQ Builder/Reference tests: function and field lists come from the `catalog.functions`/`catalog.fields` responses (a fixture with an extra function appears without code change; no function name is hard-coded outside `demo/`); stage edits re-emit SQQ text; Validate surfaces `E301` for a missing `as_of` and blocks Insert/Save; Run preview renders ≤ 100 rows; Reference search meets its budget and **Open in Builder** loads the example.
- [ ] Dot-app host tests (vitest + demo client): typing `.VOLARB figi=FIGI:BBG000B9XRY4` on a fixture registration mounts the host, renders the generated control bar, runs, and renders `Table`/`TimeSeries`/`Kpi`/`Text`; unknown kinds show "renderer unavailable"; `Text` never uses `innerHTML`; `unmount()` cancels the run and disposes every renderer (no leak across 20 mount/unmount cycles). *(A1-r1, I14; replaces "disposes the Perspective worker")* `Table` renders through the kit `DataTable`: a 300-row fixture renders 300 rows; a 1,500-row fixture renders exactly 1,000 rows and the footer "Showing first 1,000 of 1,500 rows"; the pack-hygiene test finds zero `new Worker`, zero `SharedWorker` and zero imports of `@perspective-dev/*` or `@finos/perspective*` in pack code. *(A1)* Accordion groups, `run_label`, progress text "n/N completed" with Cancel, output tabs, and `select_param` re-runs (a second click cancels the first run) behave as specified; `Bar`/`Line`/`Radar`/`Choropleth` render fixture Arrow data, pause on `setVisible(false)` and leak nothing across 20 cycles.
- [ ] Sample-app tests: each of the seven codes renders every output listed in §4.13 from the demo fixtures (`.EARNMON` bubble → "renderer unavailable · N rows" while SPEC-0017's `Scatter` is absent); `.FSCORE` row selection fills the Security detail tab; `.BONDRV` cell selection updates both pair charts; `.ECODASH` country click updates the series; `.OSCBT` shows the 11 metric columns on both analysis tabs *(A1-r1)* and a `stock_metrics` row click sets `security_detail` and updates `equity_curve`; every sample's `DotWidgetSpec` fixture passes SPEC-0009's `select_param`/`ParamKind` validation rules (checked by a TS port of those rules on the fixtures); fixtures are byte-identical across two runs with the same seed.
- [ ] Freshness test: fixed historical `as_of` → `*`; `as_of = now` with `max_known_at` 30 s old → `A`; 10 min → `L`; stale beyond threshold → `S`; demo outputs → `*` with `sourceProvider: "demo"` and the badge; provenance footer lists `name@version`, commit, `query_hash` and "Demo data" when applicable.
- [ ] `StudioExtension` host test (demo notebooks): a fixture extension's `readNotebook` triggers exactly one Read approval per notebook per session and `readSelection` reuses it; `proposeEdit` with an outdated `baseRevision` returns `conflict`; a rejected proposal leaves the notebook untouched; an approved one is applied and its new revision matches the shared revision fixtures (§4.8.2); `runCells` never starts without a Run approval; `openSqqEditor` opens the Builder with the given text.
- [ ] Captures: every §6 M1 Playwright command exits `0` with zero page errors and writes its PNG under `docs/screenshots/squant/spec-0016/` (attached to the PR for the reviewer's by-eye check against the owner's reference screens); `e2e/smoke-commands.e2e.ts` passes.
- [ ] §5 M1 budgets met on the demo client; timing output recorded.

**M2 — Rust studio module and live wiring**
- [ ] `python3 tools/check_deps.py` exits `0`; `cargo deny check` passes with the unchanged `deny.toml`.
- [ ] Project tests: create/open/rename/trash; path-escape attempts (`../`, absolute, symlink to outside) are rejected; *(A1, replaces the stale-`base_sha256` write test)* `notebook.apply_ops` with a stale `base_revision` returns `EditConflict` and leaves the file byte-identical; a valid apply writes nbformat JSON with sorted keys and 1-space indent and returns the revision computed by the shared fixtures; `create_from_example` copies files and executes nothing.
- [ ] VCS tests (`GixVcs` or, if recorded as blocked, `SnapshotVcs`): init → commit → modify → diff → restore → log → tag, fully offline; no code path performs network I/O (asserted by building without any network feature and by a test that the implementation exposes no remote API). *(A1)* The committed blob of a notebook with outputs has `outputs = []`, `execution_count = null`, no `metadata.widgets` and unchanged cell ids, while the working file keeps its outputs and `status` reports it clean.
- [ ] *(A1, replaces the `.ipynb` conversion round trip)* `import_ipynb` of an nbformat 4.4 fixture produces a 4.5 notebook with cell ids and byte-identical cell sources; importing a notebook containing `import socket; socket.create_connection(...)` executes nothing (egress hook in log mode records zero attempts).
- [ ] *(A1-r1, B1; the `ManifestPolicyResolver` criterion moved to M3)* Policy-record tests: `create` writes a record with the restrictive defaults; `settings_set` changing a security field does nothing until the approval card is approved (rejected → record and file byte-identical), and the card's diff lists exactly the changed fields; editing `squant.toml`'s `[network]` out-of-band makes the next job for that project fail with `PolicyDrift` and nothing runs, **Approve** adopts the file and **Revert** restores the mirror; a job whose user code rewrites `squant.toml` or the record (pure Python) gets `PermissionError` and the next job still runs under the recorded policy; an app whose snapshot `squant-app.toml` is altered after publish is refused with `PolicyDrift`; every `JobSpec` built by this Spec in the test suite takes network/limits/host services/ceiling from the record (a test double of the record store is the only source wired).
- [ ] *(A1-r1, I18)* Ceiling tests (job kinds of §4.1.1): with a fixture row known 1 ns after the expected ceiling, the job sees it absent and `sq.prices(..., as_of_date=ceiling + 1 ns)` raises `ValueError`, for: a dot-app run with an explicit `AsOf`, a dot-app run with default `"now"` (ceiling = dispatch instant from the injected clock), a scheduled run with `as_of = "trigger"` and with a fixed instant, a publish dry run, a headless `runCells` (ceiling = project `as_of` at the approval instant), and a utility job (ceiling 1970-01-01, every `sq.*` read empty or raising).
- [ ] *(A1-r1, I12)* Headless prefix run: `runCells(path, [c3, c7])` on a closed 10-cell fixture executes exactly cells 0–7 in a `JobKind::Notebook` over `.squant/runs/<run_id>.ipynb`, the Run card listed "cells 1–8 (requested: 4, 8)" (1-based), the source notebook is byte-identical afterwards and the copy is deleted.
- [ ] *(A1-r1, I14)* `Table` on the shared engine (SPEC-0020 M2 on `main`): exactly one `acquirePerspective()` lease per mounted `Table` output, released on `dispose()` (20 mount/unmount cycles leave zero leases); a 10,000-row output passes its Arrow buffer unchanged to `table.update` (spy); zero `new Worker` in pack code; with `acquirePerspective()` stubbed to reject, the output shows "Grid engine unavailable · N rows" and creates no DOM grid.
- [ ] Publish pipeline test: lint blocks a `dot` app calling `duckdb.connect` (and allows it only with `allow_unverified=True`, producing `pit = "unverified"` and the `UNVERIFIED` badge); dry run captures schema fingerprints; snapshot files are read-only and match `MANIFEST.sha256`; the project commit is tagged; re-publishing `name@version` with changed content fails `VersionConflict`; rollback switches the active version. *(A1)* The seven built-in apps install as `origin = "builtin"`, cannot be unpublished, and a user app named `FSCORE` is rejected.
- [ ] Sample dot-apps run in a worker against the synthetic SPEC-0015 store: with all datasets present `.FSCORE`, `.OSCBT`, `.EQRV`, `.ECODASH`, `.TECHA` produce real (non-demo) outputs matching their `OutputSpec`s; with a dataset removed and `data = auto` the whole run is demo (`squant.demo = "true"` on every output); with `data = real` they report "Data unavailable"; `.BONDRV` and `.EARNMON` are demo-only; every shipped SQQ string compiles; `demo/examples.json` equals the templates' `example.toml` set.
- [ ] Terminal integration on the real client: `.VOLARB` (a fixture user app) resolves through the SPEC-0015 `.*` fallback; the client shim is removed and the type-equality test passes.
- [ ] Scheduler tests with an injected clock: cron + IANA tz across a DST transition computes the exact due instants; `skip` vs `run_once` catch-up; `retain_runs` pruning; `run.json` contents; at most one concurrent scheduled job; *(A1)* a notebook target runs as `JobKind::Notebook` and stores the executed `.ipynb`.
- [ ] Bundle tests: export excludes `outputs/`, `.squant/`, `.ipynb_checkpoints/` and a planted `.env`, and contains stripped notebooks; import rejects zip-slip, symlink, oversized, high-ratio (bomb) and tampered-hash fixtures; signature states `trusted`/`unknown signer`/`unsigned` are reported and `invalid` is rejected; nothing executes before approval; an exported then imported app renders byte-identical outputs for the same params and `as_of`.
- [ ] §5 M2 budgets met on fixtures (`QNT` open, publish, render, scheduler, bundles); `studio_bench` output recorded.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks across `.await` in production Rust; zero `print(` in `python/squant/src/squant/{studio,apps}/**`.

**M3 — live notebook engine** *(A1; replaces the Marimo integration test with stricter criteria)*
- [ ] `studio.lab.open` yields a Studio-role session bound to `127.0.0.1`; the token URL is absent from Rust logs, desktop telemetry (`recentLogs`), `Debug` output, panel persistence and every persisted file *(A1-r1: including every file of the WebView2 user-data folder after the app exits, scanned for the token string)*; the iframe element carries exactly the §4.3.3 `sandbox`, `allow` and `referrerpolicy` values; with SPEC-0015's CSP the main document has no `connect-src` to `127.0.0.1`. *(A1-r1)* After load, the frame's `location.search` contains no `token`; in the real WebView2 frame `navigator.clipboard.readText()` rejects.
- [ ] *(A1-r1, B1/I11 — moved from M2)* `ManifestPolicyResolver` tests: a cwd inside a project yields the policy **record's** network policy, clamped limits, host-service allowlist (`llm` only with `sdk_enabled`), `as_of` ceiling and `allow_subprocess`; a cwd inside an app snapshot yields the registry record's policy with `allow_subprocess = false`; any other cwd yields `None`; a manifest that differs from its record yields `Err(PolicyDrift)`. End to end: a cell in a `denied` project runs `open('../squant.toml','w')` (→ `PermissionError`), `PUT /api/contents/squant.toml` from frame JS (→ 403), then restarts its kernel: the new kernel still has the recorded policy (`socket.create_connection` to the would-be allowed host raises `PermissionError`).
- [ ] *(A1-r1, I1)* Two `QNT` panels on projects A and B get two servers with different origins; script in A's frame cannot read B's frame (`parent.frames[1].document` throws), cannot list or write B's files, and cannot start a kernel with B's cwd; two panels on the same project share one server.
- [ ] *(A1-r1, I18)* Kernel ceilings: a Studio kernel of a project with `as_of = "now"` has `SQUANT_AS_OF_CEILING` equal to the spawn instant of the injected clock and `sq.prices(..., as_of_date=ceiling + 1 ns)` raises inside it; after the selector moves `as_of` and the kernel restarts, the new ceiling applies; an Apps-role kernel of an app published with a fixed `[as_of]` has exactly that ceiling and `AsOfPicker` refuses a later instant.
- [ ] *(A1-r1, nit)* Exact-origin navigation guard (`notebook-frame.ts`): every iframe `load` event after the first must be followed within 5 s by a valid `bridge.ready` from the session's exact origin; otherwise the host sets the frame to `about:blank`, closes the session and shows "Notebook view closed: it navigated away". Test: a frame that navigates itself to another `127.0.0.1` port is torn down within 5 s and never receives `bridge.hello`. Downloads from the frame are never auto-opened (WebView2 default; recorded by S-M3-7); blocking executable extensions needs a host `DownloadStarting` handler in `src-tauri`, recorded as an open item for SPEC-0015 M3 if S-M3-7 finds the default insufficient.
- [ ] Bridge tests (vitest with a fake frame + Python/Playwright test against a real server): messages with a wrong origin, a wrong `source`, a missing or wrong nonce, or `targetOrigin "*"` from the frame are ignored and counted; `bridge.hello` is posted only to the exact frame origin; `notebook.apply` with a stale `baseRevision` returns `conflict` and leaves the live model unchanged; an applied edit is undoable in the editor; `notebook.run` executes only the given cells; `sqq.openEditor` opens the Builder and **Insert** adds a `%%sqq as_of=…` cell at the requested index.
- [ ] `StudioExtension` live test: an approved edit on an open notebook is visible in the live editor model; on a closed notebook it is written through `apply_ops` and the `.py` twin is re-synced; a desynced pair blocks `commit` with `PairDesync`.
- [ ] Theme & branding: the generated `--jp-*` mapping equals `tokens.css` values (parity test); code cells use the approved monospace, all other editor UI uses Inter; a DOM scan of the loaded editor (Playwright against the loopback server, test build) finds no visible text matching `/Jupyter|JupyterLab|Voil[aà]/` and no third-party logo element, the document title is "SQuant Studio", and the kernel label reads "Python 3 (sandboxed)".
- [ ] App view: a published `notebook` fixture app renders in the Apps role with code hidden, no tracebacks, no request leaving `127.0.0.1` (CSP + egress log), and its kernel uses the app manifest's network policy; Present hides code cells via `jupyter.source_hidden`.
- [ ] `sq.ui` tests: every widget constructs headless and in a live kernel; `SecurityPicker` returns canonical FIGIs only (a bare ticker is never accepted as value); `AsOfPicker` refuses instants after the kernel ceiling; `Progress.update(37, 50)` shows "37/50 completed"; `Grid.on_select` fires with the row key; widget assets load with zero non-loopback requests.
- [ ] Notebook templates (seven samples + four starters) execute headless through `JobKind::Notebook` with `data = auto` and zero cell errors, except chart cells, which are *gated* on SPEC-0017's `sq.viz` interface (§4.14) and are verified when it lands.
- [ ] Studio RAM (owner decision (b)): on the Windows CI runner (`squant-windows`, SPEC-0009 §6.1), one open Studio session with the fixture workload measures ≤ 600 MB (server ≤ 130, first kernel ≤ 150, editor renderer ≤ 300 — per-component values recorded) *(A1-r1: measured exactly by SPEC-0009 §5.1 — private bytes, Δ WebView2 tree and Δ host ≤ 20 MB, `studio_ram_fixture.ipynb`, max over 60 s, all three runs pass)*, each additional kernel ≤ 150 MB; the 1,500 MB terminal scenario (without `QNT`) is unchanged; Studio ready < 3.0 s cold and < 300 ms re-show.
- [ ] Every M3 spike item of §8.3 is closed with recorded evidence.

**All milestones**
- [ ] `QNT` and `WIDGETS` are reported for promotion to `Implemented` in the M3 handoff (status edit itself is an Architect cross-cutting change in `sentinel-core`).
- [ ] All commands in Section 6 applicable to the milestone exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside the milestone's closed list in Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. *(A1)* Milestones, Dependencies & Spike Checklist

### 8.1 Milestones

| Milestone | Deliverables | Depends on (must be on `main`) | Can start |
|---|---|---|---|
| **M1 — Studio UI (demo)** | §4.3.1–4.3.2 Studio shell, §4.5 dot-app host + renderer contract + 8 renderers (*(A1-r1)* `Table` on the kit `DataTable`, 1,000-row cap) + `WIDGETS` gallery (demo, `DataTable`), §4.8.1–4.8.2 extension host against demo notebooks, §4.10 SQQ Builder/Reference, §4.11 Help Center, §4.12 Featured, §4.13 sample-app screens (d), §4.15 demo client, captures | SPEC-0020 M1 (UI kit, Panel Host API — merged); npm on `main`: `lightweight-charts`, `apache-arrow`, `@codemirror/{state,view,language,commands}` (`@codemirror/lang-python` used when PR #62 merges, plain text otherwise). *(A1-r1)* No Perspective package is used in M1. **No** SPEC-0008/0009/0015 code. | **Now** |
| **M2 — Studio core** | §4.1 projects/env/examples/queries + *(A1-r1)* policy records, approval card, drift handling, §4.1.1 ceilings for job kinds, §4.2 VCS + output stripping, §4.4 publish + built-ins (`dot`) + registry records, §4.6 scheduler, §4.7 bundles, §4.8.1 headless prefix runs, Python `sq.app`, sample dot-apps + demo generators, starter `.ipynb` templates, live wiring of the M1 UI, *(A1-r1)* `Table` switched to the shared Perspective engine | SPEC-0009 M1; SPEC-0015 M2 (hooks, `catalog.functions`) and M3 (typed client, `.*` fallback); *(A1-r1)* SPEC-0020 M2 (`acquirePerspective()`) | After those merge |
| **M3 — notebook engine** | §4.3.3 embedding, §4.8.3 bridge, §4.16 lab extensions, *(A1-r1, I11 — moved from M2)* `ManifestPolicyResolver`, kernel fields of `studio.env.status`, `studio.lab.*`, `notebook` apps + Present/Preview, pairing (`jupytext.toml`, `PairDesync`), `sq.ui`, notebook templates, Studio RAM, navigation guard | SPEC-0009 M2 (owner licence exceptions (a) granted 2026-12-08; it ships `KernelPolicyResolver`); M2; *(A1-r1)* ADR-0002 §8 `AGENTS.md` text applied on `main` (merge gate, ADR-0002 §9); Studio CSP delta (SPEC-0015 §4.9) signed off and applied | After SPEC-0009 M2 + M2 |

SPEC-0018 M1 may start as soon as this Spec's M1 `extensions.ts` contract (§4.8.1) is merged.

### 8.2 Acceptance per milestone

A milestone is accepted when its own §7 block and the "All milestones" block pass. M3 additionally requires §8.3 to be closed. Each milestone is one PR from its own worktree.

### 8.3 M3 spike checklist (each item MUST be resolved with recorded evidence — a named test or literal output in the handoff and PR body — before M3 is accepted; a negative result triggers an Architect amendment, never a silent workaround)

| ID | Unverified item (research §13) | Resolution required |
|---|---|---|
| S-M3-1 | Notebook-editor frontend RSS inside a WebView2 cross-site iframe; App-view (Voilà) RAM and latency | Measured numbers vs §5 |
| S-M3-2 | Whether WebView2 sends Lax cookies to a cross-site `127.0.0.1` iframe; whether `appendToken` + `Authorization` header alone suffice for static, settings, theme, `files/` and WebSocket endpoints | Test against the real server in WebView2 |
| S-M3-3 | Tauri 2 IPC isolation from the cross-origin iframe on WebView2 (capability with no `remote`) | Test: `window.__TAURI_INTERNALS__`/IPC calls from the frame fail |
| S-M3-4 | Branding completeness with SPEC-0009's `page_config.json` list (S-M2-11) in the real WebView2 frame | Branding DOM scan green; residual IDs filed as SPEC-0009 errata |
| S-M3-5 | macOS `tauri://localhost` → `http://127.0.0.1` frame (mixed content) | Recorded result; Windows is the release gate |
| S-M3-6 | Whether `allow-modals` is needed (`beforeunload`, print) | Decision recorded; §4.3.3 list updated only with evidence |
| S-M3-7 | *(A1-r1: required, was optional)* Exact-origin confinement of the frame: the load-event guard of §7 works on WebView2; whether runtime CSP narrowing of `frame-src` to the exact port per window is also possible; WebView2 default download behaviour from a sandboxed cross-origin frame (prompt, auto-open, executable types) | Guard test green; recorded feasibility of the CSP narrowing; recorded download behaviour (an executable auto-open or silent save → SPEC-0015 errata for a host download handler) |
| S-M3-8 | Residual third-party widget CSS mismatch (bqplot, ipydatagrid) under the theme | Screenshot evidence + list of overrides |
| S-M3-9 | Licence and exact pin of the approved code font package (`@fontsource/jetbrains-mono`, OFL-1.1) | Licence text hash + pin recorded |
| S-M3-10 | Whether the editor can start with its left sidebar collapsed / single-document layout via settings overrides | Recorded setting or "not possible" |
