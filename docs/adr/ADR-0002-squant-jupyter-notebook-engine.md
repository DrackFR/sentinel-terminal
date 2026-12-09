# ADR-0002: SQuant Notebook Engine — Embedded JupyterLab with Rust-Brokered Kernels (Marimo Dropped)

- **Status:** Accepted by the human owner (2026-12-08). The `AGENTS.md` text in §8 is **proposed**; the Tech Lead applies it after owner approval of the wording. Until then the Specs below are the binding contract.
- **Date:** 2026-12-08
- **Deciders:** human owner (decisions 1–4 and sign-offs (a)–(c)); Architect (design, this record); Tech Lead (governance items, application of §8)
- **Supersedes:** `docs/architecture/02-engineering-governance-and-ui.md` §7 (lines ~270–276, "Notebooks Reativos (Marimo em servidor local loopback)") and the "Marimo reactive notebooks" clause of `/AGENTS.md` §1 and `crates/sentinel-squant/AGENTS.md` §5
- **Amends:** `SPEC-0009` (A2), `SPEC-0016` (A1), `SPEC-0018` (A1). `SPEC-0015` A1 (separate Architect thread) already renames the language to SQQ and moves the desktop paths.
- **Inputs:** `docs/research/2026-12-08-jupyter-embedding-design.md` (design, measurements, licence audit), `docs/research/2026-12-08-bquant-feature-inventory.md` (feature surface)
- **Numbering note:** `ADR-0001` (`ADR-0001-sentinel-host-crate.md`) is being added on another branch; this record is `ADR-0002`.

---

## 1. Context

- `/AGENTS.md` §1 freezes the quantitative runtime as "Persistent Python worker pool managed by `uv` … Marimo reactive notebooks + `.CMD` declarative widgets". Changing it requires a human-approved ADR.
- The owner wants SQuant to reproduce the surface of a professional, JupyterLab-based quant platform (IDE, notebook toolbar query editor, widgets, app mode, gallery, help center, AI assistant). The Python widget ecosystem the samples need (ipywidgets, bqplot, ipydatagrid, Plotly widgets, anywidget) targets the Jupyter widget protocol, and the app-mode model (code-hidden notebook apps) is Voilà's.
- SPEC-0009 already defines the worker sandbox every user-code process must run in: `env_clear` allowlist, PEP 578 egress hook, Job Objects, read-only data, scratch, `SQUANT_HOST_CHANNEL` with a 256-bit nonce, no secrets in workers.
- Constraints: Rule S1 (the desktop never talks to external providers and imports no HTTP clients), Rule S6 (GPL/AGPL/LGPL blocked; MPL-style weak copyleft needs a reviewed exception), `apps/desktop/AGENTS.md` §2 (UI 2.0, no third-party branding, no monospace font), §4 (1,500 MB terminal RAM budget, projected ≈ 1,097 MB).
- Measured on the dev machine (Windows 11, CPython 3.12.10, 2026-12-08): lean `jupyter_server` + JupyterLab ≈ 92 MB, 2.1 s cold start; `ipykernel` 59.5 MB idle, 107 MB with pandas/widgets/plotly/bqplot/ipydatagrid and a 100k×6 frame; frontend in a WebView2 cross-site iframe estimated 150–300 MB (unverified).

## 2. Decision

1. **Jupyter is embedded** as SQuant's notebook engine (owner: "Jupyter will be embedded"). **Full JupyterLab 4.x** is served by **one Rust-supervised loopback `jupyter_server` per role** (Studio: Lab + Voilà preview, rooted at the projects root; Apps: standalone Voilà, rooted at the immutable app registry), bound to `127.0.0.1`, token-authenticated (256-bit, per start), hardened (terminals off, no extension manager, no package installs, no news/update checks, XSRF on, CSP `frame-ancestors` limited to Sentinel's origins, `default-src`/`connect-src 'self'` so nothing loads from a CDN), shown by `QNT` in a **sandboxed cross-origin iframe** (`allow-scripts allow-same-origin allow-forms allow-downloads`), themed to UI 2.0 by **four small prebuilt first-party lab extensions** (theme, bridge, SQQ toolbar, app/present).
2. **Rust starts every kernel.** A thin Python `KernelProvisioner` (`squant-broker`) forwards spawn/poll/signal/kill over a nonce-authenticated named pipe to a Rust **`KernelBroker`**, which ignores the requested command, rebuilds argv itself, resolves the project policy from the canonical working directory, and spawns `ipykernel` through the **same** sandbox primitive as SPEC-0009 workers. The server process itself cannot create processes (audit hook + Job Object `ACTIVE_PROCESS = 1`).
3. **Voilà** renders notebook-kind apps; **native `.NAME` dot-apps remain the primary app path** (zero user JS in the main WebView).
4. **`.ipynb` (nbformat ≥ 4.5, cell ids) is canonical**, paired with jupytext `py:percent` for diffs and AI review; outputs are stripped on commit.
5. **Marimo is dropped entirely** — no dependency, server, file format, conversion/import path or template.
6. **`jupyterlab-lsp` / `python-lsp-server` MUST NOT ship** (LGPL `docstring-to-markdown`); completion and inspection come from ipykernel + jedi.
7. **Language name: SQQ** (SQuant Query) — `.sqq`, `sq.query(...)`, `%%sqq` cell magic, "SQQ Editor" toolbar button, "SQQ Builder"/"SQQ Reference" panels.
8. **Integration seams are ours:** the kernel layer (broker, kernelspecs, connection files) and the versioned `sentinel.bridge.v1` postMessage protocol (origin + per-frame nonce checks; read / apply cell ops / run / active-notebook / open SQQ editor), so a future native client can replace the JupyterLab frontend without touching SPEC-0018.
9. **The AI assistant edits at cell level** through the bridge (or host-side when the notebook is closed) with a revision (base-hash) conflict check; every read, write and run is approval-gated by the Studio host.

### Owner sign-offs (2026-12-08, binding)

- **(a) Licences.** Reviewed exceptions **approved**: `certifi` (MPL-2.0), `fqdn` (MPL-2.0), `elkjs` (EPL-2.0, compiled into the JupyterLab core bundle) — same treatment as the existing libzmq MPL-2.0 exception (exact version pins, written justification, used unmodified); `dompurify` taken under **Apache-2.0**; Font Awesome Free attribution shipped. `python-lsp-server` / `jupyterlab-lsp` stay excluded.
- **(b) RAM.** The 1,500 MB ceiling keeps applying to the terminal itself (12 panels @ 500 tps, without `QNT`). **One open Studio session** (server + one kernel + JupyterLab frontend) gets its **own ceiling of 600 MB**, measured separately. Sub-budgets (SPEC-0009 §5, SPEC-0016 §5): server ≤ 130 MB, first kernel ≤ 150 MB (fixture workload; idle ≤ 80 MB), frontend renderer ≤ 300 MB, headroom 20 MB; **each additional kernel ≤ 150 MB** (≤ 1,050 MB at the cap of 4 kernels).
- **(c) Code font.** **One self-hosted OFL monospace font**, e.g. JetBrains Mono via `@fontsource`, limited to notebook cells, the SQQ editor/builder text, tracebacks/code output and code blocks; all other UI stays Inter. The desktop font package is added by a **narrow npm chore PR** (exact pin, licence check); the notebook theme bundles it through SPEC-0009's pre-declared `python/squant/js` dependencies.

### Governance items agreed with the Tech Lead

- **`Cargo.lock`** is committed in the same PR as the dependency change, limited to the packages that change introduces, with the lock diff in the PR body (also for `python/squant/uv.lock` and `python/squant/js/package-lock.json`). SPEC-0009's hygiene note and Protected list are corrected accordingly.
- **Desktop paths:** SQuant widgets live under `apps/desktop/src/widgets/squant/**` (discovered by the existing `../widgets/*/index.ts` glob), the typed client under `apps/desktop/src/ipc/squant/**` (SPEC-0015). The planned `apps/desktop/src/squant/**` layout would trip `static-invariants.test.ts` and is not discovered by `registry/bootstrap.ts`.
- **Mock-first milestones** so work starts now: SPEC-0009 M1 (runtime core) / M2 (Jupyter); SPEC-0016 M1 (Studio UI on a seeded demo client) / M2 (Rust studio) / M3 (live engine); SPEC-0018 M1 (rail + orchestrator on `MockLlmPort`) / M2 (gateway IPC).

## 3. Consequences

**Positive**
- Fidelity with the reference platform: Lab IDE, debugger, widgets, app mode, toolbar extensions — weeks of integration instead of months of rebuilding.
- One sandbox implementation (Rust) for jobs and kernels; the server holds no process-creation power.
- User HTML/JS (outputs, widget front ends) stays in the `127.0.0.1` origin, isolated from Tauri IPC; the main document's `connect-src` is unchanged.
- Removes Marimo's dependency tail and the `docutils` exception; one kernel model, one file format, one app model.

**Negative / costs**
- RAM: a Studio session costs up to 600 MB on top of the terminal budget (accepted by the owner as a separate budget).
- Upstream surface: ~930 bundled npm packages with a regular advisory cadence; our extensions track JupyterLab's extension API; branding suppression depends on plugin IDs. Mitigation: exact pins, licence + advisory audit in the provisioning gate, a quarterly bump job.
- New residual risks (documented in SPEC-0009 §4.9.8): Windows message-mode interrupt unsupported (signal mode via an inheritable event instead); kernel ZMQ ports on loopback guarded only by the 256-bit connection key in a user-only file; native code (incl. libzmq) bypasses PEP 578 hooks — mitigated by never placing secrets in kernels/server and by Job Object process limits.
- Two files per notebook (`.ipynb` + `.py` twin) with a desync check (`PairDesync`).
- Unverified items are carried as spike checklists that gate SPEC-0009 M2 and SPEC-0016 M3 (WebView2 cookies/token, IPC isolation from the iframe, minimal CSP, plugin IDs, subprocess-deny behaviour, frontend RSS).

## 4. Rejected Options

| Option | Why rejected |
|---|---|
| **(b) Own vanilla-TS notebook UI over `@jupyterlab/services`** | Every Lab feature (file browser, debugger, inspector, completer, outline, find/replace, widget manager with a self-hosted module loader) must be rebuilt and kept in step with JupyterLab internals — months of work and high upkeep. Worse, user outputs and widget JS would run in Sentinel's privileged origin, violating SPEC-0016's isolation rule; isolating them needs an iframe renderer, which is most of what (a) already gives. Also needs an S1 carve-out for a main-document WebSocket. |
| **(c) Rust ZMQ kernel client with native cells** (`jupyter-protocol`, `zeromq`) | Same output-isolation problem as (b), plus implementing the comm/widget protocol in Rust↔TS; longest path. Kept possible later: the broker owns kernels and connection files, so a Rust client can attach without changing the sandbox. |
| **Marimo as primary engine (status quo)** | Diverges from the Jupyter widget protocol and the app-mode model the owner asked to replicate; reactivity is not part of the target surface; clean diffs are recovered by jupytext pairing. |
| **Marimo kept as an optional second engine** | Doubles sandbox-parity work (different server/kernel process model), adds ~100+ MB per session, keeps the `docutils` exception, and splits templates, apps and assistant semantics. |
| **One-way Marimo import** | Not needed (no Marimo notebooks exist in the product) and would require a Marimo install in an overlay; dropped with Marimo. |
| **Per-project Jupyter servers** | ~100 MB each; one server per role with Rust-side per-kernel policy resolution gives the same isolation. |
| **Python provisioner that spawns kernels itself** | Re-implements the sandbox in a second language and gives `jupyter_server` spawn power. |
| **JupyterLite (WASM)** | Cannot use the native/shared-memory workloads, DuckDB files or host services the SDK depends on. |
| **Proxying the kernel WebSocket through Tauri IPC** | Tauri custom protocols are request/response; would add latency to every IOPub message. The loopback iframe connection is acceptable under S1 (§8.3). |

## 5. Licence Summary

Full tables in SPEC-0009 §4.12. Python: all BSD/MIT/Apache/ISC/PSF except reviewed exceptions libzmq (MPL-2.0, in `pyzmq`), `certifi` (MPL-2.0), `fqdn` (MPL-2.0). npm (bundled): 434 MIT, 377 BSD-3, 72 ISC, 22 BSD-2, 16 Apache-2.0, `dompurify` (Apache-2.0 elected), Font Awesome Free (attribution), `elkjs` (EPL-2.0, reviewed exception). Excluded: `python-lsp-server` / `jupyterlab-lsp` (→ LGPL `docstring-to-markdown`), `jupyter-collaboration` (out of scope), `marimo` (dropped). No Rust dependency is added for the Jupyter protocol.

## 6. Security Summary

Loopback bind + per-start token + host check + XSRF + CSP; server cannot spawn; kernels spawned only by the Rust broker with the SPEC-0009 bootstrap, project network policy (default `Denied`), process creation denied by default, Job Object memory/CPU caps, `as_of` ceiling; iframe sandbox without popups/top-navigation; bridge with exact-origin and per-frame-nonce checks and explicit `targetOrigin`; token URLs never stored, logged or persisted; all assistant reads/writes/runs approval-gated by the host.

## 7. Follow-up edits outside the amended Specs (not made by this ADR)

- **SPEC-0015:** add `ui` to the lazy subpackage list of `squant/__init__.py` (§4.2 item 6); state that the notebook manager is constructed by SPEC-0016's `studio::register` (it needs SPEC-0016's `KernelPolicyResolver`) rather than by the desktop host (§4.9); reference SPEC-0009 §4.12 for the `jupyter` layer and the libzmq re-attribution (§4.12); its M2 "needs SPEC-0009" means SPEC-0009 **M1**.
- **SPEC-0017:** extend `sq.viz` with `bar`, `kde`, `radar`, `choropleth` and a `size`/`color` channel on `scatter` (and the native `Scatter` renderer) for SPEC-0016's samples; theme name `sentinel_obsidian` → UI 2.0 tokens; move `bqplot`/`ipydatagrid` into the `viz` layer and `ipywidgets` to SPEC-0009's `jupyter` layer.
- **SPEC-0020:** add a `--font-code` token (owner decision (c)) to `tokens.css` and `docs/design/ui-2.0/tokens.css`, and narrow `static-invariants.test.ts` rule 2 so that token (and only it) may name the approved monospace font.
- **SPEC-0035:** M3 "nine Marimo strategy templates" → `.ipynb` + paired `.py` templates.
- **SPEC-0001 / SPEC-0005 / SPEC-0011:** cosmetic "Marimo" mentions in out-of-scope lines and catalog keywords (optional).
- **Narrow npm chore PR:** add the approved monospace font package to `apps/desktop/package.json` (exact pin, OFL-1.1 licence check).
- **`docs/architecture/02` §7:** mark superseded by this ADR (human edit).

## 8. Proposed `AGENTS.md` Text (applied by the Tech Lead after owner approval)

### 8.1 `/AGENTS.md` §1 — replace the Quantitative Runtime line

Current:
> - **Quantitative Runtime (BQuant):** Persistent Python worker pool managed by `uv`, exchanging data via Apache Arrow IPC / shared memory; Marimo reactive notebooks + `.CMD` declarative widgets.

Proposed:
> - **Quantitative Runtime (SQuant):** Persistent Python worker pool managed by `uv`, exchanging data via Apache Arrow IPC / shared memory; JupyterLab notebooks served by a host-supervised loopback `jupyter_server`, with every `ipykernel` kernel spawned by the Rust kernel broker inside the worker sandbox; Voilà for notebook apps; `.CMD` declarative dot-apps as the primary app path (ADR-0002).

### 8.2 `/AGENTS.md` §2 — add a workspace-map line (and fix the crate name)

Add after the `tools/` line:
> - `python/` — Python distributions launched only by Rust supervisors, never imported by the host process: `python/squant/` (SQuant SDK, worker and notebook-kernel runtime, notebook-engine configuration and prebuilt lab extensions) and `python/sentinel_extract/` (document KPI extraction).

Replace the `crates/sentinel-bquant/` line (stale since the SPEC-0011 rename):
> - `crates/sentinel-squant/` — Rust-supervised `uv` Python worker pool, Jupyter server supervisor and kernel broker, Arrow IPC / shared-memory bridge, read-only storage access, and `as_of_date` enforcement.

### 8.3 `/AGENTS.md` §3 — append to **S1**

> Clarification (ADR-0002): a loopback connection from an origin-isolated, sandboxed iframe to Sentinel's own host-supervised, per-session-token-authenticated notebook server (`127.0.0.1`) is not an external provider connection. Such services may be reached only from those iframes; the main document's `connect-src` never includes them, and `apps/desktop` still imports no HTTP or WebSocket client.

### 8.4 `crates/sentinel-squant/AGENTS.md` — replace §5 (and the stale header)

Header line 1 and 3: `crates/sentinel-bquant` → `crates/sentinel-squant`; "Sentinel BQuant" → "Sentinel SQuant"; `import sentinel_bq as bq` / `bq.*` → `import squant as sq` / `sq.*`; `bquant_scratch` → `squant_scratch` (SPEC-0009 A1 rename).

Proposed §5:
> ## 5. Notebook Engine, Apps & `.CMD` Widgets
>
> - **Notebook engine (`QNT`):** JupyterLab served by one Rust-supervised `jupyter_server` per role on `127.0.0.1` with a per-start token, embedded by the desktop only in a sandboxed cross-origin iframe. Terminals, the extension manager, package installs, language servers and outbound news/update checks are disabled. Notebooks are `.ipynb` (nbformat ≥ 4.5) paired with jupytext `py:percent`; outputs are stripped on commit.
> - **Kernels:** spawned ONLY by the Rust `KernelBroker` through the same sandbox primitive as pool workers (`env_clear` allowlist, audit hooks, Job Object limits, `SQUANT_HOST_CHANNEL` nonce, project network policy — default denied, process creation denied unless the project opts in). The Python provisioner is an RPC proxy; the server process never creates processes. FORBIDDEN: kernelspecs or provisioners that spawn processes from Python; `jupyterlab-lsp` / `python-lsp-server`; Marimo.
> - **Apps:** declarative dot-commands (e.g. `.VOLARB`, `.SMFT_KPI`) emitting Arrow tables to native Sentinel panels with auto-generated control bars are the primary path; notebook apps render through Voilà on a separate loopback server rooted at the immutable app registry.
> - **Headless execution:** schedules and assistant runs execute `.ipynb` as worker jobs (`JobKind::Notebook`), never in an interactive kernel.

### 8.5 `apps/desktop/AGENTS.md` §2 — monospace exception (owner decision (c)) and notebook branding

Replace the Typography lead bullet:
> - **Typography:** fonts are self-hosted from `@fontsource-variable` packages (SIL OFL 1.1). There is no CDN and **no monospace font anywhere**.

with:
> - **Typography:** fonts are self-hosted from `@fontsource` / `@fontsource-variable` packages (SIL OFL 1.1). There is no CDN. **Monospace is allowed only for code:** one approved OFL monospace font (ADR-0002), exposed as the `--font-code` token, may be used for notebook cells, the SQQ editor and builder text, tracebacks and code output, and code blocks — nowhere else. All other UI, data, tickers and commands stay Inter.

Append to the "No third-party branding" bullet:
> The embedded notebook engine is presented as "SQuant Studio": its logo, product name, help links and about dialog are suppressed, and UI text calls it "Notebook"; upstream identifiers required by its APIs may appear only in `python/squant/**`.

### 8.6 `apps/desktop/AGENTS.md` §4 — Studio budget (owner decision (b); additional line)

Append to the "Hard CI Budgets" bullet:
> The 1,500 MB aggregate excludes SQuant Studio: one open Studio session (notebook server + one kernel + notebook frontend) has its own **600 MB** ceiling, measured separately; each additional kernel may add ≤ 150 MB (ADR-0002, SPEC-0009 §5).
