# SPEC-0020: Terminal UI 2.0 — Design System, Custom Titlebar, Workspace Tabs, Launchpad, Panel Chrome & Shared UI Kit

- **Spec ID:** `SPEC-0020`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 — Milestone M1 (Parallel — SPEC-0006 ∥ SPEC-0007 ∥ SPEC-0020 M1, after the sequential SPEC-0011 kickoff)`; `Milestone M2 (narrow follow-up PR on this Spec, after SPEC-0006 merges and before Wave 4: Tauri window-chrome config + shared Perspective engine, §2, §4.15)`; `Milestone M2.1 (narrow engine follow-up PR on this Spec after M2, A6: viewer helper, grid sheet, viewer stylesheets, worker-loss detection; it merges before any Wave 4 grid pack merges, §2, §4.15)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high)`, independent clean context (never the implementing session)
- **Depends On:** `SPEC-0005` *(merged shell; its frozen contracts stay frozen)*, `SPEC-0011` *(merged first: catalog domain rename, the `widgets/*/index.ts` pack discovery in `bootstrap.ts`, the identity-resolution hook `Registry.resolveIdentity?` and the no-undo `LayoutManager` resolution method)*, **Architect precondition P1** *(the shell prototypes `docs/design/ui-2.0/screens/00-components.html`, `01-launchpad.html`, `02-launchpad-ultrawide.html` (3440×1440), `03-new-tab.html`, their captures `docs/design/ui-2.0/png/00..03-*.png`, `README.md`, `base.css` and the prototype fonts are committed on `main` before the branch is cut; **satisfied**: prototypes 00–22 are on `main`)*, **Architect precondition P1b** *(`02-launchpad-ultrawide.html` draws 13 panels on one page, which breaks the 12-panel cap of `apps/desktop/AGENTS.md` §5; the Architect redraws it with 12 panels, the `ALRT` form becoming a popover, before the branch is cut; Q7; **satisfied** by PR #10)*. **M2 only:** `SPEC-0006` merged, and the pre-Wave-4 npm chore (`@perspective-dev/client`, `@perspective-dev/viewer`, `@perspective-dev/viewer-datagrid`, `@perspective-dev/server`, `apache-arrow`; A3.1) on `main`
- **Target Subsystem(s):** `apps/desktop` (WebView shell, design tokens and fonts, shared UI kit, command palette view, Tauri window chrome)
- **Branch / Worktree Convention:** `feat/spec-0020-terminal-ui-2` in worktree `../sentinel-spec-0020`
- **Architectural References:** `docs/design/ui-2.0/DESIGN.md`, `docs/design/ui-2.0/tokens.css`, `apps/desktop/AGENTS.md` (§2 "UI 2.0" is authoritative), `docs/architecture/02-engineering-governance-and-ui.md` (UI governance; its "Obsidian & Brushed Silver" section is superseded), `docs/research/2026-12-07-personalbb-port-audit.md` (items P-23, P-25, P-27, P-29; §6 license alerts; §7 lessons)

> **Amendment A1 (2026-12-07, Architect — PersonalBB port).** Four tested pure cores from the owner's earlier project (PersonalBB, audit items P-23, P-25, P-27 and P-29) are ported as **semantics and test vectors only**. The code is not copied, and none of the old trade dress (Bloomberg-like layout, wording or colors) is carried over; every visual stays UI 2.0. None of the four sources is on the audit's §6 do-not-port list (`ds/desktop.ts`, `ds/shell/fuzzy.ts`, `ds/shell/cmderror.ts`, `ds/shell/sechead-logic.ts`, `dt/smoke.mjs` and `dt/ui/shot.mjs` are the owner's own code, with no FinceptTerminal lineage). Fixtures are synthetic. The body below is corrected in place; this block lists every change and why.
> - **P-25: free-window geometry (§4.5, §4.9).** A new pure module `src/shell/geometry.ts` holds the launchpad geometry in integer px. It provides: magnetic edges to the canvas and to neighbors (`GUTTER_PX` gap when the two panels are level, flush alignment when they are near), grid snap, resize limits, Windows-style dock zones, first-fit placement with a least-overlap fallback and a cascade fallback, a `cascade()` arrangement, corrupt-rect repair on load, a usable-canvas guard, and all-offscreen detection. Each function maps onto `commitRect`, `dockPanel`, `openPanel`, `cascade`, `setCanvas` and `LaunchpadView`. PersonalBB stored fractions of the desk. Sentinel keeps integer px and a scrollable canvas, so "off-screen" is redefined in §4.5. One rule is intentionally different from PersonalBB: **the magnet wins over the grid on an axis it catches**, because Sentinel has a single "Snap 8px" toggle and the `GUTTER_PX` gaps must survive snapping.
> - **P-29: smoke gate and screenshot harness (§4.14, §6, §7).** A jsdom smoke gate (`smoke-commands.test.ts`, which runs in CI through `npm run test`) opens **every** catalog command and fails on any error log, mount failure or empty body. A Playwright smoke (`e2e/smoke-commands.e2e.ts`) does the same in Edge against `?demo=1`. A guarded single-capture harness (`e2e/shot.e2e.ts`) refuses non-local URLs, port 1420, any URL without `demo=1`, any page whose connection label is not "Demo", and any output path under `docs/design/**`. Both e2e files run only against the demo/mock path, never against real data or the user's workspace (audit §7 lessons: "done only when seen running"; "dev and test never touch real data").
> - **P-23: command ranking (§4.5 picker, §4.10).** `apps/desktop/src/command-bar/search.ts` gains tiered ranking (`rankCommands`), accent folding, a recency bonus from the persisted recent command lines, ticker-aware symbol ordering and a one-typo "Did you mean" helper (`didYouMean`). The public API (`suggest`, `analyzeInput`, `fuzzyScore`, `Suggestion`, `SearchContext`, `Segment`) keeps its signatures, and the protected `search.test.ts` must still pass byte-identical. **Ownership change (explicit):** `apps/desktop/src/command-bar/search.ts` moves from the Protected list into the **M1 closed list** of §2. SPEC-0011 is the only other Spec that touches `command-bar/**` (it edits only `catalog.ts` and `parser.ts`, rename only) and it merges before SPEC-0020 branches, so the boundaries stay disjoint. `catalog.ts`, `parser.ts`, `dispatcher.ts` and `symbols.ts` stay protected. The SPEC-0005 §4.4 fuzzy follow-up is closed by this Spec.
> - **P-27: panel status semantics (§4.6, §4.7, §4.12).** The panel freshness badge becomes a button that opens a **freshness popover** (state, source, updated, age, market, entitlement, demo, optional "Refresh now" through the new `PanelHost.setRefreshHandler`). The **market phase** (open, pre-market, after hours, closed, trades 24/7, unknown) appears in that popover and in the security selector's accessible label. It does not add a visible element to the header: DESIGN.md §2.4 fixes the header anatomy (Q9). The kit `format.ts` gains `changeOf`, `formatChange` and `priceDigits`, with sign, flat and missing-value rules, for every widget that shows a change. The new kit module `ui/market-phase.ts` holds `marketPhase`, the shared regular-session table (also used by the New-tab market-hours line) and `sessionStateAt`. PersonalBB's freshness-dot states are **not** ported: SPEC-0005's `FreshnessCode` model and the D5 rules already supersede them and stay frozen.
> - **Boundary additions (§2).** `command-bar/search.ts` (above) and one new test file, `src/__tests__/smoke-commands.test.ts`. Every other new file lives under globs M1 already owns (`src/shell/**`, `src/ui/**`, `e2e/**`). The remaining tests extend existing M1 test files. `package.json` is unchanged: the e2e files run through the existing `e2e:shots` script or `npm exec playwright test <file>`.
> - **Performance (§5).** The palette search budget (p95 < 8 ms) is re-measured with the new ranking, including recency and symbol ordering. The drag fixture now includes the magnet and grid pipeline against 11 neighbors. The jsdom smoke gate has a wall-clock ceiling of 20 s (audit §7: no test over about 20 s).
> - **New open questions:** Q9–Q12 (§8).
> - **Critic pass (2026-12-07).** Added SPEC-0011's `identity-hook.test.ts` (PR #5) to the M1 existing-test list under the test-adaptation rule; the license and trade-dress item is now two static scans (`PROVENANCE_OK`, `TRADE_DRESS_OK`, §6); the reviewer's by-eye comparison and PR attachments moved to a stage-gate list; preconditions P1 and P1b are marked satisfied; the holiday-aware note names `sentinel_core::calendar` (SPEC-0028 M2) as the calendar source; routing normalized. The closed boundary is unchanged.

> **Amendment A2 (2026-12-08, Architect — issue #30 review follow-up; owner decisions of the issue #27/#29/#30 triage; audited against `main` @ `0db16d7`):** the body is corrected in place (§4.6, §4.10, §4.11, §4.12, §4.14, §6, and a sanctioned-deviation list under §7 "Stage-gate process checks"); this block lists every change and why. The behaviour changes (A2.4 explicit selection, A2.5 gallery samples, A2.6 header title) ship in the issue #30 follow-up code PR, inside the M1 closed list. The closed boundary is unchanged. The A2.5 Wave 4 flag stays open for an owner decision.
> - **A2.1 — The guarded single-capture command must run from `apps/desktop` (§6; issue #30 item c6).** The commented example ran `npm --prefix apps/desktop exec -- playwright test e2e/shot.e2e.ts` from the repository root. `npm --prefix … exec` keeps the caller's working directory: `npm --prefix apps/desktop exec -- node -e "console.log(process.cwd())"` prints the repository root. Playwright then does not load `apps/desktop/playwright.config.ts` (`testMatch: /.*\.e2e\.ts$/`) and finds no tests. Passing `--config apps/desktop/playwright.config.ts` from the root is also wrong: `e2e/shot-guard.ts:7` derives `REPO_ROOT` from `process.cwd()` + `../..`, so captures would resolve outside the repository. *The §6 line is corrected in place* to run inside `apps/desktop` with `npx playwright test`. `SENTINEL_SHOT_OUT` stays repo-relative, because relative outputs resolve against `REPO_ROOT` (`e2e/shot-guard.ts:44`, `e2e/shot.e2e.ts:53`). The `npm --prefix apps/desktop run e2e:shots` line is correct as is, because `npm run` uses the package directory as its working directory. The corrected line has not yet been run on a machine with Edge and `@playwright/test` installed; the next local e2e run records its literal output.
> - **A2.2 — `e2e:shots` overwrites tracked captures (§6; issue #30 item tl3).** `e2e/shots.e2e.ts:12` writes to `docs/screenshots/ui-2.0/spec-0020`, as §6 step 2 requires, and those PNGs are tracked. *§6 gains the sentence in place.* No code change.
> - **A2.3 — Smoke lanes, not workers (§4.14 Playwright smoke, layer 2; issue #30 item c9).** The body said "The run uses 4 workers." `e2e/smoke-commands.e2e.ts:64-70` runs one test with `CONCURRENCY = 4` lanes, so one test occupies one Playwright worker although `playwright.config.ts:14` sets `workers: 4`. *§4.14 layer 2 is corrected in place.* The intent (a fresh context per command, one summary, one report) is met. No code change.
> - **A2.4 — Enter and the fuzzy tiers (§4.10 "Palette behavior"; issue #30 items tl1 and tl2).**
>   - *Default suggestion (tl1, current behaviour).* `completesOnEnter` (`command-bar/CommandBar.ts:261-273`, `FUZZY_TIERS` at `:28`) refuses all three A1 fuzzy tiers, not only `typo`. *§4.10 "Palette behavior" gains the rule in place.* The rule was introduced on purpose (`f230746`). Never silently applying a fuzzy match is the right rule for a trading terminal. The code PR adds a `letters`-tier case to `palette.test.ts` and corrects that test's title.
>   - *Explicit selection (tl2, new behaviour in the code PR).* *§4.10 "Palette behavior" gains the rule in place.* An arrow selection is not silent, so this keeps the rule above. `Tab` still completes, and `Alt+Enter` still accepts the offer.
> - **A2.5 — Gallery tooltips are plain text (§4.12 `gallery.ts` row; issue #30 item v3).** `attachTooltip` is text-only by contract (§4.12 `Tooltip.ts` row). The gallery's "Menu · tooltip" section shows plain-text static samples (a `.ui-tooltip.is-static` modifier, added by the code PR). The prototype's rich cards (bold title, key/value rows, a rule, a kbd chip, AI provenance; prototypes 00, 01 `CRYP` and 17) are a sanctioned deviation (§7 list, item 17). *The §4.12 `gallery.ts` row is corrected in place.* **Flag for Wave 4:** SPEC-0021 (`CRYP`) and SPEC-0023 (tear sheet) will need those cards and may not hand-build tooltips ("never re-implement chrome"). Before Wave 4 the owner decides whether §4.12 widens `attachTooltip` to structured content (`{ title, rows, kbd, note }`, rendered with `textContent` only).
> - **A2.6 — Panel header title next to a visible selector (§4.6; issue #30 item v22).** The dispatcher's `PanelSpec.title` for a security command is `<SYMBOL> <CODE>` (`command-bar/dispatcher.ts:53`, protected), and the header shows `displayOverride.title ?? state.title` (`shell/PanelView.ts:348`), so `AAPL DES` reads "AAPL DES" next to an "AAPL" selector. *The §4.6 header "Title" rule is extended in place:* the visible title becomes the function title, and the panel `aria-label` becomes `<chip> <SYMBOL> <function title>` so the accessible name still carries the security. Prototype 04 reads "Description"; the catalog title differs from it the way §7 sanctioned-deviation item 9 records.
> - **A2.7 — "Open in this tab" (§4.11 recent screens; issue #30 item v13).** `NewTabPage.ts:526` tags the first recent row "Open in this tab", and every row opens into the current tab, as §4.11 says. The prototype's "Open in tab 1" means "already open in tab 1", which needs a tab-to-screen link that `workspace.ts` does not track. Kept as is; §4.11 now names the tag, and the §7 list records it (item 14).
> - **A2.8 — Sanctioned deviations from the prototypes (new list under §7 "Stage-gate process checks"; issue #30 items v21, v9, v11, v14-v20, vc1, vc2, v3, v5, v6, v8, v13).** The 18-item list lives in §7, so the reviewer records these as known, not as merge-blocking deviations. Each item names the rule that mandates it and the owner that may change it.

> **Amendment A3 (2026-12-09, Architect — Wave 4 screens unblock; audited against `main` @ `441e81f`):** the body is corrected in place (header "M2 only", §2 M2 hygiene, §4.15, §6 `DOM_HYGIENE_OK`, §7 M2 engine item). This block lists every change and why. The closed boundary changes in one place: the fix round adds one test of `src/__tests__/static-invariants.test.ts` to the M2 list (A3.1).
> - **A3.1 — Erratum: Perspective 5.x packages and API (header, §4.15, §6, §7).**
>   - *Names.*
>     - Upstream deprecated `@finos/perspective`, `@finos/perspective-viewer` and `@finos/perspective-viewer-datagrid`: "This package is no longer maintained. Please upgrade to @perspective-dev/client".
>     - Their successors are `@perspective-dev/client`, `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid`, version 5.x (5.12.0 on 2026-12-09).
>     - The engine binary ships in `@perspective-dev/server`, a dependency of the client. §4.15 imports its `.wasm` file, so the npm chore declares it directly too, at the same version.
>     - Every Perspective package on a page must be the same `major.minor`, because `init()` throws otherwise.
>   - *API changes the §4.15 sketch relies on.* Checked against the 5.12.0 package types and the upstream bundling guide (`perspective-dev.github.io/guide/how_to/javascript/importing.html`).
>     - **Explicit registration.** WebAssembly is no longer loaded implicitly. The binaries must be registered for the whole page before the first `worker()`, and the `viewer` binary also backs every `Client`. §4.15 registers the `viewer` binary through the viewer's `init_client` and the wasm32 engine binary through the client's `init_server`, both fetched from same-origin Vite `?url` assets.
>     - **No `fetch(` in the static checks except two calls.** The fetches above are the only exception, in two checks:
>       - `DOM_HYGIENE_OK` (§6) exempts exactly `fetch(VIEWER_WASM_URL)` and `fetch(SERVER_WASM_URL)` in `src/ui/engines/perspective.ts`.
>       - The "no direct networking" test in `src/__tests__/static-invariants.test.ts` (line 58 on `main`) also covers that file. Its exemption is identical: those two calls, that one file. *Fix round 2026-12-09:* that one test is added to M2's closed list (§2). The other option, a registration form without a literal `fetch(`, was rejected, because it would hide the network call from both checks instead of naming it.
>       - Every other `fetch(` stays forbidden.
>     - **Viewer glue passed explicitly (fix round 2026-12-09).**
>       - *The problem.* `@perspective-dev/viewer` 5.12.0 installs its runtime provider at module load (`provide_viewer_runtime`, `dist/esm/perspective-viewer.js`). That provider wraps the inlined wasm-bindgen glue in a `Blob` and runs `import(blobUrl)` unless the glue module was passed as the second argument of the viewer's `init_client(wasm, wasm_module?)` (typed in `dist/esm/bootstrap.d.ts`). Registering a `viewer` binary makes the registry's `init()` await that runtime, so without the glue argument `acquirePerspective()` would reject in Tauri under any CSP without `blob:` in `script-src`.
>       - *The fix.* §4.15 imports `@perspective-dev/viewer/dist/wasm/perspective-viewer.js` (exported through the package's `"./dist/*"` entry; its default export is the wasm-bindgen `__wbg_init`) and passes it as that second argument.
>       - *Residual object URL.* The viewer still creates an object URL for its inlined glue and stores it for `get_worker_url()`. What the evidence shows: the 5.12.0 glue has no `Worker` constructor import, and with the glue passed, the bundle code we read neither imports nor runs that URL. A consumer could still read it through `get_worker_url()`, and no Sentinel code calls that (pack rules, §4.15). If any code did run it, A4's CSP (no `blob:` in `script-src` or `worker-src`) would block it.
>     - **Bounded worker start (round 2).** `worker()` resolves only on the worker's first message and attaches its own `onerror` only after it. So a worker that never loads or whose engine init throws would hang `acquirePerspective()`. §4.15 now creates the worker itself, listens for `error`/`messageerror` before handing it over, and races the handshake against a 30 s timeout. A failure terminates the worker and rejects with a fixed `Error`, and §7 tests both the `error` and the silent case.
>     - **Load order (fix round 2026-12-09).** `init_client({ viewer })` throws "viewer wasm was registered, but @perspective-dev/viewer is not loaded" unless the viewer module ran first. The engine therefore dynamically imports `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid` (plugin registration) itself, registers the binaries after both, and awaits the registration before `worker(...)`. Packs never depend on import order.
>     - **Own same-origin worker.** `worker()` with no argument starts the engine in a `blob:` URL worker built from inlined source. If that fails, it falls back to running the source on the main thread through `Function()`. Both are outside the production CSP. The engine therefore passes its own same-origin worker, `worker(Promise.resolve(new PerspectiveServerWorker()))`.
>       - `PerspectiveServerWorker` is the default export of the Vite import `@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker`: a separate same-origin chunk, built from a self-contained script with no imports and no fetch.
>       - The query-suffix form is used because Vite resolves a bare package path only through its module resolver. `new Worker(new URL("@perspective-dev/…", import.meta.url))` would be read as a path relative to the importing file.
>       - `?worker&inline` is forbidden: it inlines the worker as base64 and starts it from a `blob:`/`data:` URL. So is any other inline or `blob:` worker.
>     - **Lease type and shutdown.** The lease type is `Client` from `@perspective-dev/client`, and `client.terminate()` stops the worker.
>     - **`viewer.load()` and `table.update()`.** `viewer.load()` accepts a `Table`, as in 3.x, or a `Client` followed by `viewer.restore({ table })`. `table.update()` still takes an Arrow `ArrayBuffer`. The client copies each request before it posts it to the worker, so the caller's buffer is not detached (SPEC-0008 §4.5 and §7 are corrected to match, SPEC-0008 A3.2).
>     - **Embedded LLM agent.** `<perspective-viewer>` 5.x embeds an LLM agent (`agentConfig`, `agentPrompt`, with presets for remote chat-completions APIs). No Sentinel code calls it, and the CSP lists no remote origin, so it cannot reach one.
>   - *Not covered by this erratum.* Compiling WebAssembly inside the Tauri window needs `'wasm-unsafe-eval'` in `script-src`, and the viewer's inline style attributes need `style-src-attr 'unsafe-inline'`. The production CSP has neither today. Those changes are Amendment A4 (approved by the owner, 2026-12-09), not part of this erratum.
>   - *Bundling.*
>     - The Perspective modules load through a dynamic `import()` inside `acquirePerspective()`, so they form their own chunk outside the §5 shell budget.
>     - The `viewer` binary is about 2.1 MB and the wasm32 `server` binary about 2.7 MB. The Memory64 binary is not registered.
>     - The upstream guide asks Vite to build with `target: 'esnext'`. `apps/desktop` has no `vite.config.*`, and no M2 path adds one. If `npm run build` fails on the Perspective modules, the implementer stops with `BLOCKED: vite target`, and the Architect amends the boundary.
>   - **License gate: decided, option (a) (Tech Lead, PR #57, 2026-12-09; the owner may overrule).**
>     - *Finding.* Every 4.x and 5.x release of `@perspective-dev/viewer` depends on `pro_self_extracting_wasm` (Apache-2.0), which pulls `leb128` 0.0.5 and `buffer-pipe` 0.0.3, both MPL-2.0 (npm registry metadata, read 2026-12-09).
>     - *Decision.* A per-package MPL-2.0 exception for exactly `leb128` and `buffer-pipe`, unmodified, on the same rationale as the `deny.toml` per-crate MPL-2.0 exceptions: weak, file-level copyleft, with no obligation on Sentinel's own source. S6 bans only GPL/AGPL/LGPL. It is recorded in the PR #57 body. The distributed desktop bundle's third-party notice must point to the upstream source of both packages (MPL-2.0 §3.2). Any modification of them, or any other MPL package, needs a new decision.
>     - *State on `main`.* PR #57 (merged, 4571f26) pins `@perspective-dev/client`, `@perspective-dev/server`, `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid` at exactly 5.12.0. `@perspective-dev/server` is declared directly, as §4.15 requires. The deprecated `@finos/*` 3.7.1 set is not used.
> - **A3.2 — One engine, M2 first (§4.15; Tech Lead routing decision, 2026-12-09).**
>   - *Problem.* SPEC-0008 §2/§4.0 and SPEC-0021 §2/§4.0.1 allowed a pack to branch without M2 and ship its own worker. That contradicted §2 ("M2 … must merge before any Wave 4 widget pack branches") and §4.15.
>   - *Fix.* Both packs now treat M2 as a hard prerequisite and have no pack-local engine (SPEC-0008 A3.2, SPEC-0021 A1.2). SPEC-0023 `IDEA` uses the same engine (SPEC-0023 A1.1).
>   - *Body change.* §4.15 drops its "when this module exists" escape.
>   - *Owner question.* Q8 is decided as recommended (owner, 2026-12-09). These edits follow it.
> - **A3.3 — SPEC-0011 A2 now exists (§3).**
>   - *Where it lives.* The consolidated catalog amendment cited in §3, §4.14 and the §7 sanctioned deviations 10–11 is SPEC-0011 A2, unit A2-b (§4.8.6 there).
>   - *Context members.* SPEC-0011 A2 freezes the optional `WidgetMountContext` members C3–C5 (unit A2-a) and names this Spec as the owner of their shell wiring. That wiring is a later SPEC-0020 follow-up amendment, not M1 or M2 (§3), and widgets feature-detect the members until then.
>   - *C7.* C7 `paintSparkline` was delivered by M1.
> - **A3.4 — M2 merge gate (§2 hygiene; Tech Lead decision, fix round 2026-12-09).**
>   - *Gate.* M2 merges only when both of these hold:
>     - (1) Amendment A4, or a revision of it, is signed off by the owner and the Tech Lead and applied in the M2 diff. *Satisfied for A4 as written:* the owner approved A4 on 2026-12-09 (TECHLEAD thread) and its text is applied in the body; the M2 diff must set `csp` to exactly the A4.1 string (A4 as revised by the owner on 2026-12-09; the unrevised A4 string no longer satisfies this item). A revision of A4 needs a new sign-off;
>     - (2) A4's §7 check, as revised by A4.1, passes on a `tauri build` binary, with zero `securitypolicyviolation` events (including zero `style-src-elem`) and the effective CSP recorded in the PR. *Still required.*
>   - *A4.1 (owner, 2026-12-09).* The M2 gate now needs the revised string: `csp` set to exactly the A4.1 string, and the §7 check run against it. The PR #73 built-binary run that found the `style-src-elem` violations used the unrevised A4 string, so it does not satisfy item (2). The A4.1 hashes are the ones PR #73's built-binary record verified.
>   - *Why.* The packs would otherwise branch on an engine that cannot start in Tauri.
>   - *Not affected.* The gate binds this Spec's merge. It does not change A4's status, which is APPROVED (owner, 2026-12-09).
>   - *Defence in depth.* The packs render a deterministic "Grid engine unavailable" state if `acquirePerspective()` rejects anyway (SPEC-0008 A3.4, SPEC-0021 A1.4, SPEC-0023 A1.2, SPEC-0024 A2).

> **Amendment A4 — APPROVED (owner, 2026-12-09; given to the Tech Lead in the TECHLEAD thread; `style-src` revised by A4.1 below):** the production CSP that the M2 shared Perspective engine (§4.15) needs inside the Tauri window. It stays inside M2's closed boundary (`tauri.conf.json` is already an M2 path). On approval, the "Text to apply on sign-off" block below was applied to the §2 directive list, §4.2, the §6 CSP assertion and §7. The §2 merge gate of A3.4 is a separate Tech Lead decision, and its built-binary check is still required.
> - **Why the current CSP blocks the engine.** The production `app.security.csp` on `main` @ `441e81f` is `default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; frame-ancestors 'none'`. §4.2 adds only `font-src 'self'`. With the A3.1 design, these things fail:
>   1. *WebAssembly compilation.* Both binaries pass through stage 0 on the main thread: the registry runs their self-extracting wrapper with `WebAssembly.instantiateStreaming` (`registry.js`, 5.12.0). The viewer runtime then compiles `perspective-viewer.wasm` on the main thread, and the server bytes are transferred to the worker, which compiles the engine. Chromium (WebView2) blocks `WebAssembly.compile`/`instantiate` when `script-src` lacks `'wasm-unsafe-eval'`. The Tauri 2 CSP guide (`v2.tauri.app/security/csp`) also says a WebAssembly frontend must "include `'wasm-unsafe-eval'` as a `script-src`".
>   2. *Fetching the binaries.* `init()` receives `fetch(VIEWER_WASM_URL)` and `fetch(SERVER_WASM_URL)`, which are same-origin bundle assets. `connect-src` is set explicitly, so it does not fall back to `default-src 'self'`, and today it admits only the IPC endpoints.
>   3. *Content type (round 2).* `instantiateStreaming` requires the `.wasm` responses to be served as `application/wasm`. Tauri's asset protocol has no `.wasm` extension mapping (`tauri-utils` `MimeType`). It reaches `application/wasm` only by sniffing the bytes, and the fallback for unknown content is `text/html`. If stage 0 fails, the 5.12.0 registry logs "Stage 0 wasm loading failed, skipping" and the engine does not start. The §7 check therefore records the `Content-Type` of both `.wasm` responses.
>   4. *Worker.* The engine's worker is a same-origin bundle file (A3.1). `worker-src` falls back to `child-src` and then to `script-src 'self'`, so the worker is already allowed. An explicit `worker-src 'self'` pins that, so a later `script-src` change cannot widen workers, and it states that `blob:` workers are excluded.
>   5. *Inline style attributes (fix round 2026-12-09).* The viewer's Yew components render inline `style` attributes. The clean-context review of the upstream v5.12.0 sources found, for example, `<regular-layout style={title_style}>` in `components/main_panel/render.rs`. `style-src 'self'` blocks those attributes. Its constructable stylesheets (`adoptedStyleSheets`/`replaceSync`) and CSSOM writes (`style.setProperty`, `style.cssText`) are not affected.
> - **Proposed exact CSP** (production `app.security.csp`, replacing the §4.2 result; *historical string: A4.1 below replaces its `style-src` directive, and the A4.1 string is the one that applies*):
>   `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'`
>   Compared with `main`, it adds `'wasm-unsafe-eval'` to `script-src`, `style-src-attr 'unsafe-inline'` (fix round), `font-src 'self'` (already in §4.2), `'self'` to `connect-src`, and `worker-src 'self'`. Nothing else changes; in particular `style-src` stays `'self'`.
> - **Alternatives considered and not proposed.**
>   - `'unsafe-eval'` also enables `eval`, `Function` and string timers. `'wasm-unsafe-eval'` is enough, because the engine needs only WebAssembly compilation.
>   - `worker-src blob:` is needed only by the no-argument `worker()`, which A3.1 forbids. A `blob:` source would let any script that can build a Blob start a worker.
>   - No remote origin is proposed: no CDN, no font or wasm host, and none of the LLM endpoints of the viewer's embedded agent.
>   - `'unsafe-inline'` in `style-src` stays excluded (§4.2 rule). It would also admit injected `<style>` elements, whose selectors can read attribute values. `style-src-attr` is the narrower directive: it covers `style="…"` attributes only.
>   - `'unsafe-hashes'` with per-attribute hashes is not workable, because the viewer computes its attribute values at runtime.
>   - Inlining the binaries as base64 to avoid `connect-src 'self'` would add about 6.4 MB of JavaScript, parsed on every start.
> - **Security rationale.**
>   - `'wasm-unsafe-eval'` permits only WebAssembly compilation and instantiation. `script-src` still admits only bundled same-origin scripts.
>   - `eval` and `Function` stay blocked. Perspective's single-threaded `Function()` fallback therefore fails closed, and `acquirePerspective()` rejects (§4.15).
>   - `connect-src 'self'` adds only the app's own read-only asset origin (`http://tauri.localhost` on Windows, `tauri://localhost` elsewhere), which is not an exfiltration target. No remote origin is listed, so no remote binary can be fetched.
>   - The residual risk is that code already running in the page could compile WebAssembly from bytes it holds. Such code can already run arbitrary script, so the added surface is small.
>   - **`style-src-attr 'unsafe-inline'` (fix round).**
>     - *No script.* A `style` attribute cannot run script in Chromium, which supports no CSS expressions or bindings.
>     - *No remote fetch.* Any `url()` inside it is still governed by `img-src`/`font-src`, both `'self'` (plus `data:` for images), so it cannot fetch a remote resource or exfiltrate data.
>     - *No selectors.* A `style` attribute holds no selectors, so it cannot read attribute values the way an injected `<style>` sheet could; `style-src 'self'` still blocks such sheets.
>     - *Residual risk.* Restyling or overlaying UI through an attribute on injected markup, which already needs an HTML-injection flaw. §4.1 rule 9 and `DOM_HYGIENE_OK` forbid `innerHTML`-style writes in Sentinel code, and Sentinel's own code still may not write style attributes (rule 9 is unchanged).
>   - **Tauri's injected nonces and hashes.**
>     - *What Tauri does.* Tauri appends its own hashes and nonces to the script and style directives at build time (Tauri 2 CSP guide), and A4 changes none of that.
>     - *Why it matters here.* Under CSP3, a nonce or hash in a directive makes `'unsafe-inline'` in that same directive ignored. A4 therefore keeps the attribute rule in its own directive, `style-src-attr`, and relies on Tauri adding nothing to it.
>     - *How it is proved.* The §7 check below records the effective policy of the built page to prove that. If `style-src-attr` carries a nonce or hash there, the check fails, and A4 is revised with a new sign-off.
> - **Text applied on sign-off (owner, 2026-12-09).**
>   - §2, M2 list, `tauri.conf.json` item: "the `font-src` / `style-src` directives of `app.security.csp`" becomes "the `script-src`, `style-src`, `style-src-attr`, `font-src`, `connect-src` and `worker-src` directives of `app.security.csp`, set to exactly the A4 string".
>   - §4.2: "`app.security.csp` gains `font-src 'self'`" becomes "`app.security.csp` is exactly the A4 string". The §4.2 sentence "`style-src 'self'` is unchanged, and **no `'unsafe-inline'`** is added to `csp`" becomes "`style-src 'self'` is unchanged, and no `'unsafe-inline'` appears in `script-src` or `style-src`. The only `'unsafe-inline'` in `csp` is the A4 `style-src-attr` source". This replaces the earlier wording, which contradicted the A4 string (round 2).
>   - §6 `WINDOW_CHROME_CONFIG_OK`: the two CSP assertions become one exact match, `assert csp == "<A4 string>", csp`. An exact match means `'unsafe-eval'`, `blob:` or a remote origin cannot slip in.
>   - §7 (M2) gains a recorded, local, non-CI check that runs on a **`tauri build` binary only, on Windows**.
>     - *Never `tauri dev`.* Dev differs in both directions: Vite injects `<style>` elements there, and the dev page runs under `devCsp`/Q3 rather than `csp`.
>     - *Procedure.* In the built app, a fixture acquires the engine through `acquirePerspective()` and loads one table into a `<perspective-viewer>` with the Datagrid plugin.
>     - *Record.* The record has three parts:
>       - the **effective CSP of the built page** as delivered, including the hashes and nonces Tauri appended: the `Content-Security-Policy` response header of the index document in DevTools → Network, or the `<meta http-equiv="Content-Security-Policy">` content if Tauri injects one;
>       - the count of `securitypolicyviolation` events from a document-level listener;
>       - the `Content-Type` of both `.wasm` responses, which must be `application/wasm`.
>     - *Worker-side violations.* A CSP violation inside the worker is not reported to the document's listener. The check therefore also requires `acquirePerspective()` to resolve: a worker-side violation surfaces as the bounded-start rejection of §4.15.
>     - *Pass condition.* The check passes when the violation count is zero, `acquirePerspective()` resolves, `perspectiveWorkerCount() == 1`, both `.wasm` responses are `application/wasm`, and the effective policy equals the A4.1 string plus only Tauri's own hashes and nonces in `script-src`/`style-src`. A4.1 adds that the `style-src-elem` violation count is zero.
>     - *On failure.* Any violation or difference stops the PR. The fix is then an A4 revision with a new sign-off, never a wider directive added in code.
>   - `devCsp` is governed by Q3 (decided, owner, 2026-12-09): the dev string is the A4.1 string with `style-src` extended by `'unsafe-inline'`, for dev only, and it carries **no** hashes (see the A4.1 `devCsp` note).
> - **While A4 was pending (historical; A4 is now approved, and the A3.4 gate item (2) still applies).**
>   - M2 may implement §4.2 and §4.15 as written. Inside the Tauri window, `acquirePerspective()` then rejects, because WebAssembly compilation is blocked.
>   - The jsdom tests still pass, and so do Edge runs against `vite preview`, which serves no CSP. Neither proves the Tauri case.
>   - M2 does **not** merge in that state. Per the Tech Lead's merge gate (A3.4), M2 merges only after A4 is signed off and applied, and only after the built-binary check above passes.
> - **Platforms.** This reasoning covers WebView2 (Chromium), the v1 target. WebKit-based webviews (macOS, Linux) must pass the same §7 check before those targets ship.

> **Amendment A4.1 — `style-src` hashes (revision of A4; APPROVED by the owner, 2026-12-09; given to the Tech Lead in the TECHLEAD thread):** one directive of A4's CSP changes. It stays inside M2's closed boundary (`tauri.conf.json` is already an M2 path). Every other directive stays exactly A4's approved string. A4's text above stays as the record. Where it disagrees with this block on `style-src`, this block wins, and the body (§2, §4.2, §6, §7, Q3) and A3.4 are corrected in place.
> - **Finding.** The A4 §7 built-binary check, run on PR #73 (a debug `tauri build` binary over WebView2), found 2 `style-src-elem` violations. `@perspective-dev/viewer` 5.12.0 inserts `<style>` elements into the viewer's shadow root from its wasm. A4 point 5 foresaw only inline `style` attributes, constructable stylesheets and CSSOM writes, not inserted `<style>` elements.
> - **Decision (owner).** `style-src` becomes `'self'` plus two SHA-256 hashes. In a diagnostic build this gave zero violations.
> - **A4.1 exact CSP** (production `app.security.csp`; replaces the A4 string everywhere):
>   `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=' 'sha256-rjC4ta+DkxJjU72hK9nIKZxg1UN00ALy4b/FYtZ7KHc='; style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'`
> - **Hash list: as verified in PR #73's built-binary record.** The M2 diff carries the hash list that PR #73's built-binary record verified. The owner-approved values are:
>   - `'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='`, the SHA-256 of the empty string (the Architect recomputed this with `openssl` on 2026-12-09);
>   - `'sha256-rjC4ta+DkxJjU72hK9nIKZxg1UN00ALy4b/FYtZ7KHc='`.
>   - *Open confirmation.* The PR #73 implementer is confirming whether the viewer really inserts an empty `<style>` element. If the record shows a different list, or a different content for either hash, the Architect corrects this block, with a new sign-off if the policy changes. The implementer never edits the list on their own.
> - **Rules.**
>   1. The hashes are tied to the exact pinned viewer version, `@perspective-dev/viewer` 5.12.0. They are valid for no other version.
>   2. No `'unsafe-inline'` in `script-src` or `style-src`. The only `'unsafe-inline'` in `csp` is A4's `style-src-attr`.
>   3. `style-src` carries no nonce, no `'unsafe-hashes'` and no source besides `'self'` and the two hashes above. Tauri may still append its own hashes and nonces at build time, as A4 says, and the §7 check records them.
>   4. `devCsp` (Q3) does **not** carry the hashes: its `style-src` is exactly `'self' 'unsafe-inline'` (dev only). Every other directive equals the A4.1 string.
> - **On viewer upgrade.**
>   1. Any change to the pinned `@perspective-dev/viewer` version (and so to the pinned Perspective set, A3.1) recomputes the hashes from the new version's inserted `<style>` text.
>   2. The upgrade PR re-runs the §7 built-binary check against the new list, with zero violations.
>   3. The Tech Lead signs off the new hash list before the upgrade merges. The old hashes are not kept.
> - **Security rationale.**
>   - A hash source admits an inline `<style>` element only if its text matches the hash. An injected `<style>` element with other text stays blocked, which keeps the reason A4 excluded `'unsafe-inline'` from `style-src`.
>   - The empty-string hash admits only an empty `<style>` element, which carries no rules.
>   - `style-src-elem` stays closed to every other inline text and to every remote origin.
> - **`devCsp` note (resolved, Tech Lead, 2026-12-09).** Under CSP3, a hash or nonce in a directive makes `'unsafe-inline'` in that same directive ignored. A `devCsp` `style-src` with both the hashes and `'unsafe-inline'` would therefore block Vite's injected `<style>` elements under `tauri dev`. So `devCsp` keeps the owner's Q3 form, `style-src 'self' 'unsafe-inline'`, with **no** hashes. That already admits the viewer's inline `<style>` elements in dev. The hashes apply only to the release `csp`, which is what the §7 built-binary check verifies. The M2 implementer records one `tauri dev` run showing that Vite styles and the engine load.
> - **Text applied by this revision.**
>   - §2 M2 list: "set to exactly the A4.1 string".
>   - §4.2: the `csp` sentence names the A4.1 string and the hash rules.
>   - §6 `WINDOW_CHROME_CONFIG_OK`: the exact-match string is the A4.1 string.
>   - §7 (M2) built-binary check: the effective policy is compared with the A4.1 string, and the `style-src-elem` count must also be zero. The check re-runs on every viewer upgrade.
>   - Q3: `devCsp` carries no hashes (`style-src 'self' 'unsafe-inline'`, dev only).
>   - A3.4: the M2 gate now needs the revised string.

> **Open items — M2 shared-engine follow-ups (owned by the Architect; recorded 2026-12-09 from the PR #73 M2 implementer's report).** These are findings, not decisions. None changes M2's closed boundary, and this note solves none of them. Each is tracked in `docs/ledger.json` where it is marked below. **Decided by Amendment A6 (2026-12-09):** OI-1 by A6.1, OI-2 by A6.2 and OI-3 by A6.3. The text below stays as the record.
> - **OI-1 — The Datagrid does not auto-draw in the built Tauri page** *(ledger risk; packs must read this before they branch).*
>   - *Observed.* In the built Tauri page (WebView2), after `load(client)` and `restore({ table, plugin })`, the viewer does not draw the Datagrid. A manual `plugin.draw(view)` does draw it. Edge, with the same CSP, auto-draws.
>   - *Who is affected.* Every pack that renders a grid: SPEC-0008 (`QM`), SPEC-0021, SPEC-0023 (`IDEA`) and SPEC-0024 (`PORT`). A pack tested only in Edge or `vite preview` can pass and still show an empty grid inside Tauri.
>   - *Not decided.* The cause, and whether the fix belongs in the shared engine (§4.15) or in each pack, are open. Until the Architect decides, no pack may assume that `restore()` draws in Tauri, and no pack adds its own `plugin.draw` workaround.
> - **OI-2 — Part of the §4.15 theme contract is unreachable through 5.12.0 custom properties** *(ledger risk).*
>   - *Observed.* The `PERSPECTIVE_THEME` contract in §4.15 asks for four things that the viewer's custom properties and `::part` hooks do not reach in 5.12.0: the `--surface-2` header, the 11px uppercase header at 40 %, the hover fill, and the 1px accent selection rule.
>   - *Decision needed (owner).* Either (a) amend the §4.15 contract to what custom properties and `::part` allow, or (b) sanction a token-only stylesheet adopted into the plugin's shadow root. A constructable stylesheet is not blocked by `style-src` (A4 point 5), and (b) would still have to obey static rules 1–8 of §4.1 (tokens only).
>   - *Not decided.* Until it is, the §4.15 sentence on the theme is the target, not a checked result.
> - **OI-3 — `--psp-interface-monospace--font-family` is left unmapped.** The §4.1 no-monospace rule forbids mapping it to any monospace stack, so `PERSPECTIVE_THEME` omits it. Recorded so that the OI-2 decision covers it. Not decided.

> **Amendment A6 — M2 shared-engine follow-ups and Milestone M2.1 (2026-12-09, Architect — issue #89; audited against `main` @ `155b22b`, `@perspective-dev/*` 5.12.0).** A6 decides OI-1, OI-2 and OI-3, specifies how a worker lost after start is detected, records that `devCsp` is not enforced under `tauri dev` on Windows, and settles the PR #73 review nits. It adds **Milestone M2.1**, one small engine PR whose closed list is in §2. The body is corrected in place (header, Open items note, §2 M2.1 list, §4.1 rule 2, §4.15, §6 `NO_MONOSPACE_OK` and the M2.1 commands, §7 M2 built-binary item and M2.1 items, Q3). This block lists every change and why.
> - *Numbering.* A5 is reserved for the Studio `frame-src` amendment (D-CSP-1, named in ADR-0002 and SPEC-0015 A1 in open PR #66), so this block is A6.
> - *Authority.* OI-2 was marked as an owner decision. Issue #89 (opened by the Tech Lead from the PR #73 review) assigns OI-1 to OI-3 to the Architect, so A6 decides them. The owner may overrule any part through a later amendment.
> - *CSP.* **A6 changes no CSP.** `csp` stays exactly the A4.1 string and `devCsp` stays the Q3 string, so no owner CSP sign-off is needed (A6.3 has the evidence and a stop rule).
> - **Evidence (how A6 was measured).** All runs were local and nothing was committed.
>   - *Pages.* One scratch probe ran the same viewer code on three pages:
>     - Edge 158 against `vite` dev on port 1420;
>     - the `sentinel-desktop` debug binary loading `devUrl`, which is what `tauri dev` runs (WebView2 158.0.4370.61);
>     - a `VITE_M2_CHECK=1 npx tauri build --debug --no-bundle` binary from build slot 1, with the production `csp` and embedded assets.
>   - *Temporary fixture.* The build used a fixture that was never staged: it exposed the engine import on `window` in `src/main.ts`, and it added the A6.3 imports and the A6.3 monospace mapping to the engine files. The files were restored right after the build, and `git status` was clean.
>   - *Driving.* The pages were driven over CDP, with WebView2 remote debugging and a scratch user-data folder. The `%APPDATA%` and `%LOCALAPPDATA%` `dev.sentinel.terminal` folders that the run created were removed afterwards.
>   - *Each probe.* It acquired the engine, created a 3-row table, mounted a `<perspective-viewer>`, called `load(client)` and then `restore({ table, plugin: "Datagrid" })`, and counted the grid cells 2 s later.
>   - *Page state.* `document.visibilityState` was `"visible"` and `document.hasFocus()` was true in every run.
>   - *Static reads.* A read-only pass over the 5.12.0 packages (the `viewer`, `viewer-datagrid` and `client` dist folders, plus the inner viewer module extracted with the A4.1 stage-0 technique) supplied the code-level facts cited below.
> - **A6.1 — OI-1 decided: the cause is the viewer's layout gate, not WebView2.**
>   - *Root cause.*
>     - 5.12.0 skips a render while the `<perspective-viewer>` element's own `offsetParent` is `null`, and only marks that render as deferred. The deferred render runs on the next resize or visibility signal.
>     - The Datagrid's `draw()` and `resize()` check the plugin element's own `offsetParent` (`!this.isConnected||this.offsetParent==null||!this.model` → return, in `perspective-viewer-datagrid.js`). Under a fixed viewer, the plugin's `offsetParent` is the viewer, which is not null. So only the viewer's gate blocks the draw, and that is why PR #73's manual `plugin.draw(view)` worked.
>     - An element with `position: fixed` always has `offsetParent === null` (CSSOM View).
>     - The PR #73 check fixture set `position: fixed; inset: 40px` on the viewer element itself. Its geometry never changed after mount, so the first draw never ran.
>     - While the viewer's `offsetParent` is `null`, `flush()` resolves without drawing, and `resize()` draws. (For a viewer that is only off-screen, `flush()` did draw.)
>   - *Measured.* Cells 2 s after `restore` → after `flush()` → after `resize()`; "—" means not run on that page.
>
>     | Mount | Edge 158 (dev) | WebView2 (dev) | Built binary |
>     |---|---|---|---|
>     | viewer in flow (`display: block`, 100 %) inside a sized container | 8 | 8 | 8 |
>     | `position: fixed; inset: 40px` on the viewer, in `<body>` (PR #73 fixture) | 0 → 0 → 8 | 0 → 0 → 8 | 0 → 0 → 8 |
>     | `position: fixed` on the viewer, inside a sized container | — | 0 → 0 → 8 | 0 → 0 → 8 |
>     | viewer `position: absolute` in `<body>` | — | 8 | — |
>     | container `display: none` at `restore`, shown 300 ms later | — | 8, no call | 8, no call |
>     | container 0×0 at `restore`, grown 300 ms later | — | 8, no call | — |
>     | container off-screen at `restore`, moved in 300 ms later | — | 8, no call | — |
>
>   - *What the table rules out.*
>     - It refutes the PR #73 observation that "Edge with the same CSP auto-draws": with the PR #73 mount, Edge draws nothing either.
>     - The CSP, WebView2, the hide-until-ready `<style>`, fonts and page visibility play no part.
>     - 5.12.0 has no `notifyResize`; the viewer's public method is `resize()`.
>     - Auto-pause stayed on throughout.
>   - *Decision: an engine helper owns load, restore and the first draw* (§4.15 `restorePerspectiveViewer`), so packs cannot get it wrong.
>     - It adopts the A6.2 grid sheet first. Then it awaits `load(lease.client)` once per viewer, `restore(config)`, `flush()` and `resize()`.
>     - `resize()` costs one redraw per restore. It draws a viewer whose first draw the layout gate deferred.
>     - It resolves without drawing when the viewer is hidden or 0-size. Measured: `resize()` and `flush()` on a `display: none` viewer both resolve, and the viewer then draws by itself once shown.
>     - Packs mount the viewer in flow and never put `position: fixed` on it.
>     - `setAutoPause(false)` is not used: page visibility was ruled out, and it would keep a live View open for every hidden panel.
>   - *Manual draws stay forbidden.* No pack or engine code calls a plugin's `draw()`, because that bypasses the viewer's View ownership.
> - **A6.2 — OI-2 decided: one token-only constructable sheet, adopted by the engine (option (b), kept narrow).**
>   - *Why not option (a).* Amending the contract to what custom properties and `::part` reach would drop all four items, including the selection treatment that DESIGN.md §6 and `apps/desktop/AGENTS.md` §2 require.
>     - The Datagrid styles its `<regular-table>` in its own shadow root, through constructable sheets (`attachShadow(...).adoptedStyleSheets.push(...)`).
>     - Its only part is `regular-table`, and `::part()` takes no descendant selector. So header cells, hovered rows and selected cells cannot be reached from outside.
>   - *What is sanctioned.* Exactly one sheet, `PERSPECTIVE_GRID_SHEET`:
>     - its text lives in `src/ui/engines/perspective-grid.css`, so the §4.1 static rules 1–8 scan it;
>     - the engine imports it with `?inline` and turns it into a `CSSStyleSheet` with `replaceSync`, once per page;
>     - only the engine adopts it, appended by spread to the `adoptedStyleSheets` of each `perspective-viewer-datagrid` shadow root (§4.15);
>     - constructable sheets are not governed by `style-src` (A4 point 5), and the Datagrid's own sheets use the same mechanism.
>   - *Measured in WebView2 (dev page and built binary)* with the sheet below:
>     - **Header:** 11px, weight 500, uppercase, 0.66px tracking, `rgba(237, 237, 238, 0.4)`. Before the sheet it was 9px, weight 400, not transformed, in `--text`.
>     - **Hover:** a real mouse hover filled the row with `rgb(17, 17, 19)` (`--surface-2`).
>     - **Selection:** a click in `SELECT_ROW` mode filled the row with `rgba(120, 170, 255, 0.14)` (`--accent-dim`), with white text and `--line-soft` borders. The first cell carried a 1px `rgb(120, 170, 255)` rule.
>     - **CSP:** 0 `securitypolicyviolation` events.
>     - **Persistence:** after a later `restore({ sort })`, the sheet was still adopted, on the same shadow root.
>     - The probe used a flat table with the `td` forms of the hover and first-cell rules. The rules below differ only in their selectors: the hover rule also fills row headers (`:is(td, th)`), and the first-cell rule uses `:first-of-type` on `td`. Grouped grids were not measured. A row header carries no `psp-select-region` in row selection (read from the minified code, not measured), and a `::before` on a tree header would erase its +/− glyph. That is why the accent rule targets the first selected `td`.
>   - *The sheet.* These are the exact declarations.
>     - M2.1 may change whitespace and the file's header comment.
>     - It may also change selectors, but only if the M2.1 grouped-grid check (§7) fails, and it records the change in its PR. Declarations never change.
>     ```css
>     regular-table table thead th {
>       font-size: var(--fs-label); font-weight: 500; text-transform: uppercase;
>       letter-spacing: var(--track-eyebrow); color: var(--text-faint);
>     }
>     regular-table table tbody tr:hover :is(td, th) { background-color: var(--surface-2); }
>     regular-table table tbody :is(td, th).psp-select-region {
>       --psp--color: var(--accent-dim); --psp--background-color: var(--line-soft);
>       -webkit-text-fill-color: var(--text-strong);
>     }
>     regular-table table tbody tr > td.psp-select-region:first-of-type { position: relative; }
>     regular-table table tbody tr > td.psp-select-region:first-of-type::before {
>       content: ""; position: absolute; top: 0; bottom: 0; left: 0; width: 1px; background-color: var(--accent);
>     }
>     ```
>   - *Header background: corrected to `--surface`.* §4.15 asked for a `--surface-2` header.
>     - The rendered reference, `docs/design/ui-2.0/base.css` §9 (`.tbl th { background: var(--surface) }`), draws the table header on the panel surface, and DESIGN.md §6 names no header fill.
>     - The contract follows the reference. The header is transparent over `--psp--background-color: var(--surface)`, and the sheet sets no header background.
>     - The merged kit `DataTable` already draws its header on `--surface` (`src/ui/ui.css`, `.ui-table__head`).
>     - The `tokens.css` comment that lists "table header" for `--surface-2` disagrees, and so do the same words in `apps/desktop/AGENTS.md` §2. Fixing them is a design-doc follow-up for the Tech Lead, outside this boundary.
>   - *Selection text through `-webkit-text-fill-color`.*
>     - The Datagrid's selection rule paints `background-color: var(--psp--color)` and `color`/`border-color: var(--psp--background-color)`, all `!important`.
>     - The sheet redefines those two variables on the selected cell, and its selector beats the Datagrid's. The fill becomes `--accent-dim` and the borders `--line-soft`. It sets the text through `-webkit-text-fill-color: var(--text-strong)`, as the reference's `tr.sel td { color: var(--text-strong) }` does.
>     - So up/down colors are white in a selected row, as in the reference.
>     - Selection appears only when a pack enables a `SELECT_*` edit mode. The Datagrid default is `READ_ONLY`.
>   - *Accent rule without a shadow.* The reference draws the 1px rule with an inset `box-shadow`, which §4.1 rule 5 forbids in app code. The sheet uses a 1px `::before` on the first selected cell instead.
>   - *Map cleanup (custom properties).*
>     - Four `PERSPECTIVE_THEME` keys have no reader anywhere in 5.12.0: `--psp-active--background`, `--psp-select--background-color`, `--psp-button--font-size` and `--psp-datagrid--border-color`. This was checked with a grep over the three dist folders and the inner viewer module. M2.1 removes them.
>     - `--psp-datagrid--hover--border-color` becomes `var(--line-soft)`, in both places. The reference hover is a fill with no frame, and `--line-strong` drew a frame under the hovered row.
> - **A6.3 — OI-3 decided: the engine loads `intl.css` and `icons.css`, and the monospace property maps to `--font-ui`.**
>   - *What the files contain.*
>     - `@perspective-dev/viewer/dist/css/intl.css` (10,958 bytes) is one `perspective-viewer{…}` rule of label strings held in custom properties.
>     - `icons.css` (80,579 bytes) is one `perspective-viewer,perspective-viewer-tab{…}` rule. Every `url()` in it is `data:` (69 SVG, 2 GIF, 1 PNG).
>     - Neither has an `@import`, an `@font-face`, a remote or relative URL, or the word "monospace".
>     - Without them, the viewer renders `__MISSING__` labels (from `--psp-missing`) and solid squares where icons belong (measured on the WebView2 dev page).
>   - *Where they load: the engine module.* It imports both statically, before `./perspective.css` (§4.15 import list).
>     - Every other file under `@perspective-dev/viewer/dist/css/` is forbidden, including `pro.css`, `pro-dark.css` and `themes.css`. Those theme bundles set `font-family: "ui-monospace", …` on `perspective-viewer`.
>   - *CSP (measured on the built binary).*
>     - Vite emits the three files as one same-origin CSS asset, `assets/perspective-*.css` (92.52 kB), and loads it with a `<link rel="stylesheet">` (200, `text/css`).
>     - The page had **0** `<style>` elements in `<head>` and 0 `securitypolicyviolation` events.
>     - Every label resolved: 0 of 53 pseudo-element labels read `__MISSING__`. 26 `data:` icon masks were applied.
>     - The effective policy was the A4.1 string plus only Tauri's 9 `script-src` hashes.
>     - Vite 7.3.8 injects a `<style>` element only in dev (covered by Q3) and in non-ES library builds. A production ES build links CSS instead.
>     - **So loading them adds no inline `<style>`, changes no CSP or hash, and needs no owner CSP sign-off.**
>   - *Stop rule.* If M2.1's built-binary check shows any `<style>` element or `style-src-elem` violation caused by these files, M2.1 stops.
>     - A hash change outside a viewer upgrade is an A4 revision, signed off by the owner and the Tech Lead (A3.4 item 1).
>     - The Architect raises it; the implementer never edits `csp`.
>   - *Monospace: which elements read the property.* `--psp-interface-monospace--font-family` is read only by viewer chrome, at 5 places in the inner viewer module. The Datagrid never reads it.
>     - The expression editor's `#line_numbers`, `pre#content` and `#textarea_editable` use `var(…, monospace)`.
>     - A dropdown's `code` and `input` use `var(…), monospace`.
>   - *Monospace: measured* with `getComputedStyle` on the WebView2 dev page, with the expression editor open (`toggleColumnSettings` on an expression column).
>     - Unmapped, all three editor elements compute to `monospace`, which breaks the no-monospace rule.
>     - Mapped to `var(--font-ui)`, they compute to `Inter, system-ui, …`, on the dev page and on the built binary.
>     - Datagrid cells were Inter in both cases.
>   - *Decision.* `PERSPECTIVE_THEME` and `perspective.css` map `--psp-interface-monospace--font-family` to exactly `var(--font-ui)`.
>   - *Static checks.* The property name contains "monospace", so `NO_MONOSPACE_OK` (§6) and rule 2 of `static-invariants.test.ts` remove two exact strings before matching:
>     - the declaration `--psp-interface-monospace--font-family: var(--font-ui)` in `ui/engines/perspective.css`;
>     - the entry `"--psp-interface-monospace--font-family": "var(--font-ui)"` in `ui/engines/perspective.ts`.
>     - Nothing else is exempt. Splitting the name to get past a check is forbidden.
>   - *Later change.* If PR #66's `--font-code` token lands and the owner classes the expression editor as a code surface, a later amendment may change the value.
>   - *Residual.* The viewer-tab close button sits inside the shadow root of `perspective-viewer-tab` and computes to the UA button font (Arial). It is not monospace and cannot be reached from outside. It is recorded here, and no action is taken.
> - **A6.4 — A worker lost after a successful start: detection specified.**
>   - *Measured on the WebView2 dev page, with the real engine and client.*
>     - **Uncaught exception (a `setTimeout` throw) in the worker.** It fires `error` on the `Worker`. Perspective's own `onerror`, attached after the handshake, then calls `handle_error`. `client.on_error` callbacks fire, and every later request (`table.size()`, `client.table()`) rejects with vendor text ("Transport error: Unknown error: Uncaught Error: …"). The client never recovers.
>     - **Unhandled promise rejection in the worker.** It fires nothing on the parent, and the client keeps working.
>     - **Worker stopped from outside.** `terminate()`, standing in for a worker that vanished, fires no event at all. Every later request stays pending; they were still pending after 5 s.
>     - So event listeners catch only the loud case. A silent loss needs a bounded liveness probe.
>   - *Engine rule (§4.15, built in M2.1).*
>     - **Events.** After the handshake, the engine keeps its own `error` and `messageerror` listeners on the worker for the life of that worker.
>     - **Liveness probe, while at least one lease is held.**
>       - Every `ENGINE_HEARTBEAT_MS = 10_000`, if no probe is in flight, the engine sends `client.get_hosted_table_names()`, the cheapest round trip, which creates no server object.
>       - A probe that rejects or throws is a loss.
>       - If a probe has not settled `ENGINE_HEARTBEAT_TIMEOUT_MS = 30_000` after it was sent, the engine sends one confirmation probe. Worker replies arrive in order. It is a loss only if the confirmation probe also has not settled `ENGINE_HEARTBEAT_TIMEOUT_MS` later. One stall, such as a machine waking from sleep with a reply still queued, is therefore not a loss.
>       - 30 s equals the start timeout and the DataHub silence threshold. A worker that answers nothing for twice that long is lost for the user anyway, even if it is only busy.
>       - No probe runs while no lease is held.
>       - A probe's result counts only if it was sent on the engine's current `client` and has not been cancelled. The last release, idle termination and any loss cancel the in-flight probe and its timers. So a late rejection from a terminated client never touches a newer worker.
>     - **On a loss while leases are held:**
>       - the engine removes its listeners, stops the probe, sets `client` and `starting` to `null`, and terminates the client (errors swallowed);
>       - it sets the sticky `failure` to `Error("perspective engine stopped")`, a fixed text that never carries the event message or vendor text, and logs `warn("engine lost", { stage: "running" })`;
>       - every held lease's `lost` promise rejects with that instance (a released lease's `lost` never settles);
>       - every later `acquirePerspective()` rejects with the same instance until reload, which is the §4.15 start-failure rule;
>       - `perspectiveWorkerCount()` returns 0.
>     - **On a loss while no lease is held** (inside the 30 s idle window), the loss is treated as an early idle termination. No lease is affected and no sticky failure is set, so the next acquire starts a new worker.
>     - **After idle termination,** the terminated worker's listeners are gone, so its later events do nothing.
>     - **No restart in v1.** Rebuilding a pack's tables in a new worker is a later amendment.
>   - *Pack rule.*
>     - A pack handles `lease.lost`. When it rejects, the pack removes the `<perspective-viewer>` from the DOM without awaiting any viewer or client call, because calls on a lost client can hang. It then releases the lease and renders its "Grid engine unavailable" state (A3.4).
>     - Packs never subscribe to `client.on_error`. It carries vendor text, and 5.12.0 has no API to remove a subscription.
>     - Packs never render the text of a Perspective error.
>   - *Out of scope.* A renderer-process crash takes the whole page down. The host's WebView2 process-failure path owns that case, not the engine.
> - **A6.5 — `devCsp` is not enforced under `tauri dev` on Windows (Q3, A4.1).**
>   - *Measured twice,* by PR #73 and again for A6. The debug binary loading `http://localhost:1420/` showed:
>     - no CSP response header and no CSP `<meta>` on the document;
>     - `eval("1+1")` runs, although `devCsp` has no `'unsafe-eval'`;
>     - an injected `<style>` applies;
>     - 0 violations.
>   - *Inference.* Tauri 2 applies its CSP to the documents it serves through its own protocol. In dev, the WebView loads Vite's server directly.
>   - *What stays.* `devCsp` stays in `tauri.conf.json` exactly as Q3 decided, as declared intent for a platform or Tauri version that does enforce it.
>   - *What it means.* A dev run proves nothing about CSP. Only the release `csp` is proven, by the §7 built-binary check.
>   - *Test comment.* M2.1 softens the comment at `window-chrome-config.test.ts:36-38`, which reads as if `devCsp` were applied in dev, to: the test checks the configured text only, and Tauri does not enforce `devCsp` on the Windows dev page (A6.5).
> - **A6.6 — Test nits and the upgrade guard (PR #73 review).**
>   - *Worker URL check.*
>     - The test at `perspective-engine.test.ts:44-51` and `:218-221` checks that no `blob:`/`data:` URL reaches the `Worker` constructor. It passes by construction, because the mocked `?worker` constructor always uses `WORKER_URL`.
>     - M2.1 comments it as a stub-shape check.
>     - M2.1 makes the source-shape test (`:342-349`) the real guard: the static import declarations of `perspective.ts`, type-only ones included, must equal the §4.15 list exactly (§4.15 defines how they are collected).
>     - The test's A3.1 ban on `?inline` (`:345`) narrows to allow exactly one specifier, `./perspective-grid.css?inline`. `?worker&inline`, every other `?inline`, `blob:`, `data:`, `createObjectURL` and `get_worker_url` stay forbidden.
>   - *Listener order.* The source-shape test also asserts that the first `addEventListener("error"` in `perspective.ts` comes before the first `.worker(`, so the start-time listener is always attached before the worker is handed over.
>   - *Upgrade guard.*
>     - The hash test cannot detect a *new* inline style added by a viewer upgrade.
>     - Any `@perspective-dev/*` version bump therefore runs the runtime recapture procedure recorded in the PR #73 body:
>       1. render a Datagrid against `vite preview`;
>       2. wrap `Node.prototype.appendChild`/`insertBefore` and observe every inserted `HTMLStyleElement` with a `MutationObserver`;
>       3. hash every text state with SHA-256;
>       4. replace the hashes in `csp` and in `window-chrome-config.test.ts`, with the Tech Lead's sign-off under A4.1. The Architect amends the A4.1 string and the §6 `WINDOW_CHROME_CONFIG_OK` command in a docs PR;
>       5. re-run the §7 built-binary check.
>     - The bump also re-runs the M2.1 built-binary items (§7). The grid sheet depends on Datagrid internals (`regular-table` structure, `psp-select-region`), and the helper depends on the viewer's layout gate. A failing item stops the upgrade, and the Architect re-amends §4.15.
>   - *Deprecated `load(table)`.* Packs never call `load` at all. The only `load` call is the helper's `load(lease.client)`, and §4.15 forbids a `Table` argument.
> - **A6.7 — Milestone M2.1 and the packs.**
>   - *Scope.* M2.1 is one narrow PR on this Spec, branch `fix/spec-0020-m2-1-engine-followups`. Its closed list is in §2 and its criteria are in §7.
>   - *No changes outside the engine.* It changes no `tauri.conf.json`, no `package.json`, no Vite config and no shell or kit file.
>   - *Pack dependency.* SPEC-0008 (`QM`), SPEC-0021, SPEC-0023 (`IDEA`) and SPEC-0024 (`PORT`) **may branch now but must not merge before M2.1 is on `main`**. They consume `restorePerspectiveViewer` and `lease.lost`.
>   - *Errata for the pack specs.* These get Architect errata, outside this PR's boundary. Until those errata land, §4.15 binds the packs directly.
>     - The "Grid engine unavailable" texts (SPEC-0008 A3.4, SPEC-0021 A1.4, SPEC-0023 A1.2, SPEC-0024 A2) gain the `lease.lost` trigger and the §4.15 pack rules.
>     - SPEC-0008 §4 says "`viewer.load(table)` and `table.update(arrowBuffer)` keep their 3.x meaning". `viewer.load(table)` becomes `restorePerspectiveViewer`; `table.update` is unchanged.
>     - SPEC-0021 §4 themes its grid through `monitors.css` custom properties: header `--surface-2`, hover, selection, group-header rows and a change flash.
>       - The header, hover and selection come from `PERSPECTIVE_THEME` and the A6.2 sheet.
>       - The group-row and change-flash styling has no route under A6, because packs may not style the Datagrid shadow root. It needs a SPEC-0020 amendment that extends the grid sheet before SPEC-0021 implements it.
>   - *Ledger.* R11 (OI-1) and R12 (OI-2) are marked decided. They close when M2.1 merges.
>
> **Amendment A7 — Third-party chart attribution in the status bar (2026-12-09, owner decision; Tech Lead).** The price charts of SPEC-0008 (`G`, `GIP`, `GIP5` and the DES price card) use TradingView Lightweight Charts (`lightweight-charts`, Apache-2.0). Its README asks for the attribution notice from its NOTICE file and a link to tradingview.com on a page users can see. The NOTICE at v5.3.0 is two lines: `TradingView Lightweight Charts™` and `Copyright (c) 2025 TradingView, Inc. https://www.tradingview.com/`. The library's on-chart `attributionLogo` would satisfy that, but SPEC-0008 turns it off. **Decided (owner, 2026-12-09): "don't use the logo, just put a small disclaimer in the bottom of our app."**
> - **A7.1 — Status bar credit (§4.13, corrected in place).** After the spacer and before the last warn/error item, the status bar shows one permanent, small credit in `--text-faint` at `--fs-label`: `Charts by TradingView Lightweight Charts™ · © 2025 TradingView, Inc. · tradingview.com`, with the full NOTICE text `TradingView Lightweight Charts™ · Copyright (c) 2025 TradingView, Inc. · www.tradingview.com` as its tooltip (written without a scheme, because production sources carry no `http(s)://` URL, §4.1 static rule 8). It is not a metric segment (no `seg-i` class), and it is shown in every mode, demo included. Shrink order: the metrics never shrink; the warn/error item shrinks first (ellipsis); the credit shrinks last and keeps a minimum width of 18em, so the vendor name stays visible. The text and notice live as `CHART_CREDIT_TEXT` and `CHART_CREDIT_NOTICE` in `shell/StatusBar.ts`; this is the only place in the app that names the chart library's vendor, and SPEC-0008's `CORE_NO_BRANDS_OK` scan over `widgets/core/**` is unchanged.
> - **A7.2 — Charts keep `attributionLogo: false`.** No chart surface draws its own vendor logo or credit; any new chart surface relies on the status bar credit.
> - **A7.3 — Clickable link: follow-up.** The shell has no capability to open a URL in the system browser (no opener plugin; the main document's navigation stays local). The credit therefore shows the site as text and the NOTICE as tooltip. Making it open the system browser needs a reviewed capability (for example `tauri-plugin-opener` limited to this one URL), and the full third-party notices page (the Apache-2.0 LICENSE and NOTICE of every bundled dependency) belongs to the `HELP`/About work. Both are tracked in issue #110 and must land before the app is distributed beyond the owner.
> - **A7.4 — Test.** `statusbar.test.ts` asserts the credit text (including the copyright holder) and the NOTICE tooltip, that there is exactly one, that it sits between the spacer and the warn/error item, and that it is not counted as a metric segment.

> **Amendment A8 — Detached Launchpad windows (2026-12-09, owner request; supersedes the Q4 deferral and the "pop-out windows are deferred" line).** The owner asked for PersonalBB's detached windows, kept practical. Any panel can become its own native OS window, through **Options → Detach to new window** or by dragging its header more than 24px (`DRAG_OUT_MARGIN_PX`) past the main window's edge; the top-edge dock zones inside the window keep working.
> - **A8.1 — Peers, Rust owns state.** Every window (`main` and `lp-<n>`, URL `index.html?detached=lp-<n>`) is a peer. There is no leader window, no `BroadcastChannel` and no `localStorage` election (S4; P-71 stays rejected). `sentinel-desktop` keeps the registry of detached windows in `AppState.windows` and owns placement, off-screen repair and magnetic snapping to monitor edges and peer windows (P-55 semantics, 8px reach, applied 300ms after a move settles). Each window subscribes to the single `DataHubBroker` under its own label; its subscriptions are released on reload and when the window is destroyed. Link groups A–D and re-dock travel as Tauri events emitted by Rust (`sentinel:link-group`, `sentinel:redock-panel`).
> - **A8.2 — Lifecycle.** Closing `main` never closes detached windows. Any detached window can reopen `main` (**Main** button, Options → **Show main window**) or move its panel back (**Re-dock**, Options → **Re-dock to main window**; `main` is reopened if needed). The app exits when the last window closes or on Quit (`Ctrl+Q`, Options → **Quit Sentinel**).
> - **A8.3 — Persistence.** The open detached windows (panel identity and logical-px rect, negative coordinates allowed for secondary monitors) are saved in `StateStore` under the layout key `detached_windows`, debounced 250ms after a move or resize. On start they are restored; rects that are off every connected monitor or too small are repaired onto the nearest monitor. Quit keeps them for the next launch; closing one detached window forgets it. Freshness is never persisted: restored and re-docked panels start pending/STALE (D5), and a synthetic FIGI never reaches a live hub (S4/D2).
> - **A8.4 — Keyboard and chrome.** A detached window reuses `PanelView`, `CommandBar`, `HelpSheet`, `StatusBar` and `WindowController`: `Ctrl+K` / `` ` `` / `§` open the palette (`Enter` replaces the window's panel, `Shift+Enter` opens another detached window), `F1` help, `Ctrl+E` CSV export, `Ctrl+Q` quit.
> - **A8.5 — Budget.** The §5 frame, interaction and persistence budgets apply per window. The 12-panel cap stays per page; at most 12 detached windows are open (`MAX_DETACHED_WINDOWS`). Detach is disabled outside Tauri and in `?demo=1`.
> - **A8.6 — Closed path list (one PR, branch `feat/launchpad-windows`).** `apps/desktop/src-tauri/src/{windows.rs,commands/windows.rs,commands/mod.rs,lib.rs,state.rs}`, `apps/desktop/src-tauri/capabilities/detached-windows.json` *(new)*, `apps/desktop/src-tauri/tests/detached_windows.rs` *(new)*, `apps/desktop/src/ipc/{bindings.ts,datahub_client.ts}` *(generated bindings and the control-command list only)*, `apps/desktop/src/shell/**`, `apps/desktop/src/main.ts`, `apps/desktop/src/styles/shell.css`, `apps/desktop/src/__tests__/detached-windows.test.ts` *(new)*, `docs/run-v01.md`, `docs/screenshots/v03/launchpad-*.png`. `tauri.conf.json` and the CSP are unchanged.

> **Relationship to SPEC-0005.** This Spec **replaces the SPEC-0005 visual layer and shell UX**: SPEC-0005 §4.1 (Obsidian tokens), the grid-tiling and top-bar parts of §4.2, the badge colors of §4.3 and the matching §7 items (Obsidian hex values, `--font-mono`, pinned pills, preset buttons). It **keeps, unchanged**:
> - the frozen contracts in `apps/desktop/src/registry/contracts.ts` (SPEC-0005 §4.5 + A2, plus the SPEC-0011 identity shapes);
> - the command grammar, parser and dispatcher (`command-bar/{catalog,parser,dispatcher,symbols}.ts`, which this Spec never edits). `command-bar/search.ts` is edited **only** by Amendment A1 (ranking, §4.10): its public signatures and every assertion of the protected `search.test.ts` are kept;
> - the freshness model: `FreshnessCode`, `FreshnessMeta`, `classifyFreshness`, `normalizeFreshness`, `pendingFreshness`, `msUntilNextThreshold` and the D5 provenance rules (generation bump before `unmount()`, identity-keyed reconciliation on undo/redo, pending/STALE on identity change);
> - the S4/D2 identity rule: synthetic FIGIs exist only on the mock path and never reach a live DataHub.

---

## 1. Goal

The owner rejected the SPEC-0005 look. This Spec rebuilds the desktop shell in the UI 2.0 language (`docs/design/ui-2.0`): black ground, one accent `#78aaff`, 1px hairlines, 2px radii, Inter / Inter Tight / Unbounded self-hosted and **no monospace anywhere**, at professional-terminal density (12px data, 20px rows). It delivers:

- a frameless window with a 32px custom titlebar (app mark, terminal-style workspace **tabs**, centered command line, status cluster, Windows-style controls);
- a per-tab **Launchpad**: free-floating panels on an 8px snap grid with drag, 8-handle resize, z-order, maximize, dock and tile presets (16:9 / 32:9), pages, saved screens, an "Add component" picker, layout undo/redo and lock;
- the exact panel chrome of DESIGN.md §2.4 (drag handle, code chip, title, security selector, link group A–D, freshness, Options, maximize, close) with a function-tab row API;
- a status bar, a New-tab page, the restyled command palette;
- the shared UI kit `apps/desktop/src/ui/**` that every widget Spec composes;
- a deterministic demo workspace (`?demo=1`) for screenshots;
- *(A1)* a smoke gate that opens every catalog command, plus a guarded screenshot harness (P-29); tested free-window geometry (P-25); tiered palette ranking with "Did you mean" (P-23); and a freshness popover with market phase and change formatting (P-27).

Measurable end state:
- every §7 item passes offline;
- *(A1)* the jsdom smoke gate opens all catalog commands (82 on `main` today; the test reads the count from the catalog) with zero error records;
- 12 panels drag at p95 < 16.67 ms;
- tab switch < 50 ms;
- layout persist < 5 ms;
- first paint < 300 ms;
- the four captures (1920×1080; screen 02 at 3440×1440) match prototypes 00–03 in the chrome regions within the §6 pixel-diff threshold (the reviewer's side-by-side check is a stage-gate step, §7);
- after M2, the Tauri window is frameless with working controls, and one shared Perspective worker serves every widget pack.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths below, inside an isolated Git Worktree. **M1** runs in Wave 3 and is disjoint from SPEC-0006 (all of `apps/desktop/src-tauri/**`, `apps/desktop/src/ipc/**`, `Cargo.lock`) and SPEC-0007 (`crates/sentinel-providers/src/stream/**` + recorder): M1 touches **nothing** under `src-tauri/**`. The two `src-tauri` files of **M2** are edited only in a separate, narrow follow-up PR opened after SPEC-0006 has merged, so no SPEC-0006 amendment is needed (Q1).

### Authorized Paths — Milestone M1 (Closed List)
- `apps/desktop/src/styles/**` *(`tokens.css` copy, `fonts.ts`, `base.css`, `shell.css`)*
- `apps/desktop/src/shell/**` *(rewritten; the file list is in §4.4)*
- `apps/desktop/src/ui/**` *(new: shared UI kit, §4.12; read-only for every other Spec)*
- `apps/desktop/src/command-bar/CommandBar.ts` *(view, §4.10, plus the A1 wiring of recency and "Did you mean")*
- `apps/desktop/src/command-bar/search.ts` *(**Amendment A1**, P-23 ranking, §4.10. Public signatures are kept. SPEC-0011 is the only other Spec that touches `command-bar/**`: it edits only `catalog.ts` and `parser.ts` and merges before this branch is cut, so ownership is disjoint. The other four command-bar logic modules stay protected)*
- `apps/desktop/src/main.ts`
- `apps/desktop/index.html`
- `apps/desktop/package.json`: ONLY
  - `dependencies`: `@fontsource-variable/inter`, `@fontsource-variable/inter-tight`, `@fontsource-variable/unbounded` (all `^5.3.1`, OFL-1.1);
  - `devDependencies`: `@playwright/test` (`^1.65`, Apache-2.0);
  - `scripts`: `preview` (`vite preview --port 4173 --strictPort`) and `e2e:shots` (`playwright test`).
- `apps/desktop/package-lock.json`
- `apps/desktop/playwright.config.ts` *(new)* and `apps/desktop/e2e/**` *(new; test files are named `*.e2e.ts`, so vitest's default `*.test|spec` glob never collects them)*
- Shell-related tests in `apps/desktop/src/__tests__/`:
  - **existing:** `tiling.test.ts`, `freshness.test.ts`, `correction-round-2.test.ts`, `correction-round-3.test.ts`, `registry-widget.test.ts`, `command-bar-ui.test.ts`, `perf.test.ts`, `static-invariants.test.ts`, `ui-helpers.ts`, and `identity-hook.test.ts` *(created by SPEC-0011, PR #5; it builds `new LayoutManager(…)` and `new Shell(…)`, so the shell rewrite must adapt it under the test-adaptation rule below)*;
  - **new:** `tokens-fonts.test.ts`, `window-chrome.test.ts`, `tabs.test.ts`, `launchpad-model.test.ts`, `launchpad-pointer.test.ts`, `panel-chrome.test.ts`, `persistence.test.ts`, `new-tab.test.ts`, `statusbar.test.ts`, `palette.test.ts`, `ui-kit.test.ts`, `demo-workspace.test.ts`, `shell-perf.test.ts`, `smoke-commands.test.ts` *(A1, P-29)*.
- `docs/screenshots/ui-2.0/spec-0020/**` *(PNG captures only; `docs/screenshots/index.json` is not edited)*

### Authorized Paths — Milestone M2 (Closed List; separate PR after SPEC-0006 is on `main`)
- `apps/desktop/src-tauri/tauri.conf.json`: ONLY
  - the keys of `app.windows[0]` listed in §4.2;
  - the `script-src`, `style-src`, `style-src-attr`, `font-src`, `connect-src` and `worker-src` directives of `app.security.csp`, set to exactly the A4.1 string;
  - `app.security.devCsp` (Q3, decided).
- `apps/desktop/src-tauri/capabilities/window-chrome.json` *(new)*
- `apps/desktop/src/ui/engines/**` *(new: the shared Perspective engine, §4.15)*
- `apps/desktop/src/__tests__/window-chrome-config.test.ts`, `apps/desktop/src/__tests__/perspective-engine.test.ts` *(new)*
- `apps/desktop/src/__tests__/static-invariants.test.ts` *(A3.1, fix round: ONLY the "no direct networking" test. For `ui/engines/perspective.ts` alone, the two calls `fetch(VIEWER_WASM_URL)` and `fetch(SERVER_WASM_URL)` are removed from the text before matching, exactly as in `DOM_HYGIENE_OK` (§6). Every other test in the file, including the SPEC-0011 bootstrap-glob assertions, stays byte-identical)*

### Authorized Paths — Milestone M2.1 (Closed List; one narrow PR after M2, Amendment A6)
- `apps/desktop/src/ui/engines/perspective.ts` *(A6.1 `restorePerspectiveViewer`; A6.2 sheet adoption and map cleanup; A6.3 stylesheet imports and the monospace mapping; A6.4 `lease.lost`, worker listeners and the liveness probe)*
- `apps/desktop/src/ui/engines/perspective.css` *(A6.2 map cleanup, including the `::part(regular-table)` hover value; A6.3 monospace mapping)*
- `apps/desktop/src/ui/engines/perspective-grid.css` *(new: the A6.2 sheet text, exactly)*
- `apps/desktop/src/__tests__/perspective-engine.test.ts`
- `apps/desktop/src/__tests__/static-invariants.test.ts` *(ONLY the rule-2 test: the two exact A6.3 strings are removed from `ui/engines/perspective.{css,ts}` before matching. Every other test in the file stays byte-identical)*
- `apps/desktop/src/__tests__/window-chrome-config.test.ts` *(ONLY the comment at lines 36-38, A6.5; no assertion changes)*
- Nothing else. `tauri.conf.json` (so `csp` and `devCsp`), the capabilities, `package.json`, the lockfile, the shell, the kit and `widgets/**` stay unchanged. The temporary built-binary fixture (§7) is never committed.

**Test-adaptation rule (binding).** Two kinds of existing test assertions are behavioral contracts that must survive: the command-bar items in `correction-round-2/3.test.ts` and `command-bar-ui.test.ts`, and the D5 / identity items in `freshness.test.ts`, `correction-round-2/3.test.ts` and `registry-widget.test.ts`.
- They may be edited **only** for renamed selectors, renamed shell APIs, or the grid→launchpad geometry change. The same rule covers the SPEC-0011 identity-resolution assertions of `identity-hook.test.ts` (one undo entry per opened panel, no undo entry for the resolution, closed or re-symboled panels untouched, rejecting resolvers change nothing and log no symbol).
- An assertion may be removed or weakened only when the PR's handoff carries an `old test name → new test name` mapping that shows equivalent coverage.
- The SPEC-0011 bootstrap-glob assertions in `static-invariants.test.ts` stay byte-identical.

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `apps/desktop/src/registry/**` *(SPEC-0005/0011 lineage: contracts, bootstrap, mock DataHub)*
- `apps/desktop/src/ipc/**`, everything under `apps/desktop/src-tauri/**` *(SPEC-0006; M2 edits only the two files listed above, after SPEC-0006 merges)*
- `apps/desktop/src/widgets/**` *(widget packs, Wave 4+)*
- `apps/desktop/src/command-bar/{catalog,parser,dispatcher,symbols}.ts` *(SPEC-0011 lineage; `search.ts` moved to the M1 list by A1)*
- `apps/desktop/src/telemetry/**` *(the existing `getLogger` / `recentLogs` API is sufficient)*
- `apps/desktop/src/__tests__/{catalog-parity,dispatcher,parser,search,logger,registry}.test.ts` *(`search.test.ts` stays byte-identical after A1: it is the regression guard for the old ranking contract. New ranking tests go in `palette.test.ts`)*
- `apps/desktop/tsconfig.json`, `apps/desktop/src-tauri/gen/**` *(git-ignored and regenerated)*
- `docs/design/**` *(binding reference; `docs/design/ui-2.0/png/**` is never overwritten: running Playwright with `--update-snapshots` is forbidden)*
- `crates/**`, `tools/**`, `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`, `specs/**`, `.sentinel/**`

> **Worktree, Branch & PR Hygiene (human owner, 2026-12-07):**
> - Create worktree `../sentinel-spec-0020` on `feat/spec-0020-terminal-ui-2` from an up-to-date `main` that already contains SPEC-0011 and precondition P1.
> - Push the branch and open a **draft PR** at the start, before the first substantive commit.
> - Commit **and push** after every coherent increment, in this order: tokens+fonts → window chrome (WebView side) → geometry (A1) → layout model → launchpad view → panel chrome + freshness popover → tabs+persistence → ranking (A1) → palette/new-tab/status bar → UI kit → demo + e2e → smoke gate (A1). CI runs on the PR.
> - **M2** is a second branch `feat/spec-0020-m2-window-chrome-engines` (worktree `../sentinel-spec-0020-m2`), cut from `main` after SPEC-0006 merges and after the pre-Wave-4 npm chore; it carries only the M2 paths, has its own draft PR, and must merge before any Wave 4 widget pack branches. It merges only after the A3.4 gate is met: A4 (as revised by A4.1) signed off and applied, and the built-binary CSP check passed against the A4.1 string.
> - Attach the four captures and the perf output to the PR description.
> - Review happens on the PR diff. Merge goes through the PR after the human stage-gate.
> - Never commit `Cargo.lock` or `docs/progress.*`. Never run repo-wide formatters.

---

## 3. Out of Scope

- **Widget bodies, data and topics:**
  - any function's real content (`DES`, `G`, `QM`, `WEI`, …);
  - DataHub topics and DEMO fixture adapters for widgets *(widget-pack Specs)*;
  - Lightweight Charts, uPlot or WebGL usage *(the shell renders no market data)*. The only engine code here is the M2 shared Perspective engine host (§4.15), which renders nothing itself.
- **Catalog and registry changes:**
  - new catalog commands or aliases (none are added here; the UI 2.0 codes arrive through the consolidated catalog amendment, SPEC-0011 A2, before Wave 4). Until then, New-tab suggestions and demo panels whose code is absent from the catalog follow the rules of §4.11 and §4.14;
  - any edit to `registry/contracts.ts` or `bootstrap.ts`;
  - wiring the optional SPEC-0011 A2 context members C3–C5 (`openFunction`, `userState`, `resolveIdentity`, `openExternalUrl`, `requestMaximize`) into the `WidgetMountContext` the shell builds *(a later SPEC-0020 follow-up amendment, not M1 or M2; A3.3)*;
  - the `widgets/*/index.ts` pack glob *(SPEC-0011)*.
- **Multi-window and native OS integration:**
  - native pop-out windows ("Detach" ships disabled, §4.6; Q4);
  - native save dialogs (export downloads through the WebView, §4.6; Q5);
  - OS notifications;
  - the Windows 11 snap-layout flyout on the maximize button;
  - macOS traffic-light placement (v1 draws the same Windows-style controls on every OS).
- **Mirroring layouts into SQLite** through SPEC-0006's `get/save_workspace_layout`. SPEC-0006 runs in parallel, so v1 persists to `localStorage` only (Q6).
- **Link groups that span pages or tabs.** In v1 a group is scoped to one page.
- **Excluded surfaces:** the NASK right rail, RMS, KPI review, SQuant Studio, light theme and i18n. UI copy is English.
- **Freshness semantics:** thresholds and policies stay as they are (SPEC-0011/0006). Only their visuals change, and A1 adds the popover (§4.7).
- **Holiday-aware market status (A1).** The v1 market phase comes from a static regular-session table (`basis: "schedule"`; holidays, half-days and auctions are not checked). A holiday-aware status needs a DataHub topic fed by the `sentinel-core` exchange calendars (`sentinel_core::calendar`, SPEC-0028 M2, keyed by ISO MIC; the shell's exchange codes map to MICs through SPEC-0025's `rosetta::exchange`). That topic belongs to a later DataHub or provider Spec, and the shell then reads it with `basis: "calendar"` (§4.12).
- **CI screenshot and smoke jobs (A1).** Running Playwright in GitHub Actions and uploading captures as artifacts edits `.github/workflows/ci.yml`, which belongs to SPEC-0001. The jsdom smoke gate runs in CI already through `npm run test`.
- **Old trade dress (A1).** Ported cores bring semantics only. No PersonalBB layout, wording or colors enter the UI, and neither does its label table (the `secLabel` exchange-to-suffix map that produced "BZ Equity"). The security selector text stays as DESIGN.md §2.4 defines it.
- **Other Specs' edits:** changes to `/AGENTS.md` and SPEC-0008/0017 (token renames) are Architect edits listed in the report, not this Spec's. No SPEC-0006 amendment is needed (M2 runs after SPEC-0006 merges).

---

## 4. Contracts & Types

Rules S1/S4/S5 and D1/D2/D5 apply in full:
- the shell never imports `src/ipc/**` or `src/widgets/**` except through `bootstrap.ts`;
- it never fetches;
- it never logs user text (command lines, symbols, tab names, screen names);
- every panel header carries a freshness badge.

### 4.1 Design tokens and fonts (`src/styles/**`)

**`src/styles/tokens.css`**
- It is `docs/design/ui-2.0/tokens.css` copied **verbatim**, with exactly two edits:
  - the three `@font-face` lines are removed, because the app registers fonts in `fonts.ts`;
  - the header comment is replaced by a neutral one (`/* Sentinel UI 2.0 tokens. Source of truth: docs/design/ui-2.0/tokens.css (parity-tested). */`).
- Parity test (`tokens-fonts.test.ts`): from both files, take everything from `:root {` to EOF, strip comments and collapse whitespace. The two results must be byte-identical. Any future token change lands in `docs/design` first.
- The `<link>` in `index.html` loads `tokens.css` first.

**`src/styles/fonts.ts`** (self-hosted, CSP-safe; no CSS `@import`, no CDN). The fontsource packages register the families as "Inter Variable" etc., but the tokens name `"Inter"`, `"Inter Tight"` and `"Unbounded"`. Fonts are therefore registered through the CSSOM `FontFace` API under the token names, from the package files resolved by Vite `?url` imports:

```ts
// Exact package files (verified on 5.3.1; a test asserts each import resolves):
//   @fontsource-variable/inter/files/inter-latin-wght-normal.woff2            (+ inter-latin-ext-…)
//   @fontsource-variable/inter-tight/files/inter-tight-latin-wght-normal.woff2 (+ …-latin-ext-…)
//   @fontsource-variable/unbounded/files/unbounded-latin-wght-normal.woff2     (+ …-latin-ext-…)
export const FONT_FAMILIES = ["Inter", "Inter Tight", "Unbounded"] as const;
export const FONT_BLOCK_MS = 150; // max wait before first paint
/** Adds 6 FontFace objects (latin + latin-ext with their unicode-range, weight "100 900" / Unbounded "200 900",
 *  display "block") to doc.fonts; resolves when the latin faces are loaded or after FONT_BLOCK_MS, whichever is first.
 *  Never rejects: a failed face is reported via telemetry (scope "fonts", family only). No-op when FontFace is absent (jsdom). */
export function registerFonts(doc?: Document): Promise<void>;
```

**Other style files.**
- `src/styles/base.css`: reset, hairline scrollbars, `:focus-visible` = 1px `--accent-line` outline, `::selection` = `--accent-dim`, `body { overflow: hidden }`.
- `src/styles/shell.css`: titlebar, tabs, toolbar, canvas, panel chrome, palette, new-tab page, help sheet, status bar.
- The kit's own CSS lives in `src/ui/ui.css` (§4.12).

**Monospace removal.**
- JetBrains Mono and every monospace usage are removed: the `--font-mono` token, the `.mono` class and every `monospace` keyword.
- Tickers and commands render in Inter 500. Code chips render in Unbounded.

**Static style rules** (enforced in `static-invariants.test.ts` over `src/**` excluding `__tests__`, `ipc/`, `widgets/`; CSS is checked with comments stripped; `styles/tokens.css` is exempt from rules 1–3 because the parity test guards it):
1. No `#hex`, `rgb(a)(` or `hsl(a)(` outside `styles/tokens.css`.
2. Every `font-family:` value is a `var(--font-display|--font-ui|--font-chip)`. No `monospace`, `JetBrains` or `--font-mono` anywhere. *Sole exception (A6.3):* the exact mapping of `--psp-interface-monospace--font-family` to `var(--font-ui)` in `ui/engines/perspective.{css,ts}`. That property name is the viewer's, and the mapping removes monospace from the viewer.
3. Every `font-size:` is a `var(--fs-*)` (or `inherit`).
4. `border-radius:` is one of `var(--radius)`, `var(--radius-md)`, `0` or `50%` (dots only).
5. `box-shadow:` is only `var(--glow)` or `none`.
6. No `gradient(` in CSS.
7. No `!important`.
8. No `https?://`.
9. In TS: no `.innerHTML =`, `insertAdjacentHTML`, `outerHTML =`, `setAttribute("style"` or `.style.cssText`. Only `style.setProperty` and individual CSSOM properties are allowed; CSP `style-src 'self'` blocks style attributes, but not CSSOM writes.
10. No `console.(log|debug|info)`.
11. No `fetch(`, `WebSocket` or `XMLHttpRequest`.
12. No `<table` and no `createElement("table")`.

### 4.2 Custom window chrome (Tauri)

**Milestones.** The WebView side (`window-controller.ts`, titlebar, drag region, controls) ships in **M1** and behaves as the browser no-op controller until M2 lands; with native decorations still on, the app briefly shows both titlebars. The `tauri.conf.json` diff and the capability file below ship in **M2**.

**`tauri.conf.json` diff (exact, M2).** `app.windows[0]` keeps `label` `main`, `title`, `width` 1600, `height` 900, `minWidth` 1024, `minHeight` 640 and `resizable` true. It adds:
- `"decorations": false`
- `"shadow": true` *(keeps the Windows 11 resize hit-area and 1px border; Q2)*
- `"center": true`
- `"backgroundColor": "#000000"` *(no white flash before first paint)*

`app.security.csp` is exactly the A4.1 string. Its `style-src` is `'self'` plus the two A4.1 hashes and nothing else, and no `'unsafe-inline'` appears in `script-src` or `style-src`. The only `'unsafe-inline'` in `csp` is the A4 `style-src-attr` source. The hashes are tied to the pinned `@perspective-dev/viewer` 5.12.0 and follow the A4.1 viewer-upgrade rule. Nothing else in the file changes. In particular, `app.security.capabilities` is **not** set, so Tauri keeps auto-discovering every file in `capabilities/`. SPEC-0006 must not set it either without listing `window-chrome`.

**`src-tauri/capabilities/window-chrome.json` (new, exact):**
```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "window-chrome",
  "description": "Custom titlebar: drag region and window controls (SPEC-0020)",
  "windows": ["main"],
  "permissions": [
    "core:window:allow-start-dragging",
    "core:window:allow-minimize",
    "core:window:allow-toggle-maximize",
    "core:window:allow-close",
    "core:window:allow-is-maximized"
  ]
}
```
`cargo check -p sentinel-desktop` validates the file against the ACL at build time through `tauri-build`.

**`src/shell/window-controller.ts`:**
```ts
export interface WindowController {
  readonly native: boolean;                 // true only inside Tauri
  startDragging(): Promise<void>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  close(): Promise<void>;
  isMaximized(): Promise<boolean>;
}
/** isTauri() (from @tauri-apps/api/core) ? controller over getCurrentWindow() (@tauri-apps/api/window, resolved lazily)
 *  : browser no-op controller (native=false, isMaximized() resolves false). Errors are caught and logged
 *  (scope "window", operation name only); they never throw into the UI. */
export function createWindowController(): WindowController;
```

**Drag region behavior.**
- The drag region is the titlebar's free space: every titlebar pixel that is not a tab, button or the command line.
- On `mousedown` with `buttons === 1`:
  - `detail === 2` calls `toggleMaximize()`;
  - otherwise it calls `startDragging()`.
- The `data-tauri-drag-region` attribute is **not** used; the behavior is explicit and unit-testable.
- The maximize glyph switches between maximize and restore after each toggle and on the DOM `resize` event, via `isMaximized()`. No event-listen permission is needed.

**Window controls.**
- Each control is 46×32. Glyphs are 10px hairline icons.
- Close hovers to `--down`; the others hover to `--glass-hover`.
- In a plain browser (Vite dev, vitest, Playwright) the controls render identically and do nothing.

### 4.3 Workspace model: tabs, pages, screens (`src/shell/workspace.ts`)

```ts
export const MAX_TABS = 16, MAX_PAGES_PER_TAB = 8, MAX_SCREENS = 64, CLOSED_TAB_STACK = 10, MAX_MOUNTED_PANELS = 36;
export interface PageModel { readonly id: string; name: string; readonly layout: LayoutManager }   // §4.5
export interface TabModel {
  readonly id: string;
  title: string;                // "New tab" until the first panel opens, then "<CODE> <catalog title>" unless renamed
  titleIsCustom: boolean;
  chip?: string;                // optional Unbounded chip (automatic: first panel's code; settable via rename popover)
  readonly pages: PageModel[];
  activePageIndex: number;
}
export interface ScreenSnapshot { readonly name: string; readonly savedAtUtc: string; readonly page: PersistedPageV1 }  // §4.9
export class WorkspaceModel {
  constructor(opts: { persistence: WorkspacePersistence; now?: () => number });
  subscribe(listener: () => void): () => void;
  get tabs(): readonly TabModel[]; get activeTab(): TabModel; get activePage(): PageModel; get screens(): readonly ScreenSnapshot[];
  newTab(opts?: { title?: string }): TabModel | undefined;             // undefined at MAX_TABS
  closeTab(id: string): boolean;                                       // pushes a serialized snapshot onto the closed stack;
                                                                       // closing the last tab leaves one fresh "New tab"
  reopenClosedTab(): TabModel | undefined;                             // Ctrl+Shift+T; panels come back pending/STALE (D5)
  activateTab(id: string): void; cycleTab(delta: 1 | -1): void; activateTabIndex(i: number): void;
  renameTab(id: string, title: string): boolean;                       // trimmed, 1..48 chars; empty = revert to automatic
  moveTab(id: string, toIndex: number): boolean;                       // drag reorder and Ctrl+Shift+PageUp/PageDown
  addPage(): PageModel | undefined; removePage(index: number): boolean; renamePage(index: number, name: string): boolean;
  activatePage(index: number): void; cyclePage(delta: 1 | -1): void;
  saveScreen(name: string): ScreenSnapshot;                            // current page; same name overwrites (UI confirms)
  deleteScreen(name: string): boolean;
  loadScreen(name: string, target: "current-page" | "new-tab"): boolean; // current page: one undo entry on that page
}
```
- The closed-tab stack lives in memory only (session). Tab and page operations are **not** layout-undo entries.
- **Mount policy.** The active page's panels are mounted and visible. Other visited pages stay mounted but `hidden` (`setVisible(false)`) up to `MAX_MOUNTED_PANELS`. Beyond that, the least-recently-visited pages are dehydrated: their widgets are unmounted and their state is kept. A dehydrated page remounts on activation. Every subscription ends on unmount, per the widget contract.

### 4.4 Shell module map and public API (`src/shell/**`)

| File | Responsibility |
|---|---|
| `Shell.ts` | Root orchestrator: builds titlebar, launchpad host, status bar, palette, help sheet; owns the global keyboard map (§4.8) |
| `layout.ts` | `LayoutManager` (one launchpad page, §4.5). Still exports `PanelSpec` **with an unchanged shape** (imported by the protected `dispatcher.ts`), plus `PanelState`, `Rect`, `TickerGroup`, `TICKER_GROUPS`, `PresetId`, `PRESETS`, `autoTile` |
| `workspace.ts` | §4.3 |
| `persistence.ts` | §4.9 |
| `FreshnessBadge.ts` | Unchanged exported types and functions; new visuals (§4.7) |
| `PanelView.ts` | Panel chrome + widget mount lifecycle (§4.6) |
| `SecuritySelector.ts`, `LinkGroupMenu.ts`, `PanelOptionsMenu.ts` | Header controls (§4.6) |
| `interaction.ts` | Pointer gestures, snapping, dock zones (§4.5). Calls `geometry.ts` and holds no geometry math of its own |
| `geometry.ts` | *(A1, P-25)* Pure integer-px geometry: clamp, magnet, grid, resize, dock zones and rects, placement, cascade, rect repair, usable canvas, visibility (§4.5). No DOM |
| `LaunchpadView.ts`, `LaunchpadToolbar.ts` | Canvas host, keyed reconcile, zoom; 28px toolbar (§4.5) |
| `AddComponentPicker.ts`, `ScreensMenu.ts`, `PageMenu.ts` | Toolbar popovers |
| `Titlebar.ts`, `TabStrip.ts`, `window-controller.ts` | §4.2, §4.8 |
| `NewTabPage.ts`, `StatusBar.ts`, `HelpSheet.ts` | §4.11, §4.13 |
| `throughput.ts` | Counting `DataHubClient` decorator for the status bar (§4.13) |
| `demo/demo-workspace.ts` | `?demo=1` fixtures (§4.14) |

```ts
export interface ShellOptions {
  registry: Registry;
  preset?: PresetId;                       // tile preset of the first page (default "32:9")
  now?: () => number;                      // monotonic ms (double-Esc), injectable
  wallClock?: () => number;                // epoch ms for the titlebar clock (demo freezes it)
  keyTarget?: Document | HTMLElement;
  persistence?: WorkspacePersistence;      // default: createLocalStoragePersistence(); tests: createMemoryPersistence()
  windowController?: WindowController;     // default: createWindowController()
  demo?: DemoOptions;                      // §4.14
}
export class Shell {
  constructor(root: HTMLElement, opts: ShellOptions);
  readonly tabs: WorkspaceModel; readonly commandBar: CommandBar;
  get layout(): LayoutManager;             // active page of the active tab (test compatibility)
  get canvas(): HTMLElement;               // active page canvas element
  get panelElements(): readonly HTMLElement[];
  executeInput(line: string, opts?: { target?: "current" | "new-tab" }): string | undefined; // error text or undefined
  openHelp(): void; closeHelp(): void; get isHelpOpen(): boolean;
  stepZoom(delta: 1 | -1): number;         // replaces stepTopbarScale (Ctrl+Alt+Up/Down)
  destroy(): void;
}
```

**`executeInput` semantics** (dispatcher semantics kept):
1. `planCommand(line, usingMockDataHub ? mockIdentityResolver : unresolvedIdentity)`.
2. On a parse error, return the error. The return type stays `string | undefined`; the palette computes the A1 "Did you mean" offer itself from the same line (§4.10).
3. On a full page (12 panels), return `"Page full (12 panels). Add a page or close a panel."`.
4. Otherwise call `layout.openPanel(spec)`, which is one undo entry. When the mock path supplied a FIGI, set `figiOrigin = "mock"`.
5. On the live path, when `registry.resolveIdentity` exists, await it. Apply the result through the SPEC-0011 no-undo method (`applyResolvedIdentity`, §4.5), with `figiOrigin = "verified"`.
6. A brand-new tab's automatic title becomes `<code> <catalog title>`.

### 4.5 Launchpad page model (`layout.ts`) and interaction (`interaction.ts`, `LaunchpadView.ts`)

```ts
export const GRID_PX = 8;                               // snap step ("Snap 8px")
export const GUTTER_PX = 4;                             // gap used by tile presets, dock zones and placement
export const MAX_PANELS_PER_PAGE = 12;                  // perf budget cap
export const MIN_PANEL: Readonly<{ w: number; h: number }> = { w: 200, h: 120 };  // px
export type TickerGroup = "A" | "B" | "C" | "D" | "None";           // widened from A|B|C|None
export const TICKER_GROUPS: readonly TickerGroup[] = ["A", "B", "C", "D", "None"];
export type PresetId = "16:9" | "32:9";
export const PRESETS: Readonly<Record<PresetId, { id: PresetId; label: string; cols: number; rows: number; maxPanels: 12 }>>;
//  "16:9": { label "16:9 notebook",  cols 12, rows 8 }   "32:9": { label "32:9 ultrawide", cols 24, rows 6 }  (tile templates)
export interface Rect { x: number; y: number; w: number; h: number }  // integer CSS px, canvas coordinates (zoom 1)
export interface CanvasSize { width: number; height: number }         // host size in px
export type DockZone = "left" | "right" | "top" | "bottom" | "top-left" | "top-right" | "bottom-left" | "bottom-right" | "fill";
export interface PanelState {   // SPEC-0005 fields unchanged, plus:
  /* id, commandCode, invokedCode, title, symbol?, figi?, exchange?, assetClass?, modifier?, group, rect, freshness */
  z: number;                                   // stacking order; focus raises to max+1 (normalized past 10_000)
  displayOverride?: { chip?: string; title?: string; suffix?: string };  // demo-only (§4.14); never set by the dispatcher
  figiOrigin?: "mock" | "verified";            // S4/D2: a "mock" FIGI is never kept on a live DataHub (§4.9)
  functionTab?: string;                        // last active function tab (PanelHost, §4.6)
}
export class LayoutManager {
  constructor(opts?: { preset?: PresetId; canvas?: CanvasSize; idPrefix?: string });
  // observation (unchanged names): subscribe, preset, panels, focusedPanelId, focusedPanel, getPanel, undoDepth, redoDepth
  get maximizedId(): string | undefined; get locked(): boolean; get snap(): boolean; get canvasSize(): CanvasSize;
  // UNDOABLE: exactly one undo entry per successful call; refused (false/undefined) while locked, except open
  openPanel(spec: PanelSpec, at?: Rect): PanelState | undefined;   // undefined at MAX_PANELS_PER_PAGE
  closePanel(id: string): boolean; closeFocused(): boolean;
  movePanel(id: string, dir: Direction, toEdge?: boolean): boolean;  // keyboard: GRID_PX step; toEdge: canvas edge - GUTTER_PX; overlap allowed
  resizePanel(id: string, dir: Direction, toEdge?: boolean): boolean;// Alt+Arrow grow/shrink GRID_PX; toEdge: to canvas edge
  commitRect(id: string, rect: Rect): boolean;                       // end of a pointer gesture (rect already snapped by geometry.ts);
                                                                     // normalizes via normalizeRect (A1); false if the rect is corrupt
  dockPanel(id: string, zone: DockZone): boolean;                    // rect = dockRect(zone, canvasSize) (A1)
  cascade(): boolean;                                                // A1: cascadeRects over all panels in z order; one undo entry
  tile(preset: PresetId): boolean;                                   // non-overlapping autoTile over the canvas; sets page preset
  setPreset(id: PresetId): boolean;                                  // alias of tile (compat)
  setGroup(id: string, group: TickerGroup): boolean;                 // join adopts the group's symbol; seeding as SPEC-0005
  setSymbol(id: string, figi: string, symbol: string): boolean;      // widget onNavigateSymbol (user action)
  retargetSecurity(id: string, target: { symbol: string; figi?: string; exchange?: string; assetClass?: string;
                   figiOrigin?: "mock" | "verified" }): boolean;     // header security selector (user action)
  replaceWith(page: PersistedPageV1): boolean;                       // screen load
  // NOT undoable (view state or data provenance)
  focus(id: string): boolean; cycleFocus(delta: 1 | -1): string | undefined;   // focus also raises z
  toggleMaximize(id: string): boolean; restoreMaximized(): boolean;
  setLocked(locked: boolean): void; setSnap(snap: boolean): void;
  setCanvas(size: CanvasSize): void;                                 // A1: a size below MIN_CANVAS is ignored (the last usable size is kept)
  setFreshness(id: string, meta: FreshnessMeta): void;
  setFunctionTab(id: string, tabId: string): void;
  applyResolvedIdentity(panelId: string, expectedSymbol: string, identity: CanonicalIdentity): boolean; // SPEC-0011 §4.5 method, signature kept verbatim
  undo(): boolean; redo(): boolean;
  toPersisted(): PersistedPageV1; static fromPersisted(page: PersistedPageV1, opts: { live: boolean; canvas?: CanvasSize }): LayoutManager;
}
```

**Model invariants.**
- `applyResolvedIdentity` never calls `pushUndo()`. This is the SPEC-0005 reviewer follow-up, implemented by SPEC-0011 and kept here under the name SPEC-0011 chose.
  - It also updates `exchange` / `assetClass` (the `layout.ts:515` follow-up) and group propagation.
  - It is a no-op if the panel was closed or its symbol changed in the meantime.
- Undo snapshots and the D5 `identityKey` reconciliation are unchanged: a changed or re-created identity restores as pending/STALE.
- `UNDO_LIMIT` stays at 100. A new undoable change clears redo.
- Focus, z-order, maximize, lock, snap, canvas resize, freshness, function-tab changes and identity resolution create **no** undo entries.

**Geometry (`geometry.ts`; Amendment A1, ported from PersonalBB P-25 as semantics and vectors).** Rects are integer CSS px at zoom 1, in canvas coordinates. Rects loaded from persistence or the demo are rendered exactly as stored once they pass `sanitizeRect` (§4.9), so the demo can reproduce the prototype's px geometry. The canvas scrolls right and down, so a rect may extend past the host, but never into negative coordinates. Tile presets and dock zones leave `GUTTER_PX` gaps. Grid lines sit at `GUTTER_PX + k·GRID_PX`. Keyboard moves and resizes step by `GRID_PX` from the current position and do not re-snap.

```ts
export const MAGNET_PX = 8, DOCK_EDGE_PX = 24, PLACE_STEP_PX = 32, CASCADE_STEP_PX = 24, MIN_SHOWN_PX = 24, MAX_COORD_PX = 16_384;
export const MIN_CANVAS: Readonly<CanvasSize>;      // { width: MIN_PANEL.w + 2*GUTTER_PX, height: MIN_PANEL.h + 2*GUTTER_PX } = 208 × 128
export const DEFAULT_CANVAS: Readonly<CanvasSize>;  // { width: 1920, height: 1000 }
export type Side = "n" | "s" | "e" | "w";
export function gridLine(v: number): number;                                         // GUTTER_PX + Math.round((v - GUTTER_PX) / GRID_PX) * GRID_PX
export function clampMove(r: Rect, c: CanvasSize): Rect;
export function magnetMove(r: Rect, others: readonly Rect[], c: CanvasSize, reach?: number): { rect: Rect; caughtX: boolean; caughtY: boolean };
export function snapMove(raw: Rect, others: readonly Rect[], c: CanvasSize, snap: boolean): Rect;
export function resizeRect(start: Rect, handle: ResizeHandle, dx: number, dy: number, c: CanvasSize): Rect;
export function magnetResize(r: Rect, handle: ResizeHandle, others: readonly Rect[], c: CanvasSize, reach?: number): { rect: Rect; caught: ReadonlySet<Side> };
export function snapResize(start: Rect, handle: ResizeHandle, dx: number, dy: number, others: readonly Rect[], c: CanvasSize, snap: boolean): Rect;
export function tileRect(f: { x0: number; x1: number; y0: number; y1: number }, c: CanvasSize): Rect;   // fractions 0..1 → px
export function dockRect(zone: DockZone, c: CanvasSize): Rect;
export function dockZoneAt(px: number, py: number, c: CanvasSize): DockZone | null; // pointer in canvas px; may be < 0 or > size
export function defaultPanelSize(c: CanvasSize): { w: number; h: number };
export function coverage(r: Rect, others: readonly Rect[]): number;
export function placeRect(others: readonly Rect[], c: CanvasSize, anchor?: Rect): Rect;
export function cascadeRects(n: number, c: CanvasSize): Rect[];
export function normalizeRect(r: Rect): Rect | null;
export function sanitizeRect(raw: unknown): Rect | null;
export function repairRects(list: readonly unknown[], fallback: (index: number, accepted: readonly Rect[]) => Rect): { rects: Rect[]; repaired: number[] };
export function usableCanvas(measured: CanvasSize, windowSize?: CanvasSize): { size: CanvasSize; measured: boolean };
export function anyVisible(rects: readonly Rect[], viewport: Rect): boolean;
```

The following rules are normative. In them, `clamp(v, a, b) = min(max(v, a), max(a, b))`, `G = GUTTER_PX`, and `W`/`H` are the canvas size.
1. **`clampMove`.** It sets `x = clamp(x, 0, W − w)` and `y = clamp(y, 0, H − h)`. A rect wider or taller than the canvas lands at 0 on that axis.
2. **Magnet lines.**
   - Lead lines (the left or top side) start as `[G]`. Trail lines (the right or bottom side) start as `[W − G]` / `[H − G]`.
   - For each other panel `o`, let `dx` and `dy` be the gaps between the two rects on each axis (0 when they overlap on that axis).
   - If `dy ≤ reach`, x gets the lead line `o.x + o.w + G` and the trail line `o.x − G` ("beside": the panels touch with a gutter).
   - If `dy ≤ 4·reach`, x also gets the lead line `o.x` and the trail line `o.x + o.w` ("near": the edges align flush).
   - The y lines are built the same way, using `dx`.
3. **Magnet on an axis.**
   - `s` is the lead line nearest the lead side, and `e` is the trail line nearest the trail side, each only within `reach` (on equal distance, the earlier line in list order wins).
   - If there is neither, the axis is unchanged.
   - Otherwise the side with the smaller distance wins, and the lead side wins a tie. The position becomes `s` or `e − size`.
4. **`snapMove`.**
   - First `b = clampMove(raw)`, rounded to integers.
   - With snap on, each axis takes the magnet position if the magnet caught it; otherwise it takes `gridLine(position)`. The result is clamped again.
   - **The magnet wins over the grid.** PersonalBB applied the grid last; Sentinel deviates on purpose so `G` gaps survive the single "Snap 8px" toggle.
   - With snap off, `snapMove` returns `b` unchanged.
5. **`resizeRect`.** This is the PersonalBB edge model:
   - `e`: `w = clamp(w + dx, MIN.w, W − x)`;
   - `s`: `h = clamp(h + dy, MIN.h, H − y)`;
   - `w`: `x' = clamp(x + dx, 0, x + w − MIN.w)` and `w' = x + w − x'`;
   - `n`: likewise on y.
   Only the dragged sides move.
6. **`magnetResize`.** Only the dragged sides may stick. A side moves to the nearest line within reach only if the resulting size stays at least `MIN_PANEL`.
7. **`snapResize`.**
   - It runs `resizeRect`, then (with snap on) `magnetResize`.
   - Every dragged side the magnet did not catch moves to `gridLine`, but only if the size stays at least `MIN_PANEL` and the side stays within `[0, W]` / `[0, H]`.
   - Sides that were not dragged never move.
8. **`tileRect`.**
   - `lead(v) = G + round((L − 2G)·v) + (v > 0 ? G/2 : 0)`.
   - `trail(v) = G + round((L − 2G)·v) − (v < 1 ? G/2 : 0)`.
   - The rect is `x = lead(x0)`, `w = trail(x1) − x`, and the same for y.
   - `dockRect` maps the zones to fractions: `left` [0,½]×[0,1], `right` [½,1]×[0,1], `top` [0,1]×[0,½], `bottom` [0,1]×[½,1], the four quarters, and `fill` [0,1]². `tile()` presets convert each `autoTile` grid cell to fractions (`x0 = x/cols`, `x1 = (x + w)/cols`, and the same for y with `rows`) and pass them through `tileRect` as well.
9. **`dockZoneAt`.**
   - Edge flags: `l = px ≤ 24`, `r = px ≥ W − 24`, `t = py ≤ 24`, `b = py ≥ H − 24`. With none set, the result is `null`.
   - Corner shares: `cx = max(56, round(0.12·W))` and `cy = max(56, round(0.15·H))`.
   - Corners are checked first, in order: `top-left` = `(l && py ≤ cy) || (t && px ≤ cx)`, then `top-right`, `bottom-left`, `bottom-right` (symmetric).
   - Next, `py < 0` (the pointer past the top edge, over the toolbar) gives `fill`.
   - Otherwise the result is `left`, `right`, `top`, then `bottom`, in that order.
10. **`defaultPanelSize`.** `w = max(MIN.w, floor8((W − 4G)/3))` and `h = max(MIN.h, floor8((H − 3G)/2))`, with `floor8(v) = floor(v/8)·8`. Three columns and two rows fit with gutters.
11. **`coverage(r, others)`.** The sum of `area(r ∩ inflate(o, G))` over every other panel, where `inflate` grows the rect by `G` on each side (half-open intervals). Overlaps among the others count twice; that is accepted.
12. **`placeRect`** (`openPanel` without `at`):
    - The size comes from rule 10. An empty page places the panel at `(G, G)`.
    - Candidate x values are `{G} ∪ {G + k·PLACE_STEP_PX} ∪ {o.x + o.w + G for each o}`; y values likewise with `o.y + o.h + G`. Only candidates with `x + w ≤ W − G` and `y + h ≤ H − G` are kept.
    - The scan goes y ascending, then x ascending, and keeps the first candidate with the strictly least `coverage`.
    - If that least value is at most `0.3·w·h`, the candidate is used; a value of 0 is first-fit.
    - Otherwise the panel cascades from `anchor` (the focused panel, or the top-z panel if none is focused) to `(a.x + 24, a.y + 24)` if that fits inside `W − G` / `H − G`, and to `(G, G)` if it does not. Overlap is allowed.
13. **`cascadeRects(n)`.**
    - Size: `w = min(W − 2G, max(520, round8(0.55·W)))` and `h = min(H − 2G, max(340, round8(0.6·H)))`, with `round8(v) = round(v/8)·8`.
    - The first rect starts at `(G, G)`; each next one moves `+24, +24`.
    - When the next rect would pass `W − G` or `H − G`, it restarts at `(G, G)`.
    - `LayoutManager.cascade()` applies the rects to the panels in ascending z order (one undo entry) and is offered as **Cascade panels** in the toolbar's Desktop ▾ menu, after a separator.
14. **`normalizeRect`** (used by `commitRect` and `openPanel(at)`):
    - It returns `null` if any field is not finite; `commitRect` then returns `false` with no undo entry.
    - Otherwise it rounds each field, raises `w`/`h` to at least `MIN_PANEL`, caps them at `MAX_COORD_PX`, and clamps `x ∈ [0, MAX_COORD_PX − w]` (y likewise).
    - It never re-snaps.
15. **`sanitizeRect`** (persisted or demo data, §4.9) returns `null` when:
    - the value is not an object;
    - any of x, y, w or h is not a finite **number** (a numeric string is rejected);
    - after rounding, `w` or `h` is below `MIN_SHOWN_PX`;
    - `x + w < MIN_SHOWN_PX` or `y + h < MIN_SHOWN_PX` (the panel sits at negative coordinates, which scrolling cannot reach);
    - `x` or `y` is greater than `MAX_COORD_PX − MIN_SHOWN_PX`.

    Otherwise `w`/`h` are raised to at least `MIN_PANEL` and capped at `MAX_COORD_PX`, and `x`/`y` are clamped into `[0, MAX_COORD_PX − w]` / `[0, MAX_COORD_PX − h]`.
16. **`repairRects`.** Every entry goes through `sanitizeRect`. A rejected entry `i` takes `fallback(i, accepted)`, a fresh object. On load the fallback is `placeRect(accepted, canvas)` over the panels already accepted in persisted order. The function returns the repaired indexes.
17. **`usableCanvas`.**
    - A measured size is usable when both sides are finite and at least `MIN_CANVAS`.
    - Otherwise the function uses `windowSize` with its height reduced by the 80px of chrome (titlebar 32 + toolbar 28 + status bar 20; width unchanged) when that is usable, and `DEFAULT_CANVAS` when it is not. In both fallback cases `measured` is `false`.
    - `LayoutManager.setCanvas` ignores unusable sizes, so no placement, tile, dock or cascade is ever computed against a hidden or 0×0 host. This was PersonalBB's root cause: a 2×2 tile computed on an 8×8 px desk gave `w = −1`, which was saved and restored off-screen.
18. **`anyVisible`.** True when some rect overlaps `viewport` by at least `MIN_SHOWN_PX` on both axes.

**All-offscreen detection (`LaunchpadView`).**
- **When it runs.** 320 ms after a reconcile, host resize, scroll or zoom change, and only when all of these hold: the host measures usable, the page has at least one panel, and no panel is maximized.
- **Viewport.** The host's visible region in canvas coordinates: scroll offset and client size, each divided by the zoom.
- **Overlay.** If `!anyVisible(rects, viewport)`, the view shows an `EmptyState` overlay: "**No panel is visible.** <n> panels are outside the visible area." It has two actions:
  - **Arrange panels**: `tile(page preset)`, one undo entry;
  - **Scroll to panels**: scrolls to the smallest panel x/y, no undo entry.
- The overlay disappears as soon as a panel becomes visible.
- Each appearance is logged once as `launchpad panels offscreen` with `{ count }` only.

**Pointer gestures (`interaction.ts`).**
```ts
export type ResizeHandle = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
export class GestureController {
  constructor(layout: LayoutManager, view: { elementOf(id: string): HTMLElement | undefined; zoom(): number }, raf?: (cb: FrameRequestCallback) => number);
  begin(panelId: string, kind: "move" | ResizeHandle, clientX: number, clientY: number): void;
  move(clientX: number, clientY: number): void;   // rAF-coalesced: at most one style write per frame
  end(): void;                                    // commitRect or dockPanel: exactly one undo entry
  cancel(): void;                                 // Esc during a gesture: restore, no undo entry
}
```
- **Hit zones.** The header's drag handle and empty header area start `move`. The 8 resize handles are 4px edge strips plus 8×8 corners, with the matching resize cursors.
- **Pointer capture.** The gesture uses `setPointerCapture` and falls back to mouse events (jsdom).
- **During a gesture:**
  - only the active panel's `transform: translate3d(...)` (move) or `width`/`height` (resize) is written, via CSSOM;
  - the model is not notified;
  - other panels are untouched;
  - the body gets class `is-gesturing`, and widgets keep rendering.
- **Snap and dock (A1).**
  - Each frame of a move computes `snapMove(raw, others, canvas, snap)`, and each frame of a resize computes `snapResize(...)`. `others` are the page's other visible panels; a maximized panel is never among them.
  - With snap on, the magnet (canvas margins and neighbor edges, with `GUTTER_PX` gaps, within `MAGNET_PX`) wins on any axis it catches, and the 8px grid applies otherwise.
  - While a move's pointer gives `dockZoneAt(...) !== null`, a 1px `--accent-line` outline previews `dockRect(zone)`, and dropping calls `dockPanel(zone)` instead of `commitRect`.
  - All geometry comes from `geometry.ts`; `interaction.ts` holds no geometry math of its own.
- **Lock.** Locked pages ignore gesture starts, and their close buttons are hidden.
- **Maximize.** A maximized panel fills the canvas host; the other panels get `setVisible(false)`. Double-clicking the header, the ▢ button, `Ctrl+Shift+M` and `Esc` restore it.

**Canvas (`LaunchpadView.ts`).**
- Canvas size = host size (window − titlebar 32 − toolbar 28 − status bar 20; 1920×1000 at 1920×1080). Panels outside the host extend a scrollable canvas.
- Zoom steps are `["fit", 0.85, 1, 1.15, 1.3, 1.5]`, driven by the toolbar's right segment and `Ctrl+Alt+↑/↓`. Zoom is CSS `transform: scale()` on the canvas content, and pointer math divides by the zoom.
- Reconciliation is keyed by panel id and writes only changed fields (as SPEC-0005 did).

**Launchpad toolbar (28px)**, exactly as in `screens/01-launchpad.html`, with hairline separators between groups:
- left: **Save screen** · **Screens ▾** | **+ Add component** | **↶** **↷** | **Page n of k ▾** (switch, add up to 8, rename, delete with confirm) | **Lock layout** (toggle) · **Snap 8px** (toggle, on by default);
- right: **Desktop 16:9 ▾** (tile/dock preset menu: 16:9 notebook, 32:9 ultrawide, then a separator and **Cascade panels** (A1); the label shows the page preset) · **100% ▾** (zoom menu) | panel count **`n panels`** (tooltip "max 12 per page").
- Undo and redo are disabled when their depth is 0.

**Built-in launchpad control panel (`WS`).** Executing the catalog command `WS` (Workspaces) opens a shell-owned system panel instead of a placeholder. It matches the floating "Launchpad" panel of the prototype and the owner reference:
- the header shows a muted live clock and `Launchpad: <tab title>`, then Options, maximize and close; there is no code chip, security selector, link square or freshness badge, because it is not a data surface (D5 applies to data widgets);
- the body is one compact 30px row: Save screen, Screens ▾, an "Add component" field, undo/redo, a page segmented control (1, 2, …), "Desktop" and `+` (new page).
It counts toward the 12-panel cap. `PanelView` renders it before any registry lookup, and every other code goes through `registry.findWidget` unchanged.

**Add component picker.**
- A popover over the catalog: ranked filter via `rankCommands` from `search.ts` (A1, §4.10; same tiers, fold and recency as the palette, with `limit` = the full catalog); domain tabs All + the 7 domains; rows show code chip · title · aliases · scope · a `Widget` or `Placeholder` chip from `registry.findWidget`.
- Picking a command opens it on the current page with a `PanelSpec` built from the catalog entry (`pendingFreshness()`). The builder is exported as the pure `panelSpecFromCatalog(entry: CommandSpec, focused?: PanelState): PanelSpec` from `AddComponentPicker.ts`, and the smoke gate (§4.14) reuses it.
- A `security`-scope command adopts the focused panel's symbol when the asset class applies. Otherwise it opens with an empty selector, focused.

### 4.6 Panel chrome (`PanelView.ts`) and the Panel Host API (`src/ui/panel-host.ts`)

**Header anatomy (26px, exactly DESIGN.md §2.4 / owner ref #09):**
`[⠿ drag] [CODE chip] [Title + optional suffix] ··· [security selector ▾] [link square] ····· [freshness] [≡ Options] [▢ maximize] [× close]`
- **Surface.** The header is `--surface-2` with a 1px bottom hairline `--line`. The body is `--surface`. The default border is `--line`.
- **Focus.** A focused panel gets a `--line-strong` border and a 1px `--accent` top rule.
- **Title.** Inter 500 `--fs-title`. *(A2.6)* When the panel shows a visible security selector and its `displayOverride` sets no `title`, the visible header title is the function's registration or catalog title, for example "Security description" for `DES`. The panel's `aria-label` keeps the security the visible title no longer carries: `<chip> <SYMBOL> <function title>` (e.g. `DES AAPL Security description`), so two panels on different securities stay distinguishable. `PanelSpec.title` is unchanged (tabs, persistence), and `dispatcher.ts` is not touched. Global-scope panels and panels without a visible selector keep their title.
- **Code chip.** Unbounded `--fs-micro` on `--glass`.
- **Security selector.** Rendered only for `security` / `either` scope commands.
  - At rest it is a hairline box showing `SYMBOL` (Inter 500) plus the asset class in `--text-muted` and a chevron.
  - *(A1, P-27)* Its `aria-label` and kit tooltip read `<SYMBOL> <asset class> · <market phase label>` (§4.12 `MARKET_PHASE_LABEL`, e.g. "AAPL EQ · Open", "BTC CC · Trades 24/7"). The visible text is unchanged, because DESIGN.md §2.4 fixes the header (Q9). The phase is recomputed on the status-bar one-second tick and on a security change.
  - Clicking it or typing turns it into an input, with a symbol-only suggestion list (`suggest()` results of kind `symbol`, limit 8).
  - `Enter` re-targets the panel: one undo entry, via `retargetSecurity`. The typed text is validated through `planCommand("<typed> <invokedCode>")`, so the grammar and identity rules of the dispatcher apply unchanged.
  - On the live path, identity is then resolved without an undo entry.
  - `Esc` cancels.
- **Link group.** An 8px square in `--link-a..d`, or a hairline outline for None.
  - Click opens a menu: None, A, B, C, D, with keyboard support.
  - Panels in the same group (same page) follow each other's security, using the SPEC-0005 propagation and D5 rules.
- **Options (≡ Options).** The button shows the icon and the word "Options". It opens a 210px `Menu`, item for item as in `screens/01-launchpad.html`:
  - section label "Export": **Export as CSV** (`Ctrl+E`), **Export as PNG**;
  - separator, then **Settings**, **Link group ▸** (None/A/B/C/D), **Detach to new window** (**rendered disabled**, with the tooltip "Detached windows arrive in a later Spec"; Q4);
  - separator, then **Help** (`F1`).

  Export and Settings are enabled only when the widget registered a handler through the Panel Host. Export downloads `ExportResult` through a Blob plus an anchor `download`.
- **Maximize / restore and close.** Close is hidden on locked pages.
- **Function tab row (22px, optional).** Rendered only when the widget calls `setFunctionTabs`. It uses the titlebar tab style.

**Panel Host API.** The shell-to-widget channel that leaves the frozen contracts untouched. A widget gets the host with `getPanelHost(container)`; it never imports `src/shell/**`.
```ts
export interface FunctionTab { readonly id: string; readonly label: string; readonly disabled?: boolean }
export type ExportFormat = "csv" | "png";
export interface ExportResult { readonly filename: string; readonly mime: string; readonly data: Blob | string }
export interface PanelHelp { readonly summary: string; readonly sections?: readonly { title: string; body: string }[] }
export interface PanelHost {
  readonly panelId: string;
  readonly initialFunctionTab: string | undefined;              // restored from persistence
  setFunctionTabs(tabs: readonly FunctionTab[], activeId: string, onSelect: (id: string) => void): void;
  setActiveFunctionTab(id: string): void;
  clearFunctionTabs(): void;
  setExportHandler(handler: ((format: ExportFormat) => Promise<ExportResult>) | undefined, formats?: readonly ExportFormat[]): void;
  setSettingsRenderer(render: ((container: HTMLElement) => () => void) | undefined): void;  // returns dispose
  setHelp(help: PanelHelp | undefined): void;
  setTitleSuffix(text: string | undefined): void;               // e.g. "North America Equities"
  setDemoData(on: boolean): void;                               // "Demo data" label, bottom-right of the body
  setBusy(busy: boolean): void;                                 // 1px accent progress hairline under the header
  setRefreshHandler(handler: (() => Promise<void>) | undefined): void;  // A1: "Refresh now" in the freshness popover (§4.7);
                                                                // the widget re-requests through its DataHub topics (S4); the shell never fetches
}
/** Returns the host the shell registered for this mount container, or undefined (e.g. widget unit tests). */
export function getPanelHost(container: HTMLElement): PanelHost | undefined;
/** Shell-only. WeakMap-backed; returns an unregister function. */
export function registerPanelHost(container: HTMLElement, host: PanelHost): () => void;
```
- **One host per mount generation.** After `unmount` or a remount, every method of the old host is a no-op. This is the same provenance rule as the D5 callbacks.

**Mount lifecycle hardening** (the SPEC-0005 follow-up for `PanelView.ts:152`):
1. `unmountCurrent()` bumps the generation **before** calling the old widget's `unmount()`. The call is wrapped in `try/catch`; on throw, it logs `log.error("widget unmount threw", { panel, code })` and **the remount continues**.
2. `widget.mount()` is wrapped the same way. On throw, the body shows an `EmptyState` ("**This function failed to load.** Close the panel or try again.") with a Retry action, the freshness stays pending/STALE, and the failure is logged.
3. `setVisible()` calls are wrapped the same way.

No user text (symbol, modifier, dot-command name) is ever logged.

**Placeholder body.** It applies when no widget is registered. It keeps the SPEC-0005 rows (Command, Invoked, Symbol, FIGI, Exchange, Asset class, Modifier, Group) in `dl.placeholder`, rendered with the kit's `KeyValue`, plus the Statement "**<CODE> is not available yet.** Its widget arrives with a later Spec." The mock-path subscription logic is unchanged.

### 4.7 Freshness badge visuals (`FreshnessBadge.ts`, rule D5)

`FreshnessCode`, `FreshnessMeta` and every function keep their signatures and behavior. Only the color map and markup change:
```ts
export const FRESHNESS_COLOR_TOKEN: Readonly<Record<FreshnessCode, string>> =
  { A: "--accent", L: "--text-muted", S: "--warn", STALE: "--warn", "*": "--warn" };
```
- The badge is the code letter (Inter 500 `--fs-micro`) preceded by a 5px dot.
  - For `A`, the dot and letter are `--accent` and the dot has `box-shadow: var(--glow)`.
  - For the other codes the dot is flat.
- The tooltip (kit `Tooltip`) and `aria-label` keep the SPEC-0005 wording: description | source | updated | entitlement note.

**Freshness popover (A1, P-27).** The badge is rendered as a `button` with `aria-haspopup="dialog"` and `aria-expanded`. A click, `Enter` or `Space` opens a 240px `openPopover` anchored below it. A second activation, `Esc` or an outside click closes it, and focus returns to the badge. It is never opened for the `WS` system panel, which has no badge. Content, top to bottom:
1. **Head.** The badge dot plus `FRESHNESS_DESCRIPTION[code]`. When the panel holds `pendingFreshness()`, it reads "Waiting for data" instead.
2. **Rows** (kit `KeyValue`, dense). A missing value shows "—", never `0` or an empty cell.
   - **Source:** `sourceProvider` ("—" while it is `"pending"`).
   - **Updated:** `fmtDate(updatedAtUtc, "datetime")`, or "—" when `isPlausibleTimestamp` is false.
   - **Age:** `<n> s` under 60 s, `<n> min` under 60 min, `<n> h` under 48 h, otherwise `<n> d`, each floored. It shows "—" when the timestamp is implausible.
   - **Market:** shown only for panels with a symbol: `MARKET_PHASE_LABEL[phase]`. For a schedule-based phase that is not `live` or `unknown`, it adds " · regular hours, holidays not checked" (Q10).
   - **Entitlement:** `entitlementNote`, shown only when present.
   - **Data:** "Demo data", shown only when the panel or app is in demo mode.
3. **Footer.** **Refresh now** (kit `Button`, `sm`, `primary`), shown only when the widget registered `setRefreshHandler`. Activating it closes the popover, sets `setBusy(true)` until the promise settles and ignores re-entry while busy. A rejection logs `panel refresh failed` with `{ code }` only.

Rules:
- While open, the popover refills on `setFreshness`, on the badge's threshold timer and on the one-second tick, without moving its anchor.
- It never logs its content.
- The freshness semantics of SPEC-0005/0011 are unchanged. PersonalBB's dot states (`fixture`, `manual`, `error`) are **not** ported: Sentinel's `FreshnessCode` and `DemoBadge` already cover them.

### 4.8 Titlebar, tabs and keyboard map (`Titlebar.ts`, `TabStrip.ts`, `Shell.ts`)

**Titlebar (32px), left to right:**
- **App mark** "SENTINEL": Inter Tight 300, 13px, +0.02em, 80% white.
- **Tab strip:**
  - each tab is 12px Inter 500 with an optional Unbounded code chip and the title;
  - inactive tabs are `--text-muted`; the active tab is `--text-strong` with a 1px `--accent` underline and a glow dot while the tab is live (any panel on its active page is `A`);
  - tabs have a close `×` on hover and when active, and a `+` button ("New tab (Ctrl+T)" tooltip);
  - double-click or F2 renames inline;
  - pointer-drag reorders, with a 4px threshold and a 1px accent insertion marker;
  - tabs shrink to a 96px minimum, then the strip scrolls with hairline chevrons.
- **Drag region:** the free space (§4.2).
- **Command line, centered, 360–520px:**
  - a hairline box with the placeholder "Search functions, securities, commands" and a `Ctrl K` hint chip;
  - click opens the palette anchored under it (§4.10).
- **Status cluster:**
  - market clock: `<ZONE> HH:MM:SS` (bold) + `UTC HH:MM:SS`, tabular, one timer aligned to the second. The zone defaults to `NY` (`America/New_York` via `Intl.DateTimeFormat`) and is persisted as `marketClockZone`; clicking the clock cycles NY, LDN, SAO, TYO and the local zone;
  - connection: dot + bold label. `Live` (accent dot with glow) when the DataHub is real, `Mock` (`--text-faint` dot) on the mock path, `Demo` in demo mode;
  - notifications count of warn/error telemetry since last viewed; click opens a popover with the last 20 records (time · scope · message).
- **Window controls** (§4.2).

**Global keyboard map.** Shortcuts never fire inside editable targets except the palette keys. Popovers and menus trap focus and close on Esc.

**Keyboard routing to widgets (binding for every widget pack).** The global handler listens on `keyTarget` in the **bubble** phase. A `keydown` inside a focused panel's body reaches the widget's own listeners first. The shell ignores any event whose `defaultPrevented` is `true` or whose propagation the widget stopped. Widgets must never consume `Ctrl+K`, `` ` ``, `§`, `F1`, `Tab`/`Shift+Tab`, `Shift/Alt+Arrows`, `Ctrl+Alt+Arrows`, `Ctrl+T/W/Tab` or `Ctrl+S`. They may consume `Esc`, `Ctrl+Z`/`Ctrl+Shift+Z`/`Ctrl+Y` and `Ctrl+E` only while they have a pending local action for that key (for example an in-progress drawing or a non-empty drawing undo stack); otherwise those keys propagate to the shell.

| Keys | Action | Undo entry |
|---|---|---|
| `Ctrl+K`, `` ` ``, `§` | Open palette (`Ctrl+K` toggles) | — |
| `Shift+Enter` (in palette) | Execute into a new tab | open = 1 (new tab's page) |
| `Ctrl+T` / `Ctrl+W` / `Ctrl+Shift+T` | New tab / close tab / reopen last closed | — (tab ops) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Ctrl+1..8`, `Ctrl+9` | Next / previous / nth / last tab | — |
| `F2` / `Ctrl+Shift+PageUp`·`PageDown` | Rename tab / move tab left·right | — |
| `Alt+PageUp` / `Alt+PageDown` | Previous / next page | — |
| `Tab` / `Shift+Tab` | Cycle panel focus (outside editables) | — |
| `Esc` | Close the topmost popover / palette / help; else restore a maximized panel; double `Esc` within 350 ms closes the focused panel (auto-repeat ignored) | close = 1 |
| `Shift+Arrows` / `Ctrl+Shift+Arrows` | Move 8px / to canvas edge | 1 |
| `Alt+Arrows` / `Alt+Shift+Arrows` | Resize 8px / expand to canvas edge | 1 |
| `Ctrl+Z` / `Ctrl+Shift+Z`, `Ctrl+Y` | Undo / redo layout (active page) | — |
| `Ctrl+Shift+M` | Maximize / restore focused panel | — |
| `Ctrl+Shift+L` | Lock / unlock layout | — |
| `Ctrl+S` | Save screen (opens name popover) | — |
| `Ctrl+E` | Export the focused panel as CSV (when its widget registered an export handler) | — |
| `Ctrl+Alt+↑/↓` | Zoom step | — |
| `F1` | Help sheet for the focused panel (catalog entry + `PanelHelp`) | — |

### 4.9 Persistence (`persistence.ts`; versioned, local, never secrets)

```ts
export const WORKSPACE_STORAGE_KEY = "sentinel.workspace";
export const WORKSPACE_SCHEMA_VERSION = 1;
export interface PersistedPanelV1 { id: string; commandCode: string; invokedCode: string; title: string; symbol?: string;
  figi?: string; figiOrigin?: "mock" | "verified"; exchange?: string; assetClass?: string; modifier?: string;
  group: TickerGroup; rect: Rect; z: number; functionTab?: string }            // NO freshness (D5)
export interface PersistedPageV1 { id: string; name: string; preset: PresetId; locked: boolean; snap: boolean;
  zoom: "fit" | number; focusedId?: string; maximizedId?: string; panels: PersistedPanelV1[] }
export interface PersistedTabV1 { id: string; title: string; titleIsCustom: boolean; chip?: string; activePageIndex: number; pages: PersistedPageV1[] }
export interface PersistedWorkspaceV1 { schema: "sentinel.workspace"; version: 1; savedAtUtc: string; activeTabId: string;
  tabs: PersistedTabV1[]; screens: { name: string; savedAtUtc: string; page: PersistedPageV1 }[];
  recent: string[]; pinned: string[]; marketClockZone: string }                // §4.11 recents (max 8), pinned (max 12); §4.8 clock zone
export interface WorkspacePersistence {
  load(): PersistedWorkspaceV1 | undefined;     // validated; undefined on absent/corrupt/unsupported
  save(ws: PersistedWorkspaceV1): boolean;      // synchronous; false on quota/IO error (logged, state kept in memory)
}
export function createLocalStoragePersistence(storage?: Storage): WorkspacePersistence;
export function createMemoryPersistence(): WorkspacePersistence;   // tests and demo mode (never touches localStorage)
export function validateWorkspace(raw: unknown): PersistedWorkspaceV1 | undefined;  // hand-written guards, no new dependency
```

**Writes.**
- Every model change schedules a debounced save after 250 ms idle.
- `visibilitychange` (hidden) and `pagehide` flush immediately.

**Reads.**
- Invalid JSON or a failed validation loads a default workspace: one "New tab" whose page holds 0 panels. This is logged as `workspace state invalid`, with no content.
- An unsupported `version` is copied to `sentinel.workspace.v<version>.bak` before falling back, and is logged with `{ version }`.
- Caps are re-enforced on load (16 tabs, 8 pages, 12 panels per page, 64 screens).
- *(A1, P-25)* `validateWorkspace` does **not** reject a workspace for a bad rect. Each page's rects go through `repairRects` (§4.5 rules 15–16), and the same applies to screens on `loadScreen`:
  - a usable rect is kept, rounded, raised to at least `MIN_PANEL` and clamped as rule 15 says;
  - a corrupt rect (non-number, non-finite, a numeric string, below `MIN_SHOWN_PX`, unreachable at negative coordinates, or beyond `MAX_COORD_PX`) is replaced by `placeRect` against the panels already accepted.
  
  Repairs are logged once per load as `workspace rects repaired` with `{ count }` only. The repaired workspace is saved on the next debounced write. The canvas used for the placement is the last usable size (`usableCanvas`; `DEFAULT_CANVAS` before the first measurement), never a 0×0 host.

**D5 / S4 on restore.**
- Every restored panel starts `pendingFreshness()`.
- Under a live DataHub (`registry.usingMockDataHub === false`):
  - a panel with `figiOrigin === "mock"` drops its `figi`;
  - a symbol-bearing panel without a verified FIGI is re-resolved through `registry.resolveIdentity` (no undo entry).

  A synthetic FIGI can therefore never become a live `market:quote:<FIGI>` subscription.
- Mock FIGIs are kept on the mock path.

**Privacy.** Persisted state holds only layout and identity data, never credentials. The payload is never logged.

### 4.10 Command palette restyle (`CommandBar.ts`)

The **logic is unchanged** except for the A1 ranking inputs, the "Did you mean" offer and the A2 Enter rules described at the end of this section: `refresh`, `move`, `completionFor`, `autocomplete`, `submit`, the `handleKey` key map (plus `Alt+Enter` while an offer is shown), and the telemetry rule "never log raw command text". The view and options change:
```ts
export interface CommandBarOptions {
  execute(input: string, opts?: { target: "current" | "new-tab" }): string | undefined;  // widened; old callers still compile
  recentLines?: () => readonly string[];                                                 // A1: recency source (newest first)
}
export class CommandBar {   // existing public API kept: element, isOpen, value, currentSuggestions, selectedIndex,
                            // open(), close(), setValue(), refresh(), handleKey(), completionFor()
  open(opts?: { anchor?: HTMLElement; initial?: string; target?: "current" | "new-tab" }): void;
}
```
- `Shift+Enter` submits with `target: "new-tab"`.
- When opened, the palette anchors under the titlebar command line, or under the New-tab launcher when `anchor` is given. It is 640px wide on `--surface` with a 1px `--line` border.
- Rows are 24px: Unbounded code chip · title (Inter 400 `--text`) · aliases and domain (`--text-faint`) · applicable asset-class chips for `security` commands. The selected row is `--accent-dim` with a 1px accent left rule. Symbol rows show symbol (Inter 500) · name · class and exchange.
- The footer hint (11px, `--text-faint`) is the grammar hint or the parse status, plus "Enter open · Shift+Enter new tab · Tab complete · Esc close".
- The `.mono` class is removed. The `command-bar__*` class names are kept.

**Ranking (`search.ts`; Amendment A1, P-23).** Only the ranking of the command segment and the order of symbol rows change. These stay as they are:
- the grammar segments (`analyzeInput`);
- asset-class discovery (the empty-query `context` path and its specificity order);
- the `applicable` filter;
- `fuzzyScore` (exported unchanged for compatibility);
- every assertion of the protected `search.test.ts`.

```ts
/** NFD, strip U+0300–U+036F, lower-case ("Índice" -> "indice"). Index keys are folded once at module load. */
export function fold(s: string): string;
/** Letters of q in order inside cand (both folded); null when absent or q longer than cand.
 *  Per letter: +1; +8 if at index 0, else +6 after a separator /[\s\-._/:]/; +5 if adjacent to the previous letter,
 *  else −0.5·min(3, gap). Minus 0.05·cand.length at the end. */
export function subseqScore(q: string, cand: string): number | null;
/** Two different words that differ by exactly one insertion, deletion, substitution or adjacent swap. */
export function oneTypo(a: string, b: string): boolean;
export type MatchTier = "exact" | "prefix" | "alias" | "keyword" | "word" | "title" | "typo" | "letters" | "title-letters";
export interface RankedCommand { readonly command: CommandSpec; readonly score: number; readonly tier: MatchTier }
export interface RankOptions {
  limit?: number;                                  // default 12
  recency?: (code: string) => number;              // 0..1, clamped; bonus = 24 × value
  filter?: (c: CommandSpec) => boolean;            // e.g. `applicable` for the symbol context
}
export function rankCommands(query: string, commands: readonly CommandSpec[], opts?: RankOptions): RankedCommand[];
/** Recency of each command code from the persisted recent lines (newest first, max 8): parseCommandInput (parser.ts, pure,
 *  never logs) each line; for kind "security"/"global" the canonical command.code gets weight 1 − i/8 (first occurrence wins).
 *  Lines that fail to parse, dot and copilot lines are skipped. Unknown codes return 0. */
export function recencyFromLines(lines: readonly string[]): (code: string) => number;
/** The single corrected command line for a failed line, or undefined. */
export function didYouMean(line: string): { line: string; code: string } | undefined;
// suggest() keeps its signature and gains an optional third parameter:
export function suggest(input: string, limit?: number, opts?: { recentLines?: readonly string[] }): Suggestion[];
```

**Command tiers** (q = the folded, trimmed command query; the first tier that matches decides; an empty q matches nothing):

| Tier | Condition | Score |
|---|---|---|
| `exact` | code = q | 1000 |
| `prefix` | code starts with q | 900 − 2·(code length − q length) |
| `alias` | an alias = q | 850 |
| `alias` | an alias starts with q | 700 − (shortest such alias length − q length) |
| `keyword` | q length ≥ 2 and a keyword = q | 660 |
| `keyword` | q length ≥ 3 and a keyword starts with q | 640 − (shortest such keyword length − q length) |
| `word` | q length ≥ 3 and a title word (split on `[^a-z0-9]+`) starts with q | 600 − 4·word index − 0.1·title length |
| `title` | q length ≥ 3 and the title contains q | 500 − 0.5·index − 0.1·title length |
| `typo` | q length ≥ 3 and `oneTypo(q, code or an alias)` | 400 |
| `letters` | q length ≥ 3, same first letter as the code and `subseqScore(q, code) ≠ null` | 300 + min(that score, 60) |
| `title-letters` | q length ≥ 4 and `subseqScore(q, title) ≥ 1.4·q length` | 100 + min(that score, 60) |

- **Bonuses.** After the tier score come the symbol-context bonus already in `suggest` (`+ (20 − number of asset classes)` when a class is set) and the recency bonus `+ 24 × clamp(recency(code), 0, 1)`.
- **Ordering.** Score descending; on a tie, the code in ascending code-point order.
- **Keyword tier.** It is Sentinel's own: PersonalBB had no keywords. It keeps `fomc → MECO`, `jupyter → QNT` and `vault → KEYS`.

**Symbol rows** (`firstToken` only, as today; k = the folded symbol, n = the folded name):
- exact `k = q` scores 950;
- a prefix of `k` scores `870 − min(k length − q length, 50)`, plus 24 if the symbol is a recent symbol (the symbols of the recent lines, newest first);
- with q length ≥ 3, a word of `n` that starts with q scores `450 − 4·word index`;
- nothing else matches.

Commands and symbols share one list, sorted as above, with symbols after commands on equal score.

**"Did you mean" (`didYouMean`).**
1. If `parseCommandInput(line).ok` is true, the result is `undefined`. The helper uses the parser's pure function, never `planCommand`, which logs. Lines that start with `?`, `/` or `.` also return `undefined`.
2. Take the tokens (split on whitespace). The suspect token is token 0 for a one-token line. Otherwise it is the first token at index ≥ 1 that is neither an asset-class token (`toAssetClass`) nor a resolvable code or alias.
3. Let t be the folded suspect. If t is shorter than 3 characters, the result is `undefined`.
4. Collect every command whose code or alias (each at least 3 characters) satisfies `oneTypo(t, name)`.
5. If exactly one command is collected, build the corrected line with that token replaced by the command's code. Return it **only if `parseCommandInput(corrected).ok`**; otherwise the result is `undefined`.

This is a pure function, and it never logs.

**Palette behavior (`CommandBar.ts`).**
- **Recency.** `suggest` receives `recentLines` = `PersistedWorkspaceV1.recent` through `CommandBarOptions.recentLines?: () => readonly string[]`, an additive option.
- **Showing the offer.** When `submit` gets an error, the footer shows the parser's error text unchanged. If `didYouMean(line)` returns a correction, it adds a ghost `Button` labelled "Did you mean `<corrected line>`?".
- **Accepting it.** Clicking the button or pressing `Alt+Enter` sets the input to the corrected line and submits it.
- **Enter and the fuzzy tiers (A2.4).** When the typed line does not parse, Enter completes it from the selected suggestion only if that suggestion matched through a non-fuzzy tier (`exact`, `prefix`, `alias`, `keyword`, `word`, `title`). A suggestion matched only through `typo`, `letters` or `title-letters` is never applied silently. The line is submitted as typed, and the parser error and the "Did you mean" offer follow.
- **An explicit selection applies (A2.4).** If the user moved the selection with `ArrowUp`/`ArrowDown` since the last input or refresh, Enter applies the selected suggestion whatever its tier. `Tab` still completes, and `Alt+Enter` still accepts the offer.
- **Clearing it.** The offer clears on the next `input` event, on `Esc`, when focus leaves the input (after a 150 ms grace if the pointer is over the offer), or after 8 s.
- **Telemetry.** Only `{ kind: "did_you_mean", accepted: boolean }` is logged. Neither the line nor the code is ever logged (S5).

### 4.11 New-tab page (`NewTabPage.ts`)

It renders whenever the active page has 0 panels, in place of the empty canvas, region by region as `screens/03-new-tab.html` (the prototype wins where this list is silent):
- **Left rail:** Start (active), Functions, Screens, Securities, Research, Help, Favorites, Messages (count), Settings. Rails other than Start, Functions, Screens and Help render disabled with the tooltip "Arrives with a later Spec".
- **Market-hours line:** the date plus local times for New York, São Paulo, London and Tokyo and an open/closed word per market, computed from the wall clock and the shared regular-session table `MARKET_SESSIONS` of `ui/market-phase.ts` (A1, §4.12; no data feed). The prototype's "closes in 5h 15m" is `sessionStateAt(...).msToChange`.
- **Statement:** "**Every market, one quiet screen.** Type a function, a security or a question; Sentinel opens it in this tab."
- **Launcher field.** The large (36px) hairline field with inline completion and the "Try" example chips of the prototype. It is focused on `Ctrl+T`, and it opens the palette anchored to itself.
- **Suggested functions.** Twelve cards (code chip · catalog title · one-line description), in the prototype's order: `WEI`, `G`, `N`, `PORT`, `ECO`, `HMAP`, `RRG`, `CENB`, `OVD`, `SPLC`, `RMS`, `MOST`, plus "Browse all <n>" (n = live catalog count). A card whose code is absent from the catalog renders disabled with the tooltip "Arrives with a later Spec"; the `New` tag is shown for codes added by the UI 2.0 catalog amendment. `RRG` resolves through its catalog alias if the owner picks `ROT` (SPEC-0022 Q2).
- **Recent screens.** The saved screens, newest first (name, panel count, saved time), opening into this tab; the first row is tagged "Open in this tab" (A2.7). The last 8 executed command lines are kept in `PersistedWorkspaceV1.recent` for the launcher's completion and are never logged.
- **Pinned securities** and **Market snapshot.** These are data surfaces, which the shell does not own. In demo mode they render the prototype's demo constants with the `DemoBadge`. Outside demo mode, pinned securities render as symbol chips only (persisted `pinned: string[]` in `PersistedWorkspaceV1`, max 12), and the snapshot shows the Statement "**Market snapshot.** Appears when the monitors pack is installed." (SPEC-0021 may later register a snapshot provider; out of scope here).
- **Footer:** the "For you" strip of the prototype (three related functions: `HELP` · `WS` · `KEYS`).

The tab's automatic title is "New tab". After the first panel opens, the page switches to the canvas.

### 4.12 Shared UI kit (`src/ui/**`, owned by this Spec; read-only for every other Spec)

**Conventions.**
- Vanilla TypeScript with DOM factories and no framework.
- Every component returns `{ readonly el: HTMLElement; update(next: Partial<Props>): void; destroy(): void }` (`UiComponent<P>`).
- Styling comes only from `ui.css` and tokens.
- Keyboard accessible, with ARIA roles. No `innerHTML`. Strings are set with `textContent`.
- `src/ui/index.ts` re-exports everything and imports `ui.css` once.
- Widgets import from `../../ui` and **never re-implement chrome** (panel header, tabs, menus, tables, tooltips).
- The kit's look is `docs/design/ui-2.0/base.css` §0–§16, translated to rule-compliant CSS: base.css draws inset hairlines (outline button, switch, selected row rule) with `box-shadow: inset …`, which static rule 5 forbids in the app, so the kit uses `border`, `outline` or a 1px pseudo-element instead. The visual result must match.
- **Exact export names** (widget Specs cite these and nothing else): `Button`, `TextInput`, `Chip`, `Tabs`, `Segmented`, `Select`, `Checkbox`, `Radio`, `Switch`, `Slider`, `TreeNav`, `openMenu` (module `Menu`), `attachTooltip` (module `Tooltip`), `openPopover`, `KeyValue`, `StatFigure`, `Statement`, `EmptyState`, `DataTable`, `InlineBar`, `Sparkline`, `paintSparkline`, `HeatCell`, `heatStep`, `PanelToolbar`, `DemoBadge`, `icon`, `readToken`, `clearTokenCache`, the `format.ts` helpers (including the A1 `changeOf`, `formatChange` and `priceDigits`), the A1 market-phase exports (`marketPhase`, `sessionStateAt`, `MARKET_SESSIONS`, `MARKET_PHASE_LABEL`, `TWENTY_FOUR_SEVEN_CLASSES`), and the Panel Host API. "`Menu`" and "`Tooltip`" in widget Specs mean `openMenu` and `attachTooltip`.

| Module | API (abridged; exact types are defined in the file and tested in `ui-kit.test.ts`) |
|---|---|
| `types.ts` | `interface UiComponent<P> { readonly el: HTMLElement; update(next: Partial<P>): void; destroy(): void }`, `type Tone = "neutral" \| "accent" \| "up" \| "down" \| "warn"` |
| `tokens.ts` | `readToken(name: \`--${string}\`): string` (cached `getComputedStyle(document.documentElement)` read for canvas code), `clearTokenCache(): void` |
| `format.ts` | `fmtNumber(v, { dp?, compact? })`, `fmtPct(v, dp?)`, `fmtSigned(v, dp?)`, `fmtCompact(v)` (1.2K / 3.4M / 5.6B / 7.8T), `fmtDate(iso, "date" \| "time" \| "datetime")`, `toneOf(v): Tone`. Uses U+2212 minus and returns "—" for null/NaN. **A1 (P-27):** `priceDigits(last)`, `changeOf(last, prev)` and `formatChange(chg, pct, { digits?, pctDigits? })`, specified below the table |
| `icons.ts` | `icon(name: IconName, size?: 10 \| 12 \| 14): SVGElement` (`createElementNS`, 1px stroke, `currentColor`). Names: at least every glyph used by the shell prototypes (drag, menu, maximize, restore, close, minimize, chevron-down/left/right, plus, undo, redo, lock, unlock, snap, search, bell, save, layout, folder, desktop, export, gear, link, detach, doc, ai) plus check, sort-asc, sort-desc |
| `popover.ts` | `openPopover(anchor: HTMLElement, content: HTMLElement, opts?: { placement?: "below" \| "above" \| "right"; width?: number; onClose?: () => void }): { close(): void }`. A single top layer `#ui-layer`; viewport-clamped; closes on Esc or outside click; restores focus |
| `Button.ts` | `Button({ label?, icon?, variant: "primary" \| "accent" \| "glass" \| "ghost" \| "outline", size?: "sm" \| "md" \| "lg", iconOnly?, pressed?, disabled?, title?, onClick })` (base.css §12: 18/22/28px) |
| `TextInput.ts` | `TextInput({ value, placeholder?, size?: "sm" \| "md" \| "lg", kind?: "text" \| "number" \| "date", min?, max?, step?, dp?, unit?, invalid?, onInput?, onCommit?, onCancel? })`: hairline box, `--surface`, focus border `--accent-line`, `invalid` border `--down` (base.css §13). `number` adds hairline ▲/▼ steppers and parses `.`-decimals only; `date` accepts and emits ISO `YYYY-MM-DD` (no native picker) |
| `Radio.ts` | `Radio<T extends string>({ items: { value: T; label: string; disabled?: boolean; disabledReason?: string }[], value: T, onChange })`: 11px ring, checked = accent ring + accent dot (base.css §13); arrow keys move |
| `Switch.ts` | `Switch({ on, label?, disabled?, onChange })`: 22×12 track, on = `--accent-dim` + accent knob (Lock layout, Snap) |
| `Slider.ts` | `Slider({ value, min, max, step, label?, format?: (v: number) => string, onInput?, onChange })`: 1px `--line` track, `--accent-line` fill, 8px accent knob; arrows step, `PageUp/PageDown` ×10 |
| `TreeNav.ts` | `TreeNav({ sections: { id, label, collapsed?: boolean, items: { id, label, checked?: boolean, disabled?: boolean }[] }[], activeId?, onSelect, onToggleCheck? })`: 20px rows, 11px uppercase section headers, active item `--accent-dim` + 1px accent left rule, optional `Checkbox` per item; arrows, `←/→` collapse/expand |
| `Chip.ts` | `Chip({ text, kind: "code" \| "tag" \| "status", tone?: Tone, active?: boolean, onClick?, onRemove? })`: `code` = Unbounded `--fs-micro` on `--glass`; `tag` with `onRemove` renders the prototype's removable filter tag (×) |
| `Tabs.ts` | `Tabs({ items: { id, label, chip?, disabled? }[], activeId, size: "title" \| "function", onSelect })`: 1px accent underline on the active item; arrow-key navigation |
| `Segmented.ts` | `Segmented({ items: { id, label }[], activeId, onSelect })` on `--glass`; active = `--glass-strong` + `--text-strong` |
| `Select.ts` | `Select<T extends string>({ options: { value: T; label: string }[], value: T, label?, onChange })`: custom listbox on `popover`, type-ahead |
| `Checkbox.ts` | `Checkbox({ checked, label?, indeterminate?, onChange })`: checked = `--accent` fill with a black tick |
| `Menu.ts` | `openMenu(anchor, items: MenuItem[]): { close(): void }`, where `MenuItem = { id, label, shortcut?, icon?, checked?, disabled?, disabledReason?, onSelect } \| { separator: true }` |
| `Tooltip.ts` | `attachTooltip(target: HTMLElement, text: string \| (() => string), opts?: { delayMs?: number }): () => void`: one shared tooltip element, 400 ms delay, 11px |
| `KeyValue.ts` | `KeyValue({ groups: { title?: string; rows: { key: string; value: string \| HTMLElement; tone?: Tone }[] }[], dense?: boolean })`: `dl`, labels 11px uppercase `--text-faint`, values right-aligned tabular |
| `StatFigure.ts` | `StatFigure({ label, value, unit?, delta?: { value: string; tone: Tone }, size: "h2" \| "h3" })`: Inter Tight 300, `--track-display` |
| `Statement.ts` | `Statement({ lead: string, rest?: string })`: white lead phrase + `--text-muted` continuation |
| `EmptyState.ts` | `EmptyState({ lead, rest?, actions?: { label, onClick }[] })` |
| `DataTable.ts` | `DataTable<R>({ columns: Column<R>[], rows: readonly R[], rowKey: (r) => string, groupBy?: (r) => string, collapsedGroups?: string[], sort?: { columnId, dir }, selectedKey?, onSort?, onSelect?, onActivate?, maxRows?: number })` with `Column<R> = { id, header, align?: "left" \| "right" \| "center", width?: string, value: (r) => string \| number \| null, render?: (r) => HTMLElement, tone?: (r) => Tone }`. DOM `div` grid (`role="table"`/`"row"`/`"cell"`), sticky 11px uppercase header, 20px rows, 7% row hairlines, no zebra, hover `--surface-2`, selection `--accent-dim` + 1px accent left rule, collapsible group headers, windowed above 100 rows. **Hard cap 1,000 rows** (S3): beyond it, it renders the first 1,000 plus a footer and logs `table row cap`. For static or reference data only; streaming grids use Perspective (`apps/desktop/AGENTS.md` §4) |
| `InlineBar.ts` | `InlineBar({ value, min, max, diverging?: boolean, tone?: Tone })`: 6px bar for contribution tables (`--up-fill` / `--down-fill` / accent) |
| `Sparkline.ts` | `Sparkline({ values: readonly number[], width, height, tone?: Tone, area?: boolean, baseline?: number })`: `<canvas>` 2D, DPR-aware, colors via `readToken`; area fill fades to transparent (the one allowed gradient, canvas only); `setVisible`-safe (no timers). Also exports the pure painter `paintSparkline(ctx: CanvasRenderingContext2D, values: Float64Array \| readonly number[], opts: { x: number; y: number; width: number; height: number; tone?: Tone; area?: boolean; baseline?: number; dpr?: number }): void`, used by the component and by packs that paint many sparklines on one canvas (SPEC-0021 item C7) |
| `HeatCell.ts` | `heatStep(v: number, scale: number): -3..3` and `HeatCell({ value, scale, text })`: background `--heat-n3..p3` |
| `PanelToolbar.ts` | `PanelToolbar({ left: HTMLElement[], right?: HTMLElement[] })`: 24px in-body controls row (period, regression, filters) with hairline bottom |
| `DemoBadge.ts` | `DemoBadge()`: "Demo data" label, 10px `--text-faint`, bottom-right (also used by `PanelHost.setDemoData`) |
| `panel-host.ts` | §4.6 |
| `gallery.ts` | `renderKitGallery(root: HTMLElement): () => void`: demo-only page that lays out every component above in the arrangement of `screens/00-components.html` (`?demo=1&screen=00`, §4.14); never imported by widgets. Its "Menu · tooltip" section shows plain-text static `.ui-tooltip.is-static` samples, because `attachTooltip` is text-only; the prototype's rich tooltip cards are a sanctioned deviation (A2.5, §7) |
| `market-phase.ts` | *(A1, P-27)* Pure, no DOM: `MarketPhase`, `MARKET_PHASE_LABEL`, `TWENTY_FOUR_SEVEN_CLASSES`, `MarketHours`, `MARKET_SESSIONS`, `sessionStateAt`, `marketPhase`, specified below |

**Change formatting (`format.ts`, A1, P-27).** Locale `en-US`, with U+2212 for minus:
```ts
export function priceDigits(last: number | null | undefined): 2 | 4;   // 4 when |last| < 1, else 2 (null → 2)
export function changeOf(last: number | null | undefined, prev: number | null | undefined): { chg: number | null; pct: number | null };
export interface ChangeText { readonly abs: string; readonly pct: string; readonly dir: "up" | "down" | "flat" | null; readonly tone: Tone }
export function formatChange(chg: number | null | undefined, pct: number | null | undefined, o?: { digits?: number; pctDigits?: number }): ChangeText;
```
- **`changeOf`.** It returns `{ null, null }` unless both inputs are finite numbers. Otherwise `chg = last − prev` and `pct = chg / prev × 100`, with `pct = null` when `prev === 0`.
- **`formatChange`.** Defaults: `digits` 2, `pctDigits` 2.
  - **Each figure.** A missing value (null, undefined or non-finite) shows "—". Otherwise `shown = Number(v.toFixed(d))`. The sign is taken from `shown`, never from the raw value. The text is `+`, `−` (U+2212) or nothing, then `fmtNumber(|shown|, { dp: d })` with en-US grouping, then `%` for the percentage.
  - **Direction.** It is `null` when both figures are missing. Otherwise the absolute figure decides when its shown sign is non-zero, and the percentage decides when it is not. A change that shows as zero everywhere is `flat`.
  - **Tone.** `up` maps to `"up"`, `down` to `"down"`, and every other direction to `"neutral"`. A change that rounds to zero is never colored.

**Market phase (`market-phase.ts`, A1, P-27):**
```ts
export type MarketPhase = "open" | "pre" | "after" | "closed" | "live" | "unknown";
export const MARKET_PHASE_LABEL: Readonly<Record<MarketPhase, string>> =
  { open: "Open", pre: "Pre-market", after: "After hours", closed: "Closed", live: "Trades 24/7", unknown: "—" };
export const TWENTY_FOUR_SEVEN_CLASSES: readonly string[] = ["CC", "PERP"];   // Q12
export interface MarketHours { readonly open: boolean; readonly reason?: "before" | "after" | "break" | "weekend" | "holiday" | null;
  readonly basis: "schedule" | "calendar" }                                     // "calendar" is reserved for a future DataHub topic
export interface Session { readonly label: string; readonly zone: string;     // IANA zone
  readonly regular: readonly (readonly [string, string])[];                    // "HH:MM" local, start inclusive, end exclusive
  readonly pre?: readonly [string, string]; readonly post?: readonly [string, string];
  readonly source: string }                                                    // citation: publisher, page title, retrieval date (no URL: static rule 8)
export const MARKET_SESSIONS: Readonly<Record<string, Session>>;              // keyed by PanelState.exchange code
export function sessionStateAt(exchange: string, nowMs: number): (MarketHours & { msToChange?: number }) | undefined;
export function marketPhase(sec: { symbol?: string; assetClass?: string; exchange?: string }, hours: MarketHours | null | undefined): MarketPhase;
```
- **`MARKET_SESSIONS` (v1, regular sessions only, Monday to Friday local time).**
  - `US`: `America/New_York`, regular 09:30–16:00, pre 04:00–09:30, post 16:00–20:00.
  - `LN`: `Europe/London`, 08:00–16:30.
  - `TY`: `Asia/Tokyo`, 09:00–11:30 and 12:30–15:30.
  - `HK`: `Asia/Hong_Kong`, 09:30–12:00 and 13:00–16:00.
  - `B3`: `America/Sao_Paulo`, the regular cash-equity session as published on B3's official trading-hours page on the implementation date. Its `source` cites that page, and the PR description records the URL.

  Each row's `source` cites the exchange's official page. Any other exchange code (`FX`, `NYM`, `CRYPTO`, …) has no row.
- **`sessionStateAt`.**
  - It reads local weekday and time through `Intl.DateTimeFormat(…, { timeZone, hourCycle: "h23" })`. An unknown exchange returns `undefined`.
  - Saturday or Sunday gives `{ open: false, reason: "weekend" }`.
  - Inside a regular interval gives `open: true`, with `msToChange` = the time until that interval ends.
  - Between two regular intervals gives `reason: "break"`.
  - Before the first regular start gives `reason: "before"` inside `pre`, and `reason: null` otherwise.
  - After the last regular end gives `reason: "after"` inside `post`, and `reason: null` otherwise.
  - Every result has `basis: "schedule"`. Holidays are not known (Q10).
  - Display rule for `msToChange` (New-tab line): ceil to the minute, rendered as `<h>h <m>m`.
- **`marketPhase`** (the PersonalBB P-27 precedence):
  - no `symbol` gives `unknown`;
  - an `assetClass` in `TWENTY_FOUR_SEVEN_CLASSES` gives `live`, whatever `hours` says;
  - missing `hours` gives `unknown`;
  - `hours.open` gives `open` (open wins over a stale reason);
  - reason `before` gives `pre`, reason `after` gives `after`;
  - any other reason (`break`, `weekend`, `holiday`, `null` or none) gives `closed`.
- **Shell use.** The shell computes `marketPhase(panel, sessionStateAt(panel.exchange, wallClock()))`. Demo mode uses the frozen wall clock, so captures are deterministic.

### 4.13 Status bar (`StatusBar.ts`) and throughput (`throughput.ts`)

The status bar is 20px, 11px, `--text-faint` with bold values in `--text`, in the order of `screens/01-launchpad.html`:
- `<n> panels`
- `Layout <preset label>` (e.g. "16:9 notebook")
- a dot (accent with glow when live) followed by `DataHub <n> upd/s`
- `Mem <n> MB`, from `performance.memory.usedJSHeapSize` when available, else "—"; read through a local typed guard
- a spacer, then *(A7)* the third-party chart credit `Charts by TradingView Lightweight Charts™ · © 2025 TradingView, Inc. · tradingview.com` (faint, the NOTICE text as tooltip, not a metric segment, shrinks after the warn/error item, min 18em), then the last warn/error telemetry message, or "No errors" (click opens the notifications popover)
- a reserved 96px end slot (the "Demo data" tag sits over it in demo mode).

In demo mode the four metrics are fixed demo constants taken from the prototype, so captures stay deterministic.

It refreshes once per second from a single interval.

```ts
/** Wraps the registry DataHubClient handed to widgets; counts onArrowBatch deliveries per second.
 *  Pass-through: the same ArrayBuffer object reaches the widget (no copy), unsubscribe is forwarded,
 *  queryArrowBatch/executeControlCommand are delegated untouched. */
export function countingDataHub(inner: DataHubClient): { client: DataHubClient; ratePerSecond(): number; dispose(): void };
```
The label is "upd/s": batches delivered per second. True tick counts need Arrow decoding and are a SPEC-0006 telemetry follow-up.

### 4.14 Demo workspace (`?demo=1`, `demo/demo-workspace.ts`)

`main.ts` parses `location.search`. The demo options are:
```ts
export interface DemoOptions { screen: "00" | "01" | "02" | "03"; overlay?: "palette" | "picker"; fn?: string;
  frozenWallClockUtc: "2026-12-07T15:45:01Z" } // NY 10:45:01; the single UI 2.0 demo instant shared by every widget Spec
```
**Common behavior.**
- `?demo=1` uses `createMemoryPersistence()`, so the user's saved workspace is never read or written.
- The titlebar clock is frozen at the instant above, and the connection label reads "Demo".
- An app-level "Demo data" tag (`DemoBadge`) sits bottom-right, as in the prototype.

| URL | State (prototype) |
|---|---|
| `?demo=1&screen=00` | The UI-kit gallery (`ui/gallery.ts`) inside the full chrome, arranged as `screens/00-components.html` |
| `?demo=1` or `&screen=01` | Exactly `screens/01-launchpad.html` (1920×1080): tabs "Launchpad: Credit PM" (active, live dot), "Macro", "Brazil" (chip `BR`); "Page 1 of 3"; Snap 8px on; preset 16:9; 9 panels with the prototype's px rects, codes, titles and suffixes, security selectors, link groups and freshness (G, N, BAS, WEI, CRYP, GLCO, WL "Performance map", ECO, and the floating `WS` launchpad control panel); CRYP focused; the GLCO Options menu open; notifications count 3 |
| `&screen=02` | Exactly `screens/02-launchpad-ultrawide.html` at **3440×1440**: the "Launchpad: Cross-asset" tab, preset 32:9, the prototype's panels (GRID, MOST, FX, G, N, HMAP, ECO, MOV, CRYP, `AI`, WEI, GLCO) at their px rects, capped at 12 per page (P1b) |
| `&screen=03` | Exactly `screens/03-new-tab.html`: the New-tab page (§4.11) with its demo constants, tabs Credit PM, Macro, Brazil and an active "New tab" |
| `&overlay=palette` / `&overlay=picker` | Screen 01 with the command palette open under the titlebar command line and `AAPL D` typed, or with the Add-component picker open. Compared by the reviewer with the "Command palette (Ctrl K)" and menu regions of `00-components.html` |
| `?demo=1&fn=<url-encoded line>` | One tab with that single function, maximized. This is the **only** capture entry point for every widget Spec (1920×1080). There is no `?open=` or `layout=single` deep link |

If a prototype contradicts this table, the prototype wins, and the PR notes the difference.

- **Functions.** Demo panels use catalog codes only. The header shows the invoked code, so aliases (`ECO` for `MECO`, `MOV` for `MOST`, `HMAP` for `IMAP`) appear as in the prototype. When the prototype shows a code that is not in the catalog (`BAS`, `CRYP`, `GRID` until SPEC-0011 A2 lands; `AI`, which stays a display chip for `NASK`), the demo opens the nearest existing catalog code with an explicit `PanelState.displayOverride` (chip, title, suffix), lists every substitution in a `DEMO_SUBSTITUTIONS` table, and drops a substitution once its code enters the catalog.
- **Freshness.** Freshness is set through `layout.setFreshness` with `updatedAtUtc = Date.now() − offset`. Badges therefore pass `normalizeFreshness`; only letters are visible, so captures are deterministic.
- **Bodies.** Registered widgets mount as usual. Unregistered ones show a demo placeholder body (code chip, title, `DemoBadge`).

**Smoke gate: every catalog command opens (A1, P-29).** The rule is "not done until seen running", applied to the whole catalog (audit §7: registry test, every command has a handler, a panel and help). Two layers, both against the mock DataHub or demo path only, never real data, the user's workspace or BYOK keys:

1. **`src/__tests__/smoke-commands.test.ts`** (jsdom, part of `npm run test`, so it gates CI):
   - **Setup.** It iterates `COMMANDS` as read at runtime and never hard-codes the count. For each entry it uses a fresh `Shell` on a mock registry with `createMemoryPersistence()`.
   - **Picker path.** It calls `shell.layout.openPanel(panelSpecFromCatalog(entry))`, then flushes microtasks and the fake rAF. This path needs no symbol, so every command is covered.
   - **Line path.** It also opens every command whose `assetClasses` (or `global` scope) admit a line built from `SMOKE_SYMBOL_BY_CLASS` (test-local: `EQ` AAPL, `ETF` SPY, `IDX` SPX, `CUR` EURUSD, `CMD` XAUUSD, `FUT` CL1, `BND` US10Y, `CC` BTC).
     - The line is `<CODE>` for `global` scope.
     - Otherwise it is `<SYMBOL> <CODE>`, where the symbol is the first entry of that table whose class appears in the command's `assetClasses`. No class token is used (`BTC PERP` is the `HYPE` alias).
     - For an `either` command it is `<CODE>`.
     - The path calls `shell.executeInput(line)`.
   - **Assertions per command.**
     - `executeInput` returns `undefined`.
     - Exactly one panel exists, and its code chip text equals the invoked code (or it is the `WS` system panel).
     - The body is not empty: non-whitespace text, a `canvas`, an `svg` or a `[role="table"]`.
     - No mount-failure `EmptyState` is shown.
     - The header has a freshness badge, except on `WS`.
     - F1 opens the help sheet with the catalog title.
     - Zero `error` records appear in `recentLogs()` during that command. `warn` records are printed with the command code and do not fail.
   - **Uncovered commands.** A command for which the line rule finds no symbol fails with `no smoke line for <CODE>`. Every catalog command on `main` today admits one, so extending `SMOKE_SYMBOL_BY_CLASS` is part of any catalog change that adds a class.
   - **Completion.** The test ends with `opened.size === COMMANDS.length` on both paths and prints `smoke: <ok>/<total> commands opened`.
   - **Budget.** Wall-clock < 20 s (§5).
2. **`e2e/smoke-commands.e2e.ts`** (Playwright, Edge, local, run by `e2e:shots`):
   - For each catalog command (the test imports `src/command-bar/catalog.ts` in Node), it opens `?demo=1&fn=<encodeURIComponent(line)>` in a **fresh browser context**, using the same line rule as layer 1.
   - The page settles when the panel's code chip is present and its body has no `[data-busy]`, within at most 10 s.
   - The run fails on any `pageerror`, any `console` message of type `error`, a missing panel, an empty body (as above), the mount-failure `EmptyState`, or a settle timeout.
   - `retries: 0`. A navigation that throws inside the harness (not in the app) is retried once and reported as `harness:` in the output.
   - It prints one line per command (`ok <line>` or `FAIL <line> <problems>`) and a summary `smoke: <ok>/<total> passed`. It writes a JSON report to `<os.tmpdir()>/sentinel-smoke-commands.json`, never inside the repository.
   - The run uses 4 concurrent lanes inside one test, each lane opening a fresh browser context per command, so the run prints one summary line and writes one JSON report (A2.3).

**Guarded screenshot harness (A1, P-29): `e2e/shot.e2e.ts`.** Its capture test is skipped unless `SENTINEL_SHOT_FN` is set. Its guard self-tests always run. It captures one function, the way widget Specs need, through the single entry point `?demo=1&fn=`. Inputs (environment): `SENTINEL_SHOT_FN` (command line), `SENTINEL_SHOT_OUT` (PNG path), optional `SENTINEL_SHOT_W` / `SENTINEL_SHOT_H` (default 1920×1080), and optional `SENTINEL_SHOT_CLICK` (CSS selector clicked once before the capture). The guards (a)–(c) are one pure function, `assertShotTarget(baseUrl: string, url: string, outPath: string): void` in `e2e/shot-guard.ts`, which throws an `Error` naming the violated guard. It is self-tested by negative cases (§7). Guards fail the test **before** any navigation or write:
- **(a) Local URL only.** The base URL must be `http://127.0.0.1:<port>` or `http://localhost:<port>`, and the port must not be `1420`. Port 1420 is the `npm run dev` / `tauri dev` port, the user's running instance (PersonalBB guarded its live port the same way).
- **(b) Demo only.** Every navigated URL contains `demo=1`.
- **(c) Safe output path.** `SENTINEL_SHOT_OUT` resolves (after `path.resolve`, case-insensitive on Windows) under `docs/screenshots/` or `os.tmpdir()`, and never under `docs/design/`.
- **(d) Demo confirmed.** After load, the titlebar connection label reads exactly "Demo". Otherwise nothing is written.
- **(e) Fresh state.** Each run uses a fresh browser context, so no storage carries over from earlier runs.

Before the capture, the harness awaits `document.fonts.ready` and the panel settle rule above. Any `pageerror` or `console.error` fails the test after printing up to 12 distinct messages. The PNG is written only on success. The harness prints `saved <path>`.

### 4.15 Shared Perspective engine (M2, `src/ui/engines/perspective.ts`)

Every widget pack (SPEC-0008 `QM`, SPEC-0021 grids, SPEC-0023 `IDEA`, SPEC-0024 `PORT`) uses **one** Perspective worker per app, so RAM stays inside the 1,500 MB ceiling. Packs never start their own Perspective worker. M2 merges before any of them branches (A3.2).
```ts
export interface PerspectiveLease {
  readonly client: import("@perspective-dev/client").Client;
  /** A6.4: never settles while the worker lives; rejects once with the sticky Error("perspective engine stopped") if the
   *  worker is lost while this lease is held. release() and idle termination never settle it. */
  readonly lost: Promise<never>;
  release(): void;                                    // idempotent
}
/** Lazily starts the single Perspective worker on the first acquire; ref-counted; terminates it (client.terminate()) 30 s after the last release.
 *  Never rejects silently: a start failure rejects every pending acquire with an Error whose message has no user data. */
export function acquirePerspective(): Promise<PerspectiveLease>;
/** A6.1: the only way a pack loads and restores a <perspective-viewer> (steps in "Viewer lifecycle" below).
 *  HTMLPerspectiveViewerElement and ViewerConfigUpdate come from `import type { … } from "@perspective-dev/viewer"`. */
export function restorePerspectiveViewer(
  viewer: HTMLPerspectiveViewerElement,
  lease: PerspectiveLease,
  config: ViewerConfigUpdate,
): Promise<void>;
// PERSPECTIVE_GRID_SHEET (A6.2) is module-private: never exported.
/** perspective-viewer CSS custom properties mapped to UI 2.0 tokens (A6.2: panel --surface under a transparent header,
 *  20px rows, --line-soft row rules and hover rule, no zebra, --up/--down text; A6.3: interface font --font-ui).
 *  The header type, the hover fill and the selection are drawn by the A6.2 grid sheet, not by properties. */
export const PERSPECTIVE_THEME: Readonly<Record<`--${string}`, `var(--${string})` | "none">>;
export function perspectiveWorkerCount(): number;   // test/telemetry hook (0 or 1)
```
- The theme map lives in `src/ui/engines/perspective.css`, token variables only (static rules 1–8 apply).
  - *A6.2/A6.3:* it holds no key without a 5.12.0 reader (`--psp-active--background`, `--psp-select--background-color`, `--psp-button--font-size` and `--psp-datagrid--border-color` are removed).
  - `--psp-datagrid--hover--border-color` is `var(--line-soft)`, in both places.
  - `--psp-interface-monospace--font-family` is exactly `var(--font-ui)`.
  - The engine hides the viewer's own status bar (`#status_bar`): `--psp-status-bar--display` is `none`, in both places, the map's one non-token value (PR #92, SPEC-0008 critic C1).
- The module is imported only by widget packs; the shell itself never acquires it.
- **Startup (A3.1 and its fix round, Perspective 5.12.0).** The exact sequence:
  ```ts
  // asset and worker static imports of perspective.ts (the full static import list is "Static imports (A6.6)" below)
  import VIEWER_WASM_URL from "@perspective-dev/viewer/dist/wasm/perspective-viewer.wasm?url";
  import SERVER_WASM_URL from "@perspective-dev/server/dist/wasm/perspective-server.wasm?url";
  import PerspectiveServerWorker from "@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker";

  // once per page (memoized; a failure rejects every pending acquire, and later acquires reject with the same error until reload)
  const [psp, viewer] = await Promise.all([import("@perspective-dev/client"), import("@perspective-dev/viewer")]);
  await import("@perspective-dev/viewer-datagrid");                         // registers the Datagrid plugin
  const viewerGlue = await import("@perspective-dev/viewer/dist/wasm/perspective-viewer.js");
  await viewer.init_client({ viewer: fetch(VIEWER_WASM_URL) }, viewerGlue);  // glue passed: no blob: import()
  psp.init_server(fetch(SERVER_WASM_URL));                                  // wasm32 only; Memory64 not registered

  // on every worker start (the first acquire, and the first acquire after a 30 s idle termination)
  const ENGINE_START_TIMEOUT_MS = 30_000;
  const w = new PerspectiveServerWorker();                                  // created by the engine, never by psp
  let onFail!: () => void;
  const failed = new Promise<never>((_, reject) => { onFail = () => reject(new Error("perspective engine failed to start")); });
  w.addEventListener("error", onFail);                                      // attached BEFORE w is handed to psp
  w.addEventListener("messageerror", onFail);
  const timer = setTimeout(onFail, ENGINE_START_TIMEOUT_MS);
  let client: Client;
  const started = psp.worker(Promise.resolve(w));
  try {
    client = await Promise.race([started, failed]);
  } catch {
    w.terminate();
    started.then((late) => late.terminate(), () => undefined);              // a late handshake is never leased
    throw new Error("perspective engine failed to start");                  // fixed message, no user or vendor text
  } finally {
    clearTimeout(timer);
    w.removeEventListener("error", onFail);
    w.removeEventListener("messageerror", onFail);
  }
  ```
- **Bounded worker start (round 2).**
  - *The hang.* In 5.12.0, `worker()` posts `{ cmd: "init" }` and resolves only on the worker's first message. Its own `onerror` is attached only after that handshake. A worker script that fails to load (404, CSP) or an engine whose async init throws (instantiate failure, out of memory) would therefore leave `psp.worker(...)` pending forever.
  - *The fix.* The engine creates the `Worker`, attaches `error` and `messageerror` listeners before handing it over, and races the handshake against them and a 30 s timeout.
  - *On failure.* It calls `w.terminate()` and rejects every pending acquire with the fixed `Error("perspective engine failed to start")`, which the packs' "Grid engine unavailable" states rely on (A3.4).
  - *A late handshake.* If the race is lost to the timeout and the handshake still arrives later, that late client is terminated at once (`client.terminate()`) and never leased.
  - *Why 30 s.*
    - A cold start (both binaries read from the local asset protocol, stage 0 decompression on the main thread, then compilation of the about 2.7 MB engine binary in the worker) takes seconds even on slow hardware, so 30 s means a real failure, not a slow machine.
    - It equals the 30 s idle-termination window, so a stuck start never outlives an idle engine.
    - It equals the 30 s DataHub silence threshold after which a panel already shows `S`.
  - The asset URLs are same-origin, never a CDN.
  - `init_client` and `init_server` run exactly once per page. The registry keeps both registrations across worker restarts.
  - The engine never calls `worker()` without an argument, never omits the glue argument, and never uses `?worker&inline`. So no `blob:` script, no `blob:` worker and no `Function()` fallback exist.
- **Static imports (A6.6; exact list, asserted by the source-shape test).** `perspective.ts` has exactly these top-level import declarations, and no other:
  - *How the test collects them.* It strips comments and matches `/^import\s+(?:type\s+)?(?:[^"';]+\s+from\s+)?"([^"]+)";/gm`. Inline `import("…")` types and dynamic `import()` calls do not count. The three CSS side-effect imports must keep their relative order.
  - type-only imports from `@perspective-dev/client` (`Client`) and `@perspective-dev/viewer` (`HTMLPerspectiveViewerElement`, `ViewerConfigUpdate`);
  - `../../telemetry/logger`;
  - `@perspective-dev/viewer/dist/css/intl.css`, then `@perspective-dev/viewer/dist/css/icons.css`, then `./perspective.css` (in this order);
  - `./perspective-grid.css?inline`;
  - the three asset and worker imports of the startup sequence above.
- **Viewer lifecycle (A6.1).** `restorePerspectiveViewer(viewer, lease, config)` runs these steps in order:
  1. If `viewer.isConnected` is false, it rejects with the fixed `Error("perspective viewer is not mounted")` and calls nothing.
  2. If a `WeakMap<viewer, { client, loaded: Promise<void> }>` already records a different client for this viewer, it rejects with the fixed `Error("perspective viewer belongs to another lease")` and calls nothing. A pack never reuses a viewer across leases: it removes its viewer before it releases its lease.
  3. On the first call for this viewer, it installs the grid-sheet observer and adopts the sheet into the existing Datagrid children (below), before anything draws.
  4. On the first call for this viewer and client, it records `viewer.load(lease.client)` in the map and awaits it. Concurrent calls await the same promise. A rejected `load` removes the entry, so the next call loads again. It never passes a `Table`.
  5. It awaits `viewer.restore(config)`, then `viewer.flush()`, then `viewer.resize()`. `resize()` draws a viewer whose first draw the 5.12.0 layout gate deferred (the viewer's own `offsetParent === null`). On a hidden or 0-size viewer it resolves without drawing, and the viewer draws by itself once shown.
  - Errors from steps 4–5 propagate. Their messages may carry vendor text, so the pack never renders them.
  - The engine never calls `setAutoPause`, `setAutoSize` or a plugin's `draw()`.
- **Grid sheet (A6.2).** `PERSPECTIVE_GRID_SHEET` is the text of `src/ui/engines/perspective-grid.css` (exactly the A6.2 rules), imported with `?inline`. The engine builds it into one `CSSStyleSheet` per page with `replaceSync`.
  - *First helper call for a viewer (step 3 above).* The engine appends the sheet by spread to the `adoptedStyleSheets` of every `perspective-viewer-datagrid` child's shadow root. It also installs one `MutationObserver({ childList: true })` on the viewer, which does the same for every Datagrid child added later.
  - *Adoption rules.* Adoption is idempotent per shadow root, and the plugin's own sheets stay first.
  - *Never.* The engine never removes or replaces a plugin's own sheets, and writes no other style into any viewer or plugin shadow root.
  - *Feature detection.* Where `CSSStyleSheet.prototype.replaceSync` or `adoptedStyleSheets` is missing, adoption does nothing. jsdom 31 has both. Under vitest, a `?inline` CSS import is `""`, so unit tests assert sheet identity and order, and read the rules from disk.
  - *Theme contract, as met in 5.12.0.*
    - Through custom properties: 20px rows, `--line-soft` row rules, no zebra (the Datagrid default) and `--up`/`--down` text.
    - Through the sheet: the header in 11px uppercase at 40 % with `--track-eyebrow`, the hover fill `--surface-2`, and the selection fill `--accent-dim` with `--text-strong` text and a 1px `--accent` rule on the first cell.
    - The header has no fill of its own: it sits on the panel `--surface`, as `docs/design/ui-2.0/base.css` §9 draws it.
- **Viewer stylesheets (A6.3).** `intl.css` (labels) and `icons.css` (`data:` icons only) load only through the engine's static imports. A production build delivers them as a same-origin `<link rel="stylesheet">`, never as a `<style>` element. No other file under `@perspective-dev/viewer/dist/css/` is imported anywhere, because the theme bundles set a monospace `font-family`.
- **Worker loss (A6.4).** The startup sequence above is unchanged up to its `finally` block, which still clears the start timer and removes the start-time `onFail` listeners.
  - *Listeners.* Before `startWorker` returns the client, the engine attaches its loss listeners (`error`, `messageerror`) to the same worker. It keeps them until that worker is idle-terminated or lost.
  - *Liveness probe.* While at least one lease is held, every `ENGINE_HEARTBEAT_MS = 10_000` the engine sends one `client.get_hosted_table_names()` if none is in flight.
    - A probe that rejects or throws is a loss.
    - A probe still unsettled after `ENGINE_HEARTBEAT_TIMEOUT_MS = 30_000` triggers one confirmation probe. It is a loss only if the confirmation probe is also unsettled `ENGINE_HEARTBEAT_TIMEOUT_MS` later.
    - A result counts only if it was sent on the current `client` and was not cancelled. The last release, idle termination and any loss cancel the in-flight probe and its timers.
  - *On a loss with leases held:*
    - the engine detaches its listeners, stops the probe and clears the idle timer;
    - it sets `client` and `starting` to `null` and calls `client.terminate()`, with errors swallowed;
    - it sets the sticky `failure` to `Error("perspective engine stopped")` and logs `warn("engine lost", { stage: "running" })`, never with the event's text;
    - every held lease's `lost` rejects with that instance (a released lease's `lost` never settles);
    - every later acquire rejects with the same instance until reload;
    - `perspectiveWorkerCount()` returns 0.
  - *On a loss with no lease held* (the idle window), it counts as an early idle termination, with no sticky failure.
  - *Unobserved `lost`.* Each `lost` promise has an engine-side no-op `catch`, so an unobserved `lost` raises no `unhandledrejection`.
- **Pack rules (A3.1).**
  - Packs never call `init`, `init_client`, `init_server`, `worker` or `get_worker_url`, and never depend on import order. The engine has already loaded `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid`.
  - Packs create a `<perspective-viewer>` only after `acquirePerspective()` resolves.
  - No code calls the viewer's `agentConfig` or `agentPrompt`.
  - **Mounting (A6.1).** The `<perspective-viewer>` sits in flow inside the panel body: `display: block`, 100 % of a sized container. A pack never sets `position: fixed` on the viewer element.
  - **Loading (A6.1).** Packs load and restore a viewer only through `restorePerspectiveViewer`, for the first restore and for every later one. They never call `viewer.load`, `viewer.restore`, `setAutoPause`, `setAutoSize` or a plugin's `draw()`, and never pass a `Table` to anything.
  - **Styling (A6.2/A6.3).** Packs import no Perspective CSS. They adopt, insert or write no style into a viewer or plugin shadow root. Beyond `perspective.css`, they may apply only `PERSPECTIVE_THEME`, through `style.setProperty`.
  - **Loss (A6.4).** Packs handle `lease.lost`. When it rejects, a pack removes its `<perspective-viewer>` from the DOM without awaiting any viewer or client call, releases the lease, and renders "Grid engine unavailable" (A3.4). Packs never subscribe to `client.on_error` and never render the text of a Perspective error.
  - **Open items.** OI-1, OI-2 and OI-3 are decided by A6 (A6.1–A6.3). The rules above bind every grid pack, and SPEC-0008, SPEC-0021, SPEC-0023 and SPEC-0024 must not merge before M2.1 is on `main` (A6.7).

---

## 5. Performance & RAM Budget

The budgets below are measured in jsdom by `shell-perf.test.ts` unless stated otherwise. Measured values are embedded in the test names, so the vitest reporter prints them. The fixtures are placeholder widgets on the mock DataHub.

| Budget | Fixture | Ceiling |
|---|---|---|
| Panel drag frame | 12 panels; 1,000 synthetic `pointermove` → rAF flush cycles (fake rAF) on one panel, including `snapMove` / `snapResize` (magnet against the 11 other panels + grid) and `dockZoneAt`, and style writes (A1) | **p95 < 16.67 ms** (design target < 4 ms) |
| Placement (A1) | `placeRect` on a 1920×1000 canvas with 11 panels, 1,000 runs | p95 < 1 ms |
| Focus / z-order switch | 12 panels, 2,000 `cycleFocus` | p95 < 8.33 ms (SPEC-0005 budget kept) |
| Keyboard move/resize reflow | 12 panels, 1,000 ops | p95 < 8.33 ms |
| Tab switch | 2 tabs × 12 panels, 200 alternations, hydrated; plus 20 switches into a dehydrated tab | **p95 < 50 ms** (both) |
| Layout persist | 16 tabs × 2 pages × 12 panels + 64 screens: `toPersisted` + `validateWorkspace` + `JSON.stringify` + `setItem` | **p95 < 5 ms** |
| Workspace restore | Same fixture: `getItem` + parse + validate + model build (no mount) | p95 < 20 ms |
| Palette search | SPEC-0005 fixture (82 commands + 1,000 mock symbols, per keystroke), **re-measured with the A1 ranking**: `suggest(input, 12, { recentLines })` with 8 recent lines, plus `didYouMean` on the failing lines of the fixture | p95 < 8 ms (`suggest`); `didYouMean` p95 < 1 ms |
| Smoke gate (A1) | `smoke-commands.test.ts`, all catalog commands on both paths | wall-clock < 20 s |
| First paint (Edge) | `vite preview` production build at 1920×1080: navigation start → `performance.mark("sentinel:first-paint")`, set in the first rAF after the titlebar, toolbar and status bar are in the DOM with fonts registered or `FONT_BLOCK_MS` elapsed; median of 5 cold loads, measured by `e2e/shell.e2e.ts` | **< 300 ms** |
| Manual WebView trace | Edge DevTools Performance recording of a 5 s drag of one panel among 12 in `?demo=1` (and `tauri dev` when available) | Recorded, non-gating: p95 frame time and long tasks in the handoff `perf_notes` |
| Shell heap | `?demo=1&screen=01` after 60 s, `performance.memory.usedJSHeapSize` in Edge | < 40 MB, recorded, non-gating |
| Bundle | `vite build` output | Shell + ui + command-bar JS < 120 KB gzip; fonts ≤ 450 KB total (6 woff2, measured ≈ 437 KB); no other new asset |

None of these may regress by more than +10% in later Specs.

**Decided (owner, 2026-12-09; issue #77): retry once.**
- *Budgets.* The jsdom timing proxies in `shell-perf.test.ts` keep every budget in the table above. No ceiling, fixture size or sample count changes.
- *Rule.* A timing assertion that fails is re-run once, and it must pass on the second run. A real regression fails on both runs, so it still fails the test.
- *Scope.* The rule covers only the timing assertions of `shell-perf.test.ts`. Non-timing assertions are never re-run. `perf.test.ts` (palette search), the smoke gate's wall-clock ceiling and the Edge and heap measurements are not covered.
- *Implementation.* The test-file change is a narrow SPEC-0020 follow-up, implemented in its own PR. It touches only `apps/desktop/src/__tests__/shell-perf.test.ts`, which already belongs to the M1 closed list (§2). It is not part of M2.

---

## 6. Deterministic Verification Commands

Run from the worktree root and record literal outputs in the handoff:

```bash
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src'); skip=lambda p: '__tests__' in p.parts or p.parts[3] in ('ipc','widgets'); bad=[str(p) for p in root.rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and not skip(p) and p.name!='tokens.css' and re.search(r'#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(', p.read_text(encoding='utf-8'))]; assert not bad, f'COLOR_LITERAL:{bad}'; print('TOKENS_ONLY_OK')"
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop'); ok={'src/ui/engines/perspective.css': r'--psp-interface-monospace--font-family:\s*var\(--font-ui\)', 'src/ui/engines/perspective.ts': r'\x22--psp-interface-monospace--font-family\x22:\s*\x22var\(--font-ui\)\x22'}; files=[p for p in list((root/'src').rglob('*'))+[root/'index.html'] if p.is_file() and p.suffix in {'.ts','.css','.html'} and '__tests__' not in p.parts and p.name!='tokens.css']; text=lambda p: re.sub(ok.get(p.relative_to(root).as_posix(), r'(?!)'), '', p.read_text(encoding='utf-8')); bad=[str(p) for p in files if re.search(r'monospace|JetBrains|--font-mono|\bmono\b', text(p))]; assert not bad, f'MONOSPACE:{bad}'; t=re.sub(r'/\*.*?\*/', '', (root/'src/styles/tokens.css').read_text(encoding='utf-8'), flags=re.S); assert not re.search(r'monospace|JetBrains|--font-mono|@font-face', t), 'TOKENS_MONO_OR_FONTFACE'; print('NO_MONOSPACE_OK')"   # A6.3: only the exact --psp-interface-monospace--font-family -> var(--font-ui) mapping in ui/engines/perspective.{css,ts} is exempt
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src'); bad=[str(p) for d in ('shell','ui','styles') for p in (root/d).rglob('*.ts') if re.search(r'\.innerHTML\s*=|insertAdjacentHTML|outerHTML\s*=|setAttribute\(\s*[\"\x27]style|\.style\.cssText|\bconsole\.(log|debug|info)\s*\(|\bfetch\s*\(|\bWebSocket\b', (re.sub(r'\bfetch\((?:VIEWER|SERVER)_WASM_URL\)', '', p.read_text(encoding='utf-8')) if p.as_posix().endswith('ui/engines/perspective.ts') else p.read_text(encoding='utf-8')))]; assert not bad, f'DOM_HYGIENE:{bad}'; print('DOM_HYGIENE_OK')"   # A3.1: only the two wasm fetches in ui/engines/perspective.ts are exempt
# --- M2 only (window-chrome config + shared engine) ---
python3 -c "import json; c=json.load(open('apps/desktop/src-tauri/tauri.conf.json')); w=c['app']['windows'][0]; assert w['decorations'] is False and w['label']=='main', w; csp=c['app']['security']['csp']; assert csp==\"default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=' 'sha256-rjC4ta+DkxJjU72hK9nIKZxg1UN00ALy4b/FYtZ7KHc='; style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'\", csp; assert 'capabilities' not in c['app']['security']; cap=json.load(open('apps/desktop/src-tauri/capabilities/window-chrome.json')); assert sorted(cap['permissions'])==sorted(['core:window:allow-start-dragging','core:window:allow-minimize','core:window:allow-toggle-maximize','core:window:allow-close','core:window:allow-is-maximized']), cap; print('WINDOW_CHROME_CONFIG_OK')"
cargo check -p sentinel-desktop --all-targets
# --- M2.1 only (A6; WINDOW_CHROME_CONFIG_OK above re-runs unchanged) ---
git diff --exit-code origin/main...HEAD -- apps/desktop/src-tauri
npm --prefix apps/desktop exec -- vitest run src/__tests__/perspective-engine.test.ts src/__tests__/static-invariants.test.ts src/__tests__/window-chrome-config.test.ts --reporter=verbose
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src'); bad=[str(p) for p in root.rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and '__tests__' not in p.parts and re.search(r'@perspective-dev/viewer/(dist/css|themes)/', p.read_text(encoding='utf-8')) and not (p.relative_to(root).as_posix()=='ui/engines/perspective.ts' and sorted(re.findall(r'@perspective-dev/viewer/(?:dist/css|themes)/[\w./-]+', p.read_text(encoding='utf-8')))==['@perspective-dev/viewer/dist/css/icons.css','@perspective-dev/viewer/dist/css/intl.css'])]; assert not bad, f'PERSPECTIVE_CSS:{bad}'; print('PERSPECTIVE_CSS_OK')"   # A6.3: only intl.css and icons.css, only from the engine (widgets/ included)
# --- M1 and M2 ---
npm --prefix apps/desktop run e2e:shots   # local only (Windows + installed Edge, channel "msedge"); not run in CI; includes e2e/smoke-commands.e2e.ts (A1)
# --- A1 checks (M1) ---
npm --prefix apps/desktop exec -- vitest run src/__tests__/smoke-commands.test.ts --reporter=verbose
git diff --exit-code origin/main...HEAD -- apps/desktop/src/__tests__/search.test.ts apps/desktop/src/command-bar/catalog.ts apps/desktop/src/command-bar/parser.ts apps/desktop/src/command-bar/dispatcher.ts apps/desktop/src/command-bar/symbols.ts
python3 -c "import pathlib, re; p=pathlib.Path('apps/desktop/src'); bad=[str(f) for f in [p/'shell/geometry.ts', p/'ui/market-phase.ts', p/'command-bar/search.ts'] if re.search(r'\bdocument\b|\bwindow\b|HTMLElement|getLogger|localStorage', f.read_text(encoding='utf-8'))]; assert not bad, f'PURE_CORE:{bad}'; print('PURE_CORES_OK')"
python3 -c "import pathlib,re,subprocess; files=[f for f in subprocess.run(['git','diff','--name-only','origin/main...HEAD'],capture_output=True,text=True,check=True).stdout.split() if not f.startswith(('specs/','docs/')) and pathlib.Path(f).is_file()]; bad=[f for f in files if re.search(r'fincept|pw/lean|globalseries', pathlib.Path(f).read_text(encoding='utf-8',errors='ignore'), re.I)]; assert not bad, bad; print('PROVENANCE_OK')"
python3 -c "import pathlib,re; root=pathlib.Path('apps/desktop/src'); bad=[str(f) for d in ('shell','ui','command-bar','styles') for f in (root/d).rglob('*') if f.is_file() and re.search(r'BZ Equity|BLOOMBERG|FIXTURE', f.read_text(encoding='utf-8',errors='ignore'))]; assert not bad, bad; print('TRADE_DRESS_OK')"
# guarded single capture (A1); must refuse port 1420, a non-demo URL and an output under docs/design:
# run it from apps/desktop (npm --prefix … exec keeps the caller's working directory; A2.1); SENTINEL_SHOT_OUT stays repo-relative:
#   (cd apps/desktop && SENTINEL_SHOT_FN="AAPL DES" SENTINEL_SHOT_OUT=docs/screenshots/ui-2.0/spec-0020/fn-aapl-des-1920x1080.png npx playwright test e2e/shot.e2e.ts)
git diff --name-only origin/main...HEAD
```

`e2e:shots` runs the following with `channel: "msedge"`, `deviceScaleFactor: 1` and a viewport of 1920×1080 (screen 02: 3440×1440):
1. It builds and serves `vite preview`.
2. For each screen 00–03, it captures the app (`?demo=1&screen=NN`) to `docs/screenshots/ui-2.0/spec-0020/NN-<name>-<W>x<H>.png`, plus `01-overlay-palette` and `01-overlay-picker`.
3. It captures the prototype `docs/design/ui-2.0/screens/NN-*.html` live in the same browser session. Using identical clips, it masks panel bodies in both captures (`.panel__body` in the app, the matching prototype selector recorded in `e2e/shots.map.ts`).
4. It compares the **chrome regions** with Playwright's built-in comparator (`toMatchSnapshot`, `maxDiffPixelRatio: 0.02` per region; the live prototype capture is the baseline, written to `test-results/`). The regions are the titlebar (0,0,W,32), the launchpad toolbar (0,32,W,28), the status bar (0,H−20,W,20) and every panel header strip, with W×H the screen's viewport.
5. It prints the first-paint medians.

No new image-diff dependency is added. `docs/design/ui-2.0/png/**` is never written. Running `e2e:shots` overwrites the tracked captures; revert them with `git restore docs/screenshots` if the run was not meant to update them (A2.2).

---

## 7. Binary Acceptance Criteria

**Design system and fonts**
- [ ] `tokens-fonts.test.ts` proves the `:root`…EOF parity of `src/styles/tokens.css` with `docs/design/ui-2.0/tokens.css` (comments and whitespace normalized; `@font-face` lines removed from the app copy only).
- [ ] `registerFonts()` adds exactly 6 `FontFace`s named `Inter`, `Inter Tight` and `Unbounded`, built from the six package files of §4.1. Each `?url` import resolves under `vite build`. Each of the three packages' `package.json` declares `"license": "OFL-1.1"` (asserted by the test). It resolves within `FONT_BLOCK_MS` with a stubbed `FontFace` and never rejects.
- [ ] The §6 checks `TOKENS_ONLY_OK`, `NO_MONOSPACE_OK` and `DOM_HYGIENE_OK` print, and the 12 static style rules of §4.1 pass in `static-invariants.test.ts`. The SPEC-0011 bootstrap-glob assertions in that file are byte-identical to `main`.
- [ ] `vite build` output has no external URL in any emitted CSS or JS, and the built `dist/index.html` has no inline `<style>`, `style=` attribute or inline `<script>`.

**Window chrome**
- [ ] **(M2)** `WINDOW_CHROME_CONFIG_OK` prints, and `cargo check -p sentinel-desktop --all-targets` exits 0, which proves that `tauri-build` accepts the capability. The M2 PR diff lists only the M2 paths of §2.
- [ ] **(M2)** The A4 built-binary check, recorded and local (non-CI), on a `tauri build` binary on Windows, never `tauri dev`. A fixture acquires the engine through `acquirePerspective()` and loads one table into a `<perspective-viewer>` with the Datagrid plugin. The PR records the effective CSP of the built page, the `securitypolicyviolation` count (with the count per `effectiveDirective`) and the `Content-Type` of both `.wasm` responses. It passes when the violation count is zero, the `style-src-elem` count is zero (A4.1), `acquirePerspective()` resolves, `perspectiveWorkerCount() == 1`, both `.wasm` responses are `application/wasm`, and the effective policy equals the A4.1 string plus only Tauri's own hashes and nonces in `script-src`/`style-src`. Any violation or difference stops the PR; the fix is an A4 revision with a new sign-off, never a wider directive added in code. The same check re-runs on every `@perspective-dev/viewer` upgrade (A4.1), with the A6.6 recapture procedure and the M2.1 items below.
- [ ] **(M2.1)** The M2.1 PR diff lists only the M2.1 paths of §2. `git diff --exit-code origin/main...HEAD -- apps/desktop/src-tauri` exits 0, and `WINDOW_CHROME_CONFIG_OK` still prints.
- [ ] **(M2.1)** The A6 built-binary check is recorded, local and non-CI. It runs on a `tauri build --debug --no-bundle` binary on Windows. A temporary fixture, never committed, exposes the engine on `window`, and the tree is clean after the build. All of the following hold.
  - **A4.1 conditions.** Every A4.1 pass condition above holds, including 0 violations, 0 `style-src-elem` violations and the effective policy.
  - **CSS delivery (A6.3).** The document `<head>` has no `<style>` element. The engine CSS (`perspective.css` + `intl.css` + `icons.css`) arrives as a same-origin `<link rel="stylesheet">` with `text/css`.
  - **Auto-draw (A6.1).** A viewer mounted in flow in a sized container through `restorePerspectiveViewer` shows more than 0 grid cells within 2 s, with no manual draw. With `position: fixed` on the viewer element itself, the helper also gives more than 0 cells within 2 s of resolving. A viewer restored inside a `display: none` container draws within 2 s of being shown.
  - **Computed styles (A6.2/A6.3).** `getComputedStyle` gives:
    - a header `th` of `11px`, `uppercase`, in the `--text-faint` color;
    - a hovered row cell (real mouse move) of `--surface-2`;
    - in `SELECT_ROW` mode after a click, a selected cell of `--accent-dim` with a 1px `::before` in `--accent`;
    - with the expression editor open, `#line_numbers`, `pre#content` and `#textarea_editable` computing to a family that starts with `Inter` (none is `monospace`);
    - 0 pseudo-element labels reading `__MISSING__`;
    - the same header, hover and selection checks on a `group_by` grid in `SELECT_ROW` mode. If the first-cell rule does not draw there, M2.1 may change selectors only (A6.2).
  - **Worker loss (A6.4).** An init script captures the engine's `Worker` and the fixture terminates it. Within 85 s (10 s + 30 s + 30 s, plus margin) `lease.lost` rejects with `Error("perspective engine stopped")`, and the next `acquirePerspective()` rejects with the same instance.
- [ ] **(M1)** `git diff --name-only origin/main...HEAD` on the M1 branch lists no path under `apps/desktop/src-tauri/**`.
- [ ] `window-chrome.test.ts` with a stub `WindowController`:
  - `mousedown` (primary, `detail 1`) on free titlebar space calls `startDragging` exactly once;
  - `detail 2` calls `toggleMaximize`;
  - `mousedown` on a tab, button or the command line calls neither;
  - minimize, maximize and close call their methods;
  - the glyph flips after `isMaximized()` resolves `true`.
- [ ] Without Tauri, `createWindowController().native === false`, all five methods resolve without throwing, and nothing is logged above `debug`.

**Tabs and persistence**
- [ ] `tabs.test.ts`:
  - `Ctrl+T` creates and activates "New tab", and refuses past 16 with a status message;
  - `Ctrl+W` closes; `Ctrl+Shift+T` restores the last closed tab with its pages, rects, groups and symbols, and with every badge pending/STALE;
  - closing the last tab leaves exactly one fresh tab;
  - `Ctrl+Tab`, `Ctrl+Shift+Tab`, `Ctrl+1..9` cycle and jump;
  - `F2` and double-click rename (trim, 48-character cap, empty reverts to automatic);
  - pointer-drag and `Ctrl+Shift+PageUp/Down` reorder;
  - the automatic title becomes `<CODE> <title>` after the first open.
- [ ] `persistence.test.ts`:
  - a v1 round trip is lossless for every persisted field and never contains freshness;
  - corrupt JSON and a `version: 2` payload both fall back to the default workspace;
  - the v2 payload is copied to `sentinel.workspace.v2.bak`;
  - caps and integer rects are re-enforced on load;
  - a quota error returns `false`, keeps in-memory state, and logs no payload or user text;
  - demo mode never calls `localStorage`;
  - **under a live stub DataHub a persisted `figiOrigin:"mock"` FIGI is dropped and produces zero `market:quote:` subscriptions** (S4/D2).

**Launchpad**
- [ ] `launchpad-model.test.ts`:
  - placement is deterministic;
  - the 13th open on a page is refused with the exact message of §4.4;
  - the following each produce exactly one undo entry: `commitRect`, `dockPanel` (all 9 zones), `tile("16:9")`, `tile("32:9")` (no overlaps, full coverage), keyboard move, keyboard resize, `retargetSecurity`, `setGroup` (A–D) and `replaceWith`;
  - the following produce zero undo entries: focus/z-order, maximize, lock, snap, `setCanvas`, `setFreshness`, `setFunctionTab` and **`applyResolvedIdentity`**;
  - locked pages refuse geometry changes and close;
  - undo/redo keep the SPEC-0005 D5 identity reconciliation.
- [ ] `launchpad-pointer.test.ts`:
  - dragging a header and each of the 8 handles moves or resizes only that panel's element during the gesture (other panels' style objects untouched, model not notified);
  - `end()` commits one undo entry snapped to 8px;
  - dock-zone preview appears within 24px of an edge;
  - `Esc` cancels with no undo entry;
  - double-click maximizes and restores;
  - resize never goes below `MIN_PANEL`;
  - snap off yields unsnapped but integer-grid commits.
- [ ] Toolbar: Save screen, Screens ▾ (load into page = one undo entry; open in new tab), + Add component (filters all 82 commands; `Widget`/`Placeholder` chip; security-scope adoption rule), ↶/↷ disabled at depth 0, Page ▾ (add up to 8 / rename / delete with confirm), Lock layout, Snap 8px, Desktop preset ▾, zoom ▾ and `n panels` all work through DOM events in tests; executing `WS` opens the built-in launchpad control panel (no freshness badge, counts toward 12).

**Panel chrome**
- [ ] `panel-chrome.test.ts`:
  - the header DOM order is exactly §4.6;
  - focused panels carry the accent top rule class;
  - the security selector is absent for global-scope commands;
  - selector `Enter` with `MSFT` re-targets with one undo entry and propagates to the same link group only;
  - the link menu offers None/A/B/C/D, and the square uses `--link-a..d`;
  - Options shows the 6 items of §4.6 in prototype order, with Detach disabled and Export/Settings disabled until registered; `Ctrl+E` exports CSV for the focused panel;
  - Export CSV triggers one Blob download (stubbed `URL.createObjectURL`);
  - F1 opens the help sheet with `PanelHelp` text.
- [ ] Panel Host: `getPanelHost(container)` returns the host during mount and `undefined` after dispose. Calls on a stale host (after remount) change nothing. Function tabs render a 22px row, `onSelect` fires, and the active tab persists across reload.
- [ ] Mount hardening:
  - a widget whose `unmount()` throws does not abort the remount (the new identity mounts, one `error` record `widget unmount threw` with no user text);
  - a widget whose `mount()` throws shows the failure `EmptyState` with Retry, keeps a STALE badge and logs once;
  - every pre-existing D5 provenance test still passes.
- [ ] Freshness visuals: `FRESHNESS_COLOR_TOKEN` equals §4.7. `A` renders the glow dot, and `L`, `S`, `STALE` and `*` render flat dots in their tokens. Tooltip and `aria-label` text are unchanged from SPEC-0005.

**Palette, new tab, status bar, kit**
- [ ] `palette.test.ts`:
  - every SPEC-0005 command-bar behavior passes with the restyled view: shortcuts, ranking, Tab completion, alias preservation, error display, no user text in telemetry;
  - `Shift+Enter` opens in a new tab;
  - the palette anchors under the titlebar command line;
  - no element has class `mono`.
- [ ] `new-tab.test.ts`: an empty page renders the New-tab page with every §4.11 region in order: left rail, market-hours line (frozen clock → the prototype's times and open/closed words), the Statement, the launcher (focused after `Ctrl+T`), the 12 suggested cards in the prototype's order (catalog codes open their function; absent codes are disabled with the tooltip), recent screens, pinned securities (persisted, max 12), the market snapshot (demo constants in demo mode, the Statement otherwise) and the footer. Recent command lines are persisted and never logged. The first open switches the page to the canvas.
- [ ] `statusbar.test.ts`: shows `<n> panels`, `Layout <preset>`, `DataHub <n> upd/s` (a stub DataHub delivering 30 batches in 1 s shows 30), `Mem` or "—", and the last warn/error message or "No errors"; demo mode shows the fixed constants. `countingDataHub` hands the **same** `ArrayBuffer` object to the widget (`toBe`) and forwards unsubscribe.
- [ ] `ui-kit.test.ts`: every component module in §4.12 (including `Radio`, `Switch`, `Slider`, `TreeNav` and the `number`/`date` kinds of `TextInput`) renders, updates and destroys without leaking listeners, and is keyboard operable where interactive. `src/ui/index.ts` exports exactly the names listed in §4.12 "Exact export names" (asserted against a constant list). `paintSparkline` is pure: identical inputs give an identical canvas call log.
  - `DataTable` caps at 1,000 rows with a footer and a telemetry record; windows rows above 100; sorts; collapses groups; and creates no `<table>` element.
  - `Checkbox` checked uses the accent fill.
  - `Sparkline` draws with colors read via `readToken`.
  - `format.ts` uses U+2212 and returns "—" for NaN.

**Demo and visual acceptance**
- [ ] **(M2)** `perspective-engine.test.ts` (worker stubbed): two concurrent `acquirePerspective()` calls start exactly one worker; releasing both terminates it after 30 s (fake timers); a start failure rejects every pending acquire; `PERSPECTIVE_THEME` values are all `var(--…)` tokens; *(A3.1)* the four Perspective modules are imported before `init_client`, and `init_client` is called exactly once, with `{ viewer }` and the viewer glue module as its second argument. `init_server` is called exactly once. `worker` is always called with a `PerspectiveServerWorker` instance. The spied `Worker` constructor never receives a `blob:` or `data:` URL. After a start failure, every later acquire rejects with the same error. *(Round 2)* The bounded start is proven twice:
  - with a stubbed `Worker` that fires `error` before answering, `acquirePerspective()` rejects with `Error("perspective engine failed to start")`, and `terminate()` is called once;
  - with a stubbed `Worker` that never answers, advancing fake timers by 30 s rejects every pending acquire with the same `Error` and calls `terminate()` once, and a handshake delivered after the timeout terminates that client without leasing it. The `static-invariants.test.ts` "no direct networking" test passes with the two-call exemption only.
- [ ] **(M2.1)** `perspective-engine.test.ts` (worker and viewer stubbed, fake timers) covers the following.
  - **Loss events (A6.4).**
    - After the handshake, with two leases, an `error` event and (separately) a `messageerror` event on the worker each make both `lost` reject with the same `Error("perspective engine stopped")`.
    - `client.terminate` is called once, and `perspectiveWorkerCount()` is 0.
    - The next acquire rejects with that same instance, and no new worker is created.
    - An `ErrorEvent` that carries a message still gives exactly the fixed text, and the logger payload carries no event text.
    - A second event after the loss changes nothing.
  - **Liveness probe (A6.4).**
    - The client stub gains `get_hosted_table_names`, which resolves by default. The existing M2 assertions are kept unchanged.
    - When `get_hosted_table_names` never settles, every held `lost` rejects after 10 s + 30 s + 30 s (the confirmation probe), and not before.
    - When the first probe stalls but the confirmation probe answers, there is no loss.
    - When the probe rejects or throws, the loss happens at that probe.
    - A probe in flight at idle termination that rejects after a new acquire has started a new worker changes nothing.
    - A loss with a lease whose `lost` is never observed raises no unhandled rejection.
    - A released lease's `lost` stays unsettled after a loss.
    - When the client answers, `lost` is unsettled after 120 s.
    - No probe is sent while no lease is held.
  - **Idle window (A6.4).**
    - A loss inside the idle window sets no sticky failure, and the next acquire starts a new worker.
    - An event on a worker that was already idle-terminated does nothing.
  - **Viewer helper (A6.1).**
    - `restorePerspectiveViewer` calls `load(lease.client)`, `restore(config)`, `flush()` and `resize()` in that order.
    - On a second call for the same viewer it skips `load`.
    - For a disconnected viewer it rejects with `Error("perspective viewer is not mounted")` and calls nothing.
    - Two concurrent calls on a new viewer call `load` once. After a rejected `load`, the next call loads again.
    - A viewer used with one lease and then passed with a lease on another client (after idle termination) rejects with `Error("perspective viewer belongs to another lease")` and calls nothing.
    - The sheet is adopted before `load` is called.
  - **Grid sheet (A6.2).**
    - The sheet is appended once per Datagrid shadow root, after the existing sheets, even across repeated calls.
    - A Datagrid child added after the first call also receives it.
    - `perspective-grid.css`, read from disk, holds exactly the A6.2 selectors and declarations.
  - **Theme map (A6.2/A6.3).**
    - `PERSPECTIVE_THEME` and `perspective.css` drop the four dead keys.
    - Both map the hover border to `var(--line-soft)` and `--psp-interface-monospace--font-family` to `var(--font-ui)`.
    - The parity test still holds.
  - **Source-shape test (A6.6).**
    - The static import specifiers of `perspective.ts` equal the §4.15 list exactly.
    - The first `addEventListener("error"` comes before the first `.worker(`.
    - The engine source has no `.draw(`, `setAutoPause`, `setAutoSize` or `on_error`.
    - The blob:/data: constructor check is commented as a stub-shape check.
    - The `?inline` ban narrows to exactly `./perspective-grid.css?inline` (A6.6).
  - **Static checks.** The `static-invariants.test.ts` rule-2 test and `NO_MONOSPACE_OK` (§6) pass with the A6.3 exemption only, and fail if any other `monospace` text is added under `src`. `PERSPECTIVE_CSS_OK` (§6) prints.
  - **Comment-only change.** The `window-chrome-config.test.ts` diff changes only the comment at lines 36–38 (A6.5).
- [ ] `demo-workspace.test.ts`:
  - `?demo=1` builds the 3-tab (Credit PM, Macro, Brazil) 01-launchpad page with the encoded rects;
  - `screen=00/02/03` and `overlay=palette|picker` produce their states; `screen=02` holds at most 12 panels;
  - `fn=AAPL%20DES` produces one maximized panel;
  - demo mode never touches `localStorage`;
  - the clock reads the frozen instant.
- [ ] `npm run e2e:shots` exits 0 on the implementer's Windows machine. It produces the 4 screen captures and the 2 overlay captures in `docs/screenshots/ui-2.0/spec-0020/`, reports every chrome region within `maxDiffPixelRatio 0.02` of the live prototype capture, and reports a first-paint median < 300 ms. The literal output is in the handoff.

**Amendment A1: PersonalBB ports (all vectors are exact; canvas `C = 1600×900` and `D = 1920×1000` unless stated)**
- [ ] **Geometry (`launchpad-model.test.ts`, pure `geometry.ts`):**
  - `clampMove({-50,2000,400,300}, C)` = `{0,600,400,300}`.
  - Magnet with `o = {100,100,400,300}`:
    - `magnetMove({506,120,300,200}, [o], C).rect` = `{504,120,300,200}` (touches with the 4px gutter; the y axis stays put);
    - `{503,106,300,200}` → `{504,100,…}` (the top aligns flush);
    - `{7,600,300,200}` with no others → x = 4 (canvas margin);
    - `{900,600,300,200}` → unchanged;
    - `{506,700,300,150}` → x stays 506 (not level with `o`).
  - `snapMove` with snap on and no others:
    - `{13,13,300,200}` → `{12,12,…}` (grid);
    - `{10,10,…}` → `{4,4,…}` (magnet beats grid);
    - `{8,300,…}` → x = 4;
    - `{21,300,…}` → x = 20.
  - `snapMove({506,121,300,200}, [o], C)` → `{504,124,…}` (magnet on x, grid on y).
  - Snap off returns the clamped, rounded rect unchanged.
  - `resizeRect` from `s = {200,200,400,300}` in C:
    - `w`, −50 → `{150,200,450,300}`;
    - `nw`, +500/+500 → `{400,380,200,120}`;
    - `se`, +5000/+5000 → `{200,200,1400,700}`;
    - `n`, −500 → `{200,0,400,500}`.
  - `magnetResize({200,200,494,300}, "e", [{700,200,300,300}], C)` → `{200,200,496,300}` (the right edge stops at 700 − 4).
  - `snapResize(s, "se", 13, −5, [], C, true)` → `{200,200,412,292}`.
  - `dockRect` on D:
    - `left` `{4,4,954,992}`, `right` `{962,4,954,992}`;
    - `top` `{4,4,1912,494}`, `bottom` `{4,502,1912,494}`;
    - `top-left` `{4,4,954,494}`, `bottom-right` `{962,502,954,494}`;
    - `fill` `{4,4,1912,992}`.
  - `dockZoneAt` on D:
    - edges: `(2,450)` left, `(1919,450)` right, `(960,10)` top, `(960,1001)` bottom;
    - past the top edge: `(960,−5)` fill;
    - corners: `(3,40)` top-left, `(1800,0)` top-right, `(0,990)` bottom-left, `(1920,1000)` bottom-right;
    - corner share boundary: `(230,10)` top-left, `(231,10)` top;
    - edge band boundary: `(24,500)` left, `(25,500)` null;
    - away from the edges: `(40,450)` and `(960,500)` null.
  - `defaultPanelSize`: D → `632×488`, `1024×600` → `336×288`, `400×200` → `200×120`.
  - Eight successive `openPanel` calls on D, each focusing the new panel, place at:
    - `(4,4)`, `(640,4)`, `(1276,4)`, `(4,496)`, `(640,496)`, `(1276,496)`, all `632×488`;
    - then `(4,4)` (cascade from `(1276,496)` would overflow, so it wraps);
    - then `(28,28)`.
  - `cascadeRects(12, D)` is `(4+24i, 4+24i)` at `1056×600`. `cascadeRects(12, 1024×600)` wraps after index 9 (`…,(220,220),(4,4),(28,28)`) at `560×360`. `cascade()` is one undo entry and is refused on a locked page.
  - `sanitizeRect` returns `null` for:
    - `{10,10,−1,−1}`;
    - `w: 0`;
    - `w: 16`;
    - `x: NaN`;
    - `w: Infinity`;
    - `x: "0"`;
    - `null`, `undefined` and `7`;
    - `{−600,200,500,400}`;
    - `{−490,0,500,400}`;
    - `{20000,0,500,400}`.
  - `sanitizeRect` returns:
    - `{0,0,500,400}` for `{−100,0,500,400}`;
    - `{13,7,200,120}` for `{12.6,7.4,150.2,100}`;
    - `{0,0,16384,500}` for `w: 99999`;
    - `{15744,0,640,480}` for `{16000,0,640,480}`;
    - an identical rect for `{100,100,640,480}`.
  - `repairRects([bad, good, bad], fb)` returns `repaired = [0, 2]`, and the fallback objects are fresh copies.
  - `usableCanvas`:
    - `({1920,1000})` → measured;
    - `({8,8}, {1400,930})` → `{1400,850}`, not measured;
    - `({0,0})` → `DEFAULT_CANVAS`, not measured;
    - `({NaN,900}, {1000,780})` → `{1000,700}`, not measured.
  - `setCanvas({8,8})` leaves `canvasSize` unchanged.
  - `anyVisible` with viewport `{0,0,1920,1000}`:
    - `[{2000,4,632,488}]` → false;
    - `[{1900,…}]` → false;
    - `[{1896,…}]` → true;
    - `[]` → false.
- [ ] **Geometry wiring (`launchpad-pointer.test.ts`, `persistence.test.ts`):**
  - A drag that ends with the pointer at `(960,−5)` calls `dockPanel("fill")`, not `commitRect`.
  - `commitRect` with a non-finite field returns `false` and adds no undo entry.
  - A persisted page whose rects include `{x:1,y:1,w:−1,h:−1}` and `{x:"0",…}` loads with those panels re-placed by `placeRect`, other panels untouched, and one `workspace rects repaired` record holding only `{ count: 2 }`.
  - A page whose every panel is outside the viewport shows the "No panel is visible" overlay after 320 ms (fake timers). **Arrange panels** tiles with one undo entry, and the overlay then disappears.
  - Desktop ▾ → **Cascade panels** produces the `cascadeRects` positions in z order.
- [ ] **Ranking (`palette.test.ts`; `search.test.ts` unchanged and passing).** Pure-function vectors use a synthetic fixture defined in the test:
  ```
  CHART  [GP, G, GIP]  "Price chart"        [candles]
  CGRID                "Chart grid"
  DESC   [DES]         "Company description"
  DIV                  "Dividends"
  DOCS                 "Filings"
  DCF                  "Discounted cash flow"
  FIN                  "Financial analysis"
  GARCH                "GARCH volatility"
  HELP                 "Help"
  NEWS                 "News"
  W                    "Monitor"
  IPCA                 "Índice de preços ao consumidor"  [inflação]
  ```
  - `fold("Índice de Preços")` = `"indice de precos"`.
  - `"chart"` → `[CHART exact, CGRID word]`.
  - `"d"` → `DCF, DIV, DESC, DOCS` (shorter first, then code order).
  - Recency `DOCS = 1` puts `DOCS` first. Recency `DOCS = 2, DIV = −5` gives the same order as `DOCS = 1` (clamped).
  - `"gp"` → `CHART` (alias). `"g"` → `[GARCH prefix, CHART alias]`. `"dividends"` → `DIV` (word).
  - `"cahrt"` and `"chrt"` → `CHART` first (typo). `"garh"` → `GARCH` (typo).
  - `"indice"`, `"ÍNDICE"` and `"precos"` → `IPCA` (word, folded). `"inflacao"` and `"infla"` → `IPCA` (keyword). `"candles"` → `CHART` (keyword).
  - `"xyz"`, `"petr4"`, `""` and `"  "` → `[]`. `limit: 2` returns 2.
  - `subseqScore("xy","chart") === null`, and `subseqScore("cha","chart") > subseqScore("crt","chart")`.
  - `oneTypo` is true for `cahrt`, `chat`, `chartt`, `chrat` and `hcart` against `chart`, and false for `chart`/`chart` and `ch`/`chart`.
  - On the real catalog:
    - `"d"` → `DES, DOM, DVD`, and with recency `DVD = 1` → `DVD` first;
    - `"hlep"` → `HELP`; `"dess"` → `DES`; `"kalsh"` → `KALSHI`;
    - `"prediction"` → `KALSHI, POLY`; `"Prédiction"` gives the same.
  - Symbol order: `suggest("aapl")` has the `AAPL` symbol first. A recent `MSFT` line ranks the `MSFT` symbol above other `M…` prefixes for `"m"` among symbols.
  - Every assertion of `search.test.ts` passes, and the file is byte-identical to `main`.
- [ ] **"Did you mean" (`palette.test.ts`).**
  - `didYouMean` returns:
    - `"AAPL DESS"` → `"AAPL DES"`;
    - `"AAPL EQ DESS"` → `"AAPL EQ DES"`;
    - `"AAPL TAPS 5D"` → `"AAPL TAS 5D"`;
    - `"EURUSD TAPS"` → `"EURUSD TAS"`;
    - `"HLEP"` and `"hlep"` → `"HELP"`;
    - `"KALSI"` → `"KALSHI"`;
    - `"AAPL GIPP"` → `"AAPL GIP"`.
  - It returns `undefined` for:
    - `"DESS"` (the corrected `DES` needs a symbol);
    - `"AAPL WEII"` (ambiguous: `WEI`/`WEIF`);
    - `"AAPL FAA"` (codes shorter than 3 are never offered);
    - `"AAPL MOVV"` (the corrected `MOST` takes no symbol);
    - `"AAPL DES"` (valid);
    - `"?hlep"` (free-form).
  - In the palette, submitting `AAPL DESS` shows the parser error and the offer. `Alt+Enter` opens `DES` for `AAPL` with one undo entry. Typing, `Esc` and the 8 s timer each clear the offer. Telemetry holds only `{ kind: "did_you_mean", accepted }`, and no record contains `DESS` or `AAPL`.
- [ ] **Panel status (`ui-kit.test.ts`, `panel-chrome.test.ts`).**
  - `formatChange` returns:
    - `(0.31, 0.82)` → `{ "+0.31", "+0.82%", up }`;
    - `(−1.2, −1.05)` → `{ "−1.20", "−1.05%", down }` (U+2212);
    - `(0, 0)` and `(−0.001, −0.004)` → `{ "0.00", "0.00%", flat, tone neutral }`;
    - `(0.00004, 0.5, { digits: 4 })` → `{ "0.0000", "+0.50%", up }`;
    - `(null, null)` and `(NaN, NaN)` → `{ "—", "—", null }`;
    - `(undefined, 1.5)` → `{ "—", "+1.50%", up }`;
    - `(2, null)` → `{ "+2.00", "—", up }`;
    - `(1234.5, 3.2).abs` → `"+1,234.50"`;
    - `(−0.00123, −1.2, { digits: 4 })` → `{ "−0.0012", "−1.20%", down }`.
  - `changeOf` returns:
    - `(110, 100)` → `{10, 10}`;
    - `(90, 100)` → `{−10, −10}`;
    - `(5, 0)` → `{5, null}`;
    - `(5, null)`, `(null, 5)` and `(5, undefined)` → `{null, null}`.
  - `priceDigits`: `38.52` → 2, `0.1234` → 4, `−0.5` → 4, `1` → 2, `null` → 2.
  - `marketPhase` (with `S = { symbol: "X", assetClass: "EQ", exchange: "US" }`):
    - `open: true` → open, and `{ open: true, reason: "before" }` → open;
    - reason `before` → pre, `after` → after;
    - `holiday`, `weekend`, `break`, `null` and none → closed;
    - `undefined` / `null` hours → unknown;
    - no symbol → unknown;
    - `assetClass: "CC"` or `"PERP"` with undefined hours → live.
  - `sessionStateAt("US", t)`, where the time after each instant is New York local:
    - `2026-12-07T15:45:01Z` (10:45:01) → open, `msToChange` = 18,899,000;
    - `08:59:59Z` (03:59:59) → closed with reason null;
    - `09:00:00Z` (04:00) → `before`;
    - `14:29:59Z` (09:29:59) → `before`;
    - `14:30:00Z` (09:30) → open;
    - `20:59:59Z` (15:59:59) → open;
    - `21:00:00Z` (16:00) → `after`;
    - `2026-12-08T00:59:59Z` (19:59:59) → `after`;
    - `2026-12-08T01:00:00Z` (20:00) → closed with reason null;
    - `2026-12-12T15:45:00Z` → `weekend`;
    - `2026-07-06T13:30:00Z` → open (EDT) and `13:29:59Z` → `before`.
  - `sessionStateAt` at other exchanges:
    - `TY`: `2026-12-07T15:45:01Z` → closed (Tue 00:45 local); `2026-12-08T01:00:00Z` → open; `2026-12-08T02:45:00Z` → `break`.
    - `LN`: `2026-12-07T15:45:01Z` → open; `2026-12-07T16:30:00Z` → closed.
    - `HK`: `2026-12-07T15:45:01Z` → closed.
    - `B3`: `2026-12-07T15:45:01Z` → open; `2026-12-12T15:45:00Z` → `weekend`.
    - `sessionStateAt("FX", …)` → `undefined`.
  - Every `MARKET_SESSIONS` row has a non-empty `source` with no `://`.
  - At the frozen demo instant the New-tab line reads US open "closes in 5h 15m", B3 open and Tokyo closed.
- [ ] **Freshness popover (`panel-chrome.test.ts`).**
  - The badge is a `button` with `aria-haspopup="dialog"`. Click, `Enter` and `Space` open the popover, and `Esc` closes it and refocuses the badge.
  - Rows appear in the §4.7 order:
    - Source shows "—" and the head reads "Waiting for data" under `pendingFreshness()`;
    - Updated and Age show "—" for an epoch timestamp;
    - Age reads `45 s` / `4 min` / `3 h` / `2 d` for ages of 45 s, 4.5 min, 3.2 h and 50 h;
    - Market reads `Open · regular hours, holidays not checked` for `AAPL` at the demo instant, and `Trades 24/7` for `BTC`. It is absent for a global panel.
  - **Refresh now** is absent until `setRefreshHandler` is called. Once registered, activating it calls the handler exactly once while busy (a second activation during the pending promise is ignored). A rejection logs `panel refresh failed` with `{ code }` only.
  - The security selector's `aria-label` is `AAPL EQ · Open` at the demo instant, and its visible text is unchanged.
  - The `WS` system panel has no badge and no popover.
- [ ] **Smoke gate (`smoke-commands.test.ts`).** It passes in `npm run test` (CI) and prints `smoke: <n>/<n> commands opened`, with n = `COMMANDS.length` (82 on `main` today) on both paths. It records zero `error` logs and runs in < 20 s.
- [ ] **E2E smoke and harness guards** (local Edge run, literal output in the handoff):
  - `e2e/smoke-commands.e2e.ts` prints `smoke: <n>/<n> passed`.
  - `e2e/shot.e2e.ts`, run with the §6 example environment, passes one positive capture of `?demo=1&fn=AAPL%20DES`.
  - It also passes three negative self-tests that run its guard function (exported from the e2e helper) and expect rejection:
    - base URL `http://127.0.0.1:1420`;
    - a URL without `demo=1`;
    - an output path under `docs/design/`.
  - No file under `docs/design/**` changes.
- [ ] **License and trade dress.**
  - Every source comment that mentions PersonalBB has the exact form `PersonalBB P-<nn> (semantics)` (`git grep -n PersonalBB -- apps/desktop/src` shows no other form).
  - `PROVENANCE_OK` (§6) is printed: no file changed by this Spec mentions `fincept`, `pw/lean` or `globalseries`.
  - `TRADE_DRESS_OK` (§6) is printed: no file under `apps/desktop/src/{shell,ui,command-bar,styles}/**` contains `BZ Equity`, `BLOOMBERG` or `FIXTURE`.

**Budgets and gates**
- [ ] `shell-perf.test.ts` passes every gated row of §5 (drag p95 < 16.67 ms, tab switch p95 < 50 ms, persist p95 < 5 ms, focus and reflow < 8.33 ms, restore < 20 ms), and `perf.test.ts` keeps the palette p95 < 8 ms. A timing assertion of `shell-perf.test.ts` that fails is re-run once and must pass on the second run (§5, decided by the owner on 2026-12-09, issue #77). The manual Edge trace and heap readings are recorded in the handoff `perf_notes`.
- [ ] Test-adaptation rule (§2): every edited pre-existing test is listed in the handoff with an `old → new` mapping, and no command-bar, D5 or identity assertion lost coverage. `catalog-parity`, `dispatcher`, `parser`, `search`, `logger` and `registry` tests are byte-identical to `main` and pass.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in the handoff artifact (`.sentinel/handoff-template.json` schema).
- [ ] `git diff --name-only` contains zero files outside Section 2 for the milestone's own list: in particular none under `src/registry/**`, `src/ipc/**`, `src/widgets/**`, `src/telemetry/**`, `command-bar/{catalog,parser,dispatcher,symbols}.ts` (`search.ts` is in the M1 list since A1), `crates/**`, `tools/**`, `docs/design/**` or `Cargo.lock`. The M2 `tauri.conf.json` diff touches only the keys of §4.2.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

**Stage-gate process checks (Architect and reviewer, outside the offline acceptance run).** These block the merge but are not §7 test criteria:
- The captures are attached to the draft PR; the branch is pushed and CI is green.
- The reviewer opens each capture side by side with its prototype (`docs/design/ui-2.0/screens/00-components.html`, `01-launchpad.html`, `02-launchpad-ultrawide.html`, `03-new-tab.html`, or their PNGs in `png/`; the overlays against the palette and menu regions of `00-components.html`) and records "matches" or the exact deviations per screen in the PR review. Any deviation in chrome typography, color, spacing or density blocks the merge.
- The reviewer confirms that no code was copied from PersonalBB (identifiers and structure follow this Spec) and that no Portuguese copy reached UI strings.
- **Sanctioned deviations from the prototypes (A2.8).** The reviewer records these as known, not as merge-blocking deviations. Each item names the rule that mandates it and the owner that may change it:
  1. Status bar `DataHub <n> upd/s` instead of "ticks/s" (§4.13: batches per second; true tick counts are a SPEC-0006 telemetry follow-up).
  2. Connection label "Demo" instead of "Live", plus the "Demo data" `DemoBadge` (§4.14).
  3. "Detach to new window" rendered disabled (§4.6, Q4).
  4. A 5px dot before every freshness code, including `L` and `*`, with `*` in `--warn` (§4.7 `FRESHNESS_COLOR_TOKEN`). The prototype draws a dot for `A` only and shows end-of-day in `--text-faint` with a `--line` outline (`base.css:318-322`).
  5. Placeholder panel bodies (§3, §4.6 "Placeholder body", §4.14).
  6. `ALRT` opens a 316px popover with the Statement "`ALRT` is not available yet." and Close, not the prototype's Condition/Notify/Expires form (Q7/P1b only moved `ALRT` into a popover; no Spec owns alerts yet, and a form that does nothing would be fake UI). Owner: the future alerts Spec.
  7. No "Shared by Rates desk" note on recent screens (§4.9 is local, single-user persistence; `ScreenSnapshot` has no sharer). Owner: a future sharing Spec.
  8. No `F2` kbd chip on the `WEI` card (§4.8 binds `F2` to tab rename; `apps/desktop/AGENTS.md`).
  9. New-tab cards, the launcher ghost hint ("security description") and the `DES` header title use **catalog titles**, not the prototypes' short names (§4.11 "code chip · catalog title"). Catalog rows and titles are not SPEC-0020's: they belong to the command catalog (`crates/sentinel-core/src/commands.rs`, mirrored by the protected `command-bar/catalog.ts`), changed only through the catalog amendment SPEC-0011 A2.
  10. `RRG`, `CENB` and `RMS` cards render disabled ("Arrives with a later Spec") and titled with their code (§4.11), until their catalog rows land through SPEC-0011 A2. Titles then come from the owning Specs: SPEC-0022 (`RRG`, or `ROT` per its Q2), SPEC-0021 (`CENB`, "Central bank monitor") and SPEC-0023 (`RMS`). They may differ slightly from the prototype.
  11. Screen 02's `GRID` panel shows an empty "Security ▾" selector, because the demo substitutes `GG` (security scope) for `GRID` (`demo/demo-workspace.ts:39`; §4.6 renders the selector for security-scope commands). It disappears when `GRID` enters the catalog as a global code (SPEC-0021, through SPEC-0011 A2) and the substitution row is dropped (§4.14).
  12. Market-snapshot sparklines fade the area fill to transparent instead of the prototype's flat fill (§4.12 Sparkline: "the one allowed gradient"; `apps/desktop/AGENTS.md`). A stronger fill needs a DESIGN.md decision first.
  13. The "For you" strip is `HELP` · `WS` · `KEYS` instead of `ALRT` · `ECO` · `RMS` (§4.11 Footer).
  14. "Open in this tab" instead of "Open in tab 1" (A2.7). Owner: a future §4.11/workspace amendment, if tab-to-screen tracking is wanted.
  15. Gallery date inputs show ISO `YYYY-MM-DD`, not the prototype's `12/01/26` (§4.12 `TextInput` `date` kind).
  16. The gallery omits the "Chart primitives" and "Study panes" blocks (§3: the shell renders no market data, and §4.12 has no chart component). The chart look is verified against prototype 05 by SPEC-0008.
  17. Gallery tooltips are plain-text static samples, not rich cards (A2.5; Wave 4 flag).
  18. The gallery's "Empty panel" sample stays hand-built to the prototype (primary "Import CSV", glass "Add security", `Ctrl K` kbd chip). The kit `EmptyState` is unchanged; it cannot show a kbd chip, and aligning it would restyle the shell's mount-failure and offscreen states. The gallery does lay out `Slider` and `TreeNav` (issue #30 item v8, code PR).

---

## 8. Open Questions (human owner)

- **Q1 — Tauri window chrome timing.** SPEC-0006 owns all of `src-tauri/**` in Wave 3. *Recommendation:* keep the M1/M2 split (M2 after SPEC-0006 merges) instead of amending SPEC-0006 mid-flight; the cost is a short period with native decorations plus the custom titlebar. **Decided (owner, 2026-12-09):** as recommended; window chrome stays M2.
- **Q2 — `"shadow": true` on a frameless window.** *Recommendation:* keep it; it restores the Windows 11 resize hit-area and the 1px OS border, and it is an OS effect, not a CSS shadow. **Decided (owner, 2026-12-09):** as recommended; keep `"shadow": true`.
- **Q3 — `devCsp`.** Vite dev injects inline styles. *Recommendation:* set `app.security.devCsp` with `style-src 'self' 'unsafe-inline'` for dev only, never in `csp`. **Decided (owner, 2026-12-09):** `devCsp` is dev-only and never in `csp`. It is the A4 string with `style-src` extended by `'unsafe-inline'` (`style-src 'self' 'unsafe-inline'`), for Vite dev only; it carries the A4 additions. **A4.1 note (Tech Lead, 2026-12-09):** `devCsp` does **not** take the A4.1 hashes. A hash in `style-src` would make CSP3 ignore `'unsafe-inline'` and break Vite dev styles, so `devCsp` keeps `style-src 'self' 'unsafe-inline'`. **A6.5 note (Architect, 2026-12-09):** Tauri does not enforce `devCsp` on the Windows dev page. Measured by PR #73 and again for A6: the `http://localhost:1420/` document has no CSP header or meta, `eval` runs, and an injected `<style>` applies. `devCsp` stays as decided, as declared intent. A dev run proves nothing about CSP; only the release `csp` is proven, by the §7 built-binary check.
- **Q4 — Detached windows.** *Recommendation:* ship "Detach to new window" disabled in v1 and schedule multi-window in a later Spec. **Superseded by Amendment A8 (2026-12-09):** enabled in the desktop app; stays disabled outside Tauri and in `?demo=1`.
- **Q5 — Export destination.** *Recommendation:* browser-style Blob download in v1; a native save dialog (`tauri-plugin-dialog`, shared with SPEC-0023 Q7) later.
- **Q6 — Layout persistence store.** *Recommendation:* `localStorage` in v1; mirror into SQLite through SPEC-0006's `get/save_workspace_layout` in a follow-up once SPEC-0006 has merged.
- **Q7 — 13 panels in `02-launchpad-ultrawide.html`.** The prototype exceeds the 12-panel cap that the perf budgets assume. *Recommendation:* keep the cap at 12 and have the Architect redraw screen 02 with 12 panels (the `ALRT` form as a popover from the `G` panel) before this Spec branches (precondition P1b).
- **Q8 — Shared Perspective engine ownership.** *Recommendation:* SPEC-0020 M2 owns `src/ui/engines/perspective.ts` so every pack shares one worker; the alternative (one worker per pack) costs up to ~140 MB per pack. **Decided (owner, 2026-12-09):** as recommended; M2 owns `src/ui/engines/perspective.ts` and every pack shares one worker.
- **Q9 — Visible market phase in the panel header (A1).** DESIGN.md §2.4 fixes the header anatomy and has no phase slot. PersonalBB showed an "OPEN/CLOSED/24/7" word next to the ticker. *Recommendation:* keep the header pixel-exact. Expose the phase in the freshness popover and in the security selector's accessible label and tooltip only. If the owner wants it visible, it should be a DESIGN.md change first (for example a 5px phase dot inside the selector), then a SPEC-0020 follow-up.
- **Q10 — Schedule-based phase without holidays (A1).** The v1 table knows regular hours only, so on an exchange holiday it says "Open". *Recommendation:* ship it, labeled honestly ("regular hours, holidays not checked") in the popover. Move to `basis: "calendar"` once a DataHub market-status topic backed by the `sentinel-core` exchange calendars exists (`sentinel_core::calendar` arrives with SPEC-0028 M2; the topic itself belongs to a later DataHub Spec). The alternative, showing "—" for every non-24/7 market, hides useful information on the great majority of days.
- **Q11 — Playwright in CI (A1).** The jsdom smoke gate already runs in CI. The Edge smoke and the captures run locally. *Recommendation:* a SPEC-0001 amendment adds an optional `desktop-e2e` job (Chromium, `?demo=1` only) that runs `e2e/smoke-commands.e2e.ts` and uploads the PNGs of the shot harness as workflow artifacts. Pixel comparisons stay local on Edge, because fonts render differently on Linux.
- **Q12 — Which classes trade 24/7 (A1).** PersonalBB treated crypto and perps as 24/7. *Recommendation:* `TWENTY_FOUR_SEVEN_CLASSES = ["CC", "PERP"]` in v1. `PM` (prediction markets) stays out until SPEC-0021 confirms venue hours and maintenance windows. Spot FX (`CUR`, 24/5) shows "—" until a session row with a weekly window exists.
