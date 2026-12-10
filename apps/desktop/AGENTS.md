# `apps/desktop` — Subsystem Rules

Inherits `/AGENTS.md`. This application owns the **Tauri 2** desktop shell, WebView UI, **UI 2.0** design system (custom titlebar, workspace tabs, Launchpad, shared UI kit), keyboard command bar, and high-density financial visualizations.

## 1. Layer Isolation & IPC (Rules S1, S2, S3, S4)

- **Zero direct networking or vendor imports:** Frontend code NEVER makes direct HTTP/WebSocket calls to external market providers and NEVER imports `sentinel-providers`.
- **Single DataHub subscription:** Panels subscribe exclusively to canonical DataHub topics (`market:quote:<FIGI>`, `macro:pit:<SERIES>`) and NEVER maintain parallel local caches.
- **Typed IPC:** Control commands MUST use **`tauri-specta`** generated TypeScript bindings.
- **Binary analytical streams:** Datasets exceeding **1,000 rows** MUST arrive via **Apache Arrow IPC**, never JSON.
- **Zero `console.log`:** Use structured telemetry; never log credentials (Rule S5).

## 2. Design System: "UI v2" (modern dark terminal, all-mono, colour-coded tags)

Source of truth: `docs/design/ui-2.0/DESIGN.md` and `docs/design/ui-2.0/tokens.css`. The app copy `apps/desktop/src/styles/tokens.css` is parity-tested against it (SPEC-0020). UI v2 was approved by the owner on 2026-12-10 (proposal: `docs/design/ui-2.0/tokens.css` v2 palette) and supersedes the UI 2.0 blue look, which survives as the built-in `classic` theme. Every colour and font below is a **default**: the user can switch theme, edit colours in a custom theme and pick a font per role (SET → Appearance, `src/appearance/`), so components must read tokens and font-role stacks, never hard-code them. No raw color literals (`#hex`, `rgb()`, `hsl()`) outside `tokens.css`: components consume CSS custom properties only, and canvas code reads them via the UI kit's `readToken`.

- **Ground & surfaces:** `--bg` `#000000` (canvas, chart background), `--surface` `#0a0a0b` (panel body, menus, palette), `--surface-2` `#111113` (panel header, toolbar, table header, row hover), `--surface-3` `#18181b` (pressed/selected, focused input). Quiet fills: `--glass`, `--glass-hover`, `--glass-strong`.
- **Hairlines (always 1px):** `--line` (12% white: default divider, panel border), `--line-soft` (7%: table rows, chart grid), `--line-strong` (22%: focused panel border, hover).
- **Text ladder:** `--text-strong` `#ffffff` (headline figures, active tab), `--text` `#ededee` (values), `--text-muted` (62%: labels, dimmed continuation), `--text-faint` (40%: metadata, axis labels), `--text-ghost` (24%: placeholders, disabled).
- **Accents:** `--accent` (amber `#f2a541` in v2) marks function codes, live state and AI provenance (`--ai` = `--accent`); `--select` (blue `#2f6fe0`) is the selection fill; the active tab is a white underline. `--glow` stays the only shadow.
- **Market semantics (muted, data only, never chrome):** `--up` `#4cc38a`, `--down` `#e5484d` and their `-fill` / `-fill-strong` variants; `--warn` `#d6a64a` (STALE, delayed `*`, human checkpoint); the 7-step heat ramp `--heat-n3..p3`; the series palette `--series-1..8` (accent first); link groups `--link-a..d`.
- **Typography:** fonts are self-hosted (SIL OFL 1.1), no CDN. The default is **all-mono** (JetBrains Mono) with tabular figures. Six font roles — `body`, `head`, `num`, `cmd`, `fixed`, `prose` — are composed from `--font-<role>` variables; unset roles inherit (`body` → bundled mono, others → `body`). Reading surfaces (news, descriptions, AI answers) use the `prose` role. Inter, Inter Tight and Unbounded stay bundled for user themes.
- **Colour-coded tags:** the command bar and every panel title bar show the loaded context as tags: ticker (grey), country (green), asset class (blue), function (amber), drawn by `ui/Tag.ts` from the `--tag-*` tokens.
  - Sizes come from the `--fs-*` tokens only.
- **Density:** data 12px on 20px rows; labels 11px uppercase, +0.06em, at 62% or 40%; margins of 6–12px inside panels. Fixed chrome heights: titlebar 32px, launchpad toolbar 28px, panel header 26px, function-tab row 22px, status bar 20px. A screen holds as much information as a professional terminal.
- **Shape & motion:**
  - Radius is `--radius` (2px) everywhere, or `--radius-md` (4px) for media frames.
  - No shadows except `--glow`.
  - No gradients, except the soft RRG quadrant fills and chart area fills that fade to transparent (canvas only).
  - Fades run 120–240ms on `--ease`. Nothing bounces or moves more than 4px.
- **Tables (open lists):** no zebra striping and no cell borders. Rows sit on `--line-soft` hairlines; headers are 11px uppercase at 40%; numbers are right-aligned. Hover goes to `--surface-2`; selection to `--accent-dim` with a 1px accent left rule.
- **Inputs & controls:** hairline box on `--surface`, 62% text. On focus the border becomes `--accent-line` and the value turns white. A checked checkbox is an accent fill with a black tick.
- **Statements:** empty states and section intros are a white lead phrase followed by a dimmed continuation.
- **Shared UI kit:** widgets compose `apps/desktop/src/ui/**` (owned by SPEC-0020) and get the panel chrome through its Panel Host API. They NEVER re-implement chrome: panel header, tabs, menus, tables, tooltips.
- **No third-party branding:** no third-party brand names, logos, wordmarks or copy anywhere, including UI text, demo data, file names and comments. Function mnemonics are Sentinel catalog codes. Demo data is deterministic (seeded) and labeled "Demo data".

## 3. Freshness Badges & Inline AI Provenance (Rule D5)

- Every data widget header MUST display its source freshness badge, a code letter after a 5px dot:
  - `A` (<1 min): `--accent` with the `--glow` dot;
  - `L` (1–20 min): `--text-muted`;
  - `S` / `STALE` (obsolete): `--warn`;
  - `*` (delayed/EOD): `--warn`.
- AI-presented numbers (`NASK` right-rail, `MATRIX`) MUST render clickable `--accent` (`--ai`) provenance markers. A marker opens `CF`/`KPI_EXT` at the exact source page, or shows the DuckDB SQL + `known_at` vintage. `MATRIX` promotions to `human_verified` require explicit human approval.

## 4. Specialized Rendering Engines & Performance Budgets

NEVER use standard HTML/DOM tables for streaming market data:

- **Streaming Grids, Heatmaps & Pivots** (`QM`, `EQS`, `MOST`, `HMAP`, `OMON`): **FINOS Perspective WASM** inside a dedicated Web Worker fed directly by Arrow IPC batches.
- **Financial statements** (`FA`): the ui kit **`DataTable`** (static reference data from filings, at most ~40 line rows × 9 period columns, nothing streams; TECHLEAD decision 2026-12-09, vertical slice 2).
- **Macro monitor and calendar** (`MECO`/`ECO`, `ECAL`): the ui kit **`DataTable`** (closed catalog, ≤ ~20 monitor rows, ≤ ~200 calendar rows, nothing streams) plus one **TradingView Lightweight Charts** line for the selected series (TECHLEAD decision 2026-12-09, vertical slice 3).
- **2D Financial Charts** (`G`, `HMS`, `GG`, `BETA`, `GV`): **TradingView Lightweight Charts** (HTML5 Canvas) + lean Canvas (e.g., `uPlot`) for dense histograms (`HRH`) and long macro series.
- **3D & Complex Graphs** (`OVD`, `SPLC`, `MAP`): Isolated WebGL; MUST auto-pause rendering/timers when hidden.
- **Tick Coalescing:** Rust ring buffer flushes binary batches every **16 ms (60Hz)** or **8 ms (120Hz)** (~8.33 ticks/batch at 500 tps).
- **Hard CI Budgets (12 active ultrawide panels @ 500 tps):** p95 frame time **< 16.67 ms (60Hz)** (and **< 8.33 ms** on 120Hz critical screens); aggregate RAM (Rust + WebView + WASM) **< 1,500 MB** (projected ~1,097 MB); monitor Tauri bundle bloat (< 50 MB threshold).

## 5. Command Bar & Keyboard Ergonomics

- Grammar: `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`, `.CMD` (SQuant apps), `?` / `/` (AI Copilot).
- Global shortcuts:
  - **Command bar:** `` ` `` / `§` / `Ctrl+K` open the palette from the titlebar command line; `Shift+Enter` opens the command in a new tab.
  - **Focus and close:** `Tab`/`Shift+Tab` autocomplete in the palette and cycle panel focus outside it; `Enter` opens; `Esc`×2 closes the focused panel.
  - **Move and resize:** `Shift+Arrows`/`Alt+Arrows` move/snap/resize on the 8px grid.
  - **Layout:** `Ctrl/Cmd+Z` / `Ctrl+Shift+Z` undo/redo the layout; `Ctrl+Shift+M` maximizes the panel; `Ctrl+Shift+L` locks the layout; `Ctrl+S` saves a screen.
  - **Tabs and pages:** `Ctrl+T` / `Ctrl+W` / `Ctrl+Shift+T` new, close and reopen tabs; `Ctrl+Tab` cycles tabs; `F2` renames a tab; `Alt+PageUp/PageDown` changes page.
  - **Zoom and help:** `Ctrl+Alt+↑/↓` steps the launchpad zoom; `F1` opens contextual `HELP`.
- Workspaces are terminal-style **tabs**. Each tab holds a **Launchpad** of free-floating panels on an 8px snap grid, with:
  - drag, 8-handle resize and maximize;
  - dock/tile presets for 16:9 and 32:9;
  - pages and saved screens;
  - link groups A–D;
  - layout undo/redo, where resolving identity never creates an undo entry;
  - at most 12 panels per page.
- Native Tauri pop-out windows are deferred to a later Spec.
