# ADR-0002: SQuant Notebook Engine — Embedded JupyterLab with Rust-Brokered Kernels (Marimo Dropped)

- **ADR ID:** `ADR-0002`
- **Status:** `ACCEPTED` (decision §2, human owner, 2026-12-08). **§8 (proposed governance text) is `PROPOSED`**: nothing in §8 is in force until the owner approves the wording and it is applied byte for byte in a separate governance PR. The Specs below bind implementers only within the merge gate of §9. *(r3; was "needs the owner's re-confirmation")* The fix-round change to §2 item 1 (one server per project / app version instead of one per role) is **confirmed by the owner (owner, 2026-12-09 (SQuant thread))**.
- **Convention:** follows `docs/adr/README.md` as introduced on `docs/wave5-real-data-unblock` (ADR-0001): status vocabulary, quoted proposed text, one decision per ADR. The README index row (`ADR-0002 · SQuant notebook engine · ACCEPTED (§8 PROPOSED)`) and the `docs/ledger.json` `decisions` entry are added by the Tech Lead once that README is on `main` (this PR may edit only this file).
- **Date:** 2026-12-08 (fix round 1: 2026-12-09)
- **Deciders:** human owner (decisions 1–4 and sign-offs (a)–(c)); Architect (design, this record); Tech Lead (governance items, application of §8)
- **Supersedes:** `docs/architecture/02-engineering-governance-and-ui.md` §7 (lines ~270–276, "Notebooks Reativos (Marimo em servidor local loopback)") and the "Marimo reactive notebooks" clause of `/AGENTS.md` §1 and `crates/sentinel-squant/AGENTS.md` §5
- **Amends:** `SPEC-0009` (A2), `SPEC-0016` (A1), `SPEC-0018` (A1). `SPEC-0015` A1 (separate Architect thread) already renames the language to SQQ and moves the desktop paths.
- **Inputs:** `docs/research/2026-12-08-jupyter-embedding-design.md` (design, measurements, licence audit), `docs/research/2026-12-08-bquant-feature-inventory.md` (feature surface)
- **Numbering note:** `ADR-0001` (`ADR-0001-sentinel-host-crate.md`) is being added on another branch; this record is `ADR-0002`.
- **Fix round 1 (2026-12-09, PR #66 review; changes marked *(r1)*):** §2 item 1 and §4 (per-project / per-app servers, I1), §2 item 1 (server env, I2), §3 (advisory mitigation corrected, I7; RAM per extra project), §2(c)/§8.5 (exact font package), §6, §7 (SPEC-0015 items applied in PR #66; SPEC-0017 item retargeted, I10; SPEC-0020 item covers `NO_MONOSPACE_OK`), §8.2 (composable with ADR-0001 §3.1), §8.3 (S1 wording: per-start token scoped to one project; exact session origin), §8.4 (headless rule, I13), new §9 (merge gate).
- **Fix round 2 (2026-12-09, PR #66 re-check; changes marked *(r2)*; item numbers as in SPEC-0009's fix-round-2 entry):** §3 and §6 state what each control stops and the same-user native-code residual instead of "fails closed"/"cannot" (R2-01–R2-04); the advisory gate blocks merges through the required `ci-ok` check, with `osv-scanner` for npm instead of `npm audit` (R2-05, R2-08); §7 routes D-CSP-1 to SPEC-0020 as a cross-spec request (R2-06, R2-07); §8.3 no longer claims the CSP confines a frame to its own origin (R2-10); §8.4 no longer says sandboxed code "cannot" change policy (consistency with SPEC-0009 §4.9.8); `perspective-python` is not pre-installed (R2-12/R2-14/R2-16; this ADR never named it); nits N16 (§8.1 "Current" text after SPEC-0011's rename) and N17 (§9 rows for the D-CSP-1 follow-up and SPEC-0009 M2's new dependency). §2 is unchanged in substance.
- **Fix round 3 (2026-12-09, PR #66 second re-check, final round; changes marked *(r3)*; item ids MF-1 … MF-8 as in SPEC-0009's fix-round-3 entry):** §2 item 1 and §6 — Rust creates and holds each server's listening socket and passes it to the server, so ownership needs no `/proc/<pid>/fd` lookup and the port stays held after the server exits (MF-1); secrets reach a sandboxed process only after it is non-dumpable and verified, on a channel `/proc` cannot reopen (MF-2); restrictive process DACL, `_winapi`/link/`chdir`/fd-relative rules and hook integrity (MF-3); host `uv` isolation (MF-4); ceilings never in the future (MF-5); the bundle-import card shows every security field (MF-6); bounded compile inputs (MF-7); §3 residuals updated. **Owner decisions (owner, 2026-12-09 (SQuant thread), binding; "Approve all five as you recommended"):** (1) one server per open project / app version — approved (§2 item 1 confirmed); (2) advisory SLA 7/30 days — approved; (3) `perspective-python` — dropped from the notebook layers; (4) stronger kernel isolation (restricted token / AppContainer, Landlock) — deferred until after SPEC-0009 M2, the native-code residual accepted for M2, follow-up FU-ISO-1; (5) D-CSP-1 — approved (applied by the SPEC-0020 A5 follow-up). GitHub Actions is disabled by the owner (billing): CI does not gate merges for now (§3).

---

## 1. Context

- `/AGENTS.md` §1 freezes the quantitative runtime as "Persistent Python worker pool managed by `uv` … Marimo reactive notebooks + `.CMD` declarative widgets". Changing it requires a human-approved ADR.
- The owner wants SQuant to reproduce the surface of a professional, JupyterLab-based quant platform (IDE, notebook toolbar query editor, widgets, app mode, gallery, help center, AI assistant). The Python widget ecosystem the samples need (ipywidgets, bqplot, ipydatagrid, Plotly widgets, anywidget) targets the Jupyter widget protocol, and the app-mode model (code-hidden notebook apps) is Voilà's.
- SPEC-0009 already defines the worker sandbox every user-code process must run in: `env_clear` allowlist, PEP 578 egress hook, Job Objects, read-only data, scratch, `SQUANT_HOST_CHANNEL` with a 256-bit nonce, no secrets in workers.
- Constraints: Rule S1 (the desktop never talks to external providers and imports no HTTP clients), Rule S6 (GPL/AGPL/LGPL blocked; MPL-style weak copyleft needs a reviewed exception), `apps/desktop/AGENTS.md` §2 (UI 2.0, no third-party branding, no monospace font), §4 (1,500 MB terminal RAM budget, projected ≈ 1,097 MB).
- Measured on the dev machine (Windows 11, CPython 3.12.10, 2026-12-08): lean `jupyter_server` + JupyterLab ≈ 92 MB, 2.1 s cold start; `ipykernel` 59.5 MB idle, 107 MB with pandas/widgets/plotly/bqplot/ipydatagrid and a 100k×6 frame; frontend in a WebView2 cross-site iframe estimated 150–300 MB (unverified).

## 2. Decision

1. **Jupyter is embedded** as SQuant's notebook engine (owner: "Jupyter will be embedded"). **Full JupyterLab 4.x** is served by Rust-supervised loopback `jupyter_server`s — *(r1, was "one per role")* **one per open project** (Studio: Lab + Voilà preview, rooted at that project) and **one per open app version** (Apps: the Voilà server extension on a hardened `ServerApp`, rooted at that immutable registry snapshot), so each project and app has its own origin, token and broker pipe — always run from a first-party, overlay-free **server env** with pinned server- and lab-extension allowlists *(r1)*, bound to `127.0.0.1` on a socket *(r3; was "the server binds itself")* that the Rust host creates, binds exclusively and holds, and passes to the server, which reports readiness over an authenticated pipe *(r1)*, token-authenticated (256-bit, per start), hardened (terminals off, no extension manager, no package installs, no news/update checks, XSRF on, CSP `frame-ancestors` limited to Sentinel's origins, `default-src`/`connect-src 'self'` so nothing loads from a CDN), shown by `QNT` in a **sandboxed cross-origin iframe** (`allow-scripts allow-same-origin allow-forms allow-downloads`), themed to UI 2.0 by **four small prebuilt first-party lab extensions** (theme, bridge, SQQ toolbar, app/present).
2. **Rust starts every kernel.** A thin Python `KernelProvisioner` (`squant-broker`) forwards spawn/poll/signal/kill over a *(r1)* mutually authenticated (HMAC challenge–response), current-user-only named pipe, one per server, to a Rust **`KernelBroker`**, which ignores the requested command, rebuilds argv itself, refuses a working directory outside that server's project *(r1)*, resolves the project policy from host-held records *(r1)*, and spawns `ipykernel` through the **same** sandbox primitive as SPEC-0009 workers. The server process itself cannot create processes (audit hook + Job Object `ACTIVE_PROCESS = 1`; *(r2, precise)* the Job Object exists on Windows only, so on Linux and macOS the audit hook is the only barrier, SPEC-0009 §4.9.8).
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
- **(c) Code font.** **One self-hosted OFL monospace font** — *(r1: named exactly)* **`@fontsource/jetbrains-mono`** (JetBrains Mono, OFL-1.1; exact version pinned by the npm chore PR and SPEC-0009 §4.9.7) — limited to notebook cells, the SQQ editor/builder text, tracebacks/code output and code blocks; all other UI stays Inter. The desktop font package is added by a **narrow npm chore PR** (exact pin, licence check); the notebook theme bundles it through SPEC-0009's pre-declared `python/squant/js` dependencies.

### Governance items agreed with the Tech Lead

- **`Cargo.lock`** is committed in the same PR as the dependency change, limited to the packages that change introduces, with the lock diff in the PR body (also for `python/squant/uv.lock` and `python/squant/js/package-lock.json`). SPEC-0009's hygiene note and Protected list are corrected accordingly.
- **Desktop paths:** SQuant widgets live under `apps/desktop/src/widgets/squant/**` (discovered by the existing `../widgets/*/index.ts` glob), the typed client under `apps/desktop/src/ipc/squant/**` (SPEC-0015). The planned `apps/desktop/src/squant/**` layout would trip `static-invariants.test.ts` and is not discovered by `registry/bootstrap.ts`.
- **Mock-first milestones** so work starts now: SPEC-0009 M1 (runtime core) / M2 (Jupyter); SPEC-0016 M1 (Studio UI on a seeded demo client) / M2 (Rust studio) / M3 (live engine); SPEC-0018 M1 (rail + orchestrator on `MockLlmPort`) / M2 (gateway IPC).

## 3. Consequences

**Positive**
- Fidelity with the reference platform: Lab IDE, debugger, widgets, app mode, toolbar extensions — weeks of integration instead of months of rebuilding.
- One sandbox implementation (Rust) for jobs and kernels; the server holds no process-creation power (*(r2)* enforced by the Job Object on Windows, by the audit hook only on Linux/macOS).
- User HTML/JS (outputs, widget front ends) stays in the `127.0.0.1` origin, isolated from Tauri IPC; the main document's `connect-src` is unchanged.
- Removes Marimo's dependency tail and the `docutils` exception; one kernel model, one file format, one app model.

**Negative / costs**
- RAM: a Studio session costs up to 600 MB on top of the terminal budget (accepted by the owner as a separate budget). *(r1)* Because each open project has its own server, a second project open at the same time is a second session (≈ +130 MB server, plus its kernel and frame); at most `max_studio_servers` = 2 by default.
- Upstream surface: ~930 bundled npm packages with a regular advisory cadence; our extensions track JupyterLab's extension API; branding suppression depends on plugin IDs. Mitigation: exact pins, licence gate at provisioning, *(r1, corrected; r2)* an **advisory gate in CI** — `osv-scanner` v2.7.1 over `uv.lock`, the extension workspace's `package-lock.json` and the bundled npm SBOM, with one waiver file (exact version, `approved_on`, ≤ 90-day expiry) applied by one gate script, and a weekly scheduled run (SPEC-0009 §4.5.1). Its PR-time jobs are listed in `ci-ok.needs`, so they block merges through `main`'s single required check `ci-ok`; the weekly run is outside `ci-ok`. *(r3)* That applies when CI is enabled: while GitHub Actions is disabled by owner decision (2026-12-09), the gates are run locally by the implementer with literal output in the PR and re-run by the Tech Lead before merge, and the jobs stay specified for `.github/workflows/ci.yml` and the weekly workflow file for when Actions is re-enabled. *(r3; was "PROPOSED, pending the owner")* The out-of-band bump SLA (7 days critical or exposed surface, 30 days otherwise) is approved by the owner (2026-12-09). The offline provisioning gate guarantees users install exactly that CI-audited lock. Plus a quarterly bump job.
- New residual risks (documented in SPEC-0009 §4.9.8): Windows message-mode interrupt unsupported (signal mode via an inheritable event instead); kernel ZMQ ports on loopback guarded only by the 256-bit connection key in a user-only file; native code (incl. libzmq) bypasses PEP 578 hooks — mitigated by never placing secrets in kernels/server and, on Windows, by Job Object process limits. *(r2)* **Same-user native code** (a C extension or `ctypes` call in any cell, or any program the user runs) is not contained by the sandbox. It can read and write every project's files and the host policy records, and on Windows it can read a server's token from the memory of the Sentinel host or WebView2 processes (*(r3)* no longer from the server's: sandboxed processes get a restrictive process DACL) and use that server's API. The bounds — no credentials in any sandboxed process, peer-PID-bound pipes, `PR_SET_DUMPABLE 0` on Linux set before any secret, the restrictive process DACL on Windows — are in SPEC-0009 §4.9.8. *(r3; was "the open owner question")* The owner accepted this residual for SPEC-0009 M2 and deferred stronger isolation (restricted token/AppContainer on Windows, Landlock on Linux) to follow-up FU-ISO-1 after M2. *(r3)* Further residuals recorded there: a project that opts into process creation runs unguarded children; on Linux/macOS a `setsid` descendant can escape the sweep; the `as_of` ceiling is a guarantee for `sq.*` APIs, not for raw file reads. *(r2)* The static `frame-src http://127.0.0.1:*` lets frame script navigate a notebook frame to any loopback port; a foreign page can be visible for at most 1.5 s (SPEC-0016 frame guard).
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
| ~~**Per-project Jupyter servers**~~ *(r1: no longer rejected — adopted in §2 item 1)* | The original reason ("one server per role with Rust-side per-kernel policy gives the same isolation") was wrong: with one origin and one token for all projects, frame script or a kernel of one project could list/write another project's files and start a kernel under that project's policy, and same-origin sibling frames can script each other. A per-session authorizer inside one server cannot fix the shared origin. Cost accepted: ≈ 100–130 MB per additional open project. |
| **Python provisioner that spawns kernels itself** | Re-implements the sandbox in a second language and gives `jupyter_server` spawn power. |
| **JupyterLite (WASM)** | Cannot use the native/shared-memory workloads, DuckDB files or host services the SDK depends on. |
| **Proxying the kernel WebSocket through Tauri IPC** | Tauri custom protocols are request/response; would add latency to every IOPub message. The loopback iframe connection is acceptable under S1 (§8.3). |

## 5. Licence Summary

Full tables in SPEC-0009 §4.12. Python: all BSD/MIT/Apache/ISC/PSF except reviewed exceptions libzmq (MPL-2.0, in `pyzmq`), `certifi` (MPL-2.0), `fqdn` (MPL-2.0). npm (bundled): 434 MIT, 377 BSD-3, 72 ISC, 22 BSD-2, 16 Apache-2.0, `dompurify` (Apache-2.0 elected), Font Awesome Free (attribution), `elkjs` (EPL-2.0, reviewed exception). Excluded: `python-lsp-server` / `jupyterlab-lsp` (→ LGPL `docstring-to-markdown`), `jupyter-collaboration` (out of scope), `marimo` (dropped). No Rust dependency is added for the Jupyter protocol.

## 6. Security Summary

Loopback bind + per-start token + host check + XSRF + CSP; *(r1)* one server/origin/token per project or app version; overlay-free server env with extension allowlists; *(r3; replaces the r2 text)* the Rust host creates, exclusively binds and holds each server's listening socket, so there is no squat before readiness, no other socket can receive `127.0.0.1:<port>` traffic while the server lives (checked again every 2 s from the TCP tables, without `/proc/<pid>/fd`), and the port stays held for 5 s after the server exits, by which time its frames are blanked (≤ 1 s); mutually authenticated, peer-PID-bound pipes; no secret in any environment; security policy (*(r2)* including schedules) only from host-held records, manifests write-protected against sandboxed pure-Python code and the server API (*(r2)* not against same-user native code, SPEC-0009 §4.9.8), drift blocks kernels until the user approves a diff; no clipboard read in the frame; debugger off; server cannot spawn; kernels spawned only by the Rust broker with the SPEC-0009 bootstrap, project network policy (default `Denied`), process creation denied by default, Job Object memory/CPU caps, `as_of` ceiling; iframe sandbox without popups/top-navigation; bridge with exact-origin and per-frame-nonce checks and explicit `targetOrigin`; token URLs never stored, logged or persisted; all assistant reads/writes/runs approval-gated by the host.

## 7. Follow-up edits outside the amended Specs (not made by this ADR)

- **SPEC-0015:** *(r1: applied in PR #66 as SPEC-0015 "Fix round 1")* `ui` added to the lazy subpackage list (§4.2 item 6); the desktop host constructs only `WorkerPool` and the router, and SPEC-0016's `studio::register` is the only constructor of the notebook manager (§4.9); `bqplot`/`bqscales`/`ipydatagrid` (+ `py2vega`, `gast`, `traittypes`) declared in the `viz` layer with licence rows (§4.12) and the `nbformat` row superseded by SPEC-0009's `core`; the Studio CSP delta D-CSP-1 (§4.9) — *(r2)* now a cross-spec amendment request to SPEC-0020, *(r3)* approved by the owner on 2026-12-09 and awaiting application by the SPEC-0020 A5 follow-up PR. Still open: its M2 "needs SPEC-0009" means SPEC-0009 **M1** (wording only).
- **SPEC-0017:** extend `sq.viz` with `bar`, `kde`, `radar`, `choropleth` and a `size`/`color` channel on `scatter` (and the native `Scatter` renderer) for SPEC-0016's samples; theme name `sentinel_obsidian` → UI 2.0 tokens; *(r1)* consume `bqplot`/`ipydatagrid` from the `viz` layer that SPEC-0015 now declares (SPEC-0017 does not edit `pyproject.toml`); `ipywidgets` comes from SPEC-0009's `jupyter` layer.
- *(r2; r3: the owner approved D-CSP-1 on 2026-12-09)* **SPEC-0020 (D-CSP-1):** the Architect adds an amendment ("A5 — Studio `frame-src`") to SPEC-0020 §2, §4.2, §6 `WINDOW_CHROME_CONFIG_OK` and §7, and a narrow follow-up PR `fix/spec-0020-a5-studio-frame-src` changes `apps/desktop/src-tauri/tauri.conf.json` (`csp`, `devCsp`) and the CSP constant of `apps/desktop/src/__tests__/window-chrome-config.test.ts` (from PR #73). *(r3)* The directive is added on top of the A4.1 string now on `main` (with its two `style-src` hashes); `devCsp` gains the same directive and stays hash-free, per A4.1's note. SPEC-0016 M3 merges only after it (SPEC-0015 §4.9).
- **SPEC-0020:** add a `--font-code` token (owner decision (c)) to `tokens.css` and `docs/design/ui-2.0/tokens.css`; *(r1)* narrow **both** the `static-invariants.test.ts` rule 2 and its §4.1 rule-2 text **and** the §6 `NO_MONOSPACE_OK` check (which today rejects `monospace|JetBrains|--font-mono|\bmono\b` anywhere under `apps/desktop/src` and `@font-face`/`JetBrains` in `tokens.css`) so that exactly two places may name the approved font: the single `--font-code` declaration in `tokens.css`, and `apps/desktop/src/styles/fonts.ts`, the only file that registers the `@fontsource/jetbrains-mono` files through `FontFace`. Every other file stays covered by the unchanged rule.
- **SPEC-0035:** M3 "nine Marimo strategy templates" → `.ipynb` + paired `.py` templates.
- **SPEC-0001 / SPEC-0005 / SPEC-0011:** cosmetic "Marimo" mentions in out-of-scope lines and catalog keywords (optional).
- **Narrow npm chore PR:** add the approved monospace font package to `apps/desktop/package.json` (exact pin, OFL-1.1 licence check).
- **`docs/architecture/02` §7:** mark superseded by this ADR (human edit).

## 8. Proposed `AGENTS.md` Text (applied by the Tech Lead after owner approval)

### 8.1 `/AGENTS.md` §1 — replace the Quantitative Runtime line

*(r2, N16)* If SPEC-0011's §1 wording edit lands first and has already renamed "BQuant" to "SQuant" in this line, the line is matched in that renamed form. The Proposed text replaces the whole line either way.

Current:
> - **Quantitative Runtime (BQuant):** Persistent Python worker pool managed by `uv`, exchanging data via Apache Arrow IPC / shared memory; Marimo reactive notebooks + `.CMD` declarative widgets.

Proposed:
> - **Quantitative Runtime (SQuant):** Persistent Python worker pool managed by `uv`, exchanging data via Apache Arrow IPC / shared memory; JupyterLab notebooks served by a host-supervised loopback `jupyter_server`, with every `ipykernel` kernel spawned by the Rust kernel broker inside the worker sandbox; Voilà for notebook apps; `.CMD` declarative dot-apps as the primary app path (ADR-0002).

### 8.2 `/AGENTS.md` §2 — add a workspace-map line (and fix the crate name)

*(r1, composable with ADR-0001 §3.1.)* ADR-0001 inserts its `crates/sentinel-host/` bullet "after the `crates/sentinel-bquant/` bullet", and the pending SPEC-0011 map update renames that bullet. The two edits below are written so they apply in any order with ADR-0001 and SPEC-0011: edit (2) rewrites the **text** of the SQuant crate bullet **in place** (same position), so "after the SQuant crate bullet" names the same slot whether it still reads `sentinel-bquant` or already reads `sentinel-squant`; ADR-0001's bullet stays directly below it. If SPEC-0011's update is applied in the same governance edit, its `crates/sentinel-squant/` wording is replaced by edit (2)'s, and its new `sentinel-llm`, `sentinel-extract`, `sentinel-mcp` bullets go after ADR-0001's bullet, before `apps/desktop/`. Edit (1) is anchored on the `tools/` bullet, which neither other change touches.

(1) Add after the `tools/` line:
> - `python/` — Python distributions launched only by Rust supervisors, never imported by the host process: `python/squant/` (SQuant SDK, worker and notebook-kernel runtime, notebook-engine configuration and prebuilt lab extensions) and `python/sentinel_extract/` (document KPI extraction).

(2) Replace the text of the SQuant crate bullet (today `crates/sentinel-bquant/ — …`, stale since the SPEC-0011 rename), keeping its position:
> - `crates/sentinel-squant/` — Rust-supervised `uv` Python worker pool, Jupyter server supervisor and kernel broker, Arrow IPC / shared-memory bridge, read-only storage access, and `as_of_date` enforcement.

### 8.3 `/AGENTS.md` §3 — append to **S1**

> Clarification (ADR-0002): a loopback connection from an origin-isolated, sandboxed iframe to Sentinel's own host-supervised notebook server (`127.0.0.1`), authenticated by a per-start token scoped to one project or app version, is not an external provider connection. *(r2; was "Each such iframe may load only the exact origin of its own session's server", which the static CSP does not enforce)* The desktop CSP lets such an iframe load any `127.0.0.1` port. Each iframe is held to its own session's server by the host's frame guard (exact-origin bridge, heartbeat, reload check), which hides or removes a frame that leaves that origin. The main document's `connect-src` never includes these servers, and `apps/desktop` still imports no HTTP or WebSocket client.

### 8.4 `crates/sentinel-squant/AGENTS.md` — replace §5 (and the stale header)

Header line 1 and 3: `crates/sentinel-bquant` → `crates/sentinel-squant`; "Sentinel BQuant" → "Sentinel SQuant"; `import sentinel_bq as bq` / `bq.*` → `import squant as sq` / `sq.*`; `bquant_scratch` → `squant_scratch` (SPEC-0009 A1 rename).

Proposed §5:
> ## 5. Notebook Engine, Apps & `.CMD` Widgets
>
> - **Notebook engine (`QNT`):** JupyterLab served by one Rust-supervised `jupyter_server` per open project (and one per open notebook-app version) on `127.0.0.1` with a per-start token, run only from the first-party server environment with allowlisted extensions, embedded by the desktop only in a sandboxed cross-origin iframe. Kernel network, subprocess, `as_of` and host-service policy (and every schedule) is held by the Rust host. *(r2; was "sandboxed code cannot change it")* Pure-Python sandboxed code and the notebook server's HTTP API cannot change it. Native code running as the same OS user — *(r3)* including native library file I/O reached from Python, such as DuckDB `COPY … TO` — is not contained (residual, SPEC-0009 §4.9.8). Terminals, the extension manager, package installs, language servers and outbound news/update checks are disabled. Notebooks are `.ipynb` (nbformat ≥ 4.5) paired with jupytext `py:percent`; outputs are stripped on commit.
> - **Kernels:** spawned ONLY by the Rust `KernelBroker` through the same sandbox primitive as pool workers (`env_clear` allowlist, audit hooks, Job Object limits, `SQUANT_HOST_CHANNEL` nonce, project network policy — default denied, process creation denied unless the project opts in). The Python provisioner is an RPC proxy; the server process never creates processes. FORBIDDEN: kernelspecs or provisioners that spawn processes from Python; `jupyterlab-lsp` / `python-lsp-server`; Marimo.
> - **Apps:** declarative dot-commands (e.g. `.VOLARB`, `.SMFT_KPI`) emitting Arrow tables to native Sentinel panels with auto-generated control bars are the primary path; notebook apps render through Voilà on a separate loopback server rooted at the immutable app registry.
> - **Headless execution:** schedules and publish dry runs execute `.ipynb` only as worker jobs (`JobKind::Notebook`), never in an interactive kernel. Runs requested by a Studio extension or the AI assistant execute in the live kernel when the notebook is open in Studio, and otherwise as a worker job; every such run requires the host's explicit run approval.

### 8.5 `apps/desktop/AGENTS.md` §2 — monospace exception (owner decision (c)) and notebook branding

Replace the Typography lead bullet:
> - **Typography:** fonts are self-hosted from `@fontsource-variable` packages (SIL OFL 1.1). There is no CDN and **no monospace font anywhere**.

with:
> - **Typography:** fonts are self-hosted from `@fontsource` / `@fontsource-variable` packages (SIL OFL 1.1). There is no CDN. **Monospace is allowed only for code:** one approved OFL monospace font, `@fontsource/jetbrains-mono` (ADR-0002), exposed as the `--font-code` token, may be used for notebook cells, the SQQ editor and builder text, tracebacks and code output, and code blocks — nowhere else. All other UI, data, tickers and commands stay Inter.

Append to the "No third-party branding" bullet:
> The embedded notebook engine is presented as "SQuant Studio": its logo, product name, help links and about dialog are suppressed, and UI text calls it "Notebook"; upstream identifiers required by its APIs may appear only in `python/squant/**`.

### 8.6 `apps/desktop/AGENTS.md` §4 — Studio budget (owner decision (b); additional line)

Append to the "Hard CI Budgets" bullet:
> The 1,500 MB aggregate excludes SQuant Studio: one open Studio session (notebook server + one kernel + notebook frontend) has its own **600 MB** ceiling, measured separately; each additional kernel may add ≤ 150 MB (ADR-0002, SPEC-0009 §5).

## 9. Merge Gate *(r1)*

Three current governance rules contradict this decision until the §8 text is applied:

- **R1** — `/AGENTS.md` §1: the quantitative runtime is "Marimo reactive notebooks + `.CMD` declarative widgets".
- **R2** — `crates/sentinel-squant/AGENTS.md` §5: Marimo is the primary notebook engine and a Jupyter kernel is only an optional legacy path for importing `.ipynb`.
- **R3** — `apps/desktop/AGENTS.md` §2: "no monospace font anywhere".

**Gate.** No PR whose code relies on R1, R2 or R3 being changed merges to `main` before the governance PR that applies §8 (owner-approved wording) has merged. Work on such milestones may proceed on branches; only the merge waits. Affected and unaffected milestones:

| Milestone | Gated? | Why |
|---|---|---|
| SPEC-0009 **M1** (runtime core) | **No** | Builds the `uv` worker pool, shm bridge, host services, egress/protected-path hooks, scratch, dot-widget runner and headless `JobKind::Notebook`. R1's "persistent Python worker pool managed by `uv`" is unchanged; a headless `.ipynb` job in a pool worker runs no notebook server, kernel or UI and is consistent with R2's admission of `.ipynb`. No font. |
| SPEC-0009 **M2** (Jupyter server, broker, lab-extension pipeline, code font in the pipeline's dependencies) | **Yes** | Ships JupyterLab as the engine (R1, R2) and pre-declares the monospace font package (R3). *(r2)* It also depends on SPEC-0015 M2 (the `viz` layer), which is not gated. |
| SPEC-0015 **M1** (pure-Rust SQQ compiler, catalog, registry) | **No** | No notebook engine, no UI, no font. |
| SPEC-0015 **M2** (Python SDK, worker execution) | **No** | Runs in pool workers only. |
| SPEC-0015 **M3** (host wiring) | **No** | The host composition, typed client and `uv` sidecar do not depend on R1–R3. *(r2)* It no longer carries D-CSP-1, which moved to the SPEC-0020 follow-up row below. |
| SPEC-0016 **M1** (Studio UI on the demo client) | **No** | No notebook engine (the centre pane is a read-only demo preview), no Jupyter code; code text uses `var(--font-code, var(--font-ui))`, which resolves to Inter while no `--font-code` token exists, and its hygiene test bans monospace font names. |
| SPEC-0016 **M2** (Rust studio core) | **No** | Projects, VCS, publishing of `dot` apps, schedules, bundles and headless `.ipynb` jobs use no notebook server or kernel; `.ipynb` handling is format-level (R2 already admits `.ipynb`). |
| SPEC-0016 **M3** (embedded JupyterLab, lab extensions with the code font, Voilà apps) | **Yes** | R1, R2, R3. |
| SPEC-0018 **M1-UI / M1-core** | **No** | Assistant rail and orchestrator on mocks; code blocks use the `--font-code` fallback. |
| SPEC-0018 **M2** | Indirectly | Its live-notebook criteria need SPEC-0016 M3, which is gated. |
| SPEC-0020 `--font-code` token errata and the narrow npm font chore | **Yes** | R3. |
| *(r2)* SPEC-0020 follow-up `fix/spec-0020-a5-studio-frame-src` (D-CSP-1) | **Yes** | It exists only for the embedded notebook frame (R1, R2) and relies on the §8.3 S1 clarification. *(r3)* The owner approved D-CSP-1 on 2026-12-09 and SPEC-0020 M2 (PR #73) is on `main`, so only this gate remains. |

The Tech Lead checks the gate at merge time; a gated PR's body states "ADR-0002 §9 gate: governance PR #<n> merged".
