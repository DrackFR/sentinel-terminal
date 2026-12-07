# SPEC-0008: Core Financial Widgets (UI 2.0) — DES, G/GIP (Lightweight Charts + Drawing Tools) & QM (FINOS Perspective WASM Worker)

- **Spec ID:** `SPEC-0008`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — SPEC-0008 ∥ SPEC-0009 ∥ SPEC-0010 ∥ SPEC-0021, disjoint paths)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high) or Gemini 4 Neon`
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high), independent clean context` *(never the implementing session)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0005` *(A2 frozen contracts)*, `SPEC-0006` *(DataHub client, binary endpoints)*, `SPEC-0011` *(A1: pack discovery glob; **A2 (Wave 4 pre-flight, Architect-routed)**: widget contract additions C1–C7, the canonical dataset-id registry and the consolidated UI 2.0 catalog amendment, §4.1)*, `SPEC-0020` *(M1: UI 2.0 tokens, fonts, ui kit `apps/desktop/src/ui/**`, Panel Host API, keyboard routing §4.8, demo workspace; **M2**: shared Perspective engine `src/ui/engines/perspective.ts`)*, the **pre-Wave-4 npm chore** (§4.0), **Architect precondition P2** *(prototypes `docs/design/ui-2.0/screens/04-des.html`, `05-chart.html`, `06-monitors-grid.html` and their PNGs committed on `main` before the branch is cut; `04-des` exists at critic time, `05`/`06` do not)*
- **Soft data dependencies (served by the DEMO adapter until they land):** `SPEC-0004` (Brapi, BCB/FRED), `SPEC-0007` (Finnhub WS quotes), `SPEC-0010` (EODHD, SEC EDGAR, CVM), the reference-data serving path (`fetch_dataset_arrow`, §4.6) and gap G1 (out-of-process provider host)
- **Target Subsystem(s):** `apps/desktop/src/widgets/core`
- **Branch / Worktree Convention:** `feat/spec-0008-core-widgets-des-g-qm`, worktree `../sentinel-spec-0008`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `apps/desktop/AGENTS.md`
- **Design References (binding):** `docs/design/ui-2.0/DESIGN.md`, `docs/design/ui-2.0/tokens.css`, prototypes `docs/design/ui-2.0/screens/04-des.html` (DES), `05-chart.html` (G), `06-monitors-grid.html` (QM dense quote list)

> **Amendment A1 (2026-12-07, Architect: UI 2.0).** The human owner rejected the SPEC-0005 visual layer and asked for the layout and density of a professional terminal in the UI 2.0 language (`DESIGN.md`). The body below is corrected in place; this block lists every change and why.
> - **Routing (corrected):** implementer Claude Opus 5.5 (high) or Gemini 4 Neon. Reviewer: Claude Opus 5.5 (high) in an independent clean context.
> - **Naming:** our quantitative module is **SQuant** (crate `sentinel-squant`, SPEC-0009 A1 / SPEC-0011). This Spec never names the old module.
> - **Pack layout:** the single `apps/desktop/src/widgets/index.ts` of SPEC-0005 A2 is withdrawn. Widgets ship as **packs**: this Spec owns `apps/desktop/src/widgets/core/**` and exports `WIDGET_REGISTRATIONS` from `widgets/core/index.ts`. The shell discovers every pack through `import.meta.glob('../widgets/*/index.ts', { eager: true })`, a `registry/bootstrap.ts` change routed into **SPEC-0011**. No pack edits a shared `widgets/index.ts`, so SPEC-0008 and SPEC-0021 stay disjoint.
> - **Design system:** "Obsidian & Brushed Silver", JetBrains Mono and every `--bg-*`/`--semantic-*` token are replaced by UI 2.0 tokens (`--surface`, `--line`, `--text-muted`, `--up`, `--down`, `--accent`, `--heat-*`, `--series-*`). Inter with tabular figures everywhere; **no monospace font**. Widgets compose the SPEC-0020 ui kit (`DataTable`, `Tabs`, `Segmented`, `Select`, `Checkbox`, `Menu`, `Tooltip`, `KeyValue`, `StatFigure`, `Statement`, `Chip`, `InlineBar`, `Sparkline`, `HeatCell`, `EmptyState`, `PanelToolbar`) and never re-implement chrome; the panel header (drag, code chip, title, security selector, link group, freshness, Options, maximize, close) belongs to the SPEC-0020 shell.
> - **DES** is rewritten to reproduce the owner's reference #01 exactly: quote strip, identity block, description with "See more", price chart card (1Y / Intraday, shortcuts `G` `N` `NASK`), Stats card (shortcuts `FA` `EM` `ANR`), EPS estimates grid, analyst ratings with "Show all", and the right Snapshot rail (Market info, Company stats, Valuation ratios, Dividend & yield, Risk & sentiment). The SPEC-0002 "Rosetta Stone" identifiers move to a collapsed sixth rail group, **Identifiers** (D1 preserved). The corporate-actions timeline leaves DES (it belongs to `DVD`/`EVT`); ex-dividend and pay dates stay in the rail.
> - **G** is rewritten to reproduce reference #15: left drawing toolbar, top bar (interval, chart type, Indicators, undo/redo, save template, fullscreen, snapshot PNG), last-price axis tag. Drawings persist **per security** (FIGI).
> - **QM** keeps its Perspective-in-a-worker architecture and is restyled to UI 2.0.
> - **Data honesty:** fundamentals beyond SEC/CVM facts, EPS consensus and per-firm analyst actions have no free source in `docs/architecture/01`; they are BYOK/premium (EODHD Fundamentals) or **not in v1** (per-firm analyst actions). Every dataset the DataHub cannot yet serve renders from a deterministic **DEMO fixture adapter**, badged "Demo data" (§4.6).
> - **Contract gaps found:** the frozen `ArrowQueryRequest` has no bar interval and no reference-dataset kind, and `WidgetMountContext` cannot open another function, persist user state or resolve identities. These are requested from SPEC-0011 as additive, optional contract items C1–C5 (§4.1); widgets feature-detect them and degrade as specified.
> - **npm dependencies:** `lightweight-charts`, `@finos/perspective*` and `apache-arrow` are **not** in `apps/desktop/package.json` on `main` (the old "pre-declared" note was wrong), and no Spec declares them today (SPEC-0020 adds only fonts and Playwright). They must land on `main` before Wave 4 through one Architect chore commit or a SPEC-0020 amendment (open question Q4, shared with SPEC-0021 Q8). This Spec never edits `package.json`.
> - **Panel chrome (SPEC-0020):** widgets reach the panel frame only through `getPanelHost(container)` from `apps/desktop/src/ui/panel-host.ts`: `setExportHandler` (Options → Export CSV/PNG), `setSettingsRenderer`, `setHelp`, `setTitleSuffix`, `setDemoData`, `setBusy`, and `setFunctionTabs` where a widget has views. With no host (unit tests) they fall back to in-body equivalents (§4.1).
> - **Visual acceptance:** every widget is captured at 1920×1080 and compared by the reviewer against its prototype (§7).
> - **GitHub process (human owner, 2026-12-07):** §2 "Worktree, Branch & PR Hygiene".

---

## 1. Goal

Ship Sentinel's first three production widgets as the **core pack** (`apps/desktop/src/widgets/core/`), in the UI 2.0 design language and at the information density of the owner's references:

- **`DES`**: a security description screen that reproduces reference #01 region by region, fed by canonical DataHub topics and reference datasets;
- **`G` / `GIP` / `GIP5`**: Lightweight Charts (`lightweight-charts`, Canvas) over binary Apache Arrow IPC, with a full drawing toolbar, indicators, templates and per-security drawing persistence (reference #15);
- **`QM`**: a streaming quote monitor on FINOS Perspective WASM inside a Web Worker, restyled to UI 2.0.

Done means: the three widgets mount from `widgets/core/index.ts`, run fully on the mock DataHub through the DEMO adapter, pass the automated 500 ticks/s, 12-panel frame-budget test (main-thread p95 < 16.67 ms), and match their prototypes in reviewer-inspected 1920×1080 screenshots.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. This Spec runs in parallel with `SPEC-0009` (`crates/sentinel-squant/**`, `python/squant/**`), `SPEC-0010` (`crates/sentinel-providers/src/global/**`) and `SPEC-0021` (`apps/desktop/src/widgets/monitors/**`).

### Authorized Paths (Closed List)
- `apps/desktop/src/widgets/core/**`
  - `index.ts` *(exports `WIDGET_REGISTRATIONS: readonly WidgetRegistration[]`, §4.2)*
  - `des/**` *(DES)*
  - `chart/**` *(G, GIP, GIP5: `arrow_ohlcv_adapter.ts`, `drawings/**`, `indicators/**`, `templates.ts`, `toolbar/**`)*
  - `qm/**` *(QM view + Perspective adapter)*
  - `data/**` *(dataset access helpers, the DEMO adapter and seeded fixtures for core datasets, §4.6)*
  - `engines/**` *(ONLY if SPEC-0020 does not ship the shared Perspective engine, §4.0)*
  - `perf/**` *(500 tps / 12-panel frame-budget harness)*
  - `__tests__/**`
  - `core.css` *(pack styles: token variables only)*
- `docs/screenshots/ui-2.0/spec-0008/**` *(PNG captures only; the Architect updates `docs/screenshots/index.json` on `main` after merge)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `apps/desktop/src/widgets/index.ts` *(must NOT be created)*, `apps/desktop/src/widgets/*/**` other than `core/**` *(other packs, e.g. SPEC-0021 `monitors/**`)*
- `apps/desktop/src/ui/**` *(SPEC-0020 ui kit)*, `apps/desktop/src/styles/**`, `apps/desktop/src/shell/**`, `apps/desktop/src/command-bar/**`, `apps/desktop/src/registry/**`, `apps/desktop/src/telemetry/**`, `apps/desktop/src/ipc/**`, `apps/desktop/src/main.*`, `apps/desktop/src/__tests__/**`
- `apps/desktop/package.json`, `apps/desktop/package-lock.json`, `apps/desktop/tsconfig.json`, `apps/desktop/vite.config.*`, `apps/desktop/index.html`
- `apps/desktop/src-tauri/**`, `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `crates/**`, `tools/**`, `python/**`
- `docs/architecture/**`, `docs/design/**`, `docs/screenshots/index.json`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`, `docs/ledger.json`
- `specs/**`, `.sentinel/**` *(except the gitignored `.sentinel/handoff.json` written for the handoff)*

> **Worktree, Branch & PR Hygiene (human owner, 2026-12-07):**
> - Create worktree `../sentinel-spec-0008` on `feat/spec-0008-core-widgets-des-g-qm` from an up-to-date `main` that already contains SPEC-0006, SPEC-0011 and SPEC-0020.
> - Push the branch and open a **draft PR** before the first substantive commit.
> - Commit **and push** after every coherent increment (e.g. pack skeleton, DES, chart core, drawings, indicators, QM, perf harness, screenshots). CI runs on the PR.
> - Reviews happen on the PR diff; the merge goes through the PR after the human stage-gate.
> - Never commit `Cargo.lock` or `docs/progress.*`. Never run repo-wide formatters.

---

## 3. Out of Scope

- Any change to the shell, panel chrome, tokens, ui kit, command bar, registry/bootstrap, `src/ipc/**` or `src-tauri/**` (SPEC-0011, SPEC-0020, SPEC-0006).
- Adding npm dependencies (declared on `main` before Wave 4, §4.0 and Q4).
- Any Rust backend, provider or storage change, including the reference-dataset endpoint (§4.6 lists the requests).
- Promoting command statuses in `crates/sentinel-core` (the Architect does this on `main` after merge).
- Other functions shown in the references but owned elsewhere: `FA`, `EM`, `ANR`, `EE`, `N`, `NASK`, `DVD`, `EVT` (DES only links to them), `GN`, `HMS`, `GG`, alerts, chart replay, brush/emoji/pattern drawing tools, multi-chart layouts, compare overlays (later Specs).
- Real per-firm analyst rating actions (no free source; BYOK/premium, not in v1, §4.6).
- Any direct `fetch()`, `WebSocket`, `XMLHttpRequest` or `EventSource` call (Rules S1, S4); any DOM `<table>` for streaming data (`apps/desktop/AGENTS.md` §4).

---

## 4. Contracts & Types

All widgets MUST obey:
- **S1 / S4:** data arrives only through `WidgetMountContext.dataHub` (or the DEMO adapter wrapping it, §4.6), on canonical topics (`market:quote:<FIGI>`, `market:trade:<FIGI>`) and canonical query kinds. No parallel caches of market data, no vendor calls. Per-mount view state (the rows a grid currently shows, the bars a chart currently draws) is not a cache.
- **S3 / D4:** series and grids over 1,000 rows arrive as Arrow IPC `ArrayBuffer`s, never JSON.
- **D3:** `G`/`GIP` expose the adjustment selector (`Raw` / `SplitAdjusted` / `TotalReturn`) and the `as_of` context; `AdjustmentUnavailable` from SPEC-0006 renders an inline statement and falls back to `Raw`.
- **D5:** every widget reports freshness through `ctx.onFreshnessChange(meta)` (panel freshness = worst of its live inputs). Derived numbers (ratios, market cap, beta) show their formula, inputs, `sourceProvider` and `known_at` in a `Tooltip`.
- **Design & telemetry (S5):** zero hex/rgb literals in `widgets/core/**` (canvas engines read tokens with `getComputedStyle(document.documentElement)` at mount and on theme change), Inter with `font-variant-numeric: tabular-nums`, zero monospace, zero `console.*` (use `getLogger("widgets.core")`), zero third-party terminal brand names or logos in UI text, fixtures, comments or file names.
- **Imports:** pack code imports only `../../registry/contracts` (types), `../../ui/**`, `../../telemetry/logger`, its own files, and the npm packages of §4.0. It never imports another pack, `shell/**`, `command-bar/**` or `ipc/**`.

### 4.0 Engines & npm dependencies (declared on `main` before Wave 4, consumed here)

| Package | License | Use |
|---|---|---|
| `lightweight-charts` `^5` | Apache-2.0 | `G`, `GIP`, DES price card. `layout.attributionLogo = false` (no third-party logo in chrome); the license NOTICE is shipped in the app's third-party notices (SPEC-0020 `HELP`/About). |
| `@finos/perspective`, `@finos/perspective-viewer`, `@finos/perspective-viewer-datagrid` `^3` | Apache-2.0 | `QM` grid in a dedicated Web Worker |
| `apache-arrow` `^18` (or the current major) | Apache-2.0 | decoding Arrow IPC for Canvas/DOM views and building DEMO fixtures |

- **Shared Perspective engine:** SPEC-0020 M2 ships `apps/desktop/src/ui/engines/perspective.ts` (`acquirePerspective()`, `PERSPECTIVE_THEME`; one lazily started worker shared by every pack) before Wave 4, and `QM` MUST use it. Only if M2 is not on `main` at branch time does this pack create `widgets/core/engines/perspective.worker.ts` behind the same lease interface (started on the first `QM` mount, terminated when the last unmounts) and record the duplicate-worker RAM as an open risk.
- **Who declares them:** SPEC-0020 adds only fonts and Playwright, and SPEC-0006 forbids new npm dependencies, so these packages must be added before Wave 4 by one Architect chore commit or a SPEC-0020 amendment (Q4). If any package above is absent from `package.json` at branch time, STOP and request an Architect amendment; do not edit `package.json`.

### 4.1 Upstream contract items requested from SPEC-0011 A2 (Wave 4 pre-flight; additive, optional, feature-detected)

| Id | Item (in `registry/contracts.ts`, wired by SPEC-0011 / SPEC-0020) | Used by | Behavior while absent |
|---|---|---|---|
| C1 | `DatasetArrowQuery { kind: 'dataset'; dataset: string; key: string; params: Readonly<Record<string,string>>; asOfUtc: string }` added to `ArrowQueryRequest`; SPEC-0006 follow-up handler `fetch_dataset_arrow` | DES, QM | DEMO adapter serves the dataset (§4.6) |
| C2 | `OhlcvArrowQuery.interval?: '1m'\|'5m'\|'15m'\|'30m'\|'1h'\|'4h'\|'1d'\|'1w'\|'1mo'` (default `'1d'`) | G, GIP, DES chart | `G` offers only `D`/`W`/`M` (W and M aggregated client-side from daily); `GIP` builds 1-minute bars from live quotes without history, plus DEMO history |
| C3 | `ctx.openFunction?(code: string, target?: { figi?: string; symbolDisplay?: string; modifier?: string }): void` | DES shortcuts, QM | shortcut chips render disabled with a `Tooltip` "Available when the shell supports linked functions" |
| C4 | `ctx.userState?: { get(ns: string, key: string): Promise<string \| undefined>; put(ns: string, key: string, json: string): Promise<void>; delete(ns: string, key: string): Promise<void> }` (SQLite `StateStore`, SPEC-0006 follow-up) | G drawings and templates, QM lists | `localStorage` adapter under `sentinel.v1.<ns>.<key>`, behind the same interface, migrated once C4 lands |
| C5 | `ctx.resolveIdentity?: ResolveIdentityFn` (already discovered by bootstrap per SPEC-0006 §4.5), `ctx.openExternalUrl?(url: string): void` (https only), `ctx.requestMaximize?(): void` | QM add-symbol, DES website, G fullscreen | add-symbol accepts canonical FIGIs only; website renders as copyable text; fullscreen uses the Fullscreen API on the widget root |

**Panel Host usage (SPEC-0020, not a contract change):** at mount each widget calls `getPanelHost(container)`. `DES`: `setExportHandler` (`csv` = the Snapshot rail as label/value rows, `png`), `setHelp`. `G`/`GIP`: `setExportHandler` (`png` via `chart.takeScreenshot()`, `csv` = visible OHLCV bars), `setSettingsRenderer` (default interval, chart type, magnet default), `setHelp` (tool and key list), `setTitleSuffix` (interval and adjustment, e.g. "1D · Split adj."). `QM`: `setExportHandler` (`csv` of the visible view), `setSettingsRenderer` (column set, list management), `setTitleSuffix` (list name). Every widget calls `setDemoData(true)` while any input is demo-served and `setBusy` during history loads. With no host, the "Demo data" label is the ui kit `DemoBadge` inside the body and export/settings/help are not offered.

**Keyboard routing (SPEC-0020 §4.8, binding):** keydown events reach the focused panel's container before the global shell handler, and the shell ignores events whose propagation the widget stopped or whose default it prevented. Widgets consume only the keys listed per widget and never consume `Ctrl+K`, `` ` ``, `§`, `F1`, `Tab`, `Shift/Alt+Arrows`, `Ctrl+Alt+Arrows`, `Ctrl+T/W/Tab` or `Ctrl+S`; `Esc`, `Ctrl+Z/Y` and `Ctrl+E` only under the conditions stated per widget.

### 4.2 Pack registration (`apps/desktop/src/widgets/core/index.ts`)

```ts
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ['DES'], title: 'Security description', supportedAssetClasses: PRICED, mount: mountDes },
  { codes: ['G', 'GIP', 'GIP5'], title: 'Chart', supportedAssetClasses: ANY, mount: mountChart }, // mode from ctx.invokedCode
  { codes: ['QM'], title: 'Quote monitor', supportedAssetClasses: PRICED, mount: mountQm },
];
```
- `PRICED`/`ANY` mirror `command-bar/catalog.ts` (copied as constants; the pack does not import `command-bar/**`).
- Lifecycle: `mount(container, ctx) -> { unmount(), setVisible(visible) }` (the frozen shape; export goes through `PanelHost.setExportHandler`).
  - `setVisible(false)` stops every `requestAnimationFrame` loop, DEMO tick timer, poll and chart redraw until `setVisible(true)`; live subscriptions stay open (the DataHub coalesces) but their handlers only mark state dirty.
  - `unmount()` unsubscribes every topic, disposes chart and Perspective views/tables, releases worker transfers, removes every listener and DOM node it created, and flushes pending drawing saves.

### 4.3 `DES` — Security description (`des/`, prototype `04-des.html`, reference #01)

**Layout** (two columns; at panel width < 760 px the rail moves below the main column):

| Region | Content (exact) | Ui kit / engine |
|---|---|---|
| Quote strip (24 px, full width, `--surface-2`) | `<SYMBOL> <EXCH>` · up/down glyph · last · net chg · % chg · `Vol` volume (compact, e.g. `213.4M`) · `B` bid`x`bid size / ask`x`ask size `A` · `At` HH:MM:SS (exchange time) | DOM text nodes updated once per rAF from `market:quote:<FIGI>` |
| Identity block | Name (Inter Tight 300, `--fs-h3`), asset chip (`Chip`, Unbounded, e.g. `EQ`), website (link via C5 or copyable text); right-aligned 11 px uppercase address and `CEO: <name>` | `Chip`, `Statement` |
| Description | Two-line clamp of the business description, then `See more` / `See less` toggle (expands to max 8 lines, then scrolls) | DOM |
| Price chart card | Header `PRICE CHART` + `Segmented` `1 Year` \| `Intraday`; right shortcut chips `G ›`, `N ›`, `NASK ›` (C3: open `G`, `N`, `NASK` for the same security). Body: candles + volume histogram pane, dotted last-price line, last-price tag and volume tag on the right axis, month ticks | Lightweight Charts (shared `chart/` modules) |
| Stats card | Header `STATS` + chips `FA ›`, `EM ›`, `ANR ›`; key/values: `Price`, `Shares Out`, `Market Cap` | `KeyValue` |
| EPS estimates | Header `EPS ESTIMATES` + note `(FY ends <Month>)`; columns = next quarter (`Q<n>`), next two fiscal years (`FY<yy>`); rows `Date` (expected report date `Mon YY`), `EPS` (consensus mean, 2 dp) | `DataTable` (static reference) |
| Analyst ratings | Header `ANALYST RATINGS`; columns `Firm` \| `Analyst` \| `Rating` \| `Target` (`$prev → $new`, cell `--up-fill`/`--down-fill` when raised/cut) \| `Date` (`MM/DD/YY HH:MM`); 5 most recent rows; centered `Show all` (C3: opens `ANR`) | `DataTable` (Target cell through `Column.render` with a token fill class) |
| Snapshot rail (220 px) | Title `SNAPSHOT`; groups and rows, in this order: **Market info** `Exchange`, `Currency`, `Float` · **Company stats** `Employees`, `Insiders`, `Institutions` · **Valuation ratios** `P/Sales`, `P/Book`, `EV/EBITDA`, `EV/R`, `EV`, `Trl P/E`, `Fwd P/E` · **Dividend & yield** `Trl Yld`, `Fwd Yld`, `5Y Avg Yld`, `Payout R`, `Ex Div Date`, `Div Date` · **Risk & sentiment** `Beta`, `Short`, `Short R` · **Identifiers** (collapsed) `FIGI`, `ISIN`, `LEI` (+ badge "No reported parent (not proof of independence)" when GLEIF has no parent), `CIK`/`CNPJ`, `OpenData ID`, `MIC` | `KeyValue` groups, `Tooltip` provenance |

- Numbers: Inter 12 px tabular, right-aligned; labels 11 px at 62 %; group titles 11 px uppercase at 40 %; missing values render `—` with a provenance tooltip saying why (e.g. "Requires EODHD Fundamentals (BYOK)").
- **Keyboard:** `G`, `N`, `A` (ANR), `F` (FA), `E` (EM) open the linked functions via C3 when focus is in the panel and not in an input; `S` toggles "See more"; `↑/↓` scroll. All other keys propagate.
- **States:** no security → `EmptyState` statement "**No security selected.** Type a ticker in the panel's security selector."; non-equity asset class → equity-only cards (EPS, ratings, company stats) collapse and a statement explains why; dataset error → card-level statement, never a blank panel; quote silence → strip values at `--text-faint` and freshness `S`.

### 4.4 `G` / `GIP` / `GIP5` — Chart with drawing tools (`chart/`, prototype `05-chart.html`, reference #15)

**Top bar** (28 px, `PanelToolbar`), left to right: interval `Select` (`1m 5m 15m 30m 1h 4h D W M`, availability per C2) · chart type `Menu` (`Candles`, `Bars`, `Hollow candles`, `Line`, `Area`, `Baseline`, `Heikin-Ashi`) · `ƒx Indicators` (searchable `Menu`) · undo `↶` · redo `↷` · spacer · range `Segmented` (`1D 5D 1M 3M 6M YTD 1Y 5Y MAX`) · adjustment `Select` (`Raw`/`Split adj.`/`Total return`) · `Save ▾` (Save template, Save template as…, Load template, Manage templates) · fullscreen `⤢` · camera hairline icon (Snapshot PNG). The quote summary (last, net, %, volume) belongs to the panel header area of the shell; the widget reports it through freshness meta and draws nothing duplicate.

**Left drawing toolbar** (32 px wide, vertical, hairline icons 16 px, active tool `--accent-dim` fill + accent left rule), top to bottom:

| # | Tool | Sub-tools (flyout `Menu`) | Shortcut |
|---|---|---|---|
| 1 | Cursor | Cross, Dot, Arrow | `Alt+V` |
| 2 | Trend line | Trend line, Ray, Extended line, Horizontal line, Horizontal ray, Vertical line | `Alt+T` (`Alt+H` horizontal line) |
| 3 | Channel | Parallel channel | `Alt+P` |
| 4 | Fibonacci | Retracement, Extension | `Alt+F` |
| 5 | Shapes | Rectangle, Ellipse, Triangle, Path | `Alt+R` |
| 6 | Text | Text, Price note | `Alt+X` |
| 7 | Measure | Price/date range (Δ price, Δ %, bars, Δ time) | `Alt+M` |
| 8 | Zoom | Box zoom in, Reset zoom | `Alt+Z` |
| 9 | Magnet | Off, Weak (snap within 8 px), Strong (always snap to O/H/L/C) | `Alt+G` |
| 10 | Lock | Lock / unlock all drawings | `Alt+L` |
| 11 | Hide | Show / hide all drawings | `Alt+D` |
| 12 | Remove | Remove selected, Remove all (confirm `Menu`) | `Delete` (selected) |

- **Implementation:** each drawing is a Lightweight Charts series primitive (v5 plugin API) rendered in the chart canvas (so snapshots include it). Geometry lives in a pure model (`drawings/model.ts`) anchored in **time + price** (never pixels), with hit-testing, drag handles and selection independent of rendering and unit-tested.
- **Persistence (per security):** namespace `chart.drawings`, key = canonical FIGI, value JSON `{ v: 1, figi, items: [{ id, kind, points: [{ t: <epoch s>, p: <price> }], style: { color: '<token name, e.g. series-1>', width: 1|2|3, dash: 'solid'|'dash'|'dot' }, text?, locked, hidden }] }`, max 64 KB (oldest items rejected with a statement beyond that). Saved through C4 (or its fallback) 500 ms after the last change and on `unmount()`. Drawings are interval-independent and reload whenever the panel's security changes. Colors are stored as token names, never hex.
- **Undo/redo:** per chart, last 100 drawing operations (create, move, edit, delete, lock); not persisted. `Ctrl+Z`, `Ctrl+Shift+Z` and `Ctrl+Y` are consumed only when focus is inside the chart and the relevant stack is non-empty; otherwise they propagate to the shell's layout undo.
- **Indicators (v1):** overlays `SMA`, `EMA`, `Bollinger Bands`, `VWAP` (intraday only); panes `Volume`, `RSI`, `MACD`. Pure functions in `indicators/*.ts` over typed arrays (no JSON), parameters editable in a small settings `Menu`, colors `--series-1..8`.
- **Templates:** namespace `chart.templates`, key = template name, value `{ v: 1, interval, chartType, indicators: [{ id, params }], adjustment }`; "Save template" overwrites the active one.
- **Last-price tag:** `lastValueVisible` + dotted price line on the right axis, tag fill `--up` or `--down` by the last bar's direction with `--bg` text; volume tag in the volume pane.
- **Snapshot PNG:** `chart.takeScreenshot()` → PNG `Blob` copied to the clipboard (`ClipboardItem`) with a 2 s inline confirmation statement; also served to Options → Export PNG through `PanelHost.setExportHandler`.
- **Fullscreen:** C5 `requestMaximize` when present, else the Fullscreen API on the widget root.
- **Arrow ingestion (`arrow_ohlcv_adapter.ts`):** parses the Arrow IPC stream (`timestamp_ns`, `open`, `high`, `low`, `close`, `volume`) into typed arrays with no JSON intermediates; `G` loads up to 100,000 bars; `GIP` (1 day of 1-minute bars) and `GIP5` (5 sessions) append live coalesced quotes from `market:quote:<FIGI>` into the forming bar.
- **Crosshair legend:** top-left, 12 px tabular: `O H L C V` + change of the hovered bar, plus one line per indicator.
- **Keyboard (chart focused):** tool shortcuts above; `Esc` cancels an in-progress drawing or clears the selection (consumed only then, so a second `Esc` cannot close the panel by accident); `Delete`/`Backspace` removes the selection; `←/→` pan one bar, `+/-` zoom, `Home`/`End` jump to first/last bar; `Alt+S` snapshot.
- **States:** no security → `EmptyState`; no bars in range → statement "**No bars in this range.** Try a longer range or another interval."; `AdjustmentUnavailable` → statement + `Raw`; quote silence → last-price tag dims and freshness `S`.

### 4.5 `QM` — Quote monitor (`qm/`, prototype `06-monitors-grid.html`, dense quote list)

- **Engine:** FINOS Perspective WASM in the shared (or pack) worker; `perspective-viewer` with the datagrid plugin, themed exclusively through CSS custom properties mapped to UI 2.0 tokens in `core.css` (`--surface` body, `--surface-2` header, 11 px uppercase headers at 40 %, 20 px rows, 7 % hairline row separators, no zebra, no cell borders, hover `--surface-2`, selection `--accent-dim` + 1 px accent left rule). No HTML `<table>` is created by pack code.
- **Zero-copy hand-off:** coalesced Arrow `ArrayBuffer`s from `subscribeTopic` are forwarded with `postMessage({ type: 'arrow_update', buffer }, [buffer])`.
- **Toolbar:** list `Select` (named lists, namespace `qm.lists` via C4), add-security input (canonical FIGI, or a symbol through C5 `resolveIdentity`), `Segmented` `Quote` \| `Performance`, filter input.
- **Columns (Quote view, exact order):** `Symbol` · `Class` (chip text) · `Last` · `Net` · `%` · `Bid` · `Ask` · `Volume` · `Time` · freshness dot. Hidden but present: `figi`, `updated_utc`. **Performance view:** `Symbol` · `Last` · `%` · `5D %` · `1M %` · `YTD %` · `52W range` (position bar via the datagrid's bar style). `Net`/`%` use `prev_close` from `mkt.session_ref` (§4.6).
- Up/down coloring via `--up`/`--down` text; value changes flash `--up-fill`/`--down-fill` for 240 ms (no neon).
- **Interaction:** row click → `ctx.onNavigateSymbol(figi, symbol)` (link-group sync with `DES`/`G`); double-click → C3 `openFunction('DES')`; `↑/↓` move selection, `Enter` = click, `Delete` removes the row from the current list, `/` focuses the filter.
- **States:** empty list → statement "**This list is empty.** Add a security with the field above."; per-row stale → row at `--text-faint`.

### 4.6 Data sources, datasets & the DEMO adapter (`data/`)

Every input below is requested through `ctx.dataHub`. The dataset ids are the canonical C1 ids shared with SPEC-0021; the authoritative registry of dataset ids and Arrow schemas is frozen by SPEC-0011 A2. "SPEC-0006 follow-up" below means the proposed **reference & derived datasets serving Spec** (`fetch_dataset_arrow` in `src-tauri` plus the derived `mkt.*` datasets), which the Architect must commission before these inputs can go live; until then they run on the DEMO adapter.

| Input | Topic / query | Real source (v1 status) | Feeding Spec |
|---|---|---|---|
| Quote strip, QM rows, chart live bar | `market:quote:<FIGI>` | Finnhub WS (US, BYOK free key), Brapi (B3, 15-min delayed), EODHD delayed (BYOK) | SPEC-0007, SPEC-0004, SPEC-0010; live only after gap G1 |
| OHLCV history | `queryArrowBatch({ kind: 'ohlcv', … , interval })` | B3 COTAHIST (free EOD), Tiingo/EODHD EOD (BYOK), recorder | SPEC-0004, SPEC-0010, SPEC-0006 |
| `ref.profile` (name, website, address, CEO, description, employees, identifiers) | C1 dataset, key FIGI | SEC EDGAR submissions (name, address; free), CVM FCA/FRE (BR, free), GLEIF/OpenFIGI (identifiers); **description and CEO: EODHD Fundamentals (BYOK/premium)** | SPEC-0010 (+ amendment for EODHD Fundamentals) |
| `ref.snapshot` (float, holders %, valuation, dividend, beta, short) | C1 dataset, key FIGI | Derived from SEC XBRL / CVM facts × price (P/S, P/B, EV, EV/EBITDA, Trl P/E, shares, market cap; free); dividends from corporate actions (free); beta computed from OHLCV; **float, insiders %, institutions %, Fwd P/E, short interest: BYOK/premium (EODHD Fundamentals)** | SPEC-0010, SPEC-0004, derived-dataset service (future) |
| `est.eps` | C1 dataset, key FIGI | **BYOK/premium only** (EODHD Fundamentals earnings trend). No free source in `docs/architecture/01`. | SPEC-0010 amendment |
| `est.ratings` (per-firm actions) | C1 dataset, key FIGI | **BYOK/premium, not in v1.** No free or BYOK-tier source in `docs/architecture/01` provides per-firm, per-analyst actions; the table runs on DEMO data or shows its empty state. | none in v1 |
| `mkt.session_ref` (prev close, open, YTD base, 52W hi/lo) | C1 dataset, key FIGI list or universe | derived from stored OHLCV | SPEC-0006 follow-up |

**DEMO adapter (`data/demo-hub.ts`):** `withDemoFallback(hub: DataHubClient, opts): DataHubClient`.
- It forwards every call to the real hub first. It serves a deterministic fixture **only** when (a) the hub is the mock (a `subscribeTopic` frame with `sourceProvider === 'mock'`, or `queryArrowBatch` resolving to a zero-length buffer) or (b) the real hub rejects the request as unknown or unsupported (`InvalidTopic`, unsupported query kind, `NotReady`).
- Fixtures are Arrow IPC buffers built with `apache-arrow` from a seeded PRNG (`mulberry32`, seed = FNV-1a of `dataset|key`), anchored on the SPEC-0020 demo instant `2026-12-07T15:45:01Z` (NY 10:45:01). Two runs with the same seed produce byte-identical buffers.
- Demo live ticks: a seeded random walk at 2 Hz per subscribed topic, stopped by `setVisible(false)` and frozen when the URL carries `demo=1` (SPEC-0020 demo workspace) or the test flag `freeze=1`. In demo mode C4 state (drawings, templates, lists) is in-memory, seeded with the fixture's 3 `G` drawings (one trend line, one Fib retracement, one text note) and never persisted.
- Every demo-served input reports `{ code: '*', sourceProvider: 'demo', entitlementNote: 'Demo data: deterministic fixture, not market data' }`, and the widget calls `PanelHost.setDemoData(true)` (or renders the ui kit `DemoBadge` when there is no host) while any input is demo-served.
- Demo content uses real public tickers (e.g. NVDA, AVGO, PETR4) with made-up but plausible numbers, synthetic analyst firm names ("Firm A" … "Firm F") and synthetic analyst names ("Analyst 1" …), and never a real person's name.

---

## 5. Performance & RAM Budget

- **12-panel layout, 500 ticks/s coalesced into 16 ms Arrow batches (≈ 8.33 ticks/batch):** main-thread work per batch p95 **< 16.67 ms** (60 Hz hard gate); single focused `G`/`QM` target **< 8.33 ms**.
- **100,000-bar OHLCV in `G`:** Arrow decode **< 8.33 ms**; decode + `setData` **< 50 ms**.
- **Drawings:** 200 drawings on one chart: pan/zoom redraw p95 **< 8.33 ms**; hit-test **< 1 ms**; persistence serialize **< 2 ms**.
- **Indicators:** SMA/EMA/RSI/MACD/Bollinger over 100,000 bars **< 10 ms** each.
- **DES:** first meaningful render from cached fixtures **< 50 ms**; quote-strip update **< 0.5 ms**.
- **Perspective worker RAM:** **≤ 140 MB** for 10,000 streaming quote rows.
- **Leaks:** zero monotonic growth of listeners, DOM nodes, chart instances or worker views across 20 mount/unmount cycles of each widget.
- **Anti-regression:** recorded metrics MUST NOT regress by more than **+10 %**.

---

## 6. Deterministic Verification Commands

Run from the worktree root and paste literal outputs into `.sentinel/handoff.json` and the PR description:

```bash
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.css','.html'} and '__tests__' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(', p.read_text(encoding='utf-8'))]; assert not bad, f'HARDCODED_COLOR:{bad}'; print('CORE_TOKENS_ONLY_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx'} and '__tests__' not in p.parts and re.search(r'\bconsole\.\w+\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, f'CONSOLE:{bad}'; print('CORE_NO_CONSOLE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx'} and re.search(r'\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest|EventSource', p.read_text(encoding='utf-8'))]; assert not bad, f'NETWORK:{bad}'; print('CORE_NO_NETWORK_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.css','.html'} and re.search(r'<table\b|createElement\(\s*[\'\"]table', p.read_text(encoding='utf-8'), re.I)]; assert not bad, f'DOM_TABLE:{bad}'; print('CORE_NO_DOM_TABLE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.css','.html'} and re.search(r'monospace|JetBrains|\bMono\b', p.read_text(encoding='utf-8'))]; assert not bad, f'MONOSPACE:{bad}'; print('CORE_NO_MONOSPACE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and re.search(r'bloomberg|\bbbg\b|\bbgn\b|refinitiv|tradingview|terafab', p.read_text(encoding='utf-8', errors='ignore'), re.I)]; assert not bad, f'BRAND:{bad}'; print('CORE_NO_BRANDS_OK')"
python3 -c "import pathlib, re, os; root=pathlib.Path('apps/desktop/src').resolve(); pack=root/'widgets'/'core'; ok=[str(pack), str(root/'ui'), str(root/'registry'/'contracts'), str(root/'telemetry'/'logger')]; bad=[f'{p}:{s}' for p in pack.rglob('*.ts') for s in re.findall(r'(?:from|import)\s*\(?\s*[\'\"](\.[^\'\"]+)[\'\"]', p.read_text(encoding='utf-8')) if not any(os.path.normpath(str(p.parent/s)).startswith(o) for o in ok)]; assert not bad, f'IMPORT_BOUNDARY:{bad}'; print('CORE_IMPORT_BOUNDARY_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
```

**Visual capture (local, Windows, recorded; not a CI gate).** The entry point is the SPEC-0020 demo workspace `?demo=1&fn=<url-encoded command line>` (one tab, the function maximized, real UI 2.0 chrome, mock DataHub, frozen clock `2026-12-07T15:45:01Z`). With the mock hub the pack's DEMO adapter serves every input and freezes ticks; `G` in demo mode reads drawings from an in-memory store seeded with the 3 fixture drawings of §4.6. The tool is the Playwright CLI from SPEC-0020's `@playwright/test`, Edge channel; the Edge headless CLI is the fallback.

```bash
npm --prefix apps/desktop run dev   # background; http://localhost:1420
OUT="$PWD/docs/screenshots/ui-2.0/spec-0008"
shot() { npx --prefix apps/desktop playwright screenshot --channel msedge --viewport-size "1920,1080" --wait-for-timeout 1500 "$1" "$OUT/$2-1920x1080.png"; }
A="http://localhost:1420/?demo=1&fn="
shot "${A}NVDA%20DES" 01-des
shot "${A}AVGO%20G" 02-g
shot "${A}QM" 03-qm
shot "${A}AVGO%20GIP" 04-gip
# fallback per capture: "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --hide-scrollbars --window-size=1920,1080 --screenshot=<abs png> "<url>"
```

---

## 7. Binary Acceptance Criteria

- [ ] `apps/desktop/src/widgets/core/index.ts` exports `WIDGET_REGISTRATIONS` with exactly the codes `DES`, `G`, `GIP`, `GIP5`, `QM`, conforming to `registry/contracts.ts`; `apps/desktop/src/widgets/index.ts` does not exist.
- [ ] DES (vitest + jsdom, DEMO hub): renders every §4.3 region and every Snapshot row label in the exact order (asserted against exported constants); the Identifiers group shows the non-independence badge when the fixture has no GLEIF parent; `See more` toggles; shortcut chips call C3 with the right code and target, or render disabled with the tooltip when C3 is absent; missing BYOK fields render `—` with a provenance tooltip.
- [ ] G: loads a 100,000-bar Arrow fixture with decode **< 8.33 ms** and decode + `setData` **< 50 ms**; the adjustment switcher is present and `AdjustmentUnavailable` falls back to `Raw` with a statement; the left toolbar exposes the 12 tools of §4.4 in order.
- [ ] G drawings: the geometry model round-trips (create → serialize → reload) for every tool; drawings persist per FIGI through C4 or the `localStorage` fallback and reload after the security changes away and back; undo/redo covers create/move/delete/lock; `Esc`/`Ctrl+Z` are consumed only under the §4.4 conditions (asserted with a spy on a document-level listener).
- [ ] G top bar: interval, chart type, Indicators (7 indicators), undo/redo, Save template / Load template, fullscreen and Snapshot PNG work in tests (screenshot → non-empty PNG `Blob`); the last-price tag is enabled with the token-derived up/down color.
- [ ] QM runs Perspective in a Web Worker, receives transferable Arrow buffers (the source `ArrayBuffer` is detached after `postMessage`), creates zero `<table>` elements in pack code, shows the exact §4.5 column sets, and row click calls `onNavigateSymbol`.
- [ ] DEMO adapter: serves fixtures only under the §4.6 conditions (tested with a fake real hub that serves one dataset and rejects another); same seed ⇒ byte-identical Arrow buffers; demo inputs report `sourceProvider: 'demo'` and call `PanelHost.setDemoData(true)` (or render `DemoBadge` without a host); `demo=1` or `freeze=1` stops ticks; demo-mode drawings never touch `localStorage`.
- [ ] `setVisible(false)` stops rAF loops, DEMO ticks and redraws (fake timers + rAF spy); 20 mount/unmount cycles per widget leave zero listener, DOM-node, chart or worker-view growth and every topic unsubscribed.
- [ ] `perf/frame_budget.test.ts` (12 panels: QM, G, GIP, DES; 500 ticks/s in 16 ms batches; initial 100,000-bar load) passes with main-thread p95 **< 16.67 ms** and emits `webview_frame_p95_ms` and `arrow_ipc_100k_ms` for the handoff.
- [ ] **Visual (DES):** `docs/screenshots/ui-2.0/spec-0008/01-des-1920x1080.png` exists, captured per §6; the reviewer opened it next to `docs/design/ui-2.0/screens/04-des.html` rendered at 1920×1080 and recorded PASS in the PR review for: all §4.3 regions present in the same arrangement, column/row order, 20 px rows, 12 px data, 11 px uppercase labels, tokens only, no monospace, "Demo data" label.
- [ ] **Visual (G):** `02-g-1920x1080.png` vs `05-chart.html`: left toolbar, top bar, last-price axis tag and three seeded drawings visible; reviewer PASS recorded.
- [ ] **Visual (QM):** `03-qm-1920x1080.png` vs the dense quote list in `06-monitors-grid.html`; reviewer PASS recorded.
- [ ] **Visual (GIP):** `04-gip-1920x1080.png` vs `05-chart.html` in intraday mode (same chrome, 1-minute bars, session break); reviewer PASS recorded; all four PNGs are attached to the PR description.
- [ ] Every §6 command exits `0` and its literal output is in `.sentinel/handoff.json` and the PR description.
- [ ] `git diff --name-only origin/main...HEAD` lists only `apps/desktop/src/widgets/core/**` and `docs/screenshots/ui-2.0/spec-0008/**`.
- [ ] The branch was pushed with a draft PR from the start, CI is green on the PR, and the review was done on the PR diff.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Open Questions (human owner)

- **Q1 — DEMO adapter in release builds.** *Recommendation:* keep it on in v1 builds (every demo input is badged and reports `sourceProvider: 'demo'`), with a Settings switch to hide demo-served panels once providers land.
- **Q2 — Per-firm analyst ratings.** No free source exists. *Recommendation:* ship the table on DEMO data now and revisit when a BYOK vendor with an upgrades/downgrades endpoint is approved.
- **Q3 — Lightweight Charts attribution.** *Recommendation:* disable the in-chart logo (`attributionLogo: false`) and carry the Apache-2.0 NOTICE and attribution link in the app's third-party notices (SPEC-0020), consistent with the "no third-party logos in chrome" rule.
- **Q4 — Who adds the widget npm dependencies.** `lightweight-charts`, `@finos/perspective*` and `apache-arrow` are declared by no Spec today. *Recommendation:* one Architect chore commit on `main` before Wave 4 (exact versions, licenses checked, lockfile refreshed), shared with SPEC-0021 Q8, so neither widget pack touches `package.json`.
