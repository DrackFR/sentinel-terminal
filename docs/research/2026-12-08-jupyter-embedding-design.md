# Embedding Jupyter in SQuant: design for the Architect

**Date:** 2026-12-08. **Audience:** Architect (amending SPEC-0009/0015/0016/0018) and the human owner.
**Input decision (human owner):** Jupyter will be embedded and replace Marimo as the SQuant notebook engine.
**Status:** research and design only. No code, spec or governance file was changed.
**Superseded where it differs (note added 2026-12-09):** SPEC-0009 A2, SPEC-0015 A1, SPEC-0016 A1, SPEC-0018 A1 and ADR-0002 are authoritative; the query language is named **SQQ** (`%%sqq`), not SSQL, and paths, budgets and server topology are those of the Specs.

**How the evidence was gathered.**
- On this machine (Windows 11, CPython 3.12.10), a scratch venv was created on 2026-12-08 at `%LOCALAPPDATA%\Temp\sq-jupyter-research\venv`. It holds the full candidate set: `jupyterlab jupyter_server jupyter_client ipykernel ipywidgets bqplot ipydatagrid plotly anywidget voila jupytext nbconvert jupyter-collaboration jupyterlab-lsp python-lsp-server debugpy`, installed with pip.
- Versions, licence metadata, bundled native libraries and the bundled npm licences (`third-party-licenses.json`) were read from that resolved install.
- RAM was measured on a live server and kernel there.
- Claims marked **[measured]** or **[source]** come from that install. **[web]** cites a URL. **[unverified]** is an inference that needs a spike.

---

## 0. Decision (TL;DR)

1. **Embed full JupyterLab 4.6.x (option a), structured as option (d).**
   - **What runs:** one Rust-supervised `jupyter_server` on `127.0.0.1`, shown in a sandboxed cross-origin `<iframe>` inside `QNT`.
   - **Look and integration:** themed to UI 2.0 and extended by four prebuilt Sentinel lab extensions (theme, bridge, SQuant Query editor, publish/app).
   - **Kernels are not spawned by `jupyter_server`.** A Python `KernelProvisioner` (`squant-broker`) forwards spawn, poll, signal and kill to a **Rust `KernelBroker`**. The broker launches `ipykernel` with the exact SPEC-0009 worker bootstrap: `env_clear` allowlist, audit hooks, Job Object, `SQUANT_HOST_CHANNEL` nonce.
   - **Migration path:** the server, frontend and lab extensions are replaceable. The kernel layer and the versioned `sentinel.bridge.v1` postMessage protocol are ours. A later native client (option b or c) can reuse both unchanged.
2. **Kernel sandbox: Rust spawns kernels.** The Python provisioner is a thin RPC proxy, so `jupyter_server` never holds process-creation power. That lets the server's own audit hook forbid `subprocess` entirely.
3. **App mode: Voilà 0.5.13 (BSD-3) for notebook apps.** It runs as a server extension for "Preview app" in Studio, plus a separate on-demand Voilà app server rooted at the immutable app registry for published apps. Native `.NAME` dot-apps (SPEC-0016 §4.4 `dot`) stay the first-class, zero-user-JS path.
4. **Marimo is dropped entirely.** No secondary engine. That removes Marimo's own surface and dependency tail (including the `docutils` exception) and a second kernel model. `.py` Marimo notebooks can still be imported once, through an offline conversion job (§7).
5. **File format: `.ipynb` (nbformat 4.5, with cell ids) is canonical.**
   - Every project ships `jupytext.toml` pairing `ipynb,py:percent`, so diffs and AI review use clean `.py`.
   - Outputs are stripped on commit.
   - The AI assistant edits at **cell level** through the bridge, not through whole-file rewrites.
6. **Licences.**
   - **One hard blocker:** `docstring-to-markdown` is LGPL-2.1+ and comes in through `python-lsp-server`. Do **not** ship `jupyterlab-lsp` or `python-lsp-server`.
   - **New reviewed exceptions needed:** `certifi` (MPL-2.0), `fqdn` (MPL-2.0), and `elkjs` (EPL-2.0, compiled into JupyterLab's core static bundle).
   - **Carried over:** the existing libzmq MPL-2.0 exception (bundled inside `pyzmq`'s `_zmq.pyd`).
   - **Elections and attributions:** elect Apache-2.0 for `dompurify` (MPL-2.0 OR Apache-2.0). Keep the attribution notice for Font Awesome Free (CC-BY-4.0, OFL-1.1, MIT).

---

## 1. Constraints recap (from the repo)

| Constraint | Source |
|---|---|
| Frozen stack names **Marimo**, so switching engines needs a human-approved ADR and an `AGENTS.md` §1 edit (human-only) | `/AGENTS.md` §1 |
| S1: the desktop never talks to external providers and imports no HTTP clients | `/AGENTS.md` §3, `apps/desktop/AGENTS.md` §1 |
| S6: GPL, AGPL and LGPL are blocked. MPL-2.0 needs a reviewed exception. | `/AGENTS.md` §3, SPEC-0015 §4.12 |
| Worker bootstrap: `env_clear` allowlist; PEP 578 egress hook in `sitecustomize`; read-only DuckDB/Parquet; scratch; `SQUANT_HOST_CHANNEL` named pipe with a 256-bit nonce; Job Objects | SPEC-0009 §4.1, §4.7–§4.10 |
| Notebook session < 350 MB RSS; at most 4 sessions; whole app < 1,500 MB (projected ~1,097 MB) | SPEC-0016 §5, `apps/desktop/AGENTS.md` §4 |
| Current CSP: `connect-src ipc: http://ipc.localhost; frame-ancestors 'none'`, with no `frame-src` yet (SPEC-0015 adds `frame-src http://127.0.0.1:*`) | `apps/desktop/src-tauri/tauri.conf.json` |
| No third-party brand names or logos in the UI | `apps/desktop/AGENTS.md` §2 ("No third-party branding") |
| No user HTML/JS in the main WebView; notebook surfaces only in origin-isolated sandboxed iframes | SPEC-0016 §1, §4.9 |

---

## 2. Option matrix

Rating scale: ●●● best … ○ worst.

| Criterion | (a) Full JupyterLab in iframe | (b) Own vanilla-TS UI + `@jupyterlab/services` | (c) Rust ZMQ kernel client, native cells | (d) (a) now + seams for (b)/(c) |
|---|---|---|---|---|
| **BQuant UX fidelity** (Lab IDE, file browser, toolbar button, app mode, debugger, widgets) | ●●● Identical paradigm, since BQuant is JupyterLab-based | ●○ Every Lab feature must be rebuilt (file browser, debugger, inspector, completer, outline, find/replace) | ○ Same as (b), plus the protocol layer | ●●● |
| **ipywidgets / bqplot / Plotly / ipydatagrid** | ●●● Prebuilt labextensions work as installed (`@jupyter-widgets/jupyterlab-manager`, `bqplot`, `ipydatagrid`, `jupyterlab-plotly`, `anywidget` were all present in the resolved install **[source]**) | ●○ Needs a live `WidgetManager` over `@jupyterlab/services`, a self-hosted AMD/ES module loader instead of the CDN fallback, and per-library CSS from the `--jp-*` variables | ○ Must also implement the comm protocol in Rust↔TS | ●●● |
| **Effort to F0** | ●●● Config + 4 small lab extensions + broker: weeks | ●○ Months; high long-term upkeep that tracks JupyterLab internals | ○ Longest | ●●● (seams cost ~1 extra week) |
| **RAM** (server + kernel, [measured], Win11) | ●● Server 92–101 MB + kernel 60 MB idle / 107 MB with pandas, ipywidgets, plotly, bqplot, ipydatagrid and a 100k×6 frame. Frontend iframe **[unverified]**, est. 150–300 MB. | ●● Same server/kernel; frontend somewhat lighter | ●●● No server (−~100 MB); kernel identical | ●● as (a) |
| **Security / isolation** | ●● Cross-origin iframe; all outputs and widget JS stay in the `127.0.0.1` origin, away from Tauri IPC | ○ **Outputs (HTML/JS, widget JS) would run in Sentinel's privileged origin**, which violates SPEC-0016 §4.9. An iframe would be needed anyway, cancelling most of (b)'s benefit. | ○ Same output-isolation problem as (b) | ●● |
| **Theming to UI 2.0** | ●● Theme extension maps `tokens.css` to `--jp-*`. Some third-party widgets hard-code colours. | ●●● Full control | ●●● | ●● |
| **S1** | ●● Main document makes no connections; only the iframe document talks to our loopback server (§3.4) | ● Main document opens a WebSocket to loopback; needs an explicit S1 carve-out | ●●● Rust-only (Tauri IPC) | ●● |
| **Windows** | ●● Works [measured]. Interrupts need event-handle plumbing (§4.4). | ●● | ● ZMQ over TCP loopback via pure-Rust `zeromq` 0.7.0 (MIT) **[web]**; Windows interrupt same issue | ●● |
| **AI assistant read/insert/run** | ●●● Bridge extension drives the live `NotebookPanel` model and `notebook:run-cell` commands (§3.7) | ●●● Native | ●●● Native | ●●● |
| **Rust licence posture** | No new Rust deps | No new Rust deps | `jupyter-protocol` 2.0.4 BSD-3 **[web]**; `runtimelib` 5.0.0 BSD-3, deprecated in favour of `jupyter-zmq-client` **[web]**; `zeromq` MIT **[web]** | none in F0 |

**Why not (b) or (c):** both are larger, and in both the user output HTML/JS still has to be isolated from the Tauri origin. Doing that requires an iframe-hosted renderer, which is most of what (a) already gives us, without the fidelity.

**What (d) adds over plain (a):**
- **The kernel layer is ours.** A Rust `KernelBroker` owns the connection files and processes, so a future native client, or Rust-side headless execution with `jupyter-protocol`/`zeromq`, can attach to the same kernels.
- **The Sentinel↔notebook integration is a versioned protocol (`sentinel.bridge.v1`), not JupyterLab internals.** A native front end can implement it later without touching SPEC-0018.

---

## 3. Recommended architecture

### 3.1 Process topology

```
Tauri host (Rust)
 ├─ JupyterManager ──spawns──▶ jupyter_server "studio"  (127.0.0.1:<ephemeral>, root_dir=<projects_root>)
 │      env_clear + Job Object + egress hook (bind 127.0.0.1 only, subprocess DENIED)
 │      ▲ named pipe \\.\pipe\squant-broker-<nonce> (provisioner RPC, nonce-auth)
 ├─ KernelBroker ──spawns──▶ ipykernel per notebook (SPEC-0009 bootstrap, own Job Object,
 │                            SQUANT_HOST_CHANNEL + per-kernel nonce, project NetworkPolicy)
 ├─ JupyterManager ──spawns (on demand)──▶ Voilà "apps" server (root=<squant_home>/registry/apps, no Lab)
 └─ WebView (http://tauri.localhost)
       └─ <iframe src="http://127.0.0.1:<port>/lab/tree/<project>/…?token=…" sandbox=…>  ← QNT panel
```

**One studio server per Sentinel instance.** Kernels are per notebook (JupyterLab default), capped at 4 by the broker. The server is rooted at `projects_root`. The project, and with it its `squant.toml` network policy, limits and host-service allowlist, is resolved **by Rust** from the kernel's canonicalized `cwd`; the frontend can never supply it. Rationale: one server adds ~100 MB once [measured]; per-project servers would add ~100 MB each.

### 3.2 `jupyter_server` hardening (shipped as `etc/jupyter/jupyter_server_config.d/squant.json`; Rust passes the secrets on argv/env)

| Setting | Value | Why / evidence |
|---|---|---|
| `ServerApp.ip` / `port` / `port_retries` | `127.0.0.1` / chosen by Rust / `0` | Loopback only. Rust picks the port, then probes `/api/status`. |
| `IdentityProvider.token` (via `JUPYTER_TOKEN`) | 256-bit random, per server start | `ServerApp.token` is deprecated in favour of `IdentityProvider.token` **[web full-config]** |
| `ServerApp.allow_remote_access` / `local_hostnames` | `False` / `["127.0.0.1"]` | Host-header check against DNS rebinding **[web full-config]**, **[source `check_host`]** |
| `ServerApp.allow_unauthenticated_access` | `False` | Every endpoint requires auth **[web full-config]** |
| `ServerApp.terminals_enabled` | `False`; also disable the `jupyter_server_terminals` jpserver extension | Docs: "does *not* make the server more secure by itself" **[web]**. The real guard is the broker plus the server's subprocess-deny hook. |
| `ServerApp.jpserver_extensions` | enable only `jupyterlab`, `jupyterlab_jupytext`, `voila` (preview), `squant_jupyter`; set `jupyter_lsp`, `jupyter_server_terminals`, `notebook_shim`, `jupyter_server_fileid`, `jupyter_server_ydoc` to `False` | Measured server RSS 92 MB lean vs 99–101 MB with everything enabled. Startup 2.1 s lean vs 5.1 s **[measured]**. |
| `LabApp.extension_manager` | `"readonly"` | No PyPI installs from the UI **[source `--help-all`]** |
| `LabApp.news_url` | `None` | Default fetches `https://jupyterlab.github.io/assets/feed.xml` **[source]** |
| `LabApp.check_for_updates_class` | `jupyterlab.handlers.announcements.NeverCheckForUpdate` | Class exists **[source announcements.py:119]** |
| `KernelSpecManager.ensure_native_kernel` / `allowed_kernelspecs` | `False` / `{"squant-<profile>-<fp16>", …}` written by Rust | Only broker-backed kernelspecs are visible **[web full-config]** |
| `KernelProvisionerFactory.default_provisioner_name` | `"squant-broker"` | So even a stray kernelspec without metadata goes through the broker **[web provisioning docs]** |
| `ContentsManager.allow_hidden` | `False` | Hides `.git/`, `.squant/` |
| `FileContentsManager.delete_to_trash` | `True` | Matches `studio.project.delete_to_trash` |
| `MappingKernelManager.cull_idle_timeout` / `cull_interval` / `cull_connected` | `1800` / `60` / `False` | Returns RAM from abandoned kernels |
| `ServerApp.tornado_settings.headers["Content-Security-Policy"]` | `frame-ancestors http://tauri.localhost tauri://localhost [http://localhost:1420 in dev]; default-src 'self'; connect-src 'self' ws://127.0.0.1:<port>; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline' ['unsafe-eval' only if the spike proves it necessary]; font-src 'self' data:; object-src 'none'; base-uri 'self'` | The default is `frame-ancestors 'self'` and would block embedding. User-specified headers override it **[source base/handlers.py]**, **[web jupyter-server public-server docs]**. `connect-src`/`default-src 'self'` also enforce **no CDN at runtime** inside the iframe, which catches widget managers' unpkg fallbacks. |
| `ServerApp.disable_check_xsrf` | **leave `False`** | Token-authenticated requests already skip XSRF **[source `check_xsrf_cookie`]**. Do not copy the common `disable_check_xsrf=True` iframe recipe **[web HF example]**. |
| Static page config `etc/jupyter/labconfig/page_config.json` | `{"appendToken": "true", "disabledExtensions": {…§3.6}}` | Cross-site iframe cookies are probably not sent (SameSite=Lax default, top-level site `tauri.localhost` ≠ `127.0.0.1`) **[unverified on WebView2]**. JupyterLab sends `Authorization: token` on REST and only appends `?token=` to WebSockets when `appendToken` is true or hosts differ **[source jlab_core bundle]**. `page_config["token"]` is injected by `labapp.py:737` **[source]**. |
| Server process environment | `env_clear()` plus `JUPYTER_CONFIG_DIR`, `JUPYTER_DATA_DIR`, `JUPYTER_RUNTIME_DIR`, `JUPYTER_PATH` (all under `<squant_home>/jupyter/`), `JUPYTER_PLATFORM_DIRS=1`, `SQUANT_BROKER_PIPE`, `SQUANT_BROKER_NONCE`, `SQUANT_EGRESS_POLICY=denied` | Isolates from any user-global Jupyter config, kernelspecs and extensions |
| Server audit hook | deny non-loopback `socket.*`; deny `subprocess.Popen`, `os.system`, `os.exec*`, `os.spawn*`, `os.posix_spawn`, `os.startfile`, `ctypes.dlopen` of new libs (**[unverified]** that nothing breaks; `jupyter_server/_sysinfo.py:44` calls `subprocess.Popen` for git info and must tolerate denial) | Kernels are spawned by Rust, so the server needs no process creation |

Launch: `{env}\Scripts\python.exe -m squant._runtime.jupyter.server` is a thin wrapper. It installs the hooks, then calls `jupyterlab.labapp.LabApp.launch_instance()`. Spawn the base interpreter directly, not the venv `Scripts\jupyter-lab.exe` shim: the venv redirector costs an extra ~12 MB process per launch **[measured]**.

### 3.3 Embedding element and CSP (Tauri side)

- **Tauri CSP change:** add only `frame-src http://127.0.0.1:*` (already planned in SPEC-0015 §4.9, wording to be updated). `connect-src` stays unchanged: the main document never talks to Jupyter.
- **Optional hardening:** if Tauri allows runtime CSP patching per window **[unverified]**, narrow it to the exact port.
- **Element** (created by `apps/desktop/src/squant/studio/jupyter-frame.ts`):

```html
<iframe class="sq-jupyter" title="SQuant Studio"
        sandbox="allow-scripts allow-same-origin allow-forms allow-downloads allow-modals"
        allow="clipboard-read; clipboard-write"
        referrerpolicy="no-referrer" loading="eager"
        src="http://127.0.0.1:<port>/lab/tree/<project_id>/<nb>.ipynb?token=…"></iframe>
```

- **Sandbox tokens:**
  - `allow-same-origin` is required: JupyterLab uses `localStorage`, IndexedDB and cookies. It is safe here because the origin is cross-site to `tauri.localhost`.
  - `allow-modals` is needed for `beforeunload` and the print dialog **[unverified]**.
  - No `allow-popups`, `allow-top-navigation` or `allow-popups-to-escape-sandbox`.
- **Token handling:** the URL is fetched from Rust (`studio.jupyter.url`) immediately before setting `src`. It is never stored, logged or put in history. A `SecretUrl` newtype redacts it in `Debug`.
- **Tauri IPC exposure:** verify with a test that the `127.0.0.1` frame cannot reach Tauri IPC.
  - Capabilities must not list a `remote` URL.
  - Tauri 2 blocks IPC from remote origins unless a capability grants it **[unverified for iframes on WebView2]**.

### 3.4 S1 interpretation (recommendation for an `AGENTS.md` clarification, human edit)

- **Why it is acceptable:** S1 forbids **external providers** and HTTP-client imports in `apps/desktop`. A loopback WebSocket to **our own host-supervised, per-session-token-authenticated `jupyter_server`** is not an external provider. The iframe is a separate origin; the Sentinel document itself opens no socket, and its `connect-src` is unchanged.
- **Proxying through Tauri IPC is not recommended.** Tauri custom protocols are request/response and cannot carry the kernel WebSocket stream, and proxying would add latency to every IOPub message.
- **Proposed clarifying text:** "Host-supervised loopback services authenticated by per-session secrets may be reached only from origin-isolated sandboxed iframes. The main document's `connect-src` never includes them."

### 3.5 Theming to UI 2.0 and branding

- **`@sentinel/jupyterlab-theme-ui2`** (theme plugin). A build step **generates** the `--jp-*` mapping from `apps/desktop/src/styles/tokens.css` and checks it with a parity test against SPEC-0020 tokens, so there are no hand-copied hex values. Mapping:
  - `--jp-layout-color0..4` ← `--bg`/`--surface`/`--surface-2`/`--surface-3`
  - `--jp-border-color*` ← `--line*`
  - `--jp-ui-font-color*` / `--jp-content-font-color*` ← text ladder
  - `--jp-brand-color*` and `--jp-cell-editor-active-background` ← `--accent*`
  - `--jp-ui-font-family` ← Inter
  - `--jp-code-font-family` ← see note below
  - `--jp-border-radius: 2px`
  - `--jp-elevation-z*: none`
  - Fonts are self-hosted inside the extension (OFL), no CDN.
- **Monospace-font conflict:** UI 2.0 says "no monospace font anywhere", but code cells are unusable in a proportional font. Needs an owner decision: an explicit exception for code editors only, e.g. a self-hosted OFL mono such as JetBrains Mono **[licence unverified]**.
- **Theme sync:** the theme is set from the host via the bridge (`theme.set`) and locked with the page config option `"themes-toggle-menu": disabled`.
- **Branding rule** (`apps/desktop/AGENTS.md` §2) — the JupyterLab chrome shows the Jupyter logo and name:
  - disable `@jupyterlab/application-extension:logo`;
  - set the title to "SQuant Studio";
  - remove the external links in the Help menu;
  - the exact plugin IDs come from a spike **[unverified]**.
- **Third-party widget CSS:** bqplot and ipydatagrid follow `--jp-*` variables only partially. Expect residual colour mismatch **[unverified]**.

### 3.6 Sentinel lab extensions (prebuilt, federated, shipped in the `squant` wheel under `share/jupyter/labextensions/@sentinel/*`)

| Extension | Purpose |
|---|---|
| `@sentinel/jupyterlab-theme-ui2` | §3.5 |
| `@sentinel/jupyterlab-bridge` | `sentinel.bridge.v1` postMessage RPC with the parent (§3.7). Keyboard passthrough for the global `Ctrl+K` / `` ` `` command bar. Active-notebook events. Theme sync. |
| `@sentinel/jupyterlab-sqq` | Notebook toolbar button **"SQuant Query"** (no third-party product names): a side-panel editor (CodeMirror 6 language mode, catalog autocompletion via bridge → `catalog.fields`), "Validate" via bridge → `query.compile`, and "Insert" as a `%%sqq as_of=…` cell. The magic is registered by `squant._runtime.jupyter.magics` and runs through host service `query`. |
| `@sentinel/jupyterlab-app` | Commands "Preview as app" (opens the Voilà preview in a Lab tab) and "Publish…" (bridge → host `studio.app.publish`). An app-mode toggle hides code cells via `jupyter.source_hidden` metadata (core nbformat metadata). |

**Disabled core plugins** (in `page_config.json` `disabledExtensions`; IDs **[unverified]**):
- `@jupyterlab/extensionmanager-extension`
- `@jupyterlab/terminal-extension`
- `@jupyterlab/apputils-extension:announcements`
- `@jupyterlab/hub-extension`
- `@jupyterlab/application-extension:logo`
- the help links
- `@jupyterlab/apputils-extension:themes-palette-menu`

**Build:** the extensions build with `jupyter-builder` 1.3.1 (Apache-2.0 AND BSD-2/3 AND ISC AND MIT **[source]**, now a hard dependency of jupyterlab 4.6.7 **[web PyPI]**) and Node at **build time only**. They are prebuilt into the wheel, so there is no `jupyter lab build` at runtime and no Node on user machines.

### 3.7 AI assistant integration (replaces SPEC-0016 §4.8 file-level semantics)

| Path | When | Mechanism |
|---|---|---|
| **Live edit (primary)** | Notebook open in Lab | SPEC-0018 → `StudioContext.proposeEdit` → the host shows a cell-level diff in Sentinel UI and the user approves → host posts `bridge.apply {ops, baseRevision}` to the iframe. The bridge validates `baseRevision`, a SHA-256 over the canonical `(cell_id, cell_type, source)` list, against the live `INotebookModel`; on mismatch it answers `conflict`. It then applies the ops through the shared model, so they are undoable with Ctrl+Z. If `runAfterApply`, it executes via `NotebookActions.run`/`notebook:run-cell`, and the run approval is a separate host gate. |
| **Read** | approval once per notebook per session (host-enforced) | `bridge.read` returns cells, outputs truncated to text summaries, and the jupytext `py:percent` rendering for the LLM |
| **Offline edit** | Notebook not open | Host-side write through the jupytext/nbformat library. The base revision is checked against disk, and the file is written atomically. JupyterLab shows "file changed on disk" if it is opened later. |
| **Headless run** | assistant `run`, schedules | `JobKind::Notebook` in the worker pool (§9.3), not the Lab kernel |
| **Not in F0** | — | `jupyter-collaboration` 5.0.4 (BSD-3; pycrdt MIT) **[source]**. RTC would allow server-side YDoc edits, but adds `pycrdt`, a SQLite ystore, the fileid service and more RAM and surface. Revisit if multi-view editing is needed. |

**Bridge security.**
- The parent accepts messages only when `event.source === iframe.contentWindow && event.origin === "http://127.0.0.1:<port>"`.
- The bridge accepts only `event.origin ∈ {http://tauri.localhost, tauri://localhost}`.
- Every request carries a per-frame nonce handed over in the first `bridge.hello`.
- Notebook content is treated as untrusted prompt input (SPEC-0018 §4.3 unchanged).

### 3.8 Windows specifics

- **ZMQ transport:** kernels use TCP on 127.0.0.1, because the ipc transport is unavailable on Windows. The HMAC-SHA256 key in the connection file is the guard against other local processes. Connection files go under `<squant_home>/jupyter/runtime/` with a user-only ACL.
- **Event loop:** pyzmq warns that the Proactor loop lacks `add_reader` and adds a selector thread **[measured]**. Set `WindowsSelectorEventLoopPolicy` in the server wrapper.
- **Interrupts:** see §4.4. Process trees are covered by Job Objects (§4.2).

---

## 4. Kernel sandbox parity

### 4.1 Rust spawns kernels; provisioner is a proxy (chosen)

| Approach | Verdict |
|---|---|
| `KernelProvisioner` subclass spawns ipykernel in Python, re-implementing `env_clear`, the Job Object (pywin32) and the nonce | Rejected. It duplicates the SPEC-0009 bootstrap in a second language, gives `jupyter_server` spawn power, and breaks the "single sandbox implementation" property. |
| **`SquantBrokerProvisioner(KernelProvisionerBase)` forwards to Rust `KernelBroker`** | **Chosen.** One bootstrap (Rust `pool.rs` primitives reused). The server cannot spawn. The nonce never transits the server. |
| Rust writes connection files and registers "external kernels" without a provisioner | Rejected for F0. Jupyter Server has no stable first-class external-kernel API **[unverified]**, and Lab would lose restart/interrupt. |

**Provisioner contract** (methods verified in `jupyter_client` 8.10.0 `provisioner_base.py` **[source]**: `has_process`, `poll`, `wait`, `send_signal`, `kill`, `terminate`, `launch_kernel`, `cleanup`, `pre_launch`, `post_launch`, `get_provisioner_info`, `load_provisioner_info`; entry-point group `jupyter_client.kernel_provisioners` **[web provisioning docs]**):

- **`pre_launch(**kw)`:** calls `super().pre_launch()` (port allocation, connection info, HMAC key; the docs stress the super call **[web]**). It then **drops** the `env` that jupyter_client built and sends only `{kernel_id, kernel_name, cwd, connection_file}` to the broker.
- **`launch_kernel(cmd)`:** sends `Spawn{…}`. The broker **ignores `cmd`** and rebuilds argv from the kernelspec it wrote itself, so a tampered `kernel.json` cannot inject a command. Returns the connection info.
- **`poll` / `wait` / `send_signal` / `kill` / `terminate`:** broker RPCs. `get_provisioner_info` persists only `kernel_id`.

**Broker steps for `Spawn`.**
1. Canonicalize `cwd`. It must lie inside a project under `projects_root`, else `PermissionDenied`.
2. Load that project's `squant.toml`: `NetworkPolicy`, limits clamped to the pool maxima, host-service allowlist (SPEC-0016 §4.1 rule), `as_of` ceiling.
3. Enforce the cap of 4 concurrent kernels (`SQuantError::TooManySessions`).
4. Spawn with the SPEC-0009 env allowlist plus:
   - `SQUANT_HOST_CHANNEL` and a fresh 256-bit nonce;
   - `SQUANT_AS_OF_CEILING`;
   - `JPY_PARENT_PID` (an inheritable handle to the broker process, read by `ipykernel/kernelapp.py:199` **[source]**);
   - `JPY_INTERRUPT_EVENT` (an inheritable Win32 event, read at `kernelapp.py:205` **[source]**).
5. Assign the process to a new Job Object with `KILL_ON_JOB_CLOSE`, `JOB_OBJECT_LIMIT_PROCESS_MEMORY`, CPU rate control and `ACTIVE_PROCESS` limit.
6. Run a watchdog for peak RSS. On `MemoryExceeded` the kernel is killed and Lab shows "kernel died" (restartable).

**Kernel argv:** `[<env>\python.exe, -m, squant._runtime.jupyter.kernel, -f, <connection_file>]`.
- The entry module asserts the `sitecustomize` hooks are active, installs the IPython guards (§4.3), and calls `IPKernelApp.launch_instance()`.
- **[unverified]** `-I` isolated mode still imports `sitecustomize` from site-packages. The entry module re-installs the hooks idempotently either way.

### 4.2 Resource limits

- Kernels use the same `WorkerResourceLimits` as jobs, clamped. `execution_timeout_ms` does **not** apply to interactive kernels (a long cell is legitimate). Idle culling (§3.2) and Job Object memory caps apply instead.
- The server gets its own fixed Job Object: 300 MB cap, 1 process.

### 4.3 In-kernel guards (Python, `squant._runtime.jupyter.magics`)

- **Package install:** `%pip`, `%conda`, `%mamba`, `%uv` are replaced with an error that points to Studio → Environment (SPEC-0016 §4.1 `studio.env.*`). The audit hook also denies non-loopback sockets, so `pip` cannot reach an index anyway.
- **Process creation:** `!cmd` / `%sx` / `%%bash` / `%%script` and `subprocess`/`os.system` are denied by default through `subprocess.Popen`/`os.system` audit events. A per-project `[jupyter] allow_subprocess = true` opt-in is recorded in the manifest and badged.
  - **[unverified]** `ipykernel` 7.4 and common libraries do not spawn subprocesses on import. Some (e.g. `matplotlib` font cache, `joblib` multiprocessing) might; the spike must list them.
- **SQuant Query cells:** `%%sqq` cell magic for SQuant Query.
- **Read-only data and scratch:** unchanged (SPEC-0009 §4.3/§4.10); the same `squant` SDK runs in the kernel.

### 4.4 Interrupt on Windows (verified gap)

- **The gap:** `ipykernel` 7.4.0 `_send_interrupt_children` logs "Interrupt message not supported on Windows" **[source kernelbase.py]**. Kernelspecs must therefore use `"interrupt_mode": "signal"`.
- **What signal mode does on Windows:** jupyter_client sets the inheritable event named by `JPY_INTERRUPT_EVENT` **[source launcher.py:100]**, which ipykernel's parent poller turns into a `KeyboardInterrupt`.
- **Broker duty:** it creates that event at spawn and implements `send_signal(SIGINT)` as `SetEvent`.
- **Test required:** interrupting `while True: pass` returns `KeyboardInterrupt` within 1 s.

### 4.5 Residual risks (accepted, documented)

- Native code bypasses PEP 578 hooks on Windows. libzmq itself opens sockets natively, which is expected: it binds loopback for the kernel channels. This is SPEC-0009 §4.8's existing residual risk; secrets are never in kernels.
- Any local process of the same user that reads the connection file can drive the kernel. Mitigations: per-user ACL on the runtime dir, and connection files deleted on kernel exit.

---

## 5. App mode / dashboards

| Option | Fidelity to BQuant apps | Security | RAM | Verdict |
|---|---|---|---|---|
| **Voilà 0.5.13** (BSD-3 **[web PyPI]**) | ●●● Code-hidden notebook apps with live ipywidgets/bqplot; `strip_sources=True` by default **[source]**. Bloomberg's BQuant apps follow the same ipywidgets-dashboard model. | Same broker kernels; `file_allowlist` to restrict static files **[source]**. Its `mathjax_url` defaults to cdnjs and is deprecated **[source]**, so it must be overridden to the local copy and blocked by the CSP. | +1 kernel per open app view (fresh kernel per page load; `preheat_kernel` optional **[source]**) | **Use for `notebook` apps** |
| JupyterLab "app mode" extension (our `@sentinel/jupyterlab-app` hiding code) | ●● Good for authoring preview | Full Lab UI loaded and the editor still reachable | Full Lab frontend per app | Use only as in-Studio **preview** |
| Native `.NAME` dot-apps (SPEC-0016 §4.4 `dot`) | ●● Terminal-native, Arrow to Perspective/Lightweight Charts, no widgets | ●●● Zero user JS | Lowest | **Keep as the primary production path** |

**Deployment.**
- **Studio preview:** the `voila` jpserver extension enabled on the studio server.
- **Published `notebook` apps:** a separate on-demand **apps server** (`voila` standalone, no JupyterLab).
  - Rooted at `<squant_home>/registry/apps`, so it only ever sees immutable snapshots.
  - `--no-browser`, same hardening table, `show_tracebacks=False`.
  - Idle shutdown after 10 min.
  - It shares the broker, so kernels are sandboxed identically. Network policy and limits come from `squant-app.toml`.

---

## 6. Licence audit

### 6.1 Python (resolved 2026-12-08 on Windows from PyPI; metadata read via `importlib.metadata`) **[source]**

**Recommended set:**

| Package | Version | Licence | Note |
|---|---|---|---|
| jupyterlab | 4.6.7 | BSD-3-Clause | requires `jupyter-server>=2.19`, `jupyter-builder`, `jupyter-lsp`, `httpx`, `ipykernel!=6.30.0` **[web PyPI]** |
| jupyter_server | 2.21.1 | BSD-3-Clause | hard-depends on `terminado` (BSD-2) and `jupyter_server_terminals` (BSD-3). They are installed but disabled. |
| jupyterlab_server | 2.29.0 | BSD-3-Clause | → `babel` BSD-3, `json5` Apache-2.0, `requests` Apache-2.0 → **`certifi` MPL-2.0 ⚠** |
| jupyter_client | 8.10.0 | BSD-3-Clause | provisioner API |
| jupyter_core | 5.9.1 | BSD-3-Clause | (no `pywin32` pulled in this resolution) |
| ipykernel | 7.4.0 | BSD-3-Clause | → ipython 9.19.1 BSD-3, `debugpy` 1.8.22 MIT, `psutil` BSD-3, `comm` BSD-3, `matplotlib-inline` BSD-3, `nest-asyncio2` BSD |
| pyzmq | 27.3.0 | BSD-3-Clause | **libzmq statically linked into `zmq/backend/cython/_zmq.pyd` on Windows**. Wheel ships `licenses/LICENSE.zeromq.txt` (MPL-2.0) ⚠, `LICENSE.libsodium.txt` (ISC) and `LICENSE.tornado.txt` **[source]**. libzmq moved from LGPL to MPL-2.0 at 4.3.5 **[web pyzmq changelog]**. |
| tornado | 6.6.2 | Apache-2.0 | |
| jupyter-events | 0.12.1 | BSD-3-Clause | → `jsonschema[format-nongpl]` → **`fqdn` 1.6.0 MPL-2.0 ⚠**, `isoduration` ISC, `arrow` Apache-2.0, `rfc3339/3986-validator` MIT, `rfc3987-syntax` MIT → `lark` MIT, `uri-template` MIT, `webcolors` BSD-3, `jsonpointer` BSD-3; `python-json-logger` BSD-2 |
| httpx / httpcore / anyio / h11 | 0.29.0 / 1.0.9 / 4.16.0 / 0.16.0 | BSD-3 / BSD-3 / MIT / MIT | httpx → `certifi` ⚠ |
| nbformat / nbclient / nbconvert | 5.11.1 / 0.11.0 / 7.17.2 | BSD-3 ×3 | nbconvert → `bleach` 6.4.0 Apache-2.0, `tinycss2` BSD-3, `webencodings` BSD, `mistune` 3.4.0 BSD-3, `pandocfilters` 1.5.1 BSD-3, `beautifulsoup4` 4.15.0 MIT → `soupsieve` MIT, `defusedxml` PSF, `jupyterlab_pygments` BSD-3, `pygments` BSD-2. **No docutils and no text-unidecode in this tree.** |
| ipywidgets / widgetsnbextension / jupyterlab_widgets | 8.1.9 / 4.0.16 / 3.0.17 | BSD-3 | |
| bqplot / bqscales | 0.13.1 / 0.3.7 | Apache-2.0 | → `traittypes` BSD, pandas, numpy |
| ipydatagrid | 1.4.0 | BSD-3 | → `py2vega` BSD-3 → `gast` BSD-3 |
| plotly | 7.2.0 | MIT | → `narwhals` MIT |
| anywidget | 0.11.0 | MIT | → `psygnal` BSD-3 |
| voila | 0.5.13 | BSD-3 | → `websockets` BSD-3 |
| jupytext | 1.19.8 | MIT | → `markdown-it-py` MIT, `mdit-py-plugins` MIT, `mdurl` MIT, `pyyaml` MIT; ships the `jupyterlab-jupytext` labextension |
| debugpy | 1.8.22 | MIT | Lab debugger, works offline |
| jedi / parso | 0.20.2 / 0.8.8 | MIT | IPython completion; replaces LSP |
| argon2-cffi(+bindings), cffi, pycparser | 25.1.0, 26.2.0, 2.1.1, 3.12 | MIT, MIT, MIT-0, BSD-3 | |
| send2trash, prometheus_client, websocket-client, async-lru, traitlets, platformdirs, packaging, jinja2, markupsafe, attrs, referencing, rpds-py, jsonschema-specifications, babel, json5, typing_extensions | — | BSD-3, Apache-2.0 AND BSD-2, Apache-2.0, MIT, BSD-3, MIT, Apache-2.0 OR BSD-2, BSD-3, BSD-3, MIT, MIT, MIT, MIT, BSD-3, Apache-2.0, PSF-2.0 | |
| pywinpty | 3.1.2 | MIT | Windows terminado backend (installed, unused) |

**Excluded or blocked:**

| Package | Reason |
|---|---|
| **`python-lsp-server` 1.15.0 → `docstring-to-markdown` 0.17 (LGPL-2.1-or-later)** | **BLOCKER (S6).** Do not ship `jupyterlab-lsp` 5.3.0 / `python-lsp-server`. Completion and inspection come from ipykernel + jedi. |
| `black` → `pathspec` (MPL-2.0); `ujson` (BSD-3 AND TCL) | Pulled only by pylsp. Excluded with it. |
| `jupyter-collaboration` 5.0.4 (+`jupyter-server-ydoc`, `pycrdt` MIT, `sqlite-anyio` MIT) | Licence-clean but not in F0 (§3.7) |
| `marimo` (+`docutils` exception) | Dropped (§7). The `docutils` reviewed exception in SPEC-0015 §4.12 can be removed. |

**Reviewed exceptions to request (S6):** `libzmq` (in pyzmq, MPL-2.0, unmodified; already listed), `certifi` (MPL-2.0, data file only, unmodified), `fqdn` (MPL-2.0, unmodified). *(Corrected 2026-12-09.)* MPL-2.0 obligations apply even to unmodified files whenever we distribute them: in Executable Form (libzmq inside `_zmq.pyd`) recipients must be told how to obtain the Source Code Form (§3.2(a)), and licence notices must be kept (§3.3–§3.4). Modification would add the duty to publish our changes; we do not modify these files. See SPEC-0009 §4.12.3 for the distribution model and notice file.

### 6.2 npm (bundled, prebuilt — read from every `share/jupyter/**/third-party-licenses.json` in the install, 23 files) **[source]**

| Licence | Count | Note |
|---|---|---|
| MIT | 434 | incl. CodeMirror 6 (`@codemirror/*`, `@lezer/*`), `khroma` (record says UNKNOWN; text is MIT) |
| BSD-3-Clause | 377 | `@jupyterlab/*`, `@lumino/*`, `@jupyter-widgets/*`, `@jupyter/ydoc`, etc. |
| ISC | 72 | |
| BSD-2-Clause | 22 | |
| Apache-2.0 | 16 | |
| `(MPL-2.0 OR Apache-2.0)` | 2 | `dompurify` 3.4.17 → **elect Apache-2.0** |
| `(CC-BY-4.0 AND OFL-1.1 AND MIT)` | 2 | `@fortawesome/fontawesome-free` 5.15.4: attribution notice required; allowlist entry |
| **EPL-2.0** | 2 | **`elkjs` 0.9.3 inside JupyterLab core `static/`** (mermaid diagram layout). Weak copyleft, not on the GPL/AGPL/LGPL blocklist, but it needs a reviewed exception like MPL. Disabling the mermaid plugin does not remove the file; removing it requires a custom JupyterLab core build — **[unverified]** effort. |
| Public Domain | 1 | `jsonify` (in `jupyter-collaboration` docprovider; excluded with it) |

Our own extensions add only MIT/BSD deps (`@jupyterlab/*` peer deps are provided by the host bundle). Add a CI step that parses every `third-party-licenses.json` in the provisioned env, using the same allowlist as the Python audit. This extends SPEC-0009 §4.5 `license_audit`.

### 6.3 Rust (only relevant for future option c; nothing added in F0)

`jupyter-protocol` 2.0.4 BSD-3-Clause; `runtimelib` 5.0.0 BSD-3-Clause, deprecated and renamed to `jupyter-zmq-client` (whose licence was **[unverified]**), with default features `tokio-runtime` + `ring`; `zeromq` 0.7.0 MIT (pure Rust; 0.1.0-pre was MPL-2.0) **[web crates.io]**. No libzmq on the Rust side.

---

## 7. Marimo's fate: drop

**Rationale.**
- A second engine doubles the sandbox-parity work: Marimo's server and kernel are a different process model from the broker.
- It adds ~100+ MB RAM per concurrent session.
- It keeps the `docutils` exception alive.
- It splits templates, apps and assistant semantics in two.
- BQuant parity is Jupyter.
- Marimo's real advantages (clean `.py` diffs, reactivity) are recovered by jupytext pairing for diffs. Reactivity is not a BQuant feature.

**One-way import** (optional, later): `studio.notebook.import_marimo` runs `marimo export ipynb` as a SPEC-0009 job in a throwaway overlay env. The command name is **[unverified]**, and nothing is installed in core layers.

| Spec / file | Section | Change |
|---|---|---|
| `/AGENTS.md` §1 (human-only) | Quant runtime line | "Marimo reactive notebooks" → "JupyterLab on a host-supervised loopback `jupyter_server`, Rust-brokered `ipykernel` kernels, Voilà apps". Add the S1 loopback clarification (§3.4). |
| `crates/sentinel-squant/AGENTS.md` §5 (human-only; still says `sentinel-bquant`/`bq`) | Interactive frontends | Primary engine → Jupyter; delete the "legacy compatibility" Jupyter line. |
| `docs/architecture/02-engineering-governance-and-ui.md` §7 (lines ~270–276) | Marimo vs Jupyter | Superseded by an ADR recording this decision and the measured numbers. |
| SPEC-0009 | Title, A1 "Role", §1, §4.4, §4.8, §4.9, §5, §6, §7 | See §11 |
| SPEC-0015 | §2 (CSP note), §4.9 (`MarimoManager` → `JupyterManager`), §4.12 | See §11 |
| SPEC-0016 | §1, §3, §4.1, §4.3, §4.4, §4.6, §4.8, §4.9, §5, §7 | See §11 |
| SPEC-0018 | §4.2 tools, §4.3 | See §11 |
| SPEC-0035 | M3 "nine Marimo strategy templates", layout line 118 | → `.ipynb` templates (+ paired `.py`) |
| SPEC-0001/0002/0003/0005/0011 | out-of-scope mentions | cosmetic "Marimo" → "Jupyter" (optional) |

---

## 8. Notebook file format

| Choice | Pros | Cons | Verdict |
|---|---|---|---|
| `.py:percent` primary (jupytext text notebook) | Clean diffs, AI-friendly | Loses outputs and widget state. Voilà needs `.ipynb` **[unverified for text notebooks]**. Diverges from BQuant. | No |
| **`.ipynb` canonical + jupytext pairing `ipynb,py:percent`** | Native everywhere (Lab, Voilà, nbclient). `.py` twin gives readable diffs and grep. Outputs preserved locally. | Two files to keep in sync. Jupytext's contents manager syncs on save; the host-side writer must update both. | **Yes** |

**Rules.**
- **Pairing config:** `jupytext.toml` at the project root holds `formats = "ipynb,py:percent"`.
- **Commits:** `ProjectVcs.commit` strips outputs and execution counts from staged `.ipynb` (built-in, nbstripout-like, implemented in `studio/vcs.rs`). It verifies that the `.py` twin's cell sources equal the `.ipynb` sources and refuses to commit a desynced pair (`PairDesync`). Diffs shown in Studio and to the AI use the `.py` twin.
- **Cell ids:** nbformat ≥ 4.5 is required so the assistant's cell ops address stable `cell.id`s. Older notebooks are upgraded on import.
- **Trust:** JupyterLab's notebook trust model stays on. Imported `.ipynb` is untrusted, so HTML is sanitized and JS does not run until the user trusts it.

---

## 9. Contract sketch

### 9.1 Rust (`crates/sentinel-squant/src/jupyter/{mod,manager,broker,kernelspec,server_config}.rs`; replaces `src/marimo.rs`)

```rust
/// URL carrying a 256-bit token; Debug/Display print "[REDACTED]".
pub struct SecretUrl(/* private */ String);
impl SecretUrl { pub fn expose(&self) -> &str; }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JupyterServerRole { Studio, Apps } // Lab+Voilà-preview rooted at projects_root | standalone Voilà rooted at registry/apps

#[derive(Debug, Clone)]
pub struct JupyterServerConfig {
    pub role: JupyterServerRole,
    pub env: EnvFingerprint,                        // must contain the `jupyter` layer
    pub root_dir: std::path::PathBuf,               // canonical; projects_root or <squant_home>/registry/apps
    pub server_limits: WorkerResourceLimits,        // default max_ram_mb = 300
    pub max_kernels: u8,                            // default 4 (shared across roles), hard max 8
    pub kernel_idle_cull: std::time::Duration,      // default 30 min
    pub idle_shutdown: Option<std::time::Duration>, // Apps: Some(10 min); Studio: Some(15 min without a QNT panel)
    pub dev_frame_ancestor: Option<String>,         // "http://localhost:1420" in dev builds only
}

pub struct JupyterServerHandle {
    pub server_id: u64,
    pub role: JupyterServerRole,
    pub port: u16,
    pub pid: u32,
    base_url: SecretUrl,                            // http://127.0.0.1:<port>/?token=…
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JupyterView {
    Lab { path: Option<std::path::PathBuf> },       // project-relative notebook to open
    VoilaPreview { notebook: std::path::PathBuf },  // Studio server
    App { name: String, version: String },          // Apps server, registry snapshot
}

/// Kernelspec written by Rust into <squant_home>/jupyter/data/kernels/<name>/kernel.json.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KernelSpecRef { pub name: String } // ^squant-(numpy2|numpy1)-[0-9a-f]{16}$

#[derive(Debug, Clone)]
pub struct KernelInfo {
    pub kernel_id: String,                          // jupyter kernel UUID
    pub pid: u32,
    pub project_id: String,
    pub spec: KernelSpecRef,
    pub network: NetworkPolicy,
    pub started_at: jiff::Timestamp,
    pub rss_mb: u64,
}

impl JupyterManager {
    pub fn new(cfg: SquantHostConfig, pool: &WorkerPool) -> Result<Self, SQuantError>;
    pub async fn ensure_server(&self, cfg: JupyterServerConfig) -> Result<JupyterServerHandle, SQuantError>; // idempotent per role
    pub async fn view_url(&self, server_id: u64, view: JupyterView) -> Result<SecretUrl, SQuantError>;
    pub async fn stop_server(&self, server_id: u64) -> Result<(), SQuantError>; // kills its kernels, frees port
    pub fn servers(&self) -> Vec<(u64, JupyterServerRole, u16)>;
    pub fn kernels(&self) -> Vec<KernelInfo>;
    pub async fn interrupt_kernel(&self, kernel_id: &str) -> Result<(), SQuantError>; // SetEvent on Windows
    pub async fn kill_kernel(&self, kernel_id: &str) -> Result<(), SQuantError>;
    pub async fn sync_kernelspecs(&self, installed: &[(VenvProfile, EnvFingerprint)]) -> Result<Vec<KernelSpecRef>, SQuantError>;
}

/// Wire protocol on \\.\pipe\squant-broker-<random> (UDS on Unix): length-prefixed JSON control frames;
/// first frame = 256-bit server nonce. Only the provisioner speaks it.
pub enum BrokerRequest {
    Spawn { kernel_id: String, kernel_name: String, cwd: std::path::PathBuf, connection_file: std::path::PathBuf },
    Poll { kernel_id: String },
    Wait { kernel_id: String },
    Signal { kernel_id: String, signal: KernelSignal },
    Kill { kernel_id: String },
}
pub enum KernelSignal { Interrupt, Terminate }
pub enum BrokerReply { Spawned { pid: u32 }, Status { exit_code: Option<i32> }, Ok, Denied { reason: String } }

// New SQuantError variants: JupyterUnavailable, TooManySessions, KernelOutsideProject, BrokerAuthFailed, PairDesync
```

### 9.2 Python layout (`python/squant/`)

```
pyproject.toml
  [project.optional-dependencies]
     jupyter = ["jupyterlab==4.6.*", "jupyter-server==2.21.*", "ipykernel==7.4.*", "ipywidgets==8.1.*",
                "jupytext==1.19.*", "voila==0.5.*", "debugpy", "nbformat", "nbclient"]
     viz    += ["bqplot==0.13.*", "ipydatagrid==1.4.*", "plotly", "anywidget"]
  [project.entry-points."jupyter_client.kernel_provisioners"]
     squant-broker = "squant._runtime.jupyter.provisioner:SquantBrokerProvisioner"
src/squant/_runtime/jupyter/
  __init__.py      # _jupyter_server_extension_points → server extension "squant_jupyter" (health, bridge assets)
  server.py        # wrapper: install hooks, selector loop policy, LabApp / Voila launch_instance()
  provisioner.py   # SquantBrokerProvisioner(KernelProvisionerBase)
  broker_client.py # named-pipe client, nonce handshake
  kernel.py        # kernel entry: assert hooks, install magics, IPKernelApp.launch_instance()
  magics.py        # %%sqq; %pip/%conda/!/%sx guards
  notebook_job.py  # headless executor for JobKind::Notebook (§9.3)
src/squant/_runtime/sitecustomize.py   # (existing) + subprocess audit events + "server" profile
share/jupyter/   (wheel data files)
  etc/jupyter/jupyter_server_config.d/squant.json
  etc/jupyter/labconfig/page_config.json
  labextensions/@sentinel/{jupyterlab-theme-ui2,jupyterlab-bridge,jupyterlab-sqq,jupyterlab-app}/  (prebuilt)
js/   # lab-extension sources (TypeScript, CodeMirror 6, jupyter-builder); built in CI, output copied into share/
license-allowlist.toml   # + certifi, fqdn, libzmq, elkjs, Font Awesome reviewed entries
```

Generated `kernel.json` (by Rust):

```json
{ "argv": ["<env>\\python.exe", "-m", "squant._runtime.jupyter.kernel", "-f", "{connection_file}"],
  "display_name": "SQuant · numpy2 · a1b2c3d4", "language": "python", "interrupt_mode": "signal",
  "env": {},
  "metadata": { "kernel_provisioner": { "provisioner_name": "squant-broker",
                                        "config": { "env_fingerprint": "<64 hex>" } },
                "debugger": true } }
```

### 9.3 Job API change (SPEC-0009 §4.6)

```rust
pub enum JobKind {
    Script { entry: PathBuf },
    Callable { module: String, function: String },
    DotWidget { name: String },
    /// Headless `.ipynb` execution in a pool worker (no kernel, no server): cells run in an in-process
    /// IPython InteractiveShell; a cell tagged `parameters` is overridden from args_json (papermill semantics);
    /// the executed notebook is written to scratch artifacts when `save_executed`.
    Notebook { notebook: PathBuf, save_executed: bool },
}
```

This replaces `NotebookScript`. Rationale: schedules and assistant `run` keep the single-process worker sandbox and the timeout semantics, with no ZMQ. Widgets don't render headless, which is acceptable for scheduled runs.

### 9.4 Desktop (`apps/desktop/src/squant/studio/`)

```ts
// jupyter-frame.ts
export interface JupyterFrameHandle {
  navigate(view: JupyterViewDto): Promise<void>;
  readonly bridge: BridgeClient;
  setVisible(visible: boolean): void;   // hide, never reload
  dispose(): void;
}
export function mountJupyterFrame(container: HTMLElement, client: SquantClient, serverId: number): JupyterFrameHandle;

// bridge.ts — sentinel.bridge.v1 (postMessage, origin + per-frame nonce checked)
export type CellOp =
  | { kind: 'insert'; index: number; cellType: 'code' | 'markdown'; source: string }
  | { kind: 'replace'; cellId: string; source: string }
  | { kind: 'delete'; cellId: string };
export interface NotebookSnapshot {
  path: string; revision: string;
  cells: { id: string; type: string; source: string; outputSummary?: string }[];
  pyPercent: string;
}
export interface BridgeClient {
  activeNotebook(): Promise<string | undefined>;
  read(path: string): Promise<NotebookSnapshot>;
  apply(path: string, baseRevision: string, ops: readonly CellOp[]): Promise<'applied' | 'conflict' | 'not-open'>;
  run(path: string, cellIds: readonly string[]): Promise<void>;
  onActiveChange(cb: (path: string | undefined) => void): () => void;
  setTheme(tokens: Readonly<Record<string, string>>): void;
}

// extensions.ts (SPEC-0016 §4.8, amended)
export interface NotebookEditProposal {
  readonly notebookPath: string;        // project-relative .ipynb
  readonly baseRevision: string;        // sha256 over canonical (id, type, source) list
  readonly ops: readonly CellOp[];
  readonly summary: string;
  readonly runAfterApply: boolean;      // runs only the touched code cells; separate approval
}
```

Control ops: `studio.jupyter.{open,url,stop,kernels,interrupt,kill}`, `studio.notebook.{list,create_from_template,read,apply_ops,rename,import_ipynb}`. `studio.marimo.*` is removed. `.ipynb` is native, so import is a copy plus nbformat validation and upgrade; it never executes.

---

## 10. RAM budget (measured on this machine, Python 3.12.10, Windows 11)

| Component | RSS |
|---|---|
| jupyter_server + jupyterlab, lean extensions | **92 MB** (96–100 MB after first kernel) |
| same, all installed extensions enabled (ydoc, lsp, fileid, terminals, voila, jupytext) | 99–101 MB; cold start 5.1 s vs 2.1 s lean |
| venv `Scripts\*.exe` / `python.exe` redirector shim (avoidable) | 12 MB per launched process |
| ipykernel idle | **59.5 MB**; ready in 0.9–1.7 s |
| ipykernel after `import pandas, numpy, ipywidgets, plotly, bqplot, ipydatagrid` + 100k×6 float DataFrame | **107 MB** |
| JupyterLab frontend in the WebView2 cross-site iframe (separate renderer process under site isolation) | **[unverified]**, est. 150–300 MB |

**Per-session budget (SPEC-0016 "server + kernel < 350 MB"):** met. Server ~100 + kernel 60–110 ≈ 160–210 MB for the first notebook, then +60–110 MB per additional kernel, since the server is shared.

**Whole-app budget is the real risk.** The projection of ~1,097 MB leaves ~400 MB of headroom. Server (100) + one working kernel (110) + Lab frontend (est. 200) ≈ 410 MB. The Architect should state explicitly whether the 1,500 MB CI scenario (12 panels at 500 tps) includes an open `QNT`, or define a separate "Studio open" budget.

**Levers:**
- lean extensions;
- kernel culling;
- one Lab iframe per `QNT` (notebooks open as Lab tabs, not as separate iframes);
- hide (`setVisible(false)`) rather than reload;
- server idle shutdown when no `QNT` panel has been open for 15 min.

---

## 11. Spec sections to amend (explicit list)

**Governance (human-only):** `/AGENTS.md` §1 (stack line) and §3 S1 (loopback-iframe clarification); `crates/sentinel-squant/AGENTS.md` §5; `apps/desktop/AGENTS.md` §2 (monospace exception for code editors; Jupyter branding suppression); ADR superseding `docs/architecture/02` §7.

**SPEC-0009**

- **Title and A1 "Role":** "Marimo supervisor" → "Jupyter server supervisor + kernel broker".
- **§1 Goal:** replace the Marimo clause.
- **§2:** keep the boundary, adding `crates/sentinel-squant/src/jupyter/**` (replacing `marimo.rs`) and `python/squant/src/squant/_runtime/jupyter/**`. Decide whether `python/squant/js/**` and the `share/jupyter/**` data files belong here or in SPEC-0016. Recommendation: runtime config here; lab extensions in SPEC-0016.
- **§4.1:** `VenvProfile` comment "Arrow/DuckDB/Marimo" → "/Jupyter".
- **§4.4:** "Marimo Loopback Manager" → "Jupyter loopback server supervisor (§4.9)".
- **§4.5:** pre-installed `jupyter` layer; the licence gate also parses `share/jupyter/**/third-party-licenses.json`.
- **§4.6:** `JobKind::NotebookScript` → `JobKind::Notebook` (§9.3).
- **§4.8:**
  - "Marimo kernel" → "Jupyter kernels and server";
  - server profile denies all process creation;
  - kernels deny process creation unless the project opts in;
  - `bind` loopback only for server and kernels (ZMQ).
- **§4.9:** replace wholesale with §9.1 (`JupyterManager`, `KernelBroker`, `KernelSpecRef`, `SecretUrl`, hardening table §3.2, Windows interrupt §4.4).
- **§5:** add budgets:
  - server cold start < 3.0 s p95;
  - kernel ready < 2.0 s p95;
  - server RSS < 150 MB;
  - kernel idle RSS < 120 MB;
  - broker spawn RPC < 50 ms.
- **§6:** add `pytest` for the provisioner and broker and the JS licence audit.
- **§7:** replace the Marimo criteria with:
  - loopback bind, token auth and `[REDACTED]` Debug;
  - fifth kernel refused;
  - stray kernelspec still routed through the broker;
  - kernel `cwd` outside a project refused;
  - tampered `kernel.json` argv ignored;
  - env secret stripped in the kernel;
  - egress denied in the kernel;
  - `subprocess` denied in the server;
  - Windows interrupt within 1 s;
  - Job Object memory kill;
  - terminals and extension-manager endpoints return 404;
  - no outbound request at server start (news/update check off), asserted with the egress hook in "log" mode.

**SPEC-0015**

- **§2 and §4.9 CSP line:** wording "Marimo views" → "Jupyter/Voilà views". `frame-src http://127.0.0.1:*` itself is unchanged. Add an explicit "no `remote` capability" assertion.
- **§4.9 desktop:** construct `JupyterManager` lazily (not `MarimoManager`).
- **§4.12:**
  - remove the `marimo` and `docutils` rows;
  - add the `jupyter` layer rows from §6.1, plus `bqplot` and `ipydatagrid` (viz);
  - keep the `pyzmq`/libzmq exception, re-attributed to ipykernel;
  - add the `certifi`, `fqdn` and `elkjs` (npm) exceptions, the `dompurify` election and the Font Awesome attribution;
  - add `python-lsp-server`/`jupyterlab-lsp`/`docstring-to-markdown` to **Excluded**.

**SPEC-0016**

- **Title and §1:** "embedded token-authenticated Marimo editor" → "embedded JupyterLab".
- **§2:** add `python/squant/js/**` (lab extensions) and `python/squant/share/jupyter/labextensions/@sentinel/**`, or move them to SPEC-0009 per the decision above.
- **§3:** delete the "A Jupyter server or kernel" exclusion and its rationale.
- **§4.1:** project layout `notebooks/*.ipynb` + paired `notebooks/*.py` + `jupytext.toml`; ops `studio.notebook.apply_ops`; `PairDesync`.
- **§4.2:** strip outputs on commit; pair consistency check.
- **§4.3:** rewrite per §3.3, §3.5, §3.6:
  - `studio.jupyter.open/url`;
  - sandbox tokens incl. `allow-modals`;
  - native `.ipynb`; no `marimo convert`;
  - templates `.ipynb`.
- **§4.4 table:** the `notebook` kind renders via Voilà on the Apps server; `MarimoLaunch { mode: Run }` removed.
- **§4.6:** `{ notebook = "notebooks/x.ipynb" }` → `JobKind::Notebook`.
- **§4.8:** `NotebookEditProposal` → cell ops + `baseRevision` (§9.4); approval gates unchanged; "picked up by Marimo watch" → applied to the live model via the bridge or written to disk when closed.
- **§4.9:** origin-isolated sandboxed iframes "for Jupyter and Voilà".
- **§5:** "Marimo edit session ready" → "Jupyter Studio ready", cold < 4.0 s p95 (measured server 2.1 s + kernel 0.9–1.7 s before frontend paint); per-session RSS unchanged; Voilà app first content < 3.0 s cold.
- **§7:** replace the Marimo test with the Jupyter iframe/sandbox/token test, the bridge origin/nonce test and the branding-suppression check.

**SPEC-0018**

- **§4.2 tools:**
  - `read_notebook` returns a `NotebookSnapshot` (cells + `py:percent`);
  - `propose_edit(path, ops, summary, run_after)` uses cell ops;
  - `run(path, cell_ids)` runs in the live kernel via the bridge when the notebook is open (per-run approval), else as `JobKind::Notebook`.
- **§4.2 provenance:** the `# sq-assistant:` prefix goes on each inserted code cell, and cell metadata `sentinel.ai = {profile, request_hash, ts}` is added.

**SPEC-0017:** viz layer adds `bqplot`, `ipydatagrid`; ipywidgets moves to the `jupyter` layer.

**SPEC-0035:** M3 templates become `.ipynb` + paired `.py`.

---

## 12. Biggest risks

1. **Whole-app RAM.** Studio open costs ≈ 410 MB [partly unverified] against ~400 MB of headroom (§10). Needs a budget decision before acceptance criteria are frozen.
2. **Cross-site iframe behaviour in WebView2:** SameSite cookies, `appendToken` WebSockets, `frame-ancestors` for `http://tauri.localhost`, and Tauri IPC reachability from the frame. Each needs a 1–2 day spike on Windows; macOS `tauri://localhost` → `http://127.0.0.1` mixed content is **[unverified]**.
3. **Sandbox parity gaps.**
   - Windows message-mode interrupt is unsupported in ipykernel 7.4 [source], so event-handle plumbing is required.
   - Native-code bypass of audit hooks.
   - Locally reachable ZMQ ports (HMAC-guarded).
   - The server subprocess-deny hook may break unknown code paths in `jupyter_server`, its extensions or Voilà.
4. **Upstream surface and maintenance.** JupyterLab ships ~930 bundled npm packages [source] with a regular advisory cadence. Our four extensions track JupyterLab's extension API, which changes on majors. Branding suppression and theming depend on plugin IDs and CSS variables that can change between minors. Needs exact pins plus a quarterly bump job.
5. **Licence exceptions and blocker.** `elkjs` EPL-2.0 is compiled into Lab core (needs owner approval or a custom core build). The `certifi`, `fqdn` and libzmq MPL-2.0 exceptions need owner approval. The LGPL `docstring-to-markdown` rules out LSP, so completion relies on jedi only.

Also notable: the UI 2.0 "no monospace" rule versus code editing, AI-edit consistency without RTC, and jupytext pair desync.

---

## 13. Not verified (spike checklist)

- JupyterLab frontend RSS inside a WebView2 iframe; Voilà app RAM and latency.
- Whether WebView2 sends Lax cookies to a cross-site `127.0.0.1` iframe. Whether `appendToken=true` + `Authorization` header alone suffices, including for static, settings, theme and `files/` endpoints.
- Tauri 2 IPC isolation from a cross-origin iframe on WebView2 (capability with no `remote`).
- Exact core plugin IDs to disable (logo, help links, announcements, extension manager, terminal, theme menu). Minimal CSP that JupyterLab 4.6 and Voilà accept (is `'unsafe-eval'` needed?).
- `sitecustomize` loading under `python -I`. Behaviour of `jupyter_server`/Voilà/ipykernel/common libs under a subprocess-denying audit hook.
- Effort to drop `elkjs` from a custom Lab core build. Licence of `jupyter-zmq-client`. Licence of a candidate mono font. The `marimo export ipynb` CLI name for one-way import.
- Whether Voilà can render jupytext text notebooks (assumed no; `.ipynb` is canonical anyway).
- Upload dates of the latest PyPI releases (PyPI JSON truncated; versions are the resolver's picks on 2026-12-08).

---

## Sources

- jupyter_server config reference (traits, defaults): https://jupyter-server.readthedocs.io/en/latest/other/full-config.html
- jupyter_server embedding/CSP guidance: https://jupyter-server.readthedocs.io/en/latest/operators/public-server.html ; https://discourse.jupyter.org/t/the-schemehttp-must-be-added-explicitly/25124 ; https://github.com/jupyterlab/jupyterlab/issues/6164 ; https://huggingface.co/spaces/Alfasign/jupyterlab/blame/main/start_server.sh (the `disable_check_xsrf` anti-pattern)
- jupyter_server handlers (XSRF bypass for token auth, default CSP, `check_host`): https://github.com/jupyter-server/jupyter_server/blob/main/jupyter_server/base/handlers.py
- Kernel provisioners: https://jupyter-client.readthedocs.io/en/latest/provisioning.html
- Interrupt mode spec and ipykernel message-interrupt PR (no Windows support): https://jupyter-client.readthedocs.io/en/latest/messaging.html ; https://github.com/ipython/ipykernel/pull/741
- pyzmq changelog (libzmq 4.3.5 → MPL-2.0; libsodium bundling): https://pyzmq.readthedocs.io/en/latest/changelog.html
- PyPI JSON: https://pypi.org/pypi/jupyterlab/json (4.6.7, BSD-3) ; https://pypi.org/pypi/voila/json (0.5.13, BSD-3)
- crates.io: https://crates.io/crates/runtimelib (5.0.0 BSD-3, deprecated → jupyter-zmq-client) ; https://crates.io/crates/jupyter-protocol (2.0.4 BSD-3) ; https://crates.io/crates/zeromq (0.7.0 MIT)
- Local evidence (scratch venv, not committed): `importlib.metadata` dump, `pyzmq-27.3.0.dist-info/licenses/licenses/*`, `share/jupyter/**/third-party-licenses.json`, `jupyterlab/labapp.py:737`, `jupyterlab/handlers/announcements.py:119`, `ipykernel/kernelbase.py` (`_send_interrupt_children`), `ipykernel/kernelapp.py:199-205`, `jupyter_client/launcher.py:100`, `jupyter_client/provisioning/provisioner_base.py`, `voila/configuration.py`, `voila/app.py:257-263`, `jupyter-lab --help-all`.
