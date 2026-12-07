# SPEC-0020: Terminal UI 2.0 — Design System, Custom Titlebar, Workspace Tabs, Launchpad, Panel Chrome & Shared UI Kit

- **Spec ID:** `SPEC-0020`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 — Milestone M1 (Parallel — SPEC-0006 ∥ SPEC-0007 ∥ SPEC-0020 M1, after the sequential SPEC-0011 kickoff)`; `Milestone M2 (narrow follow-up PR on this Spec, after SPEC-0006 merges and before Wave 4: Tauri window-chrome config + shared Perspective engine, §2, §4.15)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high)` *(or `Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high)`, independent clean context (never the implementing session)
- **Depends On:** `SPEC-0005` *(merged shell; its frozen contracts stay frozen)*, `SPEC-0011` *(merged first: catalog domain rename, the `widgets/*/index.ts` pack discovery in `bootstrap.ts`, the identity-resolution hook `Registry.resolveIdentity?` and the no-undo `LayoutManager` resolution method)*, **Architect precondition P1** *(the shell prototypes `docs/design/ui-2.0/screens/00-components.html`, `01-launchpad.html`, `02-launchpad-ultrawide.html` (3440×1440), `03-new-tab.html`, their captures `docs/design/ui-2.0/png/00..03-*.png`, `README.md`, `base.css` and the prototype fonts are committed on `main` before the branch is cut; all of them exist in the working tree at critic time, uncommitted)*, **Architect precondition P1b** *(`02-launchpad-ultrawide.html` draws 13 panels on one page, which breaks the 12-panel cap of `apps/desktop/AGENTS.md` §5; the Architect redraws it with 12 panels, the `ALRT` form becoming a popover, before the branch is cut; Q7)*. **M2 only:** `SPEC-0006` merged, and the pre-Wave-4 npm chore (`@finos/perspective*`, `apache-arrow`) on `main`
- **Target Subsystem(s):** `apps/desktop` (WebView shell, design tokens and fonts, shared UI kit, command palette view, Tauri window chrome)
- **Branch / Worktree Convention:** `feat/spec-0020-terminal-ui-2` in worktree `../sentinel-spec-0020`
- **Architectural References:** `docs/design/ui-2.0/DESIGN.md`, `docs/design/ui-2.0/tokens.css`, `apps/desktop/AGENTS.md` (§2 "UI 2.0" is authoritative), `docs/architecture/02-engineering-governance-and-ui.md` (UI governance; its "Obsidian & Brushed Silver" section is superseded)

> **Relationship to SPEC-0005.** This Spec **replaces the SPEC-0005 visual layer and shell UX**: SPEC-0005 §4.1 (Obsidian tokens), the grid-tiling and top-bar parts of §4.2, the badge colors of §4.3 and the matching §7 items (Obsidian hex values, `--font-mono`, pinned pills, preset buttons). It **keeps, unchanged**:
> - the frozen contracts in `apps/desktop/src/registry/contracts.ts` (SPEC-0005 §4.5 + A2, plus the SPEC-0011 identity shapes);
> - the command grammar, parser, fuzzy search and dispatcher (`command-bar/{catalog,parser,search,dispatcher,symbols}.ts`, which this Spec never edits);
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
- a deterministic demo workspace (`?demo=1`) for screenshots.

Measurable end state:
- every §7 item passes offline;
- 12 panels drag at p95 < 16.67 ms;
- tab switch < 50 ms;
- layout persist < 5 ms;
- first paint < 300 ms;
- the four captures (1920×1080; screen 02 at 3440×1440) match prototypes 00–03 in the chrome regions and are approved by the reviewer by eye;
- after M2, the Tauri window is frameless with working controls, and one shared Perspective worker serves every widget pack.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths below, inside an isolated Git Worktree. **M1** runs in Wave 3 and is disjoint from SPEC-0006 (all of `apps/desktop/src-tauri/**`, `apps/desktop/src/ipc/**`, `Cargo.lock`) and SPEC-0007 (`crates/sentinel-providers/src/stream/**` + recorder): M1 touches **nothing** under `src-tauri/**`. The two `src-tauri` files of **M2** are edited only in a separate, narrow follow-up PR opened after SPEC-0006 has merged, so no SPEC-0006 amendment is needed (Q1).

### Authorized Paths — Milestone M1 (Closed List)
- `apps/desktop/src/styles/**` *(`tokens.css` copy, `fonts.ts`, `base.css`, `shell.css`)*
- `apps/desktop/src/shell/**` *(rewritten; the file list is in §4.4)*
- `apps/desktop/src/ui/**` *(new: shared UI kit, §4.12; read-only for every other Spec)*
- `apps/desktop/src/command-bar/CommandBar.ts` *(view only, §4.10; the logic modules beside it stay untouched)*
- `apps/desktop/src/main.ts`
- `apps/desktop/index.html`
- `apps/desktop/package.json`: ONLY
  - `dependencies`: `@fontsource-variable/inter`, `@fontsource-variable/inter-tight`, `@fontsource-variable/unbounded` (all `^5.3.1`, OFL-1.1);
  - `devDependencies`: `@playwright/test` (`^1.65`, Apache-2.0);
  - `scripts`: `preview` (`vite preview --port 4173 --strictPort`) and `e2e:shots` (`playwright test`).
- `apps/desktop/package-lock.json`
- `apps/desktop/playwright.config.ts` *(new)* and `apps/desktop/e2e/**` *(new; test files are named `*.e2e.ts`, so vitest's default `*.test|spec` glob never collects them)*
- Shell-related tests in `apps/desktop/src/__tests__/`:
  - **existing:** `tiling.test.ts`, `freshness.test.ts`, `correction-round-2.test.ts`, `correction-round-3.test.ts`, `registry-widget.test.ts`, `command-bar-ui.test.ts`, `perf.test.ts`, `static-invariants.test.ts`, `ui-helpers.ts`;
  - **new:** `tokens-fonts.test.ts`, `window-chrome.test.ts`, `tabs.test.ts`, `launchpad-model.test.ts`, `launchpad-pointer.test.ts`, `panel-chrome.test.ts`, `persistence.test.ts`, `new-tab.test.ts`, `statusbar.test.ts`, `palette.test.ts`, `ui-kit.test.ts`, `demo-workspace.test.ts`, `shell-perf.test.ts`.
- `docs/screenshots/ui-2.0/spec-0020/**` *(PNG captures only; `docs/screenshots/index.json` is not edited)*

### Authorized Paths — Milestone M2 (Closed List; separate PR after SPEC-0006 is on `main`)
- `apps/desktop/src-tauri/tauri.conf.json`: ONLY
  - the keys of `app.windows[0]` listed in §4.2;
  - the `font-src` / `style-src` directives of `app.security.csp`;
  - `app.security.devCsp` (only if Q3 is approved).
- `apps/desktop/src-tauri/capabilities/window-chrome.json` *(new)*
- `apps/desktop/src/ui/engines/**` *(new: the shared Perspective engine, §4.15)*
- `apps/desktop/src/__tests__/window-chrome-config.test.ts`, `apps/desktop/src/__tests__/perspective-engine.test.ts` *(new)*

**Test-adaptation rule (binding).** Two kinds of existing test assertions are behavioral contracts that must survive: the command-bar items in `correction-round-2/3.test.ts` and `command-bar-ui.test.ts`, and the D5 / identity items in `freshness.test.ts`, `correction-round-2/3.test.ts` and `registry-widget.test.ts`.
- They may be edited **only** for renamed selectors, renamed shell APIs, or the grid→launchpad geometry change.
- An assertion may be removed or weakened only when the PR's handoff carries an `old test name → new test name` mapping that shows equivalent coverage.
- The SPEC-0011 bootstrap-glob assertions in `static-invariants.test.ts` stay byte-identical.

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `apps/desktop/src/registry/**` *(SPEC-0005/0011 lineage: contracts, bootstrap, mock DataHub)*
- `apps/desktop/src/ipc/**`, everything under `apps/desktop/src-tauri/**` *(SPEC-0006; M2 edits only the two files listed above, after SPEC-0006 merges)*
- `apps/desktop/src/widgets/**` *(widget packs, Wave 4+)*
- `apps/desktop/src/command-bar/{catalog,parser,dispatcher,search,symbols}.ts` *(SPEC-0011 lineage)*
- `apps/desktop/src/telemetry/**` *(the existing `getLogger` / `recentLogs` API is sufficient)*
- `apps/desktop/src/__tests__/{catalog-parity,dispatcher,parser,search,logger,registry}.test.ts`
- `apps/desktop/tsconfig.json`, `apps/desktop/src-tauri/gen/**` *(git-ignored and regenerated)*
- `docs/design/**` *(binding reference; `docs/design/ui-2.0/png/**` is never overwritten: running Playwright with `--update-snapshots` is forbidden)*
- `crates/**`, `tools/**`, `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`, `specs/**`, `.sentinel/**`

> **Worktree, Branch & PR Hygiene (human owner, 2026-12-07):**
> - Create worktree `../sentinel-spec-0020` on `feat/spec-0020-terminal-ui-2` from an up-to-date `main` that already contains SPEC-0011 and precondition P1.
> - Push the branch and open a **draft PR** at the start, before the first substantive commit.
> - Commit **and push** after every coherent increment, in this order: tokens+fonts → window chrome (WebView side) → layout model → launchpad view → panel chrome → tabs+persistence → palette/new-tab/status bar → UI kit → demo + e2e. CI runs on the PR.
> - **M2** is a second branch `feat/spec-0020-m2-window-chrome-engines` (worktree `../sentinel-spec-0020-m2`), cut from `main` after SPEC-0006 merges and after the pre-Wave-4 npm chore; it carries only the M2 paths, has its own draft PR, and must merge before any Wave 4 widget pack branches.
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
- **Freshness semantics:** thresholds and policies stay as they are (SPEC-0011/0006). Only their visuals change.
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
2. Every `font-family:` value is a `var(--font-display|--font-ui|--font-chip)`. No `monospace`, `JetBrains` or `--font-mono` anywhere.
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

`app.security.csp` gains `font-src 'self'`. `style-src 'self'` is unchanged, and **no `'unsafe-inline'`** is added to `csp`. Nothing else in the file changes. In particular, `app.security.capabilities` is **not** set, so Tauri keeps auto-discovering every file in `capabilities/`. SPEC-0006 must not set it either without listing `window-chrome`.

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
| `interaction.ts` | Pointer gestures, snapping, dock zones (§4.5) |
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
2. On a parse error, return the error.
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
  commitRect(id: string, rect: Rect): boolean;                       // end of a pointer gesture; snaps (if on), clamps >= MIN_PANEL
  dockPanel(id: string, zone: DockZone): boolean;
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
  setLocked(locked: boolean): void; setSnap(snap: boolean): void; setCanvas(size: CanvasSize): void;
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

**Geometry.** Rects are integer CSS px at zoom 1. Rects loaded from persistence or the demo are rendered exactly as stored, so the demo can reproduce the prototype's px geometry. With snap on, gesture and keyboard commits round x, y, w and h to multiples of `GRID_PX` measured from the `GUTTER_PX` origin. Tile presets and dock zones leave `GUTTER_PX` gaps.

**Placement.** `openPanel` without `at` places a default panel of `⌈width/3⌉ × ⌈height/2⌉` px (≥ `MIN_PANEL`, snapped):
- first-fit scan, row-major, in 32px steps, over the free canvas;
- when nothing fits, cascade +24px from the focused panel (overlap allowed).
The result is deterministic for a given canvas and panel list.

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
- **Snap and dock.** With snap on, edges snap to the 8px grid and magnetically dock to canvas edges and to neighbor edges (keeping `GUTTER_PX`) within 8px. While a move pointer is within 24px of a canvas edge or corner, a 1px `--accent-line` outline previews the dock zone; dropping calls `dockPanel`.
- **Lock.** Locked pages ignore gesture starts, and their close buttons are hidden.
- **Maximize.** A maximized panel fills the canvas host; the other panels get `setVisible(false)`. Double-clicking the header, the ▢ button, `Ctrl+Shift+M` and `Esc` restore it.

**Canvas (`LaunchpadView.ts`).**
- Canvas size = host size (window − titlebar 32 − toolbar 28 − status bar 20; 1920×1000 at 1920×1080). Panels outside the host extend a scrollable canvas.
- Zoom steps are `["fit", 0.85, 1, 1.15, 1.3, 1.5]`, driven by the toolbar's right segment and `Ctrl+Alt+↑/↓`. Zoom is CSS `transform: scale()` on the canvas content, and pointer math divides by the zoom.
- Reconciliation is keyed by panel id and writes only changed fields (as SPEC-0005 did).

**Launchpad toolbar (28px)**, exactly as in `screens/01-launchpad.html`, with hairline separators between groups:
- left: **Save screen** · **Screens ▾** | **+ Add component** | **↶** **↷** | **Page n of k ▾** (switch, add up to 8, rename, delete with confirm) | **Lock layout** (toggle) · **Snap 8px** (toggle, on by default);
- right: **Desktop 16:9 ▾** (tile/dock preset menu: 16:9 notebook, 32:9 ultrawide; the label shows the page preset) · **100% ▾** (zoom menu) | panel count **`n panels`** (tooltip "max 12 per page").
- Undo and redo are disabled when their depth is 0.

**Built-in launchpad control panel (`WS`).** Executing the catalog command `WS` (Workspaces) opens a shell-owned system panel instead of a placeholder. It matches the floating "Launchpad" panel of the prototype and the owner reference:
- the header shows a muted live clock and `Launchpad: <tab title>`, then Options, maximize and close; there is no code chip, security selector, link square or freshness badge, because it is not a data surface (D5 applies to data widgets);
- the body is one compact 30px row: Save screen, Screens ▾, an "Add component" field, undo/redo, a page segmented control (1, 2, …), "Desktop" and `+` (new page).
It counts toward the 12-panel cap. `PanelView` renders it before any registry lookup, and every other code goes through `registry.findWidget` unchanged.

**Add component picker.**
- A popover over the catalog: fuzzy filter via `fuzzyScore` from `search.ts`; domain tabs All + the 7 domains; rows show code chip · title · aliases · scope · a `Widget` or `Placeholder` chip from `registry.findWidget`.
- Picking a command opens it on the current page with a `PanelSpec` built from the catalog entry (`pendingFreshness()`).
- A `security`-scope command adopts the focused panel's symbol when the asset class applies. Otherwise it opens with an empty selector, focused.

### 4.6 Panel chrome (`PanelView.ts`) and the Panel Host API (`src/ui/panel-host.ts`)

**Header anatomy (26px, exactly DESIGN.md §2.4 / owner ref #09):**
`[⠿ drag] [CODE chip] [Title + optional suffix] ··· [security selector ▾] [link square] ····· [freshness] [≡ Options] [▢ maximize] [× close]`
- **Surface.** The header is `--surface-2` with a 1px bottom hairline `--line`. The body is `--surface`. The default border is `--line`.
- **Focus.** A focused panel gets a `--line-strong` border and a 1px `--accent` top rule.
- **Title.** Inter 500 `--fs-title`.
- **Code chip.** Unbounded `--fs-micro` on `--glass`.
- **Security selector.** Rendered only for `security` / `either` scope commands.
  - At rest it is a hairline box showing `SYMBOL` (Inter 500) plus the asset class in `--text-muted` and a chevron.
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
- Caps are re-enforced on load (16 tabs, 8 pages, 12 panels per page, 64 screens). Rects are clamped to integers ≥ `MIN_PANEL`.

**D5 / S4 on restore.**
- Every restored panel starts `pendingFreshness()`.
- Under a live DataHub (`registry.usingMockDataHub === false`):
  - a panel with `figiOrigin === "mock"` drops its `figi`;
  - a symbol-bearing panel without a verified FIGI is re-resolved through `registry.resolveIdentity` (no undo entry).

  A synthetic FIGI can therefore never become a live `market:quote:<FIGI>` subscription.
- Mock FIGIs are kept on the mock path.

**Privacy.** Persisted state holds only layout and identity data, never credentials. The payload is never logged.

### 4.10 Command palette restyle (`CommandBar.ts`)

The **logic is unchanged**: `refresh`, `move`, `completionFor`, `autocomplete`, `submit`, the `handleKey` key map, and the telemetry rule "never log raw command text". The view and options change:
```ts
export interface CommandBarOptions {
  execute(input: string, opts?: { target: "current" | "new-tab" }): string | undefined;  // widened; old callers still compile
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

### 4.11 New-tab page (`NewTabPage.ts`)

It renders whenever the active page has 0 panels, in place of the empty canvas, region by region as `screens/03-new-tab.html` (the prototype wins where this list is silent):
- **Left rail:** Start (active), Functions, Screens, Securities, Research, Help, Favorites, Messages (count), Settings. Rails other than Start, Functions, Screens and Help render disabled with the tooltip "Arrives with a later Spec".
- **Market-hours line:** the date plus local times for New York, São Paulo, London and Tokyo and an open/closed word per market, computed from the wall clock and a static session table in `NewTabPage.ts` (no data feed).
- **Statement:** "**Every market, one quiet screen.** Type a function, a security or a question; Sentinel opens it in this tab."
- **Launcher field.** The large (36px) hairline field with inline completion and the "Try" example chips of the prototype. It is focused on `Ctrl+T`, and it opens the palette anchored to itself.
- **Suggested functions.** Twelve cards (code chip · catalog title · one-line description), in the prototype's order: `WEI`, `G`, `N`, `PORT`, `ECO`, `HMAP`, `RRG`, `CENB`, `OVD`, `SPLC`, `RMS`, `MOST`, plus "Browse all <n>" (n = live catalog count). A card whose code is absent from the catalog renders disabled with the tooltip "Arrives with a later Spec"; the `New` tag is shown for codes added by the UI 2.0 catalog amendment. `RRG` resolves through its catalog alias if the owner picks `ROT` (SPEC-0022 Q2).
- **Recent screens.** The saved screens, newest first (name, panel count, saved time), opening into this tab. The last 8 executed command lines are kept in `PersistedWorkspaceV1.recent` for the launcher's completion and are never logged.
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
- **Exact export names** (widget Specs cite these and nothing else): `Button`, `TextInput`, `Chip`, `Tabs`, `Segmented`, `Select`, `Checkbox`, `Radio`, `Switch`, `Slider`, `TreeNav`, `openMenu` (module `Menu`), `attachTooltip` (module `Tooltip`), `openPopover`, `KeyValue`, `StatFigure`, `Statement`, `EmptyState`, `DataTable`, `InlineBar`, `Sparkline`, `paintSparkline`, `HeatCell`, `heatStep`, `PanelToolbar`, `DemoBadge`, `icon`, `readToken`, `clearTokenCache`, the `format.ts` helpers, and the Panel Host API. "`Menu`" and "`Tooltip`" in widget Specs mean `openMenu` and `attachTooltip`.

| Module | API (abridged; exact types are defined in the file and tested in `ui-kit.test.ts`) |
|---|---|
| `types.ts` | `interface UiComponent<P> { readonly el: HTMLElement; update(next: Partial<P>): void; destroy(): void }`, `type Tone = "neutral" \| "accent" \| "up" \| "down" \| "warn"` |
| `tokens.ts` | `readToken(name: \`--${string}\`): string` (cached `getComputedStyle(document.documentElement)` read for canvas code), `clearTokenCache(): void` |
| `format.ts` | `fmtNumber(v, { dp?, compact? })`, `fmtPct(v, dp?)`, `fmtSigned(v, dp?)`, `fmtCompact(v)` (1.2K / 3.4M / 5.6B / 7.8T), `fmtDate(iso, "date" \| "time" \| "datetime")`, `toneOf(v): Tone`. Uses U+2212 minus and returns "—" for null/NaN |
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
| `gallery.ts` | `renderKitGallery(root: HTMLElement): () => void`: demo-only page that lays out every component above in the arrangement of `screens/00-components.html` (`?demo=1&screen=00`, §4.14); never imported by widgets |

### 4.13 Status bar (`StatusBar.ts`) and throughput (`throughput.ts`)

The status bar is 20px, 11px, `--text-faint` with bold values in `--text`, in the order of `screens/01-launchpad.html`:
- `<n> panels`
- `Layout <preset label>` (e.g. "16:9 notebook")
- a dot (accent with glow when live) followed by `DataHub <n> upd/s`
- `Mem <n> MB`, from `performance.memory.usedJSHeapSize` when available, else "—"; read through a local typed guard
- a spacer, then the last warn/error telemetry message, or "No errors" (click opens the notifications popover)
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

### 4.15 Shared Perspective engine (M2, `src/ui/engines/perspective.ts`)

Every widget pack (SPEC-0008 `QM`, SPEC-0021 grids, SPEC-0023 `IDEA`, SPEC-0024 `PORT`) uses **one** Perspective worker per app, so RAM stays inside the 1,500 MB ceiling. Packs never start their own worker when this module exists.
```ts
export interface PerspectiveLease { readonly client: import("@finos/perspective").Client; release(): void } // idempotent release
/** Lazily starts the single Perspective worker on the first acquire; ref-counted; terminates it 30 s after the last release.
 *  Never rejects silently: a start failure rejects every pending acquire with an Error whose message has no user data. */
export function acquirePerspective(): Promise<PerspectiveLease>;
/** perspective-viewer CSS custom properties mapped to UI 2.0 tokens (header --surface-2, 11px uppercase at 40 %, 20px rows,
 *  --line-soft row rules, no zebra, hover --surface-2, selection --accent-dim + 1px accent rule, --up/--down text). */
export const PERSPECTIVE_THEME: Readonly<Record<`--${string}`, `var(--${string})`>>;
export function perspectiveWorkerCount(): number;   // test/telemetry hook (0 or 1)
```
- The theme map lives in `src/ui/engines/perspective.css`, token variables only (static rules 1–8 apply).
- The module is imported only by widget packs; the shell itself never acquires it.

---

## 5. Performance & RAM Budget

The budgets below are measured in jsdom by `shell-perf.test.ts` unless stated otherwise. Measured values are embedded in the test names, so the vitest reporter prints them. The fixtures are placeholder widgets on the mock DataHub.

| Budget | Fixture | Ceiling |
|---|---|---|
| Panel drag frame | 12 panels; 1,000 synthetic `pointermove` → rAF flush cycles (fake rAF) on one panel, including snap/dock math and style writes | **p95 < 16.67 ms** (design target < 4 ms) |
| Focus / z-order switch | 12 panels, 2,000 `cycleFocus` | p95 < 8.33 ms (SPEC-0005 budget kept) |
| Keyboard move/resize reflow | 12 panels, 1,000 ops | p95 < 8.33 ms |
| Tab switch | 2 tabs × 12 panels, 200 alternations, hydrated; plus 20 switches into a dehydrated tab | **p95 < 50 ms** (both) |
| Layout persist | 16 tabs × 2 pages × 12 panels + 64 screens: `toPersisted` + `validateWorkspace` + `JSON.stringify` + `setItem` | **p95 < 5 ms** |
| Workspace restore | Same fixture: `getItem` + parse + validate + model build (no mount) | p95 < 20 ms |
| Palette search | Unchanged SPEC-0005 fixture | p95 < 8 ms |
| First paint (Edge) | `vite preview` production build at 1920×1080: navigation start → `performance.mark("sentinel:first-paint")`, set in the first rAF after the titlebar, toolbar and status bar are in the DOM with fonts registered or `FONT_BLOCK_MS` elapsed; median of 5 cold loads, measured by `e2e/shell.e2e.ts` | **< 300 ms** |
| Manual WebView trace | Edge DevTools Performance recording of a 5 s drag of one panel among 12 in `?demo=1` (and `tauri dev` when available) | Recorded, non-gating: p95 frame time and long tasks in the handoff `perf_notes` |
| Shell heap | `?demo=1&screen=01` after 60 s, `performance.memory.usedJSHeapSize` in Edge | < 40 MB, recorded, non-gating |
| Bundle | `vite build` output | Shell + ui + command-bar JS < 120 KB gzip; fonts ≤ 450 KB total (6 woff2, measured ≈ 437 KB); no other new asset |

None of these may regress by more than +10% in later Specs.

---

## 6. Deterministic Verification Commands

Run from the worktree root and record literal outputs in the handoff:

```bash
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src'); skip=lambda p: '__tests__' in p.parts or p.parts[3] in ('ipc','widgets'); bad=[str(p) for p in root.rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and not skip(p) and p.name!='tokens.css' and re.search(r'#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(', p.read_text(encoding='utf-8'))]; assert not bad, f'COLOR_LITERAL:{bad}'; print('TOKENS_ONLY_OK')"
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop'); files=[p for p in list((root/'src').rglob('*'))+[root/'index.html'] if p.is_file() and p.suffix in {'.ts','.css','.html'} and '__tests__' not in p.parts and p.name!='tokens.css']; bad=[str(p) for p in files if re.search(r'monospace|JetBrains|--font-mono|\bmono\b', p.read_text(encoding='utf-8'))]; assert not bad, f'MONOSPACE:{bad}'; t=re.sub(r'/\*.*?\*/', '', (root/'src/styles/tokens.css').read_text(encoding='utf-8'), flags=re.S); assert not re.search(r'monospace|JetBrains|--font-mono|@font-face', t), 'TOKENS_MONO_OR_FONTFACE'; print('NO_MONOSPACE_OK')"
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src'); bad=[str(p) for d in ('shell','ui','styles') for p in (root/d).rglob('*.ts') if re.search(r'\.innerHTML\s*=|insertAdjacentHTML|outerHTML\s*=|setAttribute\(\s*[\"\x27]style|\.style\.cssText|\bconsole\.(log|debug|info)\s*\(|\bfetch\s*\(|\bWebSocket\b', p.read_text(encoding='utf-8'))]; assert not bad, f'DOM_HYGIENE:{bad}'; print('DOM_HYGIENE_OK')"
# --- M2 only (window-chrome config + shared engine) ---
python3 -c "import json; c=json.load(open('apps/desktop/src-tauri/tauri.conf.json')); w=c['app']['windows'][0]; assert w['decorations'] is False and w['label']=='main', w; csp=c['app']['security']['csp']; assert \"font-src 'self'\" in csp and 'unsafe-inline' not in csp, csp; assert 'capabilities' not in c['app']['security']; cap=json.load(open('apps/desktop/src-tauri/capabilities/window-chrome.json')); assert sorted(cap['permissions'])==sorted(['core:window:allow-start-dragging','core:window:allow-minimize','core:window:allow-toggle-maximize','core:window:allow-close','core:window:allow-is-maximized']), cap; print('WINDOW_CHROME_CONFIG_OK')"
cargo check -p sentinel-desktop --all-targets
# --- M1 and M2 ---
npm --prefix apps/desktop run e2e:shots   # local only (Windows + installed Edge, channel "msedge"); not run in CI
git diff --name-only origin/main...HEAD
```

`e2e:shots` runs the following with `channel: "msedge"`, `deviceScaleFactor: 1` and a viewport of 1920×1080 (screen 02: 3440×1440):
1. It builds and serves `vite preview`.
2. For each screen 00–03, it captures the app (`?demo=1&screen=NN`) to `docs/screenshots/ui-2.0/spec-0020/NN-<name>-<W>x<H>.png`, plus `01-overlay-palette` and `01-overlay-picker`.
3. It captures the prototype `docs/design/ui-2.0/screens/NN-*.html` live in the same browser session. Using identical clips, it masks panel bodies in both captures (`.panel__body` in the app, the matching prototype selector recorded in `e2e/shots.map.ts`).
4. It compares the **chrome regions** with Playwright's built-in comparator (`toMatchSnapshot`, `maxDiffPixelRatio: 0.02` per region; the live prototype capture is the baseline, written to `test-results/`). The regions are the titlebar (0,0,W,32), the launchpad toolbar (0,32,W,28), the status bar (0,H−20,W,20) and every panel header strip, with W×H the screen's viewport.
5. It prints the first-paint medians.

No new image-diff dependency is added. `docs/design/ui-2.0/png/**` is never written.

---

## 7. Binary Acceptance Criteria

**Design system and fonts**
- [ ] `tokens-fonts.test.ts` proves the `:root`…EOF parity of `src/styles/tokens.css` with `docs/design/ui-2.0/tokens.css` (comments and whitespace normalized; `@font-face` lines removed from the app copy only).
- [ ] `registerFonts()` adds exactly 6 `FontFace`s named `Inter`, `Inter Tight` and `Unbounded`, built from the six package files of §4.1. Each `?url` import resolves under `vite build`. Each of the three packages' `package.json` declares `"license": "OFL-1.1"` (asserted by the test). It resolves within `FONT_BLOCK_MS` with a stubbed `FontFace` and never rejects.
- [ ] The §6 checks `TOKENS_ONLY_OK`, `NO_MONOSPACE_OK` and `DOM_HYGIENE_OK` print, and the 12 static style rules of §4.1 pass in `static-invariants.test.ts`. The SPEC-0011 bootstrap-glob assertions in that file are byte-identical to `main`.
- [ ] `vite build` output has no external URL in any emitted CSS or JS, and the built `dist/index.html` has no inline `<style>`, `style=` attribute or inline `<script>`.

**Window chrome**
- [ ] **(M2)** `WINDOW_CHROME_CONFIG_OK` prints, and `cargo check -p sentinel-desktop --all-targets` exits 0, which proves that `tauri-build` accepts the capability. The M2 PR diff lists only the M2 paths of §2.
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
- [ ] **(M2)** `perspective-engine.test.ts` (worker stubbed): two concurrent `acquirePerspective()` calls start exactly one worker; releasing both terminates it after 30 s (fake timers); a start failure rejects every pending acquire; `PERSPECTIVE_THEME` values are all `var(--…)` tokens.
- [ ] `demo-workspace.test.ts`:
  - `?demo=1` builds the 3-tab (Credit PM, Macro, Brazil) 01-launchpad page with the encoded rects;
  - `screen=00/02/03` and `overlay=palette|picker` produce their states; `screen=02` holds at most 12 panels;
  - `fn=AAPL%20DES` produces one maximized panel;
  - demo mode never touches `localStorage`;
  - the clock reads the frozen instant.
- [ ] `npm run e2e:shots` exits 0 on the implementer's Windows machine. It produces the 4 screen captures and the 2 overlay captures in `docs/screenshots/ui-2.0/spec-0020/`, reports every chrome region within `maxDiffPixelRatio 0.02` of the live prototype capture, and reports a first-paint median < 300 ms. The literal output is in the handoff and the captures are attached to the PR.
- [ ] **The reviewer opens each capture side by side with its prototype** (`docs/design/ui-2.0/screens/00-components.html`, `01-launchpad.html`, `02-launchpad-ultrawide.html`, `03-new-tab.html`, or their PNGs in `png/`; the overlays against the palette and menu regions of `00-components.html`) and records "matches" or the exact deviations per screen in the PR review. Any deviation in chrome typography, color, spacing or density blocks the merge.

**Budgets and gates**
- [ ] `shell-perf.test.ts` passes every gated row of §5 (drag p95 < 16.67 ms, tab switch p95 < 50 ms, persist p95 < 5 ms, focus and reflow < 8.33 ms, restore < 20 ms), and `perf.test.ts` keeps the palette p95 < 8 ms. The manual Edge trace and heap readings are recorded in the handoff `perf_notes`.
- [ ] Test-adaptation rule (§2): every edited pre-existing test is listed in the handoff with an `old → new` mapping, and no command-bar, D5 or identity assertion lost coverage. `catalog-parity`, `dispatcher`, `parser`, `search`, `logger` and `registry` tests are byte-identical to `main` and pass.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in the handoff artifact (`.sentinel/handoff-template.json` schema).
- [ ] `git diff --name-only` contains zero files outside Section 2 for the milestone's own list: in particular none under `src/registry/**`, `src/ipc/**`, `src/widgets/**`, `src/telemetry/**`, `command-bar/{catalog,parser,dispatcher,search,symbols}.ts`, `crates/**`, `tools/**`, `docs/design/**` or `Cargo.lock`. The M2 `tauri.conf.json` diff touches only the keys of §4.2.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Open Questions (human owner)

- **Q1 — Tauri window chrome timing.** SPEC-0006 owns all of `src-tauri/**` in Wave 3. *Recommendation:* keep the M1/M2 split (M2 after SPEC-0006 merges) instead of amending SPEC-0006 mid-flight; the cost is a short period with native decorations plus the custom titlebar.
- **Q2 — `"shadow": true` on a frameless window.** *Recommendation:* keep it; it restores the Windows 11 resize hit-area and the 1px OS border, and it is an OS effect, not a CSS shadow.
- **Q3 — `devCsp`.** Vite dev injects inline styles. *Recommendation:* set `app.security.devCsp` with `style-src 'self' 'unsafe-inline'` for dev only, never in `csp`.
- **Q4 — Detached windows.** *Recommendation:* ship "Detach to new window" disabled in v1 and schedule multi-window in a later Spec.
- **Q5 — Export destination.** *Recommendation:* browser-style Blob download in v1; a native save dialog (`tauri-plugin-dialog`, shared with SPEC-0023 Q7) later.
- **Q6 — Layout persistence store.** *Recommendation:* `localStorage` in v1; mirror into SQLite through SPEC-0006's `get/save_workspace_layout` in a follow-up once SPEC-0006 has merged.
- **Q7 — 13 panels in `02-launchpad-ultrawide.html`.** The prototype exceeds the 12-panel cap that the perf budgets assume. *Recommendation:* keep the cap at 12 and have the Architect redraw screen 02 with 12 panels (the `ALRT` form as a popover from the `G` panel) before this Spec branches (precondition P1b).
- **Q8 — Shared Perspective engine ownership.** *Recommendation:* SPEC-0020 M2 owns `src/ui/engines/perspective.ts` so every pack shares one worker; the alternative (one worker per pack) costs up to ~140 MB per pack.
