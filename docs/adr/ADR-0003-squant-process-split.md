# ADR-0003: SQuant Studio as a Separate, Untrusted Process

- **ADR ID:** `ADR-0003`
- **Status:** `ACCEPTED` for the decision in §2 item 1 (human owner, 2026-12-09, GitHub issue #104, TECHLEAD thread). §2 items 3 and 4 (the revisions of owner defaults 1 and 5) are **accepted by the Tech Lead, 2026-12-09**, together with the SPEC-0026 milestone name (M3 — SQuant processes), the frozen-codec constraint (§5.5) and the SPEC-0020 A5 tombstone (§8). **The design in §2 items 2–9 and §3–§11 is `PROPOSED`**, and so is the governance text in §12: none of it is in force until the owner approves it. The §12 text is applied byte for byte in a separate governance PR by the Tech Lead.
- **Convention:** follows `docs/adr/README.md`: status vocabulary, quoted proposed text, one decision per ADR.
- **Date:** 2026-12-09
- **Deciders:** human owner (the decision); Architect (design, this record); Tech Lead (SPEC-0026 changes, application of §12; directions of 2026-12-09 on `apps/squant`, `QNT` and PR #88, folded in below)
- **Amends (same PR):** `SPEC-0016` (A2), `SPEC-0009` (A3), `SPEC-0015` (A2), `SPEC-0018` (A2), and `ADR-0002` (superseding note *(s1)*).
- **Requests (not edits):** SPEC-0026, SPEC-0013, SPEC-0020, SPEC-0011. Each is listed with its exact ask in §8 and in the amendment that owns it.
- **Inputs:** issue #104 (owner decision and six defaults), issue #102 (errata), ADR-0001, ADR-0002, `crates/sentinel-core/src/shp1.rs` on `main` (read for §5), Tauri 2 and WebView2 documentation (cited in §9).
- **Stacking:** written on top of PR #103 (issue #102 errata). It uses the A2.1 / A1.1 text of that PR as its base.

---

## 1. Context

- Today's text (SPEC-0015 §4.9, SPEC-0016 §4.3, SPEC-0009 §4.9.1) runs SQuant inside the **main desktop process**, in two places:
  - the desktop Rust host builds the `WorkerPool`, the router and the `JupyterManager`;
  - the main WebView renders Studio and embeds the notebook iframes.
- SQuant is Sentinel's largest attack surface:
  - user code and third-party packages;
  - notebook HTML/JS outputs and widget front ends;
  - imported bundles;
  - an LLM assistant that reads untrusted text.
- Inside the main process, anything that takes over Studio's document or Rust code has the desktop's rights:
  - the Desktop-role `SHP1` credentials: vault ops, `datahub.*`, `provider.*`, `host.shutdown`;
  - the `squant.record_tag` signing oracle (SPEC-0009 A2.1 §4.8.1);
  - every Tauri command of the main window.
  A SQuant crash also takes the terminal down with it.
- **Tauri does not isolate windows of one app.** Capabilities scope commands by window **label**. Every registered app command "is allowed to be used by all the windows and webviews of the app" unless restricted. And "on Linux and Android, Tauri is unable to distinguish between requests from an embedded `<iframe>` and the window itself" (Tauri 2, *Capabilities*, §9 [T1]). A second window in the same app is therefore a weak boundary. On Linux, a notebook iframe embedded in the main window may be able to reach the main window's commands.
- **WebView2 isolates by user data folder (UDF).** "A WebView2 control shares its WebView2 session with any other WebView2 control that uses the same UDF", and each WebView2 session (UDF) runs its own browser process (*Manage user data folders*, §9 [W1]). Tauri derives the default webview data directory from the app `identifier` (*Configuration reference*, `identifier` / `localData`, [T2]). So a second Tauri app with its own identifier gets its own UDF, its own WebView2 browser process tree and its own storage.

## 2. Decision

1. **(Owner, binding.) SQuant Studio runs as its own app process and window, treated as untrusted.**
   - It talks to `sentinel-host` over `SHP1` as `ClientRole::Squant`, and only pulls data from the host.
   - It never runs inside the main desktop process.
2. **Code location: a new Tauri app, `apps/squant`** (Tech Lead direction, 2026-12-09). It is a separate executable with its own identifier, `tauri.conf.json`, capabilities, CSP and WebView2 UDF.
   - It consumes the UI kit and tokens of `apps/desktop/src/ui/**` and `apps/desktop/src/styles/**` **in place**, through a build alias, without copies (§6.2).
   - Its Rust crate `sentinel-squant-app` may depend on `sentinel-core` only (the `SHP1` codec).
3. **`sentinel-host` spawns the SQuant app.**
   - Its control channel is the child's own stdin/stdout. Each spawn gets a one-time 32-byte pairing key on stdin, used once in the standard `SHP1` handshake with role `squant`.
   - The named host endpoint refuses role `squant`. No argv, environment, file or `K_squant` carries the credential.
   - The app holds no vault session.
   - (§4.1. Revises default 1 — "launched by the desktop" — for the reason given there. **Accepted by the Tech Lead, 2026-12-09.**)
4. **Python pools run in a dedicated runtime process, `sentinel-squant-runtime`, spawned and supervised by `sentinel-host`.**
   - The pools are workers, kernels and notebook servers.
   - The runtime is a `[[bin]]` of `crates/sentinel-squant`, so S1 is unchanged.
   - It talks to the host over its own stdio channel with a new role, `squant_runtime`.
   - `squant.record_tag` moves to that role, so the MAC key and the tag oracle never leave the host ↔ runtime pair.
   - Pools never run in the SQuant app, in the desktop, or inside `sentinel-host`'s own process.
   - (§4.5. Revises default 5 — "pools run in `sentinel-host`" — keeping its intent: out of the desktop and out of the untrusted app, under host supervision. **Accepted by the Tech Lead, 2026-12-09.**)
5. **The `Squant` role op set** is health and LLM as today (default 2), plus SQuant data and Studio ops tunnelled through two new `SHP1` ops, `squant.call` and `squant.call_arrow`.
   - The host enforces a closed table of inner ops per role (§5).
   - No `vault.*`, `datahub.*`, `provider.*`, `identity.*`, `host.*` or `squant.record_tag`.
   - Arrow results larger than the JSON limit travel as **Arrow IPC files** in a host-owned, short-lived **result spool**, never as JSON.
6. **Approvals** (default 3, kept). Any change that widens what runs or what leaves the machine is a request from SQuant, approved in the main app's trusted UI.
   - The diff is recomputed by the runtime from host-held records. The desktop never renders it from strings the untrusted process supplied.
   - The decision is sent under the Desktop role and bound to a content hash (§4.3).
7. **Rendering** (default 4, kept).
   - Notebook editor frames and notebook/App views live only in the SQuant app.
   - `dot` apps keep rendering natively in the main launchpad.
   - The main WebView loads **no** loopback frame, so the main window's CSP gets **no** `frame-src`: D-CSP-1 is withdrawn for the main window (§4.4).
   - `QNT` in the main app becomes a launcher/focus command with an approval inbox; `WIDGETS` and `.NAME` stay main-app panels.
8. **Budget** (default 6, kept). The 600 MB Studio session ceiling now includes the SQuant app process tree and the runtime. The sub-budgets are re-split (§4.6). The 1,500 MB terminal budget is unchanged.
9. **In-flight work** (Tech Lead direction, confirmed here):
   - #82 (SPEC-0015 M1) and #83 (SPEC-0009 M1) continue unchanged.
   - #88 (SPEC-0016 M1) merges as the demo client inside `apps/desktop/src/widgets/squant/**`, with a fail-closed import-boundary test and a single `shared/host.ts` shell adapter.
   - A new SPEC-0016 milestone **M1.1** creates `apps/squant` and moves `studio/`, `help/`, `featured/`, `sqq/` into it (§7).

## 3. Trust boundary

Four parties. "Trusted" means its own code is relied on to enforce policy. "Untrusted" means its output and requests are validated by a trusted party.

| Party | Process(es) | Trust | Holds | Speaks |
|---|---|---|---|---|
| **Main desktop** | `sentinel-desktop` and its WebView2 tree (UDF of `dev.sentinel.terminal`) | Trusted UI; `ClientRole::Desktop` | `session_token`, `K_desktop` (SPEC-0026 §4.3.2); no server token, no MAC key, no SQuant pool | `SHP1` named endpoint as `desktop`; Tauri IPC to its own WebView |
| **`sentinel-host`** | `sentinel-host` | Trusted; the only vault holder (ADR-0001) | unlocked vault, record MAC key `K` (SPEC-0009 §4.8.1), `K_pair` of each child it spawned | `SHP1` server: named endpoint (`desktop`, `admin`) plus one stdio channel per spawned child |
| **SQuant runtime** | `sentinel-squant-runtime` (child of the host) | Trusted first-party Rust, **no WebView, no user code in-process** | the pools, `JupyterManager`, `KernelBroker`, notebook server tokens (minted here), the result spool writer, `RecordTagSource` over its channel | stdio channel to the host as `squant_runtime`; spawns the sandboxed Python processes (SPEC-0009) |
| **SQuant app** | `sentinel-squant-app` and its WebView2 tree (own UDF, identifier `dev.sentinel.squant`) | **Untrusted**; `ClientRole::Squant` | `K_pair` (memory only), the server token URLs it is handed for its own frames, Arrow result files it is handed | stdio channel to the host as `squant`; Tauri IPC to its own WebView; loopback iframes to the notebook servers |
| **Sandboxed Python** | workers, kernels, notebook servers (children of the runtime) | **Untrusted**, no role | a job/kernel nonce for host services; never a role key, never a vault secret | SPEC-0009 private channels to the runtime only |

The boundary that matters is the main desktop process: before the split, the SQuant document lived inside it. The SQuant runtime is trusted, but it never executes user code itself. User code runs only in the SPEC-0009 sandboxed children, and their untrusted output is copied before it is decoded (SPEC-0009 §4.2).

## 4. Design

### 4.1 Process, launch and pairing (owner default 1, revised; accepted by the Tech Lead, 2026-12-09)

**Who spawns the SQuant app: `sentinel-host`, on request from the desktop.**
- **Why not the desktop.** If the desktop spawned the app, the app would need either a named-endpoint credential that the desktop passes through (a second copy of a role key inside the desktop, which the split is meant to keep apart) or a desktop-relayed channel (the desktop parses every Squant frame).
- **Why the host.** When the host spawns the app, the app's control channel *is* an anonymous pipe pair the host created (its stdin/stdout). No name exists to squat, and no other process can open it.
- **Precedent.** Delivering the secret on stdin is the same mechanism SPEC-0026 §4.3.2 already uses for the host's own token. Rust `std::process::Command` sets it up with safe code, so the host's zero-`unsafe` rule (SPEC-0026 §3) holds.
- **The launch request.** The desktop asks with the Desktop-only op `squant.app.launch` (§5).

**Pairing protocol (step by step).**
1. The desktop sends `squant.app.launch { target? }` on its Desktop channel.
2. The host checks that no SQuant app child is alive. If one is, it sends that child `HostEvent::SquantAppCommand { command: "focus", target }` and replies `{ pid, state: "focused" }`.
3. The host generates `K_pair` (32 bytes, OS CSPRNG, `Zeroizing`) and spawns `<install dir>/sentinel-squant-app[.exe] --paired`:
   - stdin, stdout and stderr are pipes;
   - the environment is cleared except `PATH`, the OS profile variables WebView2 needs (`LOCALAPPDATA`/`APPDATA` on Windows, `HOME`/`XDG_*` on Linux) and `SENTINEL_SQUANT_PAIRED=1` (not a secret);
   - the argv carries no secret.
4. The host writes one line, `<64 lowercase hex of K_pair>\n`, to the child's stdin and keeps stdin open. Stdin is then the `SHP1` byte stream host → app, and stdout is the stream app → host. Stderr carries only structured, redacted logs.
5. The app reads that line into `Zeroizing<[u8; 32]>` before it creates any window or WebView, then runs the unchanged SPEC-0026 §4.3.2 handshake over stdio:
   - with `client_role: "squant"`;
   - with `K_role = HMAC-SHA256(K_pair, "sentinel-host-v1:role:squant")`.
6. The host accepts **exactly one** handshake on that channel. A second `Hello`, a role other than `squant`, a bad MAC or no `Auth` within 5 s closes the channel and kills the child (the host tracks its handle).
7. `K_pair` is never written to disk, never logged, never reused. It dies with the child process. The host zeroizes its copy once the handshake completes.

**What this proves, and to whom.** The host learns that the peer on this channel is the process it spawned and that it holds `K_pair`. That is the same thing as holding the channel, since no other process has it. The handshake exists so the `SHP1` code path stays identical (one auth implementation) and so an inherited handle that leaked to a grandchild cannot authenticate without `K_pair`.

**`K_squant`.** The `K_squant` derivation of SPEC-0026 §4.3.2 has no remaining user. The SQuant library no longer runs in the desktop (§4.5), and the SQuant app uses `K_pair`. The named endpoint refuses role `squant` (request X-16-A2-1 item 3).

**Second instance and impostors.**
- *Second instance.* A second `squant.app.launch` focuses the existing app (step 2). There is never a second paired app.
- *Unpaired start.* A user or another program may start `sentinel-squant-app` directly, without `--paired` or with an empty stdin. That copy has no channel to the host and cannot get one: the named endpoint refuses `squant`, and no `K_pair` exists for it. It therefore starts in **demo-only mode**, with the seeded demo client, the "Demo data" badge and no host access. This is the mode the M1.1 milestone ships before the host can spawn the app (§7).
- *Impostor.* An impostor gains nothing it could not get by starting any program: it has no role and no data.

**Lifecycle.**
- **Single instance:** above.
- **Focus on re-invoke:** step 2, plus the desktop call `AllowSetForegroundWindow(pid)` on Windows. Spike **S-SQ-3** checks the call; if the OS still refuses, the taskbar entry flashes.
- **Shutdown with the main app:**
  1. The desktop exits, so the host's stdin hits EOF and the host shuts down (SPEC-0026 §4.6.1).
  2. The host closes the app's and the runtime's stdin.
  3. Each child runs the same `stdin-eof-watchdog` pattern as the host and exits within 5 s.
  4. The runtime's own Python children die with it: Job Object `KILL_ON_JOB_CLOSE` on Windows, `PR_SET_PDEATHSIG` plus process-group kill on Linux (SPEC-0009 §4.1).
- **Orphans.** If the host is killed, the OS closes its pipe ends, and the EOF watchdog fires in both children. No child relies on the host's cooperation to die.
- **The host has no Job Object.** The host forbids `unsafe`, so it cannot put children in a Job Object. EOF is the only bound. Spike **S-SQ-2** checks it on Windows and Linux: kill the host with `TerminateProcess` / `SIGKILL`, and both children must exit within 5 s.

**Crash and restart.**
- *SQuant app crash.* The host sees the child exit and emits `HostEvent::SquantAppState { state: "exited" }` to the desktop. The launcher shows "SQuant Studio closed unexpectedly · Reopen".
  - The runtime is untouched: kernels keep running, and their sessions are released by the runtime's idle shutdown (SPEC-0009 §4.9.2).
  - Its pending approvals expire.
  - A reopen is a fresh spawn: new `K_pair`, new token URLs from `studio.lab.url`.
- *Runtime crash.* The runtime is restarted on the next `squant.*` op. Every server and kernel died with it (Job Object / process-group kill).
  - The SQuant app receives `studio.lab.server_closed` for every session and blanks its frames (SPEC-0016 §4.3.3, unchanged).
  - In-flight `squant.call`s fail with `RUNTIME_UNAVAILABLE`.
- *Host crash or restart.* The desktop supervisor restarts the host (SPEC-0026 §4.6.2). Both children are already gone (EOF). The desktop launcher shows the app as not running, and the user reopens it (`QNT`). No child reconnects by itself, because no channel or name survives.
- *Reconnect.* There is none. A channel is the life of one child.

**What the SQuant app may touch on disk.**
- Its own WebView2 UDF: Tauri's default data directory for identifier `dev.sentinel.squant`, `%LOCALAPPDATA%\dev.sentinel.squant\` on Windows and `~/.local/share/dev.sentinel.squant/` on Linux ([T2]).
- Files it is handed by the result spool (read once, §5.3).
- Nothing else by design. It has no `fs` plugin, no dialog plugin and no project-file access: project files are reached only through `studio.*` ops served by the runtime, and through each notebook server's Contents API inside the frame.
- **Honest limit.** The app is an ordinary same-user process. Native code inside it can read and write every file the user can. The split does not confine file I/O, for the app or for Python. The SPEC-0016 §4.9 data-file residual (owner-accepted until FU-ISO-1) is unchanged.

**Deep links, both ways.**
- *Main → SQuant.* `squant.app.launch { target }`, where `target` is one of:
  - `{ kind: "project", project_id, notebook? }`;
  - `{ kind: "app", name, version? }` (opens a `notebook`-kind app's App view);
  - `{ kind: "help", article? }`;
  - `{ kind: "featured" }`;
  - `{ kind: "sqq", text? }` (≤ 16 KiB).

  The host passes `target` to the app as `HostEvent::SquantAppCommand { command: "open", target }`. The app treats it as a request to open UI, never to run anything.
- *SQuant → main.* `squant.terminal.open { code, figi?, modifier? }` (Squant role):
  - `code` matches `^[A-Z][A-Z0-9_]{0,15}$` or `^\.[A-Z][A-Z0-9_]{0,31}$`;
  - `figi`, if present, is the canonical `FIGI:` form;
  - `modifier` is ≤ 256 bytes of `key=value` pairs.

  The host rate-limits it to 1 per second with a burst of 3 per app, then pushes `HostEvent::TerminalOpenRequested` to Desktop connections. The desktop opens one panel for a registered code and focuses its window. It never executes anything other than what typing that code would.

### 4.2 `QNT`, `WIDGETS`, `.NAME` in the main app

- **`QNT` becomes the SQuant launcher** (registration unchanged, still in the SPEC-0016 pack). Typing `QNT`:
  1. mounts the QNT launcher panel, or focuses it if one already exists on the page;
  2. calls `squant.app.launch` (or focus).
- **The launcher panel shows** the app state, as one of:
  - `Not running` · `Starting` · `Running` · `Closed unexpectedly` · `Not installed` (the app executable is missing next to the host) · `Host not running` (no Desktop channel);
  - in the M1.1 build: `Demo only`.

  It has **Open / Switch to SQuant Studio** and **Reopen** actions, and the **approval inbox** (§4.3).
- `QNT` never renders Studio, Help Center, Featured or a notebook frame in the main WebView.
- **`WIDGETS` and `.NAME` stay main-app panels.**
  - `dot` apps run through `squant.call` / `squant.call_arrow` (`studio.app.describe/run/output`) and render natively, as today.
  - A `.NAME` of a `notebook`-kind app shows a Statement, "This app opens in SQuant Studio", plus an **Open** action that deep-links `{ kind: "app", name }`. No iframe is mounted in the main WebView.
- **Help Center, Featured, SQQ Builder and SQQ Reference** move to the SQuant app (Tech Lead direction: `studio/`, `help/`, `featured/`, `sqq/` move).
  - **Main-terminal SQQ panel — owner decision Q2 (2026-12-09): yes, in a later milestone, SPEC-0016 M4.** The milestone is reserved in SPEC-0016 §8.1. Its registry command code is assigned when M4 is specified.
    - It reuses the moved `sqq/` module: M4 moves it from `apps/squant/src/sqq/` to `apps/desktop/src/widgets/squant/shared/sqq/`, the folder both apps already import (§6.2). Nothing is copied.
    - Queries run in the runtime through `squant.call` / `squant.call_arrow` with the **Desktop** role: `query.compile/explain/run` and `catalog.*` are served to Desktop (§5.2), and the clamps are those of SPEC-0016 §4.1.1 "Interactive query".
    - Results are drawn natively in the main app with the `dot`-app renderers (`Table` on the shared engine), Arrow through the spool.
    - No notebook, frame or bridge code enters the main app. `sqq/` imports only `ui/**`, `shared/**` and the typed client, which the import-boundary test allows for `shared/` once M4 extends its allow-list to the client.
    - Nothing in these amendments forbids it.
- Featured's **Example** link (open a built-in `.CODE`) becomes a `squant.terminal.open` deep link to the main app.

### 4.3 Approvals (owner default 3)

**Which approvals cross the boundary.** Each approval is one of two kinds:
- a *trust-boundary approval*: rendered and decided only in the main app;
- an *in-app gate*: the SQuant app's own UX, which protects the user from the assistant, not from the process.

The rule: **any write to a host-held record that can widen what runs, what it can reach, or what leaves the machine is a trust-boundary approval.** Everything the SQuant process can already do through the editor it controls is an in-app gate.

| Change | Today's control (SPEC-0016) | After the split |
|---|---|---|
| `studio.project.settings_set` of `[network]`, `[limits]`, `[sandbox] allow_subprocess`, `[assistant]` fields | native approval card | **trust-boundary** (main app) |
| `[as_of]` (Studio `as_of` selector) | the selector is the approval | **in-app**: a ceiling is never later than its fix instant (SPEC-0016 §4.1.1), so `as_of` widens nothing beyond "now" |
| schedules: `studio.schedule.set` / `remove`, re-pin after "target changed" | approval card | **trust-boundary** |
| drift **Approve** (record ← file) | drift card | **trust-boundary** |
| drift **Revert** (mirror ← record) | drift card | in-app (no record write) |
| tampered record **Approve** (fresh record from displayed values) | drift card | **trust-boundary** |
| tampered record **Revert** (restrictive defaults) | drift card | in-app: it writes exactly the restrictive defaults of `studio.project.create` |
| "Settings records failed verification" rows (re-approve, re-publish, re-import, re-trust, scheduler reset) | one card | **trust-boundary**, per row (the scheduler-state reset only narrows and stays in-app) |
| publish (`studio.app.publish`, incl. `allow_unverified`), `set_active`, `rollback`, `unpublish` | Publish dialog | **trust-boundary** (registry record writes) |
| bundle import review (every security field, schedules unticked) | import card | **trust-boundary** |
| trusted signers (re-trust a key) | card | **trust-boundary** |
| packages and overlays: `studio.env.{set_layers,add_package,remove_package,lock,provision}` | explicit action | **trust-boundary** (code from the package index will run) |
| `StudioContext` **Read** / **Edit** / **Run** gates (SPEC-0016 §4.8.1), assistant `screen_preview`, per-call `sample_data` consent, LLM egress manifest | host-rendered cards | **in-app**: the SQuant process can read, edit and run that project through its own editor. The gates protect the user from the assistant, and the record field `allow_data_samples` (trust-boundary) still bounds `sample_data` |
| `studio.lab.{interrupt,kill,stop}`, kernel restart | buttons | in-app |

**Request/approval protocol.**
1. **Request.** The SQuant app calls the ordinary op (for example `squant.call { op: "studio.project.settings_set", … }`).
   - The host stamps `caller_role = squant` and forwards it to the runtime.
   - For a trust-boundary change from caller `squant`, the runtime applies **nothing**. It validates the proposal (unknown keys rejected, fixed `as_of` ≤ clock, Kalshi hosts refused by `egress::validate_rule`, schedule grammar), then reads the current record through `read_record`.
   - It builds a **canonical approval document** (§5.4) holding `{ kind, scope, before, after, effects, widening_fields }` and stores it as a pending request:
     - `request_id` (128-bit random, hex);
     - `content_sha256` = SHA-256 of the canonical document bytes;
     - `created_at`, `expires_at` (10 min);
     - the caller's app instance id.
   - It returns `{ pending_approval: { request_id, content_sha256, expires_at } }` to the SQuant app.
   - It emits topic `approval.pending { request_id }`, which the host routes to Desktop connections only.
   - The same call from caller `desktop` with an already decided request (step 3) applies. A Desktop-role caller cannot use the bypass path for a Squant-originated request.
2. **Display, main app only.** The desktop fetches `approval.get { request_id }` (Desktop-only inner op), and the runtime returns the canonical document itself. The desktop renders it with **its own** labels for every field id (a closed label table in desktop code). Free-text values are shown as quoted text with `textContent` and length caps (host names, paths, schedule ids, package names): 256 bytes each, 50 rows, with "… n more" beyond that. They are labelled "requested by SQuant Studio".
   - **No display string from the SQuant process is rendered.** The SQuant app supplies only the proposal values. The runtime derives `before` from the record and `effects`/`widening_fields` from its own rules.
   - The card shows the first 8 hex digits of `content_sha256`. The SQuant app shows the same 8 digits on its "Waiting for approval in Sentinel" state, so the user can match the two.
3. **Decision.** `approval.decide { request_id, content_sha256, decision: "approve" | "reject" }` (Desktop-only inner op). The runtime checks four things:
   1. the request exists, has not expired and is not yet decided (**single use**);
   2. `content_sha256` equals the stored one;
   3. the record's current tag-verified body still equals `before` (otherwise `STALE`: nothing is applied, and the SQuant app must re-request);
   4. for an approval, the write goes through `write_record` from the **stored** document's `after`, never from a new proposal.

   Then it emits `approval.resolved { request_id, outcome: "applied" | "rejected" | "stale" | "expired" }`, routed to both roles.
4. **The SQuant UI learns the outcome** only from `approval.resolved`. It re-reads the state with `studio.project.settings_get`, so it never trusts its own optimistic copy.

**Replay and confused-deputy protection.**
- `request_id` values are random and single-use; a decided or expired id returns `NOT_FOUND`.
- The decision binds the hash of the exact document shown. The document is built by the runtime from the record plus a validated proposal.
- The `STALE` check prevents approving a diff against a record that changed in between.
- The desktop never forwards SQuant-supplied text as an instruction. Approval is a separate Desktop-role op that only the main window's UI code calls, after a user click on a native button. There is no keyboard default: focus starts on **Reject**.

**Spam.**
- At most 5 pending requests per app instance, and at most 1 new request per 2 s; beyond that, `RATE_LIMITED`.
- Identical `content_sha256` values are collapsed into one inbox row.
- The inbox shows a count in the `QNT` launcher. Request X-16-A2-2 item 4 adds an optional titlebar badge. The inbox never steals focus or opens a modal.

### 4.4 Rendering, CSP and the bridge (owner default 4)

- **Notebook frames, App views (Voilà) and the `sentinel.bridge.v1` bridge** terminate in the SQuant app's WebView. The SPEC-0016 §4.3.3 frame element, frame guard, heartbeat and token handling are unchanged in substance; only the hosting document moves.
  - `JupyterHostConfig.frame_ancestors` and page-config `sentinelParentOrigins` name the SQuant app's origins: `http://tauri.localhost` and `tauri://localhost`, plus the M1.1 dev server origin in debug builds.
  - **Note.** Both Tauri apps serve from the same origin *string*. Origin equality is not the boundary; the process and the separate UDF are (§1, [W1]). The main window has no `frame-src`, so it can embed no loopback frame at all.
- **Main window CSP: unchanged.** It stays the SPEC-0020 A4.1 string, with no `frame-src`, so frames fall back to `default-src 'self'` and no loopback page can load in the main WebView. **D-CSP-1 is withdrawn for the main window** (request X-16-A2-2 item 1).
  - This is a real security gain over the approved ADR-0002/SPEC-0015 plan. The static `frame-src http://127.0.0.1:*` residual of SPEC-0009 §4.9.8 no longer touches the trusted window. Together with the Linux iframe/IPC limitation of [T1], the trusted window can no longer host a frame that might reach its commands.
- **SQuant window CSP** (owned by SPEC-0016, in `apps/squant/src-tauri/tauri.conf.json`; applied by M1.1 without `frame-src`, and by M3 with it):
  ```
  default-src 'self'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; frame-src http://127.0.0.1:*; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'
  ```
  - `frame-src http://127.0.0.1:*` appears only from M3 on.
  - It has no `'wasm-unsafe-eval'`: the SQuant app loads no Perspective. Its `Table` previews use the kit `DataTable` with ≤ 1,000 rows, and SQQ Builder previews ≤ 100 rows.
  - `devCsp` is the same string with `style-src 'self' 'unsafe-inline'`, following the SPEC-0020 Q3 rule.
- **SQuant capabilities.**
  - Exactly one capability file, for window label `squant`, with the five window-chrome permissions of SPEC-0020 §4.2.
  - The app's own commands: `squant_control`, `squant_arrow`, `squant_events`, `squant_events_close`, `squant_terminal_open`, `squant_app_info`.
  - No `remote` URL, no `fs`/`shell`/`dialog`/`http`/`opener` plugin.
  - [T1] says that on Linux an iframe may be able to reach these commands. If so, frame script gets at most Squant-role ops. Spike S-M3-3 is extended to record the result on Windows **and** Linux.
- **Second-window chrome.** The SQuant window uses `decorations: false` and the SPEC-0020 titlebar, window controller and tokens once SPEC-0020 exports them from the UI kit (request X-16-A2-2 item 2). Until then it uses native decorations; the swap is automatic at the milestone that sees the export.

### 4.5 Where the pools run (owner default 5, revised; accepted by the Tech Lead, 2026-12-09)

**Chosen: a third process, `sentinel-squant-runtime`, spawned by `sentinel-host`.** It is a `[[bin]]` of `crates/sentinel-squant`, and its composition root is `crates/sentinel-squant/src/runtime/**`. Reasons for not loading `sentinel-squant` into `sentinel-host`:
1. **S1 and ADR-0001.** SPEC-0026 §4.1 forbids `sentinel-host → sentinel-squant`, directly or transitively, and §3 lists "running SQuant Python workers inside `sentinel-host`" as a non-goal. A binary inside `sentinel-squant` changes no edge: the crate still depends only on `sentinel-core`.
2. **`unsafe`.** The host forbids `unsafe` (SPEC-0026 §3; X-09-A2-4). SPEC-0009 needs reviewed `unsafe` in `src/sys/**` for:
   - the restrictive process DACL;
   - the Job Object at creation;
   - the handle list;
   - `socketpair`;
   - `WSADuplicateSocketW`.
3. **Least privilege of the vault holder.** The runtime decodes untrusted Arrow from workers, mints notebook tokens, runs `uv` and holds per-server broker keys. None of that belongs in the process that holds the unlocked vault and `K`. A runtime crash must not lock the vault or stop ingestion.
4. **Simpler tag oracle.** With the runtime as a host child on a private channel, `squant.record_tag` is served **only** to role `squant_runtime`:
   - the Desktop role loses it;
   - the key `K` never leaves the host;
   - no client on the named endpoint can obtain a tag.

   So the "compromised desktop can forge tags" residual of SPEC-0009 A2.1 is replaced by "native code that takes over the runtime process or reads the host's memory", with one honest limit for a compromised desktop (§4.5.1). The runtime hardens itself at start (`sys::harden_current_process`, SPEC-0009 A3: the restrictive process DACL on Windows, `PR_SET_DUMPABLE 0` on Linux); spike S-M2-17 is retargeted to this process, which has **no WebView** (its main uncertainty).
5. **The owner's intent is kept.** Pools run neither in the SQuant process nor in the desktop. They run under the host's supervision, and the host's G1 role (one place that composes data, keys and runtime) holds.

#### 4.5.1 Record-tag threat model (option B in the three-process world)

**Who may call `squant.record_tag`.**
- Exactly one caller: the SQuant runtime, as role `squant_runtime`, on the private stdio channel that `sentinel-host` created when it spawned that runtime.
- The host refuses the op on every other channel and for every other role (`FORBIDDEN_ROLE`, before the handler runs): the named endpoint (`desktop`, `admin`) and the SQuant app's channel (`squant`).
- The handler is unchanged from SPEC-0009 A2.1 as merged. It computes `HMAC-SHA-256(K, M)` from the request fields, with `M` built by `sentinel_core::shp1::record_mac_input()` and checked against the golden vector. It creates the key single-flight, and only when the vault entry is not found. `K` never leaves the host, and nothing is logged but the type and scope.

**Does the Desktop role lose the op? Yes.**
- **Reason.** After the split, no code in the desktop reads or writes a record:
  - the composition root that installs a `RecordTagSource` moves to the runtime (SPEC-0015 M3);
  - the desktop changes a record only through `approval.decide`, which the runtime applies with its own tags.
- **Desktop has no remaining need.** Keeping the op on Desktop would leave a tag oracle in the process with the widest attack surface: the main WebView and its many panels.
- **Passages that said "Desktop role only", and how each changes:**
  - SPEC-0009 A2.1 header **TL-1** ("a new Desktop-role-only SHP1 op") is amendment history; it is superseded by the SPEC-0009 A3 "Tag oracle" bullet.
  - SPEC-0009 A2.1 header **Tech Lead rule** ("refused for the `Squant` and `Admin` roles") is history; under A3 it is refused for `Desktop`, `Squant` and `Admin`.
  - SPEC-0009 §4.6 **X-09-A2-3 item (2)** ("role **Desktop only**") is amended in place to "role **`SquantRuntime` only**". So are its SPEC-0026 targets, as merged in #103:
    - **(a)** the §4.3.4 op-table row (`Desktop` → `SquantRuntime`);
    - **(b)** the §7 "RBAC Isolation" criterion (`Desktop`, `Squant` and `Admin` all get `FORBIDDEN_ROLE`; the `SquantRuntime` client gets the golden-vector tag);
    - **(d)** the §4.3.2 note (the desktop-backed `RecordTagSource` is withdrawn, together with `K_squant`);
    - **(e)** the `ControlOp` roles in `shp1.rs` (`SquantRuntime` only, with the new `ClientRole::SquantRuntime` variant).

    Target (c) (the `_sentinel*` vault rows and single-flight creation), the `record_mac_input()` builder and the golden vector are unchanged.
  - SPEC-0009 §4.6 **X-09-A2-3 item (3)** (desktop composition root) is amended in place to the runtime's composition root.
  - SPEC-0009 §4.8.1 **op bullet** ("role `Desktop` only") is amended in place.
  - SPEC-0009 §4.8.1 **"Who can call it"** is replaced; the A2.1 text is struck through as the record.
  - SPEC-0009 §4.8.1 **"What this protects"** is re-derived as below.
  - SPEC-0009 §4.9.8 **"Policy integrity"** and **"Same-user native code"** have their desktop routes replaced by runtime routes.
  - SPEC-0015 A1.1 **TL-1** and the §8 M3 row: the source moves to the runtime.
  - SPEC-0016 §4.9 parenthesis "a process that cannot reach its Desktop-role op cannot forge one; the desktop process itself can" is amended in place.
  - ADR-0002 §3 (e1) and §8.4 (e1) get note (s1) and the substitution of §12.6.
  - The SPEC-0026 requests: X-09-A2-3 item 2 asked SPEC-0026 for a Desktop-only op. **X-15-A2-1 item 3 replaces that role** before anything is applied. SPEC-0026 on `main` does not contain the op yet, so nothing on `main` changes.

**What the tags protect, and what not, per attacker.** An attacker "can forge" when it can make the runtime accept a record body nobody approved.

| Attacker | Can it obtain a tag? | What it can do to policy state | What stops it / residual |
|---|---|---|---|
| **On-disk tampering** (any write to a record file without a tag: DuckDB `COPY … TO`, a pyarrow write, another program, a restored backup) | no | rewrite or delete a record file | detected on the next read: `PolicyTampered`, nothing runs until re-approved. Residuals: **rollback** to an older validly tagged record of the same scope; **denial of service** (a project is blocked until re-approved) |
| **Sandboxed Python, pure** | no: it holds no channel name, no `K_pair`, no inherited host handle (SPEC-0009 §4.9.4); `/proc/<pid>/fd` of other PIDs is denied (§4.8) | on-disk tampering only, through native library file I/O | as above |
| **Sandboxed Python, native code** (C extension, `ctypes`) | only by taking over the runtime or the host. On Linux, Yama `ptrace_scope ≥ 1` stops a kernel or worker from attaching to its ancestors (runtime, host, desktop). On Windows, the runtime's restrictive DACL (SPEC-0009 #48, spike S-M2-17) and the host's (X-09-A3-2) stop `OpenProcess` for memory access | on-disk tampering; with an unprotected runtime or host on Windows, read `K` or drive the channel | residual "Same-user native code" (owner-accepted until FU-ISO-1). The protection is complete on Windows only once S-M2-17 is positive and X-09-A3-2 is applied |
| **Compromised SQuant app** (its document, a frame, or native code in it) | no: role `squant` is refused the op; it cannot reach the runtime's channel. As native code it is a sibling of the runtime (both are host children): Yama stops it on Linux, the DACLs on Windows | create approval requests (rate-limited), which change nothing until the main app approves a runtime-built diff; on-disk tampering | as above; the Windows protection of the host needs X-09-A3-2 |
| **Compromised desktop** (its WebView document or its Rust) | **not through the protocol**: the Desktop role is refused the op. Native code in the desktop is an **ancestor** of the host and the runtime, so on Linux Yama 1 does **not** stop it from attaching. The runtime therefore makes itself non-dumpable at start (`PR_SET_DUMPABLE 0`, SPEC-0009 A3 `sys::harden_current_process`), and X-09-A3-2 asks the same for the host. On Windows the DACLs apply | approve any pending request, and decide nothing else; on-disk tampering | **Honest limit.** The user types the vault passphrase into the desktop (`vault.unlock` is sent from the desktop). A compromised desktop can capture it, decrypt the vault file from disk and read `K`. **Against a compromised desktop, the tags hold only until the user next unlocks the vault in it.** No design that keeps the passphrase entry in the main app closes this. It is recorded, not mitigated |
| **Compromised runtime** | **yes**: it holds the channel | tag any body (the oracle) | none: the runtime is a trusted component. It runs no user code and decodes worker output only after copying it (SPEC-0009 §4.2). Its memory is protected by #48 (Windows) and `PR_SET_DUMPABLE 0` (Linux) |
| **Compromised `sentinel-host`** | holds `K` | everything | none; it is the vault holder (ADR-0001) |

**Consequences, traced.**
- **SPEC-0015's "host compiles, workers execute".** "Host" now means the runtime, which builds `WorkerPool`, `build_router`, host services `query` and `catalog`, and every Wave 6 `register`.
  - The desktop builds **no** `WorkerPool`. Its `squant_control` / `squant_arrow` / `squant_events` commands become proxies over its Desktop `SHP1` channel to `squant.call` / `squant.call_arrow` / `HostEvent::SquantEvent`.
  - `sentinel-desktop` loses its `sentinel-squant` edge in `tools/check_deps.py` (SPEC-0015 M3).
- **`RecordTagSource`** (SPEC-0009 §4.8.1) is implemented by the runtime over its channel (op `squant.record_tag`, role `squant_runtime`).
- **Configuration.** The runtime asks the host for `SquantHostConfig` (`squant.runtime.config`, role `squant_runtime`): roots, read-only data paths from `sentinel-storage`'s `read_only_descriptors()`, the `uv` sidecar path.
- **Watchlists.** `WatchlistSource` is implemented over the channel (`squant.watchlist.members`), because the runtime cannot link `sentinel-storage`.
- **SPEC-0009 §4.9.2 listening socket and broker** are bound and held by the runtime, exactly as written; only the process name changes.
- **How the SQuant window reaches `http://127.0.0.1:<port>`.** Directly, from its iframe.
- **Token delivery path.** `studio.lab.url` → runtime → host (stdio frame) → SQuant app (stdio frame) → SQuant WebView (Tauri IPC) → `iframe.src`.
  - It never passes through argv, environment, files or logs.
  - The host treats every `squant.call` payload and result as opaque: it logs op name, role, size and outcome only (request X-16-A2-1 item 8).
  - The token never reaches the main desktop.
- **SPEC-0013 G1.** `SquantParseEngine` cannot run in the SQuant runtime (`sentinel-extract` depends on `sentinel-squant`; the reverse edge would be a cycle) or in the host (transitive edge). Request X-09-A3-1 asks SPEC-0013 to adopt the same pattern: a `[[bin]]` of `crates/sentinel-extract` spawned by the host, with the same `squant_runtime`-style channel for `SandboxRoots` and `RecordTagSource`.
- **When the runtime starts.** **Start rule (owner decision Q3, 2026-12-09).** `sentinel-host` starts the runtime **at host boot only when at least one approved schedule is enabled**, and otherwise on the first `squant.*` op of a session.
  - **Approved** means the schedule is in a project's `ProjectPolicy` record and that record passes `read_record` (tag verified). Only an approval writes it (SPEC-0016 §4.1, §4.17).
  - **Enabled** means that schedule's `enabled` field in the record is `true`. The field is new, with default `true`. Setting it either way is a `studio.schedule.set` change, so a trust-boundary approval when it comes from the SQuant app.
  - **How the host knows at boot.** The host never reads record bodies. The runtime keeps a boot hint in the host's own state with `squant.runtime.boot_hint { start_at_boot: bool }` (role `SquantRuntime`; X-15-A2-1 item 6), and the host reads it at boot.
    - The runtime recomputes the hint whenever it starts, and after every applied schedule change, project deletion or record re-approval. The hint is `true` iff at least one schedule is approved and enabled. A record that fails verification counts as no schedule.
    - The hint is **not trusted for safety**. A stale `true` only starts an idle runtime. A stale `false` only delays schedules to the first SQuant use, as before. Every dispatch still verifies the records (SPEC-0016 §4.6).
  - **Last enabled schedule disabled while the runtime runs.** The runtime sets the hint to `false`, so the next boot starts it lazily again. The running runtime keeps running until the host exits: there is no idle shutdown, so no in-flight call or kernel is cut. The scheduler simply has nothing to dispatch.
  - **Budget.** A runtime started at boot with no SQuant window open is idle (≈ 30 MB). Its RSS counts toward the terminal's 1,500 MB budget, not the Studio 600 MB budget (§4.6).

### 4.6 Budget (owner default 6)

The 600 MB ceiling of one Studio session now covers every process the session adds:

| Component (metric: SPEC-0009 §5.1 private bytes; Linux `RssAnon + RssShmem`) | Sub-budget | Basis | Measured by |
|---|---|---|---|
| SQuant app base: `sentinel-squant-app` + its whole WebView2 tree with Studio open on a project, no notebook frame | **≤ 130 MB** | owner estimate 100–150 MB (spike S-M1.1-1) | SPEC-0016 M1.1 (demo), M3 (end-to-end) |
| `sentinel-squant-runtime` process (Rust only; excluding its children) | **≤ 30 MB** | replaces the former "host growth ≤ 20 MB" | SPEC-0015 M3 |
| `jupyter_server` (Studio role, ≥ 1 kernel) | **≤ 110 MB** (was 130) | 92 MB idle, 96–101 MB with a kernel (RSS, 2026-12-08) | SPEC-0009 M2 |
| first kernel, fixture workload | **≤ 150 MB** (idle ≤ 80) | unchanged | SPEC-0009 M2 |
| notebook frame: increase of the SQuant app's WebView2 tree when the fixture notebook opens | **≤ 170 MB** (the former 300 MB "frontend" included the main WebView's growth) | spike S-M3-1 | SPEC-0016 M3 |
| headroom | 10 MB | — | — |
| **Studio session total** | **≤ 600 MB** (unchanged) | | SPEC-0016 M3 |

- **Each additional kernel ≤ 150 MB**, unchanged (≤ 1,050 MB at the 4-kernel cap).
- **Stricter sub-budgets, unchanged total — owner decision Q1 (2026-12-09): accepted.** The split above stands and the total stays 600 MB. The final numbers are set by measurement: if S-M1.1-1 or S-M3-1 measures a component above its line, the Architect returns to the owner with the numbers. No sub-budget or total is raised silently.
- **Measurement.** SPEC-0009 §5.1, unchanged except the process set:
  - *SQuant app base* is the sum over `sentinel-squant-app` and every `msedgewebview2.exe` descending from it, sampled 60 s after Studio opens with the fixture project and no notebook. There is no baseline subtraction: these processes do not exist before `QNT`.
  - *Notebook frame* is the increase of that same sum when the fixture notebook opens.
  - *Runtime* is its own PID.
  - Server and kernel are as before.
  - Three passing runs on Windows, literal values in the PR.
- **Main app, 1,500 MB:** unchanged, measured without SQuant as before.
  - The main WebView no longer hosts Studio (its < 40 MB heap growth moves out).
  - The launcher panel must add < 5 MB of WebView heap (SPEC-0016 A2 criterion).
  - When the runtime runs only for main-app `dot` apps or for schedules (no SQuant window, including a runtime started at boot under the Q3 rule of §4.5), its RSS and its workers count toward the terminal like the former in-process pool did (SPEC-0009 §5 worker line).

## 5. `SHP1` surface (what the frozen codec allows)

Read from `crates/sentinel-core/src/shp1.rs` on `main`:
- `Shp1Header` (20 bytes) and the seven `FrameKind`s are frozen.
- The only flag is `SHP1_FLAG_BINARY_SECRET`, accepted only on `ControlReq`.
- Payloads are UTF-8 JSON, ≤ 4 MiB.
- `ControlRequest { op: String, payload }`; `ControlOp` is an enum whose doc says "Later milestones may add ops; an existing op string never changes".
- `ClientRole` is `Desktop | Squant | Admin` (serde `lowercase`).
- `HostEvent` is a `#[serde(tag = "event")]` enum. SPEC-0026 §0.5.1 says "later milestones add ops and DTO variants but never change the header, a frame kind or an existing field or name".

Every proposal below is a new op string, a new enum variant or a new DTO. No header, frame kind, flag, ceiling, `request_id` rule or existing name changes (**Tech Lead constraint, 2026-12-09: the frozen codec does not change**); §5.5 checks every flow against `shp1.rs` frame by frame. The only rules beyond the codec are **host-side policy** (which role a channel accepts, the inner-op table, queue bounds), marked **(policy)**.

### 5.1 New and changed `ControlOp`s (request X-16-A2-1, X-15-A2-1)

| Op | Roles | Payload → result |
|---|---|---|
| `squant.call` | `Desktop`, `Squant` | `{ op, payload_json }` (inner op name ≤ 64 bytes; `payload_json` ≤ 256 KiB string) → `{ result_json }` (≤ 1 MiB) |
| `squant.call_arrow` | `Desktop`, `Squant` | same request → `{ spool: SpoolRefDto }` (§5.3) or `{ result_json }` |
| `squant.spool_release` | `Desktop`, `Squant` | `{ spool_id }` → `{}` |
| `squant.app.launch` | `Desktop` | `{ target? }` → `{ pid, state }` |
| `squant.app.status` | `Desktop` | `{}` → `{ state, pid?, pending_approvals }` |
| `squant.terminal.open` | `Squant` | `{ code, figi?, modifier? }` → `{}` (rate-limited, §4.1) |
| `squant.record_tag` | **`SquantRuntime` only** (was `Desktop` only, SPEC-0009 A2.1) | unchanged payload |
| `squant.runtime.config` | `SquantRuntime` | `{}` → `SquantHostConfigDto` |
| `squant.watchlist.members` | `SquantRuntime` | `{ name }` → `{ figis }` |
| `squant.event.publish` | `SquantRuntime` | `{ topic, payload_json }` → `{}`; the host fans it out per the topic table (§5.2) |
| `squant.work.next` | `SquantRuntime` | `{ max: 1..=8 }` → `{ items: [WorkItemDto] }` (long poll, ≤ 25 s; §5.5) |
| `squant.work.result` | `SquantRuntime` | `{ work_id, result_json? \| spool? \| error? }` → `{}` (§5.5) |
| `llm.list_profiles`, `llm.plan`, `llm.stream`, `llm.complete_structured`, `llm.cancel` | **+ `SquantRuntime`** (Squant keeps them, default 2) | unchanged; both roles share the `Squant` daily sub-ledger and the `role:squant` audit tag |

- **New `ClientRole::SquantRuntime`** (`"squant_runtime"`) is a new variant, accepted only on the stdio channel of a runtime the host spawned. `ClientRole::Squant` is accepted only on the stdio channel of a SQuant app the host spawned. **(policy)** The named endpoint refuses both.
- **New `HostEvent` variants:**
  - `SquantEvent { topic, payload_json }`, routed per §5.2;
  - `SquantAppCommand { command: "focus" | "open", target? }`, to the app only;
  - `SquantAppState { state }`, to Desktop only;
  - `TerminalOpenRequested { code, figi?, modifier? }`, to Desktop only.

  `HostEvent` today is pushed to Desktop connections only (SPEC-0026 §4.6.1). The request adds the per-variant audience.
- **Runtime channel: pull, not push** (replaces the first draft's "bidirectional channel", in which the host sent `ControlReq` frames). The runtime is an ordinary client: it fetches forwarded calls with the long poll `squant.work.next` and returns results with `squant.work.result`. The host never sends a `ControlReq`, so no direction rule changes (§5.5).

### 5.2 Inner-op classification (every control op and topic of SPEC-0015/0016/0018)

The host enforces this closed table on `squant.call` / `squant.call_arrow` by role: an inner op absent for the caller's role is `FORBIDDEN_ROLE`. The table is the constant `SQUANT_INNER_OPS` in `sentinel_core::shp1` (owned by SPEC-0026), mirrored as data so the host never parses a payload. The runtime applies the per-role behaviour (clamps, requests) from the host-stamped `caller_role`.

Legend:
- **S** = served to Squant as is;
- **S+c** = served with the stated clamp;
- **R** = from Squant it becomes an approval request (§4.3); from Desktop with a decided request it applies;
- **D** = Desktop only;
- **—** = removed or not exposed.

| Inner op / topic (owner spec) | Squant | Desktop | Note |
|---|---|---|---|
| `query.compile`, `query.explain` (0015) | S+c | S | ceiling = dispatch instant (SPEC-0016 §4.1.1 "Interactive query"); `E305` above it |
| `query.run` (0015, Arrow) | S+c | S | same clamp; Arrow via spool; ≤ 512 MiB per result |
| `catalog.fields`, `catalog.datasets`, `catalog.functions` (0015) | S | S | read-only, no user data |
| `catalog.watchlist` (0015) | S | S | read-only member list |
| `studio.project.{list,open,tree,settings_get}` (0016) | S | S | |
| `studio.project.create`, `create_from_example`, `rename` | S | S | create writes the restrictive defaults; nothing widens |
| `studio.project.delete_to_trash` | S | S | to the OS trash; recoverable (a compromised process could already delete files natively) |
| `studio.project.settings_set` | S (`[as_of]` only) / R (other security fields) | R-apply | §4.3 table |
| `studio.policy.{drift_get, drift_revert, tampered_revert}` (0016 A2, new names) | S | S | narrowing or no record change |
| `studio.policy.{drift_approve, tampered_approve, reset_row_resolve}` (0016 A2) | R | R-apply | |
| `studio.notebook.{list,read,apply_ops,rename,create_from_template,import_ipynb}` | S | — | project files; `import_ipynb` executes nothing |
| `studio.vcs.{status,commit,log,diff,restore,tag}` (0016 A2, names for §4.2) | S | — | |
| `studio.env.status` | S | S | |
| `studio.env.{set_layers,add_package,remove_package,lock,provision}` | R | R-apply | packages run code; `lock` contacts the index |
| `studio.examples.{list,get}` | S | S | |
| `studio.query.{list,read,save}` | S | — | |
| `studio.lab.{open,open_app,url,verify,stop,kernels,interrupt,kill}` | S | — | `url` returns a token URL to its own caller only; the main app never opens frames |
| `studio.app.{list,describe}` | S | S | |
| `studio.app.run`, `studio.app.output` (Arrow) | S | S | runs under the registry record's policy; `allow_subprocess` false |
| `studio.app.{publish,set_active,rollback,unpublish}` | R | R-apply | registry writes |
| `studio.schedule.list` | S | S | |
| `studio.schedule.{set,remove}`, re-pin | R | R-apply | |
| `studio.bundle.export` (0016 A2 name) | S | — | writes a file the user picks inside the app; secret-pattern refusal unchanged |
| `studio.bundle.inspect` | S | S | parse + hash + signature check, no install |
| `studio.bundle.import` | R | R-apply | the review card is the approval |
| `studio.trust.{list}` / `studio.trust.{add,remove}` | S / R | S / R-apply | |
| `approval.get`, `approval.list`, `approval.decide` (new) | — | **D** | §4.3 |
| `assistant.*` (0018: `profiles`, `send`, `cancel`, `tool_result`) | S | — | runs in the runtime; `llm.*` from the runtime under the Squant sub-ledger |
| topic `studio.job.started\|progress\|log\|finished` | to the caller that started the job | same | |
| topic `studio.schedule.due` | S | S | |
| topic `studio.lab.server_closed` | S | — | |
| topic `assistant.stream` | to the caller | — | |
| topic `approval.pending` | — | D | |
| topic `approval.resolved` | S | S | |
| SPEC-0009 host services `query`, `catalog`, `backtest`, `llm` | — | — | worker → runtime only (SPEC-0009 §4.7); never on `SHP1` |
| `vault.*`, `datahub.*` (incl. `request_snapshot`), `provider.*`, `identity.*`, `quota.*`, `host.shutdown`, `llm.update_config`, `squant.record_tag` | — | (Desktop as SPEC-0026; `record_tag` → `SquantRuntime`) | never Squant |

### 5.3 Arrow results: the result spool (S3/D4)

- `SHP1` payloads are JSON only, so a binary Arrow stream cannot travel in a frame without the codec changing. The runtime therefore writes each Arrow result as an **Arrow IPC stream file** `<squant_home>/state/spool/<caller_instance>/<spool_id>.arrows`:
  - `spool_id` is 128-bit random;
  - the directory is user-only (0700 / user-only ACL);
  - the file is written to a temp name and renamed.
- The reply carries `SpoolRefDto { spool_id, path, byte_len, sha256, rows, expires_at }`.
- The caller's Rust side (desktop or SQuant app):
  1. opens the file;
  2. checks `byte_len` and `sha256`;
  3. memory-maps it, or reads it once;
  4. hands the bytes to its WebView as a `tauri::ipc::Response` (binary, as SPEC-0015 `squant_arrow` does today);
  5. calls `squant.spool_release`.
- **No shared-memory handle crosses a process.** The file outlives no job: it is deleted on release, 60 s after creation, on the caller's disconnect, and at runtime start.
- **Limits and back-pressure:**
  - ≤ 512 MiB per result (SPEC-0009 §4.2 caps the worker side at 2 GiB / `max_ram_mb`);
  - at most 4 unreleased results and 1 GiB per caller instance; beyond that, `squant.call_arrow` returns `BUSY` until the caller releases;
  - 8 concurrent `call_arrow` per caller.
- The spool lies under `<squant_home>/state/`, which SPEC-0009 §4.8 already read-denies to every sandboxed profile, so no SPEC-0009 code changes (SPEC-0009 A3).
- **Cost.** A 4.58 MB result is copied once more than before. That is well inside the SPEC-0016 §5 render budgets (300 ms / 500 ms), and the SPEC-0009 < 8.33 ms shm budget is a worker ↔ runtime figure, unaffected.

### 5.4 Canonical approval document

UTF-8 JSON with sorted keys, no whitespace, integers only (sizes and limits) and RFC 3339 UTC instants:

```
{ "v": 1, "kind": <"project_settings"|"schedule"|"drift_approve"|"tampered_approve"|"publish"|"registry_change"|"bundle_import"|"trust"|"env_change">,
  "scope": <record scope, SPEC-0009 §4.8.1 grammar>, "before": {…}, "after": {…},
  "effects": [<effect ids>], "widening_fields": [<field ids>], "created_at": …, "expires_at": … }
```

`content_sha256` = SHA-256 of exactly these bytes. Field ids and effect ids come from closed lists in SPEC-0016 A2 §4.17, so the desktop's label table covers each of them.

### 5.5 Frame-by-frame check against `shp1.rs` (Tech Lead constraint: the codec does not change)

**What the codec validates**, read on `main` (`crates/sentinel-core/src/shp1.rs`):
- **`Shp1Header::decode`** checks five things:
  - `magic == "SHP1"`;
  - `version == 1`;
  - the kind is one of the seven `FrameKind`s;
  - `flags` has no bit but `SHP1_FLAG_BINARY_SECRET`, and that bit only on `ControlReq`;
  - `payload_len` ≤ the per-kind ceiling of `FrameKind::max_payload_len`: 4 MiB, except 256 KiB for `DataHubEnvelope` and 64 KiB for a binary-secret frame.
- **`request_id` rule** (`FrameKind::request_id_rule`): non-zero for `ControlReq`, `ControlResp` and `LlmStreamEvent`; zero for `DataHubEnvelope`, `Heartbeat` and `HostEvent`; any value for `Error`.
- **`check_handshake`:** before authentication, only JSON `ControlReq`, `ControlResp` or `Error`, each ≤ 1 KiB.
- **`decode_payload`:** the length matches, and JSON is UTF-8.
- **Payload DTOs:**
  - `ControlRequest { op, payload }` is `deny_unknown_fields`;
  - `ControlResponse { op, payload }`;
  - `HostEvent` is a closed `#[serde(tag = "event")]` enum, so a new event is a new variant.
- **What the codec does not check:** **direction**. That `ControlReq` is the client's frame and `HostEvent` the host's is SPEC-0026 text, enforced by each side's reader. This design keeps those directions exactly: **the host never sends `ControlReq`, and no client ever sends `HostEvent`, `Heartbeat` or `DataHubEnvelope`.**

**Runtime channel: pull model, no host-initiated requests.** This replaces the "bidirectional channel" of the first draft, which needed the host to send `ControlReq`. The runtime is an ordinary client, and work is fetched with a long poll.

| Step | Frame (sender → receiver) | `request_id` | Flags | Payload, limit | Fits because |
|---|---|---|---|---|---|
| 0. Pairing key | — (a hex line on stdin before any frame, as the host's own token, SPEC-0026 §4.3.2) | — | — | 65 bytes | not an `SHP1` frame |
| 1. Handshake | `ControlReq` Hello (runtime → host), `ControlResp` Challenge, `ControlReq` Auth, `ControlResp` Ready | non-zero | 0 | ≤ 1 KiB pre-auth | exactly SPEC-0026 §4.3.2. `client_role: "squant_runtime"` is a new `ClientRole` variant (a DTO addition) |
| 2. Ask for work | `ControlReq { op: "squant.work.next", payload: { max: 1..=8 } }` (runtime → host) | runtime-chosen, non-zero | 0 | small | client request |
| 3. Work arrives | `ControlResp { op: "squant.work.next", payload: { items: [ { work_id, kind: "call" \| "call_arrow" \| "cancel", caller_role, caller_instance, op, payload_json } ] } }` (host → runtime); after 25 s with nothing queued, `items: []`. The runtime immediately re-polls | same as step 2 | 0 | ≤ 8 × 256 KiB `payload_json` + envelope < 4 MiB | response to the runtime's own request |
| 4. Result | `ControlReq { op: "squant.work.result", payload: { work_id, result_json? (≤ 1 MiB) \| spool? (SpoolRefDto) \| error? } }` (runtime → host) → `ControlResp {}` | new non-zero | 0 | < 4 MiB | client request |
| 5. Tags, config, watchlists, LLM | `ControlReq` `squant.record_tag` / `squant.runtime.config` / `squant.watchlist.members` / `llm.*` → `ControlResp` (and `LlmStreamEvent` for `llm.stream`, `request_id` of the request) | non-zero | 0 | as each op | client requests, as SPEC-0026 already does for `llm.*` |
| 6. Events out | `ControlReq { op: "squant.event.publish", payload: { topic, payload_json (≤ 64 KiB) } }` → `ControlResp {}` | non-zero | 0 | ≤ 64 KiB | client request |
| 7. Errors | `Error { code, message }` (host → runtime) for a refused request | that request's id | 0 | small | `Error` allows any id |

- **Flow control.**
  - The runtime keeps at most **one** `squant.work.next` outstanding, and asks for at most `max` items, where `max` is its free capacity (≤ 8). The host queues the rest per caller.
  - When a caller has more than 32 queued calls, the host answers that caller's next `squant.call` with `Error { code: "BUSY" }`. The bound on outstanding calls is the caller's, not the codec's.
  - Cancellation is a `kind: "cancel"` item in the next poll.
- **Reconnect.** There is none: the channel is the runtime's stdio. On runtime exit, every queued and in-flight `work_id` fails toward its caller with `RUNTIME_UNAVAILABLE`. A new runtime gets a new channel and `K_pair`. `work_id` is 128-bit random and never reused.
- **Binary-secret flag.** Never used on the runtime channel or the app channel. It stays allowed only on the client's `ControlReq` for `vault.unlock`/`vault.put_secret`, and those ops are Desktop/Admin-only.
- **Arrow.** No Arrow byte travels in any frame, in either direction. Results go through the spool (§5.3), and the frame carries `SpoolRefDto` (JSON, ~300 bytes).

**App and desktop calls.**

| Flow | Frames | Fits because |
|---|---|---|
| `squant.call` | `ControlReq { op: "squant.call", payload: { op, payload_json ≤ 256 KiB } }` (client → host) → `ControlResp { op: "squant.call", payload: { result_json ≤ 1 MiB } }` or `Error` | client request, response with the same non-zero id; < 4 MiB |
| `squant.call_arrow` | same request → `ControlResp { payload: { spool: SpoolRefDto } }`; then `ControlReq squant.spool_release { spool_id }` → `ControlResp {}` | as above; no binary payload |
| Result spool hand-off | the file is written by the runtime and read by the caller **outside** `SHP1`; only `SpoolRefDto { spool_id, path, byte_len, sha256, rows, expires_at }` travels, as JSON | no frame carries Arrow, so S3 holds and the codec is untouched |
| Events to the apps | `HostEvent` (host → app or desktop), `request_id = 0`, new variants `SquantEvent { topic, payload_json ≤ 64 KiB }`, `SquantAppCommand`, `SquantAppState`, `TerminalOpenRequested` | host push of a closed-enum variant; `HostEvent::validate` gains arms for them (code, not codec) |
| `squant.app.launch`, `squant.app.status`, `squant.terminal.open` | `ControlReq` → `ControlResp` | client requests |

**Verdict: everything fits the frozen codec.** No header, frame kind, flag, ceiling or `request_id` rule changes. The additions are:
- new op strings;
- the `ClientRole::SquantRuntime` variant;
- four `HostEvent` variants;
- new payload DTOs.

SPEC-0026 §0.5.1 allows all of these ("later milestones add ops and DTO variants but never change the header, a frame kind or an existing field or name").

The rest is **host-side policy, not codec**:
- a role is accepted only on its own kind of channel;
- the inner-op table;
- the queue bounds.

**No codec version 2 is needed.**

## 6. Code location and build

### 6.1 `apps/squant` (Tech Lead direction)

- **Layout.**
  - `apps/squant/{package.json, tsconfig.json, vite.config.ts, index.html, src/**, e2e/**}`;
  - `apps/squant/src-tauri/{Cargo.toml, build.rs, tauri.conf.json, capabilities/squant-window.json, src/**}`.
  - Cargo package `sentinel-squant-app`, binary `sentinel-squant-app`, identifier `dev.sentinel.squant`, window label `squant`.
- **Root `Cargo.toml`:** add member `apps/squant/src-tauri`. Root `[workspace.dependencies]` gets no entry: no crate may depend on it.
- **`tools/check_deps.py`** (narrow row, SPEC-0016 M1.1):
  - add `sentinel-squant-app` to `WORKSPACE_CRATES`;
  - add the rule `"sentinel-squant-app": Rule(frozenset({"sentinel-core"}), HTTP_CLIENTS | WS_CLIENTS | HTTP_SERVERS | DB_DRIVERS)`, so every other workspace crate is forbidden, `sentinel-storage`, `sentinel-providers`, `sentinel-llm`, `sentinel-host` and `sentinel-squant` included;
  - add four self-test cases: `→ sentinel-storage`, `→ sentinel-squant`, `→ reqwest` and `→ sentinel-host`, each rejected.
- **What the app may link.** `tauri`, `tauri-build`, `serde`, `serde_json`, `tokio` (stdio), `zeroize`, and `hmac`/`sha2`/`subtle`: the handshake, the same crates SPEC-0026 item 6 uses.
- **Bundle size.** The SQuant app is a separate executable and frontend. The `< 50 MB` bundle threshold of `apps/desktop/AGENTS.md` §4 applies to each app's own bundle. The installer total (desktop + host + SQuant app + runtime) is recorded in the release PR. The Python runtime is not bundled (installed by `uv`).

### 6.2 Shared UI kit, tokens and pack modules without forks

- **Mechanism.** `apps/squant/vite.config.ts` `resolve.alias` and `tsconfig.json` `paths` map exactly four prefixes onto `apps/desktop` sources, read-only:
  - `@sentinel/ui` → `../desktop/src/ui`;
  - `@sentinel/styles` → `../desktop/src/styles` (`tokens.css`, `fonts.ts`);
  - `@sentinel/squant-shared` → `../desktop/src/widgets/squant/shared`;
  - `@sentinel/squant-demo` → `../desktop/src/widgets/squant/demo`.
- **No file is copied.** The owner of each source is unchanged: SPEC-0020 for `ui`/`styles`, SPEC-0016 for `shared`/`demo`.
- **An `apps/squant` test fails** when any file under `apps/squant/src` is byte-identical to a file under those four roots (fork detection), or when any import leaves the allowed prefixes.
- **npm.** `apps/squant/package.json` pins every dependency it shares with `apps/desktop/package.json` to the identical version (a parity test). It adds no package that `apps/desktop` does not already have, except `@tauri-apps/cli`/`@tauri-apps/api` at the desktop's versions.
- **Fonts and tokens.** They are imported from `@sentinel/styles`, so the SPEC-0020 token parity test still covers the single source.
- **Commands** (SPEC-0016 §6, M1.1):
  - `npm --prefix apps/squant run {typecheck,test,build}`;
  - `cargo check -p sentinel-squant-app`;
  - `cargo clippy -p sentinel-squant-app -- -D warnings`;
  - the guarded Playwright captures against `apps/squant`'s `vite preview` (`?demo=1`);
  - a built-binary CDP check with SPEC-0020 A6's method, cleaning `%APPDATA%`/`%LOCALAPPDATA%\dev.sentinel.squant` afterwards.

### 6.3 PR #88 guards (confirmed)

- **Import-boundary test** (`widgets/squant/__tests__/import-boundary.test.ts`, M1). Per folder, it holds an allow-list of import prefixes:
  - `studio/`, `help/`, `featured/`, `sqq/` may import only `../shared/**`, `../demo/**`, `../../../ui/**`, and type-only `../../../registry/contracts`;
  - `apps/` may import those plus `../../../ipc/squant` from M2 on;
  - `shared/` and `demo/` may import only `ui/**` and type-only contracts.

  Any other relative or bare import fails, except the pinned npm packages listed in the test. A **negative self-check** feeds a fixture with one forbidden import per rule and requires each to be reported. The test fails closed: an unknown folder fails.
- **`shared/host.ts`** is the single module that touches the shell (`PanelHost`, `setFunctionTabs`, `openFunction`, demo flag, `pickSquantClient`). No other pack file imports `ui/panel-host` or reads `location`. In M1.1 the SQuant app supplies its own `host.ts` implementation, so the move of `studio/`, `help/`, `featured/`, `sqq/` is mechanical.

## 7. Milestones and in-flight PRs

| Spec | Milestone | Under the split | Depends on |
|---|---|---|---|
| SPEC-0015 | **M1** (#82) | **Unchanged.** Pure compiler, catalog, registry. | — |
| SPEC-0015 | **M2** | Unchanged in substance: Python SDK, worker execution, `control` router, Wave 6 hooks. The router now runs inside the runtime (M3). | SPEC-0009 M1 |
| SPEC-0015 | **M3** | **Rewritten: "SQuant runtime & proxies".** `sentinel-squant-runtime` binary and `src/runtime/**` (composition root: pool, router, `RecordTagSource` / `WatchlistSource` / config over the channel, result spool, approval store); desktop `src-tauri/src/squant/**` becomes an `SHP1` proxy (no `WorkerPool`); `check_deps.py` drops `sentinel-desktop → sentinel-squant`; `uv` sidecar next to the runtime. | M2; **SPEC-0026 M3 (SQuant processes)** (X-15-A2-1, X-16-A2-1); SPEC-0006 A4.1 (desktop host client) |
| SPEC-0009 | **M1** (#83) | **Unchanged.** The crate code is process-agnostic; the M1 test tag source is unchanged. | — |
| SPEC-0009 | **M2** | Unchanged code; `JupyterManager::new` now runs in the runtime, so its DACL (#48) protects the runtime; S-M2-17 is retargeted; `frame_ancestors` names the SQuant app; the result spool sits under the already read-denied `<squant_home>/state/`. | M1; SPEC-0015 M2 |
| SPEC-0016 | **M1** (#88) | **Unchanged deliverables** plus the import-boundary test and `shared/host.ts` (§6.3). Its `QNT` panel is the **interim** in-launchpad demo panel (Studio / Help / Featured tabs) until M1.1. | SPEC-0020 M1 |
| SPEC-0016 | **M1.1** *(new)* | Creates `apps/squant` (§6), moves `studio/`, `help/`, `featured/`, `sqq/` (and SPEC-0018's `assistant/` if present), SQuant window CSP without `frame-src`, capabilities, demo-only unpaired mode; desktop `QNT` becomes the **launcher panel**, which in this milestone starts the app **unpaired (demo-only)** itself — a process with no channel and no role — and shows "Demo only"; `check_deps.py` row; captures move to `apps/squant`. | M1; SPEC-0020 M2 (merged); **ADR-0003 §12 governance text applied** (new top-level directory) |
| SPEC-0016 | **M2** | Studio core in the runtime (all of today's M2), the approval protocol (runtime side) and the desktop approval inbox, the paired launch (`squant.app.launch` replaces M1.1's unpaired spawn, which is deleted), live wiring of both apps through `squant.call`. | SPEC-0009 M1; SPEC-0015 M2 + M3; SPEC-0020 M2; **SPEC-0026 M3 (SQuant processes)**; M1.1 |
| SPEC-0016 | **M3** | Notebook engine in the SQuant app: frames, bridge, frame guard, Voilà App views, SQuant window `frame-src`. **No SPEC-0020 CSP edit is needed** (D-CSP-1 withdrawn). | SPEC-0009 M2; M2; ADR-0002 §8 text applied |
| SPEC-0018 | **M1-UI** | Path moves to `apps/squant/src/assistant/**`; it starts after SPEC-0016 M1.1. (If it merged earlier at the old path, M1.1 moves it.) | SPEC-0016 M1.1 |
| SPEC-0018 | **M1-core** | Unchanged (crate code, runs in the runtime). | SPEC-0009 M1, SPEC-0015 M2 |
| SPEC-0018 | **M2** | `GatewayIpcClient` becomes an `LlmPort` over the runtime's host channel (`llm.*` as `squant_runtime`); no named endpoint, no `K_squant`. | SPEC-0026 M3 (SQuant processes) + M2 (LLM); SPEC-0016 M3 |

**What changes for the in-flight PRs:**
- **#82:** nothing.
- **#83:** nothing. The `RecordTagSource` trait and the test source are unchanged; only the production implementer moves (SPEC-0015 M3).
- **#88:** two additions the Tech Lead already proposed: the import-boundary test with its negative self-check, and `shared/host.ts`.

No merged or in-flight M1 work is invalidated.

### 7.1 Mechanism registry (owner, dependency, binary criterion)

Every mechanism specified above. Each criterion lives in the owner Spec's §7; "X-…" marks a request whose owner writes the criterion.

| # | Mechanism | Owner (milestone) | Needs | Binary criterion |
|---|---|---|---|---|
| 1 | Host spawns the SQuant app, stdio channel, `K_pair` handshake, single instance | SPEC-0026 M3 (SQuant processes) (X-16-A2-1) | SPEC-0026 M1 (server, handshake) | X-16-A2-1 item 7 plus: a second `squant.app.launch` yields one process; a bad MAC or second `Hello` kills the child; the named endpoint refuses `squant` |
| 2 | EOF lifetime of the app and the runtime (no Job Object in the host) | SPEC-0026 M3 (SQuant processes); SPEC-0016 §4.18 (app side); SPEC-0015 M3 (runtime side) | — | spike S-SQ-2; SPEC-0015 M3 "exits within 5 s of stdin EOF" |
| 3 | Unpaired = demo-only | SPEC-0016 M1.1 | — | SPEC-0016 §7 M1.1 "Unpaired means demo-only" |
| 4 | Runtime process, `squant_runtime` role, pull-model channel (§5.5) | SPEC-0026 M3 (SQuant processes) (X-15-A2-1); SPEC-0015 M3 | SPEC-0009 M1, SPEC-0015 M2 | SPEC-0015 §7 M3 "Runtime" |
| 5 | `squant.record_tag` for `SquantRuntime` only | SPEC-0026 M3 (SQuant processes) (X-15-A2-1 item 3) | SPEC-0027 reserved entry (X-09-A2-3 item 1) | Desktop/Squant/Admin get `FORBIDDEN_ROLE`; SPEC-0015 §7 M3 "Runtime" (tag via channel) |
| 6 | `squant.call*`, inner-op table, caller-role stamping | SPEC-0026 M3 (SQuant processes) (table in `shp1.rs`); SPEC-0015 M3 (runtime dispatch) | #4 | X-16-A2-1 item 7; SPEC-0016 §7 M2 "Approvals" (role-dependent behaviour) |
| 7 | Result spool (S3/D4) | SPEC-0015 M3 (writer); SPEC-0016 §4.18 and SPEC-0015 §4.9 (readers) | #6 | SPEC-0015 §7 M3 "Runtime" (100,000 rows, no JSON, `BUSY`, deletion) |
| 8 | Approval protocol and main-app inbox | SPEC-0016 M2 (runtime store and desktop inbox) | #6; SPEC-0009 §4.8.1 `read_record`/`write_record` | SPEC-0016 §7 M2 "Approvals", "Inbox renders only runtime data" |
| 9 | `HostEvent` audiences, `SquantEvent` fan-out | SPEC-0026 M3 (SQuant processes) (X-16-A2-1 item 4) | #1, #4 | `approval.pending` never reaches a Squant channel (X-16-A2-1 criterion) |
| 10 | Deep links both ways, `terminal.open` limits | SPEC-0026 M3 (SQuant processes) (host side); SPEC-0016 M2 (both apps) | #1 | rate limit 1/s burst 3; an invalid code or FIGI is refused without reaching the desktop |
| 11 | `QNT` launcher (M1.1 unpaired, M2 paired) | SPEC-0016 M1.1 / M2 | #1 for M2 | SPEC-0016 §7 M1.1 "Launcher", M2 "Paired launch" |
| 12 | SQuant window CSP and capabilities; main CSP unchanged | SPEC-0016 M1.1 (M3 adds `frame-src`) | — | SPEC-0016 §7 M1.1 (exact-match, built binary), M3 (CSP strings) |
| 13 | `apps/squant` aliases, no-fork and version-parity tests | SPEC-0016 M1.1 | SPEC-0020 (owner of `ui`/`styles`, unchanged) | SPEC-0016 §7 M1.1 "No fork" |
| 14 | Import-boundary test, `shared/host.ts` | SPEC-0016 M1 (#88) | — | SPEC-0016 §7 M1 (two new items) |
| 15 | S1 rows: `sentinel-squant-app`; desktop loses `sentinel-squant` | SPEC-0016 M1.1; SPEC-0015 M3 | — | `check_deps.py --self-test` cases |
| 16 | Runtime self-hardening: restrictive DACL on Windows (#48), `PR_SET_DUMPABLE 0` on Linux (`sys::harden_current_process`) | SPEC-0009 M2 (function); SPEC-0015 M3 (called first in the runtime's `main`) | spike S-M2-17 (retargeted) | SPEC-0009 S-M2-17; SPEC-0015 §7 M3 "Runtime" (Linux: `/proc/<runtime>/environ` unreadable to a same-user process) |
| 17 | DACL on host and desktop | SPEC-0026 (X-09-A3-2) | X-09-A2-4 crate choice | owner Spec's criterion |
| 18 | Spool unreadable by sandboxed Python | SPEC-0015 M3 (places it under `<squant_home>/state/spool`) | SPEC-0009 M1's existing `state` read-deny (no change) | SPEC-0015 §7 M3 "Runtime": a worker `open()` of a spool file raises `PermissionError` |
| 19 | RAM split and measurement | SPEC-0016 M1.1 (base recorded), M3 (session); SPEC-0015 M3 (runtime); SPEC-0009 M2 (server, kernel) | — | SPEC-0016 §7 M3 RAM item (A2 values) |
| 20 | SPEC-0013 G1 extract runtime | SPEC-0013 (X-09-A3-1) | #4 pattern | owner Spec's criterion |

**SPEC-0026 milestone: M3 — SQuant processes** (named by the Tech Lead, 2026-12-09; after M2, DataHub/LLM serving). It needs SPEC-0026 M1 (host, server, handshake, RBAC) and delivers:
- the spawn and stdio channels of both processes;
- the role-to-channel policy;
- the ops of §5.1 with the pull model of §5.5;
- the routing table of §5.2;
- the event audiences.

The `llm.*` part for `SquantRuntime` follows SPEC-0026 M2 (LLM serving), which comes first.

It does not need SPEC-0012 (only the `llm.*` part does, as today).

## 8. Cross-spec requests (exact asks; owners apply them)

- **X-16-A2-1 → SPEC-0026 (Tech Lead): SQuant app process.**
  1. The host spawns `sentinel-squant-app` on `squant.app.launch`, as in §4.1: stdio pipes, cleared environment, `K_pair` on stdin, one handshake, stdin-EOF lifetime, single instance, `SquantAppState` events.
  2. Ops `squant.call`, `squant.call_arrow`, `squant.spool_release`, `squant.app.launch`, `squant.app.status`, `squant.terminal.open`, with the roles of §5.1.
  3. `ClientRole::Squant` is accepted only on such a channel; the named endpoint returns `FORBIDDEN_ROLE` at handshake for `squant`; the `K_squant` derivation and its `SquantHostConfig` field (SPEC-0026 §4.3.2, §4.8 item 5) are withdrawn.
  4. `HostEvent::{SquantEvent, SquantAppCommand, SquantAppState, TerminalOpenRequested}` with per-variant audience.
  5. The constant table `SQUANT_INNER_OPS` (§5.2) in `shp1.rs`.
  6. Rate limits: `terminal.open` 1/s with a burst of 3; approval-originating calls are not host-limited (the runtime limits them).
  7. RBAC criteria: a `squant` client gets `FORBIDDEN_ROLE` on `vault.*`, `datahub.*`, `provider.*`, `identity.*`, `quota.*`, `host.shutdown`, `llm.update_config`, `squant.record_tag`, `squant.app.launch`, and on the inner ops `approval.get/list/decide`.
  8. Payloads and results of `squant.call*` are never logged (op, role, size and outcome only), so token URLs and project text never reach logs.
  9. Amend §3's non-goal "running SQuant Python workers inside `sentinel-host`" to add "the host supervises the SQuant runtime and app processes; it links neither".
  10. Update the `shp1.rs` doc comment of `ClientRole::Squant` to "the SQuant Studio app process".
- **X-15-A2-1 → SPEC-0026 (Tech Lead): SQuant runtime process.**
  1. The host spawns `sentinel-squant-runtime` at boot when its stored boot hint is `true`, and otherwise lazily on the first `squant.*` op (owner decision Q3, §4.5), with the same stdio and `K_pair` scheme and role `squant_runtime`; it restarts it on the next op after a crash (and at the next boot if the hint is `true`); the runtime's absence is `RUNTIME_UNAVAILABLE`.
  2. New `ClientRole::SquantRuntime` (`"squant_runtime"`), accepted only on a runtime channel (host-side policy). Forwarded calls use the pull ops `squant.work.next` / `squant.work.result` (§5.5): no direction or codec change.
  3. Ops `squant.record_tag` (moved from Desktop to `SquantRuntime` only — the **Desktop role loses it**, §4.5.1; supersedes the role in X-09-A2-3 item 2 and in its SPEC-0026 targets (a), (b), (d) and (e); target (c), `record_mac_input()` and the golden vector are unchanged), `squant.runtime.config`, `squant.watchlist.members`, `squant.event.publish`, `squant.work.next`, `squant.work.result`; `llm.*` allowed for `SquantRuntime` on the Squant sub-ledger.
  4. `host.toml` gains a `[squant]` table: `projects_root`, `squant_home` (default `<data_root>/squant`), `max_studio_servers`, `max_app_servers`, `max_kernels`.
  5. X-09-A2-3 items 1 (reserved vault entry, SPEC-0027) and 4 stand; item 3 (desktop `RecordTagSource`) is replaced by SPEC-0015 M3's runtime implementation.
  6. Op `squant.runtime.boot_hint { start_at_boot: bool }` (`SquantRuntime` only; the host persists the flag in its own state and reads it at boot; Q3 rule of §4.5).
- **X-09-A3-1 → SPEC-0013 (G1).** Resolve G1 by building `SquantParseEngine` in a `[[bin]]` of `crates/sentinel-extract` (S1 allows `sentinel-extract → sentinel-squant`). The host spawns it like the SQuant runtime, and it receives `SandboxRoots` and a `RecordTagSource` over its own channel (role `squant_runtime`, or a sibling role named by SPEC-0026). This replaces X-09-A2-1 items (4)–(5)'s "name the process". Until it lands, SPEC-0013's pools are not built in a release build (unchanged).
- **X-09-A3-2 → SPEC-0026: process hardening of `sentinel-host` and the desktop.**
  - With the split, a native-code compromise of the SQuant app is same-user native code. On Windows it can read the memory of any process with a default DACL, which includes the desktop (`K_desktop`) and the host (`K`, vault).
  - Request: apply the restrictive DACL of SPEC-0009 §4.1 to `sentinel-host` and to the desktop, in the crate SPEC-0026 picks under X-09-A2-4. The desktop half is gated by a spike equivalent to S-M2-17, because WebView2 runs there. On Linux, make `sentinel-host` non-dumpable at start (`PR_SET_DUMPABLE 0`): the desktop is its parent, and Yama 1 lets an ancestor attach (§4.5.1).
  - On Linux, Yama `ptrace_scope ≥ 1` already stops the SQuant app (a child of the host, a grandchild of the desktop) from attaching to the desktop or the host, which are its ancestors.
- **X-16-A2-2 → SPEC-0020: chrome and CSP.**
  1. **Withdraw D-CSP-1 for the main window; A5 becomes a tombstone** (Tech Lead decision, 2026-12-09: the number is not reused). SPEC-0020 records exactly one line: "A5 — withdrawn by ADR-0003: the main window gets no `frame-src`". The main `csp`/`devCsp` stay the A4.1 strings. The follow-up PR `fix/spec-0020-a5-studio-frame-src` is not opened (it was approved but never applied). The SQuant window's own CSP is in `apps/squant/src-tauri/tauri.conf.json`, owned by **SPEC-0016**: M1.1 sets it without `frame-src`, M3 inserts `frame-src http://127.0.0.1:*` (the exact string is in §4.4 and SPEC-0016 §4.18). SPEC-0020 owns no part of it.
  2. Export the titlebar, drag region and `WindowController` from the UI kit (`src/ui/chrome/**`), so `apps/squant` reuses them through `@sentinel/ui`.
  3. Declare `apps/squant` a read-only consumer of `src/ui/**` and `src/styles/**` (no API change).
  4. Optional: a titlebar notification slot for the approval inbox count.
- **X-16-A2-3 → SPEC-0011: contracts and S1 table.**
  1. The `squant_op` (XS-1) `squant_arrow` routing is now served by the desktop proxy → host → runtime. No contract shape changes.
  2. Record that the S1 rows `sentinel-squant-app` (SPEC-0016 M1.1) and the narrowed `sentinel-desktop` row (SPEC-0015 M3) extend the SPEC-0011 §4.3 table under their own Specs' closed lists.

## 9. Verified facts and spike items

**Verified:**
- [T1] Tauri 2 *Capabilities* (v2.tauri.app/security/capabilities): window-label scoping; commands open to all windows of the app unless restricted; "On Linux and Android, Tauri is unable to distinguish between requests from an embedded `<iframe>` and the window itself"; "the API is only accessible to bundled code" unless `remote` is set.
- [T2] Tauri 2 *Configuration reference* (v2.tauri.app/reference/config):
  - `identifier` "is used in … the path to the webview data directory";
  - `app.security.csp` "will be injected on all HTML files on the built application";
  - `useHttpsScheme` default `http://<scheme>.localhost` on Windows;
  - `dataDirectory` per window.
- [W1] Microsoft Learn, *Manage user data folders* (WebView2): one session per UDF; controls sharing a UDF share a session and browser process; separate UDFs isolate cookies, storage and cache and cost one browser process each.
- [W2] Microsoft Learn, *Inheritance (Processes and Threads)*: handles are inherited only if inheritable and `bInheritHandles` is TRUE; standard handles go through `STARTUPINFO`; `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` restricts the set.

**Unverified (spike items, each gating the named milestone):**

| Id | Item | Gates |
|---|---|---|
| S-SQ-1 | A GUI-subsystem Tauri executable on Windows reads its inherited stdin/stdout pipes, and no `msedgewebview2.exe` of the app holds those pipe handles (handle enumeration in a test harness). If one does, the app clears `HANDLE_FLAG_INHERIT` on its std handles through a reviewed `sys` wrapper (SPEC-0009 §4.14 rule) before creating the WebView. | SPEC-0026 M3 (SQuant processes), SPEC-0016 M2 |
| S-SQ-2 | Host killed hard (`TerminateProcess` / `SIGKILL`): app and runtime exit within 5 s on Windows and Linux (EOF watchdog); runtime kernels die with the runtime. | SPEC-0026 M3 (SQuant processes) |
| S-SQ-3 | Focus of the existing SQuant window on `QNT` (Windows foreground lock; `AllowSetForegroundWindow` from the desktop). | SPEC-0016 M2 |
| S-M1.1-1 | SQuant app base RAM (§4.6) on the built binary. | SPEC-0016 M1.1 (recorded), M3 (budget) |
| S-M3-3 (extended) | Tauri IPC unreachable from the notebook iframe in the SQuant window, on Windows **and Linux** ([T1]). On Linux, if reachable, the result is recorded and bounded to Squant-role ops. | SPEC-0016 M3 |

## 10. Threat table (before → after)

"Before" is today's text (SQuant inside the desktop). "After" is this ADR. Each row was traced as an attacker on Windows and on Linux.

| Attacker controls | Before: can | After: can | After: cannot |
|---|---|---|---|
| **Script in the Studio document** (XSS in Studio UI, a malicious first-party bug, LLM output rendered unsafely) | every Tauri command of the main window, so the Desktop-role host channel: `vault.*` (lock, delete keys, list metadata), `datahub.*`, `provider.*`, `host.shutdown`, `squant.record_tag` (forge record tags) and every SQuant op | the SQuant app's own commands, so Squant-role ops: read any data the role may read (`as_of`-clamped), run code in any project under its **recorded** policy, request approvals (spam, rate-limited), spoof its own UI, open terminal panels (rate-limited), `llm.*` within the $5/day Squant budget | any vault, DataHub, provider, identity or host op; obtain a record tag; widen a policy record, publish, import, schedule or install packages without a main-app click on a runtime-built diff; render anything in the main window |
| **Script in a notebook frame** (output HTML, widget JS) | its own `127.0.0.1` origin; navigate its frame to any loopback port inside the **main** window (D-CSP-1 residual); on Linux possibly the main window's commands ([T1]) | the same, inside the **SQuant** window only; on Linux possibly the SQuant app's commands, hence at most Squant-role ops | reach the main window, its storage or its commands (separate process and UDF; the main CSP has no `frame-src`) |
| **Pure-Python kernel or job code** | SPEC-0009 sandbox: no secrets, protected paths, egress rules; native library file I/O reaches every user file (accepted residual) | unchanged | unchanged; record writes are still tag-checked (§4.8.1), and tags now come only through the runtime channel |
| **Native code in a kernel or job** (C extension, `ctypes`) | any same-user file; on Windows the memory of the desktop and host (default DACL): steal `K_desktop`, server tokens, `K` | any same-user file; on Windows the memory of the SQuant app and of any process without the restrictive DACL. The runtime, workers, servers and kernels carry it (SPEC-0009 §4.1, #48). The desktop and host carry it only after X-09-A3-2. On Linux, Yama `ptrace_scope = 1` lets a process attach only to its own descendants, so a kernel cannot attach to the runtime, the host or the desktop, which are its ancestors | — (residual "Same-user native code", owner-accepted until FU-ISO-1) |
| **Native code in the SQuant app** (WebView2 escape, a bug in its Rust) | n/a (it was the desktop) | everything of same-user native code; Squant role; on Windows read the desktop's and host's memory until X-09-A3-2 lands | (after X-09-A3-2) read `K_desktop` or `K` on Windows |
| **A crash** of Studio UI, a notebook frame, the app or the runtime | took the terminal down (same process) | the terminal stays up; the launcher shows the state; DataHub, vault and charts are unaffected | — |

**Residuals, in full (kept, plus what the split adds):**
- **Data-file residual (owner-accepted, SPEC-0016 §4.9).** Plain Python in a project can read and overwrite every file the user can, through DuckDB, pyarrow, pandas or polars. The split changes nothing here: FU-ISO-1 is still the only fix.
- **Same-user native code (owner-accepted for SPEC-0009 M2, FU-ISO-1).** Unchanged in kind. Its tag-forging routes are now: `K` from the host's memory, or the runtime's channel or memory. Its token-reading routes are now the runtime and the SQuant app's WebView2 tree, no longer the desktop.
- **New with the split:**
  - (a) a compromised SQuant process can pull any data the Squant role may read and run code under any project's recorded policy, which is equivalent to the user doing so in Studio;
  - (b) it can spoof its own window, including a fake "approved" state; mitigation: only the main app decides, and the SQuant UI has no Approve button for trust-boundary items;
  - (c) it can spam approval requests and terminal-open requests; mitigation: §4.3 and §4.1 rate limits, deduplication, no focus stealing;
  - (d) on Windows, until X-09-A3-2, native code in it can read the desktop's and host's memory;
  - (e) the result spool puts query results on disk for up to 60 s, in a user-only directory under `<squant_home>/state/`, read-denied to sandboxed Python. Native same-user code can read them, which it could already do with the Parquet sources.

### 10.1 Trust-boundary flows, traced as an attacker who controls the SQuant process

1. **Pairing.**
   - *Windows:* the app's stdio pipes are anonymous. Another process can get them only by duplicating a handle out of the app or the host, which needs `PROCESS_DUP_HANDLE` on a process with a default DACL, i.e. same-user native code (residual (d)). `K_pair` is only in the app's memory.
   - *Linux:* a same-user native process can reopen `/proc/<app>/fd/0` and `/proc/<app>/fd/1` (pipes can be reopened through `/proc`) and race the app for the `K_pair` line, then answer the handshake itself. If it wins, it holds the Squant role and the real app fails its handshake and exits, which the launcher shows as "Closed unexpectedly". That attacker is same-user native code, which already has more (residual "Same-user native code"). Sandboxed Python cannot do it: SPEC-0009 §4.8 denies reads of `/proc/<pid>/fd` for other PIDs. Like the host's own token on stdin (SPEC-0026 §4.3.2), pairing is not a defence against same-user native code.
   - *Attacker as the app:* it already holds the channel and gets exactly the Squant role.
2. **`squant.call`.** The attacker can send any inner op. The host checks it against `SQUANT_INNER_OPS[squant]` before forwarding, so Desktop-only ops fail with `FORBIDDEN_ROLE` there. The runtime trusts only the host-stamped `caller_role`, never a role in the payload.
3. **Approvals.**
   - The attacker can create requests, at most 5 pending.
   - It cannot decide them: `approval.decide` is Desktop-only.
   - It cannot shape what the user sees in the main app beyond the proposal values. Those are quoted text, and their `before`, `effects` and `widening_fields` are computed by the runtime.
   - It can fake an "approved" screen in its own window, but nothing changes until the record is written, and the user sees the real state in the main app.
   - *Replay:* single use plus the hash plus `STALE`.
4. **Result spool.** The attacker can read its own spool files and, as an ordinary same-user process, any file. It cannot make the runtime write outside `<squant_home>/state/spool/<its instance>/`, because the path is built by the runtime from a random id. It can stop releasing files; `BUSY` and the 60 s deletion bound that.
5. **Tokens.**
   - It receives the token URLs of its own frames, by design.
   - It can drive those servers' APIs, the same as the editor. They run kernels only under recorded policies.
   - It cannot get a token for a server whose session it did not open: `studio.lab.url` is per session and per caller.
6. **Deep links.** `terminal.open` can open main-app panels, at most 1 per second. It cannot inject keystrokes, type into the main command bar or trigger an approval.
7. **Crash or exit.** Killing the app affects nothing but its own sessions. Killing the host (as native code) is a denial of service against Sentinel that any same-user program can already cause.

## 11. Alternatives considered

| Option | Why not chosen |
|---|---|
| **Stay in-process, iframe isolation only** (today's text) | Any script in the Studio document has every main-window command and the Desktop role; on Linux, Tauri cannot tell an iframe from its window ([T1]); a crash takes the terminal down; the main CSP needs `frame-src http://127.0.0.1:*`. |
| **A second Tauri window in the same app/process** | Commands are open to all windows unless each is restricted, so it is one mistake away from full rights ([T1]). It shares the process (crash coupling), the Rust state (the Desktop `SHP1` client and session token live in that process) and, by default, the UDF. It is exactly what the owner wants to leave (Tech Lead direction). |
| **A fully separate product** (own installer, own host connection, own data copy) | Duplicates the composition host, the vault and the data path, or forces the product to hold its own credentials. It loses `.NAME`/`WIDGETS` in the terminal and the single DataHub. A separate app inside the same install, supervised by the same host, keeps the trust gain without those costs. |
| **SQuant pools inside `sentinel-host`** (default 5 as written) | §4.5: forbidden S1 edge and non-goal, host forbids `unsafe`, vault holder would parse untrusted Arrow and mint tokens, crash coupling with the vault. |
| **Desktop spawns the SQuant app** (default 1 as written) | §4.1: needs a role key relayed through the desktop or a named endpoint with a pairing secret; host spawning gives an unnamed channel by construction. |
| **Arrow over `SHP1` as base64 in JSON** | Puts an analytical table in a JSON payload (S3's spirit), costs +33 % and is capped at 4 MiB per frame; the codec has no binary data flag. |

## 12. Proposed AGENTS.md text (`PROPOSED`; applied by the Tech Lead after owner approval)

This section stays proposed text. This PR edits no `AGENTS.md`. The Tech Lead applies the text byte for byte in a separate governance PR **after #111 merges** and after the owner approves the wording.

### 12.1 `/AGENTS.md` §2 — new workspace-map line (after `apps/desktop/`)

> - `apps/squant/` — SQuant Studio app (ADR-0003): a separate Tauri 2 executable and window, treated as untrusted, spawned and paired by `sentinel-host`, speaking `SHP1` only as `ClientRole::Squant`. It hosts the Studio, Help Center, Featured, SQQ Builder/Reference and the notebook frames; it reuses `apps/desktop/src/ui/**` and `src/styles/**` read-only and links no workspace crate other than `sentinel-core`.

### 12.2 `/AGENTS.md` §2 — the SQuant crate and host bullets (text replaced in place)

> - `crates/sentinel-squant/` — Rust-supervised `uv` Python worker pool, Jupyter server supervisor and kernel broker, Arrow IPC / shared-memory bridge, read-only storage access, and `as_of_date` enforcement; its `sentinel-squant-runtime` binary is the only process that runs these pools, spawned by `sentinel-host` (ADR-0003).

(This replaces the ADR-0002 §8.2 edit (2) wording, which has not been applied yet. If ADR-0002's is applied first, this one replaces it.)

Append to the `crates/sentinel-host/` bullet:
> It spawns and supervises the SQuant runtime and the SQuant app over private stdio channels; it links neither (ADR-0003).

### 12.3 `apps/squant/AGENTS.md` (new file)

> # `apps/squant` — Subsystem Rules
>
> Inherits `/AGENTS.md`. This app is **SQuant Studio** (ADR-0003). It is **untrusted**: assume its document, its frames and its process can be taken over, and keep everything it can do bounded by `ClientRole::Squant`.
>
> - **Process and credentials.** Started only by `sentinel-host` (paired) or by hand in demo-only mode. It holds no vault session, no role key other than the per-spawn pairing key in memory, and never reads argv, environment or files for a credential.
> - **Data.** Only through `squant.call` / `squant.call_arrow` on its host channel. Arrow results arrive as spool files and are released after use. No direct DuckDB/Parquet access, no HTTP or WebSocket client, no provider code.
> - **Linking (Rule S1).** `sentinel-core` only. Never `sentinel-storage`, `sentinel-providers`, `sentinel-llm`, `sentinel-host`, `sentinel-squant`, `sentinel-extract`, `sentinel-mcp` (enforced by `tools/check_deps.py`).
> - **Approvals.** Never decides a trust-boundary change. It shows "Waiting for approval in Sentinel" with the content-hash prefix, and learns the outcome only from `approval.resolved`.
> - **UI.** Reuses `apps/desktop/src/ui/**` and `src/styles/**` through the build aliases, never copies them; `apps/desktop/AGENTS.md` §2 (design system, no third-party branding) applies unchanged; the code font follows ADR-0002.
> - **Security config.** One capability file for window `squant`, no `remote` URLs, no `fs`/`shell`/`dialog`/`http`/`opener` plugins; the CSP of ADR-0003 §4.4. Notebook content is shown only in sandboxed cross-origin iframes (SPEC-0016 §4.3.3).
> - **Budget.** Counted in the 600 MB Studio session (ADR-0003 §4.6), never in the 1,500 MB terminal budget.

### 12.4 `crates/sentinel-squant/AGENTS.md` §1 — append

> - **Where the pool runs (ADR-0003).** Workers, kernels and notebook servers are spawned only by the `sentinel-squant-runtime` binary of this crate, which `sentinel-host` supervises. NEVER construct a `WorkerPool` or `JupyterManager` in `apps/desktop`, in `apps/squant` or in `sentinel-host`.

### 12.5 `apps/desktop/AGENTS.md`

§4, replacing the ADR-0002 §8.6 line (not yet applied):
> The 1,500 MB aggregate excludes SQuant Studio, which runs as its own app (ADR-0003): one open Studio session (SQuant app, runtime, notebook server, one kernel and the notebook frame) has its own **600 MB** ceiling, measured separately; each additional kernel may add ≤ 150 MB.

§5, append:
> `QNT` opens or focuses the separate SQuant Studio app and shows its launcher and approval inbox; the main WebView never renders notebook content or loopback frames (ADR-0003).

### 12.6 Superseded proposed text of ADR-0002 §8

- §8.3 (S1 clarification): every "desktop CSP" and "main document" in it reads "SQuant app CSP" and "SQuant app document". The final sentence becomes: "The main desktop window loads no loopback frame and its CSP has no `frame-src`; `apps/desktop` and `apps/squant` import no HTTP or WebSocket client."
- §8.4 first bullet:
  - "embedded by the desktop only in a sandboxed cross-origin iframe" → "embedded only by the SQuant app (ADR-0003) in a sandboxed cross-origin iframe";
  - "Policy … is held by the Rust host" → "… held by the SQuant runtime and tagged by `sentinel-host`";
  - "*(e1: or takes over the desktop's host credentials to have records tagged)*" → "or takes over the SQuant runtime, the only process that can have records tagged (ADR-0003 §4.5.1)".
- The ADR-0002 note (s1) records this.

## 13. Merge gate

- `apps/squant` is a new top-level directory outside the closed map. SPEC-0016 **M1.1** merges only after the §12.1 line (and §12.3) is applied on `main`.
- SPEC-0015 M3 and SPEC-0016 M2 merge only after §12.2/§12.4 are applied **and** SPEC-0026 M3 (SQuant processes) is on `main`.
- #82, #83 and #88 are not gated by this ADR.

## 14. Open questions

*Status (2026-12-09):* **all five are decided.** The owner answered Q1–Q3 on 2026-12-09, in the Tech Lead's thread, each with the recommendation. The Tech Lead decided Q4 and Q5.

- **Q1 (owner) — decided 2026-12-09: accepted.** The re-split sub-budgets of §4.6 stand and the total stays 600 MB. Final numbers come from measurement, and any line exceeded on measurement goes back to the owner.
- **Q2 (owner) — decided 2026-12-09: yes, in a later milestone, SPEC-0016 M4** (§4.2). It reuses `sqq/` (moved to `shared/sqq/`), runs queries in the runtime with the Desktop role, and draws results natively, with no notebook code in the main app.
- **Q3 (owner) — decided 2026-12-09: yes.** The runtime starts at host boot only when at least one approved schedule is enabled; otherwise on first SQuant use. A runtime started at boot is ≈ 30 MB idle and counts in the terminal's 1,500 MB budget (§4.5 start rule, §4.6).
- **Q4 (Tech Lead) — decided 2026-12-09:** SPEC-0026 **M3 — SQuant processes**, after M2.
- **Q5 (Tech Lead) — decided 2026-12-09:** A5 is not reused. It becomes the one-line tombstone of X-16-A2-2 item 1.
