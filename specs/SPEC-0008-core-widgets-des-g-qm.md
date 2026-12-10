# SPEC-0008: Core Financial Widgets (UI 2.0) — DES, G/GIP (Lightweight Charts + Drawing Tools) & QM (FINOS Perspective WASM Worker)

- **Spec ID:** `SPEC-0008`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — SPEC-0008 ∥ SPEC-0009 ∥ SPEC-0010 ∥ SPEC-0021, disjoint paths)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high), independent clean context` *(never the implementing session)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0005` *(A2 frozen contracts)*, `SPEC-0006` *(DataHub client, binary endpoints)*, `SPEC-0011` *(A1: pack discovery glob; **A2 (Wave 4 pre-flight, Architect-routed; SPEC-0011 §4.8)**: widget contract additions C1–C5 (unit A2-a, hard: merged before this branch is cut) and the canonical dataset-id registry, §4.1; the consolidated UI 2.0 catalog unit A2-b is not needed here, A3.3)*, `SPEC-0020` *(M1: UI 2.0 tokens, fonts, ui kit `apps/desktop/src/ui/**`, Panel Host API, keyboard routing §4.8, demo workspace; **M2 (hard: merged before this branch is cut, A3.2)**: shared Perspective engine `src/ui/engines/perspective.ts`)*, the **pre-Wave-4 npm chore** (§4.0), **Architect precondition P2** *(prototypes `docs/design/ui-2.0/screens/04-des.html`, `05-chart.html`, `06-monitors-grid.html` and their PNGs committed on `main` before the branch is cut; `04-des` exists at critic time, `05`/`06` do not)*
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

> **Amendment A2 (2026-12-07, Architect — PersonalBB port):** ports audit items **P-26** (pure chart core and linked charts), **P-22** (indicator conventions for the seven v1 indicators) and **P-49** (worksheet rules, applied to `QM` lists) from `docs/research/2026-12-07-personalbb-port-audit.md`. The body below is corrected in place; this block lists every change and why. The closed boundary (§2) is unchanged: everything lands in `apps/desktop/src/widgets/core/**`.
> - **Provenance and license.** The behaviours, constants and test vectors come from the owner's earlier PersonalBB project at commit `e54af688`: `apps/desktop/src/functions/chart-core.ts`, `chartlink-logic.ts`, `drawings.ts`, `indicators.ts`, `studyregistry.ts`, `wgrid.ts`, `wlist-core.ts`; tests `chart-core.test.ts`, `chartlink.test.ts`, `chart-advanced.test.ts`, `indicator-golden.test.ts`, `wgrid.test.ts`, `wlist.test.ts`; fixture `tests/fixtures/indicator-golden.json`. None of them is derived from FinceptTerminal (audit §6). `pw/lean/**` (including `pw/lean/indicators.py`), `globalseries.py` and the Fincept-marked connectors were not read for this amendment, and the registry's notes that compare with the LEAN engine are not ported. The rules are restated here as spec text: the implementer writes new code from this text and never copies PersonalBB files. Every fixture uses synthetic, seeded data; no vendor response is used.
> - **Independent check of P-22.** The Architect re-implemented SMA, EMA, population σ, Bollinger, Wilder RSI and MACD from their textbook definitions, with exact rational arithmetic, and compared them with all 7,713 non-null values that the PersonalBB golden file holds for these indicators. The worst relative error was 8.9e-15. The hand vectors of §4.4.4 come from this independent implementation, not from PersonalBB.
> - **New §4.4.1 chart core (P-26):**
>   - missing values are `NaN` in typed arrays and whitespace in the chart, never 0;
>   - D→W/M resampling keeps missing values missing (exact rules and a vector);
>   - as-of and flow field joins are ported as tested primitives with no v1 consumer (Q8);
>   - minor currency units (`GBp`, `GBX`, `ZAc`, `ILA`) are applied before DES derives market cap and ratios.
> - **New §4.4.2 drawing model (P-26):**
>   - points stay (UTC epoch seconds, price);
>   - positions between and beyond bars use bar-index (logical) space, with exact interpolation and extrapolation rules;
>   - a whole-shape move shifts in bar-index space, and horizontal lines move only in price;
>   - rectangle corner handles, the magnet, Fibonacci levels, measure, ray clipping and hit-testing have exact rules.
>   - Drawings are now **scoped** per FIGI × time class (`D` for D/W/M, `I` for intraday) × adjustment mode (Q5). This replaces "interval-independent" in the old text, because PersonalBB kept date and intraday drawings apart and a price anchor differs between Raw and adjusted series.
>   - Undo/redo now works like PersonalBB: snapshot entries, consecutive duplicates collapsed, one entry per drag, a new edit clears redo, and both stacks reset when the security or scope changes.
> - **New §4.4.3 linked charts (P-26):**
>   - crosshair and visible-range sync per link group (`ctx.tickerGroup`, `None` = ungrouped);
>   - a shared wall-clock axis on which a daily bar sits at midday UTC, so daily and intraday charts line up by day;
>   - nearest-bar and range-clamping rules, echo suppression, and a per-panel Link toggle.
>   - It is a pack-local UI bus: no market data travels on it, so S4 is untouched. Cross-pack linking is a cross-spec need (Q7).
> - **New §4.4.4 indicator conventions (P-22):**
>   - a registry schema with parameter bounds, outputs and warm-ups;
>   - exact definitions: EMA seeded with the SMA of the first n values (leading gaps skipped, later gaps hold the state), Wilder smoothing, population σ, session VWAP, RSI 50 for a flat window and 100 with no loss;
>   - hand vectors;
>   - a parity fixture extracted from PersonalBB with provenance and a 1e-9 tolerance (Q6).
> - **New §4.4.5 chart colours and theme (audit §7 lesson, P-69):**
>   - every colour handed to Lightweight Charts is normalised to `#rrggbb` or `rgba(r, g, b, a)`;
>   - `color-mix()`, `var()`, `oklch()` and every other form are rejected and fall back to another token;
>   - charts re-read tokens and repaint on a theme change.
> - **New §4.5.1 quote lists (P-49):**
>   - rules for list names, the 500-security cap, name collisions (`NAME_2`) and the paste, import and export formats;
>   - a three-state header sort with missing values last, column placement and list undo/redo;
>   - the rule for the `Time` column.
>   - `localStorage` stays only as the existing C4 fallback.
>   - PersonalBB's sample templates and third-party symbol maps are not ported.
> - **§2 (descriptions only), §3, §4 preamble, §4.3, §4.4, §4.6, §5, §6, §7, §8:**
>   - the sub-paths of the existing globs are named;
>   - the out-of-scope list now names the PersonalBB features not ported;
>   - new budgets for resampling, link delivery and theme repaint;
>   - two static checks (`color-mix`, Fincept provenance);
>   - an acceptance criterion for every new rule;
>   - open questions Q5–Q9.
> - **Cross-spec needs (not implemented here):**
>   - (a) **SPEC-0020:** an explicit theme-change event (`sentinel:themechange` on `document`). The pack listens to it when it exists, and until then relies on its own observers.
>   - (b) **SPEC-0011 A2 / SPEC-0020:** a shell-level link bus, so that charts of other packs (SPEC-0021 `GRID`) can join crosshair and range sync (Q7).
>   - (c) **SPEC-0011 A2:** freeze the quote-list document of §4.5.1 in `registry/contracts.ts`. SPEC-0021 then reads the same lists for its `Watchlist` universes instead of a separate `grid.lists` namespace, through a SPEC-0021 amendment (Q9).
>   - (d) **SPEC-0028 M2 (audit P-03) plus a serving path:** SPEC-0028 M2 adds `sentinel_core::calendar` (MIC → IANA time zone and trading calendar, Rust only). The frontend can use it only after a later DataHub or SPEC-0011-follow-up amendment exposes it to the shell; until then the pack-local `MIC_TZ` table of §4.5.1 stays, and its rows must agree with SPEC-0028's MIC table.
>   - (e) **SPEC-0022 (`signals.rs`) and SPEC-0015:** adopt the §4.4.4 conventions and the same parity fixture for Rust and Python parity (audit P-22).
> - **Critic pass (2026-12-07).** Cross-spec need (d) and the §4.5.1 `MIC_TZ` note now point at `sentinel_core::calendar` (SPEC-0028 M2) plus a later serving path, not SPEC-0002; the reviewer PASS steps, PR attachments and the draft-PR/CI item moved to a stage-gate list after §7, so every §7 item is binary and runs offline; routing normalized. The closed boundary is unchanged.

> **Amendment A3 (2026-12-09, Architect — Wave 4 screens unblock; audited against `main` @ `441e81f`):** the body is corrected in place. This block lists every change and why.
> - **A3.1 — Erratum: Perspective package names (§4.0, Q4).**
>   - *Names.* Upstream deprecated `@finos/perspective`, `@finos/perspective-viewer` and `@finos/perspective-viewer-datagrid`: "This package is no longer maintained. Please upgrade to @perspective-dev/client" (npm deprecation notice). Their successors are `@perspective-dev/client`, `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid`, version 5.x (5.12.0 on 2026-12-09). §4.0 and Q4 now name them. Earlier amendment blocks keep the old names as history.
>   - *API.* The 5.x API notes that `QM` relies on live in SPEC-0020 §4.15 (its Amendment A3.1). Only the shared engine registers the WebAssembly binaries and starts the worker. The engine, not the pack, loads `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid` (custom element and Datagrid plugin), so the pack never depends on import order. The pack creates a `<perspective-viewer>` only after `acquirePerspective()` resolves. The pack loads and restores its viewer only through the engine's `restorePerspectiveViewer(viewer, lease, config)` (SPEC-0020 A6.1; the former `viewer.load(table)` wording is superseded), and `table.update(arrowBuffer)` keeps its 3.x meaning.
>   - *No embedded agent.* The pack never calls the viewer's embedded LLM agent (`agentConfig`, `agentPrompt`). AI reaches data only through SPEC-0012.
>   - *License gate.* Decided: the two MPL-2.0 packages pulled by `@perspective-dev/viewer` are accepted per package (SPEC-0020 A3.1, Tech Lead, PR #57). `main` pins the 5.12.0 set. The §4.0 rule "STOP if a package is absent at branch time" applies unchanged.
> - **A3.2 — M2 merges first, and `QM` uses the shared engine (header, §2, §3, §4.0, §4.2, §4.5, §7; Tech Lead routing decision, 2026-12-09).**
>   - *Why.* The old text let this pack branch without SPEC-0020 M2 and ship its own worker (`engines/**`). That contradicted SPEC-0020 §2 ("M2 … must merge before any Wave 4 widget pack branches") and §4.15 ("one Perspective worker per app").
>   - *Prerequisite.* SPEC-0020 M2 is now a hard prerequisite. The branch is cut only from a `main` that has `apps/desktop/src/ui/engines/perspective.ts`. If that file is absent, the implementer stops with `BLOCKED: pre-flight SPEC-0020 M2`.
>   - *Boundary.* The `engines/**` path is removed from §2, and a pack-local Perspective engine or worker is out of scope (§3).
>   - *Data path.* `QM` feeds Arrow buffers through `table.update` on a table of its leased client. The old `postMessage(…, [buffer])` hand-off and the "source buffer detached" criterion assumed a pack-owned worker, so they are replaced (§4.5, §7). The Perspective client copies each request into the worker (SPEC-0020 A3.1).
>   - *Owner question.* This follows SPEC-0020 Q8, decided as recommended (owner, 2026-12-09).
> - **A3.3 — SPEC-0011 A2 now exists (header, §2, §4.1, §4.5, §4.6).**
>   - *Header.* The header said "contract additions C1–C7", but §4.1 lists C1–C5; C6 and C7 are SPEC-0021's. The header now says C1–C5.
>   - *SPEC-0011 A2.* SPEC-0011 A2 (§4.8 there) freezes C1–C5 in unit **A2-a**, which must be on `main` before this branch is cut. It also freezes the dataset-id registry with the Arrow schemas of `ref.profile`, `ref.snapshot`, `est.eps`, `est.ratings` and `mkt.session_ref` (§4.8.4 there), and the §4.5.1 quote-list document. This pack does not need the catalog unit A2-b: `DES`, `G`, `GIP`, `GIP5` and `QM` already exist.
>   - *C5 reference.* C5's `resolveIdentity` comes from SPEC-0011 §4.5, not "SPEC-0006 §4.5".
>   - *Performance view.* `QM` reads `5D %` and `1M %` from the appended `mkt.session_ref` columns `close_5d` and `close_1m`.
> - **A3.4 — Grid engine unavailable (§4.0 table, §4.5 "States", §7; Tech Lead fix round, 2026-12-09).**
>   - *Gate.* SPEC-0020 A3.4 lets M2 merge only once its engine starts inside a built Tauri app.
>   - *Defence in depth.* If `acquirePerspective()` rejects anyway, `QM` shows a deterministic "Grid engine unavailable" statement. It never falls back to a DOM grid and never retries in a loop. A §7 test stubs the rejection.
>   - *§4.0 table.* The table says the `QM` grid runs on the shared engine, no longer "a dedicated Web Worker".
> - **A3.5 — C2 interval rejection is not swallowed (§4.6, §7; Tech Lead round 2, option 1).**
>   - *The problem.* SPEC-0011 A2-a rejects an unserved OHLCV interval with `IpcError` `not_ready`, and rule (b) of the DEMO adapter would turn that into demo intraday bars. The §4.1 C2 fallback (`D`/`W`/`M` only) could then never run.
>   - *The fix.* The adapter re-throws exactly that rejection, so `G` applies the C2 fallback. `GIP` keeps its explicit, labelled DEMO history. A §7 test covers both.
> - **A3.6 — GIP on host intraday bars (markets batch D, SPEC-0011 A6).** `GIP`/`GIP5` offer `1m`/`5m`/`15m`, open on `Raw` prices and pass the listing parsed from `symbolDisplay`; the forming bar folds quotes at the chosen step. The explicit DEMO history stays only when the C2 rejection still comes back (no exchange in the symbol). An empty host answer shows a statement by reason (personal use off, unverified listing, upstream down), never demo bars.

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
  - `chart/**` *(G, GIP, GIP5: `arrow_ohlcv_adapter.ts`, `core/**` (pure chart core, §4.4.1), `drawings/**` (§4.4.2), `link/**` (§4.4.3), `indicators/**` (§4.4.4), `theme.ts` (§4.4.5), `templates.ts`, `toolbar/**`)*
  - `qm/**` *(QM view + Perspective adapter; `lists/**` pure list rules, §4.5.1)*
  - `data/**` *(dataset access helpers, the DEMO adapter and seeded fixtures for core datasets, §4.6; `units.ts` minor currency units, §4.4.1)*
  - `perf/**` *(500 tps / 12-panel frame-budget harness)*
  - `__tests__/**` *(incl. `__tests__/fixtures/indicator-golden.v1.json`, §4.4.4)*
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
> - Create worktree `../sentinel-spec-0008` on `feat/spec-0008-core-widgets-des-g-qm` from an up-to-date `main` that already contains SPEC-0006, SPEC-0011 with its A2-a unit (A3.3), and SPEC-0020 M1 **and M2** (A3.2).
> - Push the branch and open a **draft PR** before the first substantive commit.
> - Commit **and push** after every coherent increment (e.g. pack skeleton, DES, chart core, drawings, indicators, QM, perf harness, screenshots). CI runs on the PR.
> - Reviews happen on the PR diff; the merge goes through the PR after the human stage-gate.
> - Never commit `Cargo.lock` or `docs/progress.*`. Never run repo-wide formatters.

---

## 3. Out of Scope

- Any change to the shell, panel chrome, tokens, ui kit, command bar, registry/bootstrap, `src/ipc/**` or `src-tauri/**` (SPEC-0011, SPEC-0020, SPEC-0006).
- Adding npm dependencies (declared on `main` before Wave 4, §4.0 and Q4).
- A pack-local Perspective engine or worker (A3.2): `QM` uses only the SPEC-0020 M2 engine.
- Any Rust backend, provider or storage change, including the reference-dataset endpoint (§4.6 lists the requests).
- Promoting command statuses in `crates/sentinel-core` (the Architect does this on `main` after merge).
- Other functions shown in the references but owned elsewhere: `FA`, `EM`, `ANR`, `EE`, `N`, `NASK`, `DVD`, `EVT` (DES only links to them), `GN`, `HMS`, `GG`, alerts, chart replay, brush/emoji/pattern drawing tools, multi-chart layouts, compare overlays (later Specs).
- Real per-firm analyst rating actions (no free source; BYOK/premium, not in v1, §4.6).
- Any direct `fetch()`, `WebSocket`, `XMLHttpRequest` or `EventSource` call (Rules S1, S4); any DOM `<table>` for streaming data (`apps/desktop/AGENTS.md` §4).
- PersonalBB features that A2 does not port:
  - chart features: the multi-timeframe chart, compare / expression / added series, the distribution profile, chart apps and presets, the saved-graph library, suggested charts, currency conversion of bars, and bar fields (realised volatility, drawdown, total return);
  - drawing tools: regression, pitchfork, Fibonacci fan / arcs / time, callouts and alert lines;
  - list features: the worksheet version log, the worksheet library and list numbering, sample templates, Yahoo symbol maps, the leading-zero drop (`+.31%`) and the in-cell bar scale.
  - The field joins of §4.4.1 are ported as tested primitives only and MUST NOT be wired into any widget in this Spec (Q8).
- Anything taken from PersonalBB `pw/lean/**`, `globalseries.py` or the FinceptTerminal-derived connectors (AGPL-3.0, audit §6; Rule S6), including the registry's notes on how the LEAN engine differs.

---

## 4. Contracts & Types

All widgets MUST obey:
- **S1 / S4:** data arrives only through `WidgetMountContext.dataHub` (or the DEMO adapter wrapping it, §4.6), on canonical topics (`market:quote:<FIGI>`, `market:trade:<FIGI>`) and canonical query kinds. No parallel caches of market data, no vendor calls. Per-mount view state (the rows a grid currently shows, the bars a chart currently draws) is not a cache.
- **S3 / D4:** series and grids over 1,000 rows arrive as Arrow IPC `ArrayBuffer`s, never JSON.
- **D3:** `G`/`GIP` expose the adjustment selector (`Raw` / `SplitAdjusted` / `TotalReturn`) and the `as_of` context; `AdjustmentUnavailable` from SPEC-0006 renders an inline statement and falls back to `Raw`.
- **D5:** every widget reports freshness through `ctx.onFreshnessChange(meta)` (panel freshness = worst of its live inputs). Derived numbers (ratios, market cap, beta) show their formula, inputs, `sourceProvider` and `known_at` in a `Tooltip`.
- **Missing is null, never 0 (A2):** a value the source did not give stays missing on every path: Arrow null → `NaN` in typed arrays → whitespace in charts → `—` in grids, legends and the rail → an empty CSV field. No code substitutes 0, the previous value or a neighbour's value (§4.4.1).
- **Design & telemetry (S5):** zero hex/rgb literals in `widgets/core/**` (canvas engines read tokens with `getComputedStyle(document.documentElement)` at mount and on theme change, through the normaliser of §4.4.5; Lightweight Charts only ever receives `#rrggbb` or `rgba(r, g, b, a)`), Inter with `font-variant-numeric: tabular-nums`, zero monospace, zero `console.*` (use `getLogger("widgets.core")`), zero third-party terminal brand names or logos in UI text, fixtures, comments or file names.
- **Imports:** pack code imports only `../../registry/contracts` (types), `../../ui/**`, `../../telemetry/logger`, its own files, and the npm packages of §4.0. It never imports another pack, `shell/**`, `command-bar/**` or `ipc/**`.

### 4.0 Engines & npm dependencies (declared on `main` before Wave 4, consumed here)

| Package | License | Use |
|---|---|---|
| `lightweight-charts` `^5` | Apache-2.0 | `G`, `GIP`, DES price card. `layout.attributionLogo = false` (no third-party logo in chrome); the license NOTICE is shipped in the app's third-party notices (SPEC-0020 `HELP`/About). |
| `@perspective-dev/client`, `@perspective-dev/viewer`, `@perspective-dev/viewer-datagrid` `^5` *(A3.1; successors of the deprecated `@finos/perspective*`)* | Apache-2.0 *(the viewer pulls two MPL-2.0 packages, accepted per package: SPEC-0020 A3.1)* | `QM` grid on the shared SPEC-0020 M2 engine, one Perspective worker per app *(A3.2, A3.4)* |
| `apache-arrow` `^18` (or the current major) | Apache-2.0 | decoding Arrow IPC for Canvas/DOM views and building DEMO fixtures |

- **Shared Perspective engine:** SPEC-0020 M2 ships `apps/desktop/src/ui/engines/perspective.ts` (`acquirePerspective()`, `PERSPECTIVE_THEME`; one lazily started worker shared by every pack) before Wave 4, and `QM` MUST use it. M2 is a hard prerequisite (A3.2). If `src/ui/engines/perspective.ts` is absent from `main` at branch time, STOP with `BLOCKED: pre-flight SPEC-0020 M2`. This pack never creates its own Perspective engine or worker.
- **Who declares them:** SPEC-0020 adds only fonts and Playwright, and SPEC-0006 forbids new npm dependencies, so these packages must be added before Wave 4 by one Architect chore commit or a SPEC-0020 amendment (Q4). If any package above is absent from `package.json` at branch time, STOP and request an Architect amendment; do not edit `package.json`.

### 4.1 Upstream contract items requested from SPEC-0011 A2 (Wave 4 pre-flight; additive, optional, feature-detected; frozen in SPEC-0011 §4.8.2, unit A2-a)

| Id | Item (in `registry/contracts.ts`, wired by SPEC-0011 / SPEC-0020) | Used by | Behavior while absent |
|---|---|---|---|
| C1 | `DatasetArrowQuery { kind: 'dataset'; dataset: string; key: string; params: Readonly<Record<string,string>>; asOfUtc: string }` added to `ArrowQueryRequest`; SPEC-0006 follow-up handler `fetch_dataset_arrow` | DES, QM | DEMO adapter serves the dataset (§4.6) |
| C2 | `OhlcvArrowQuery.interval?: '1m'\|'5m'\|'15m'\|'30m'\|'1h'\|'4h'\|'1d'\|'1w'\|'1mo'` (default `'1d'`) | G, GIP, DES chart | `G` offers only `D`/`W`/`M` (W and M aggregated client-side from daily); `GIP` builds 1-minute bars from live quotes without history, plus DEMO history |
| C3 | `ctx.openFunction?(code: string, target?: { figi?: string; symbolDisplay?: string; modifier?: string }): void` | DES shortcuts, QM | shortcut chips render disabled with a `Tooltip` "Available when the shell supports linked functions" |
| C4 | `ctx.userState?: { get(ns: string, key: string): Promise<string \| undefined>; put(ns: string, key: string, json: string): Promise<void>; delete(ns: string, key: string): Promise<void> }` (SQLite `StateStore`, SPEC-0006 follow-up) | G drawings and templates, QM lists | `localStorage` adapter under `sentinel.v1.<ns>.<key>`, behind the same interface, migrated once C4 lands |
| C5 | `ctx.resolveIdentity?: ResolveIdentityFn` (already discovered by bootstrap per SPEC-0011 §4.5; A3.3), `ctx.openExternalUrl?(url: string): void` (https only), `ctx.requestMaximize?(): void` | QM add-symbol, DES website, G fullscreen | add-symbol accepts canonical FIGIs only; website renders as copyable text; fullscreen uses the Fullscreen API on the widget root |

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
  - `unmount()` unsubscribes every topic, disposes chart and Perspective views/tables, releases its Perspective engine lease (A3.2), removes every listener and DOM node it created, and flushes pending drawing saves.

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
- **Minor currency units (A2, §4.4.1):**
  - prices display in their quote unit with its code (e.g. `2,345.00 GBp`);
  - every derived number that mixes the price with amounts in the major unit multiplies the price by `minorUnit(ccy).k` first. These are `Market Cap`, `EV`, `P/Sales`, `P/Book`, `EV/R`, `EV/EBITDA`, `Trl P/E`, `Fwd P/E`, `Trl Yld` and `Fwd Yld`;
  - the provenance tooltip shows the conversion (e.g. "Price 2,345 GBp = 23.45 GBP");
  - with an unknown quote currency these rows render `—` with the tooltip "Quote currency unknown".
- **Keyboard:** `G`, `N`, `A` (ANR), `F` (FA), `E` (EM) open the linked functions via C3 when focus is in the panel and not in an input; `S` toggles "See more"; `↑/↓` scroll. All other keys propagate.
- **States:** no security → `EmptyState` statement "**No security selected.** Type a ticker in the panel's security selector."; non-equity asset class → equity-only cards (EPS, ratings, company stats) collapse and a statement explains why; dataset error → card-level statement, never a blank panel; quote silence → strip values at `--text-faint` and freshness `S`.
- **Live filings (vertical slice 2, TECHLEAD 2026-12-09).** Outside demo mode (frozen workspace or mock hub), a US or B3 equity listing asks the host to sync its filings once per mount (`request_fundamentals_sync`, a symbol change remounts) and re-reads `ref.profile` and `ref.snapshot` as of the clock on `completed`/`fresh`; a failed sync is named above the identity block with the shared plain-language mapping (e.g. "**Add your SEC contact in KEYS.**"). A profile served from stored filings is *live mode*:
  - **Identity:** legal name, business address, the industry (`SIC <code> · <description>` from EDGAR, the sector from CVM) and "Fiscal year ends <Month>" under the address; website only when the filing gives one; no CEO row; the description region states "**No business description in filings.**" and "See more" is hidden.
  - **Stats and rail:** Shares Out from `shares_out`, Market Cap and the valuation ratios from the `derive.ts` formulas over `ref.snapshot` (a per-share unit such as `USD/shares` is in its currency). Rows with no source show `—` with the "Not reported by the source" tooltip. A B3 listing has no share count yet: Shares Out and Market Cap show `—` with "B3 share count not captured yet", and P/Sales, P/Book, EV and EV/R name it in their tooltip; Trl P/E stays live from the listing class's EPS.
  - **EPS estimates and Analyst ratings** are hidden (no source yet); demo mode keeps both cards.
  - **Demo labelling is per region** (strip, identity + description, price card, Stats, EPS estimates, ratings, rail): once every card has loaded, the panel label "Demo data" (`setDemoData(true)`, or the body `DemoBadge`) appears only when every shown region is demo; otherwise each demo region carries its own `DemoBadge`, and the panel label is off. The price card keeps labelling its explicit intraday demo history itself (C2 rejection). This refines the "any input demo-served" rule of §4.1 for DES.

### 4.4 `G` / `GIP` / `GIP5` — Chart with drawing tools (`chart/`, prototype `05-chart.html`, reference #15)

**Top bar** (28 px, `PanelToolbar`), left to right: interval `Select` (`1m 5m 15m 30m 1h 4h D W M`, availability per C2) · chart type `Menu` (`Candles`, `Bars`, `Hollow candles`, `Line`, `Area`, `Baseline`, `Heikin-Ashi`) · `ƒx Indicators` (searchable `Menu`) · undo `↶` · redo `↷` · spacer · range `Segmented` (`1D 5D 1M 3M 6M YTD 1Y 5Y MAX`) · adjustment `Select` (`Raw`/`Split adj.`/`Total return`; default `Split adj.`, as in the title-suffix example below) · `Save ▾` (Save template, Save template as…, Load template, Manage templates) · fullscreen `⤢` · camera hairline icon (Snapshot PNG). The quote summary (last, net, %, volume) belongs to the panel header area of the shell; the widget reports it through freshness meta and draws nothing duplicate.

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

- **Implementation:** each drawing is a Lightweight Charts series primitive (v5 plugin API) rendered in the chart canvas (so snapshots include it). Geometry lives in a pure model (`drawings/model.ts`, §4.4.2) anchored in **time + price** (never pixels) and projected through bar-index (logical) space, with hit-testing, drag handles and selection independent of rendering and unit-tested.
- **Persistence (per security and scope, A2):**
  - namespace `chart.drawings`; key = `<FIGI>|<scope>|<mode>`, where scope is `D` (D/W/M bars) or `I` (intraday) and mode is `Raw`, `SplitAdjusted` or `TotalReturn`;
  - value JSON `{ v: 1, figi, scope, mode, items: [{ id, kind, points: [{ t: <UTC epoch s>, p: <price> }], style: { color: '<token name, e.g. series-1>', width: 1|2|3, dash: 'solid'|'dash'|'dot' }, text?, locked, hidden }] }`;
  - max 64 KB per key; beyond that the oldest items are rejected with a statement;
  - saved through C4 (or its fallback) 500 ms after the last change and on `unmount()`.
  - Drawings do not depend on the interval within one scope: D → W keeps them. Switching between `D` and `I`, or switching the adjustment mode, loads that scope's set (Q5). The set reloads whenever the panel's security changes.
  - Colours are stored as token names, never hex.
- **Undo/redo:** per chart, last 100 drawing operations (create, move, edit, delete, lock), with the entry rules of §4.4.2; not persisted. `Ctrl+Z`, `Ctrl+Shift+Z` and `Ctrl+Y` are consumed only when focus is inside the chart and the relevant stack is non-empty; otherwise they propagate to the shell's layout undo.
- **Indicators (v1):** overlays `SMA`, `EMA`, `Bollinger Bands`, `VWAP` (intraday only); panes `Volume`, `RSI`, `MACD`. Pure functions in `indicators/*.ts` over typed arrays (no JSON) with the exact conventions, parameter bounds and warm-ups of §4.4.4; parameters editable in a small settings `Menu`, colors `--series-1..8`.
- **Templates:** namespace `chart.templates`, key = template name, value `{ v: 1, interval, chartType, indicators: [{ id, params }], adjustment }`; "Save template" overwrites the active one. Loading validates each indicator against the registry of §4.4.4: an unknown id is dropped with a statement, parameters are clamped to their bounds, integer parameters are rounded, and a missing parameter takes its default.
- **Link groups (A2):** `G`, `GIP` and `GIP5` sync their crosshair and visible range with the other charts of this pack in the same link group (§4.4.3).
- **Last-price tag:** `lastValueVisible` + dotted price line on the right axis, tag fill `--up` or `--down` by the last bar's direction with `--bg` text; volume tag in the volume pane.
- **Snapshot PNG:** `chart.takeScreenshot()` → PNG `Blob` copied to the clipboard (`ClipboardItem`) with a 2 s inline confirmation statement; also served to Options → Export PNG through `PanelHost.setExportHandler`.
- **Fullscreen:** C5 `requestMaximize` when present, else the Fullscreen API on the widget root.
- **Arrow ingestion (`arrow_ohlcv_adapter.ts`):** parses the Arrow IPC stream (`timestamp_ns`, `open`, `high`, `low`, `close`, `volume`) into typed arrays with no JSON intermediates. Null slots (validity bitmap) and non-finite values become `NaN`, never 0 (§4.4.1). `G` loads up to 100,000 bars; `GIP` (1 day of 1-minute bars) and `GIP5` (5 sessions) append live coalesced quotes from `market:quote:<FIGI>` into the forming bar. Without C2, `W` and `M` come from daily bars through `resampleBars` (§4.4.1).
- **Crosshair legend:** top-left, 12 px tabular: `O H L C V` + change of the hovered bar, plus one line per indicator; a missing value shows `—`. On W/M bars the date label reads `Week of <Mon DD>` / `<Mon YYYY>`.
- **Keyboard (chart focused):** tool shortcuts above; `Esc` cancels an in-progress drawing or clears the selection (consumed only then, so a second `Esc` cannot close the panel by accident); `Delete`/`Backspace` removes the selection; `←/→` pan one bar, `+/-` zoom, `Home`/`End` jump to first/last bar; `Alt+S` snapshot.
- **States:** no security → `EmptyState`; no bars in range → statement "**No bars in this range.** Try a longer range or another interval."; `AdjustmentUnavailable` → statement + `Raw`; quote silence → last-price tag dims and freshness `S`.

#### 4.4.1 Chart core (`chart/core/**`, `data/units.ts`; pure: no DOM, no chart library; A2, audit P-26)

**Missing values (audit §7: missing is null, never 0).**
- Bar columns and indicator outputs are `Float64Array`s in which a missing value is `NaN`. Arrow nulls and non-finite inputs both become `NaN`; `0` is always a real value.
- The chart adapters turn `NaN` into Lightweight Charts whitespace items (`{ time }` with no value). The table below gives the rule per series type.

| Series | Bar with `NaN` close | Bar with a close but missing O/H/L | Series with no O/H/L at all (close-only, e.g. macro) |
|---|---|---|---|
| Candles, Bars, Hollow candles, Heikin-Ashi | whitespace | whitespace | opens as `Line`; candle types disabled with the `Tooltip` "This series has closes only" |
| Line, Area, Baseline | whitespace | drawn from the close | drawn from the close |
| Volume pane | missing volume → whitespace, never a zero-height bar | — | — |

- Heikin-Ashi restarts after a whitespace bar: the next HA open = (O + C)/2 of that bar.

**Bar time.**
- D bars: UTC epoch seconds of 00:00 UTC on the session date. W bars: the Monday of the ISO week. M bars: the 1st of the month. Intraday bars: UTC epoch seconds of the bar's open.
- The axis formats intraday labels in the exchange's time zone through `localization.timeFormatter` / `tickMarkFormatter`. The model never shifts timestamps.

**Resampling (`core/resample.ts`, the C2 fallback D → W/M).**
- `periodKey(t, 'W' | 'M')`: W = 00:00 UTC of the Monday on or before the bar's UTC date (go back `(weekday + 6) % 7` days); M = 00:00 UTC of the 1st.
- `resampleBars(bars, freq)` merges consecutive bars with the same key into one output bar:
  - `open` = first non-`NaN` open of the period (`NaN` if none);
  - `high` = max of the non-`NaN` highs (`NaN` if none); `low` = min of the non-`NaN` lows (`NaN` if none);
  - `close` = last non-`NaN` close (`NaN` if none, drawn as whitespace);
  - `volume` = sum of the non-`NaN` volumes, `NaN` if none (never 0);
  - `time` = the period key; `lastTime` = time of the last daily bar merged (the legend shows it).
- The input must be strictly ascending, otherwise `RangeError`.
- Resampling runs over the bars of the declared adjustment mode (D3). The result carries that mode and is discarded, never mixed, when the mode changes.
- **Vector** (daily input, ∅ = missing):

| Daily date | O | H | L | C | V |
|---|---|---|---|---|---|
| 2026-11-02 | ∅ | ∅ | ∅ | 10 | ∅ |
| 2026-11-03 | ∅ | ∅ | ∅ | 12 | ∅ |
| 2026-11-09 | 10 | 13 | 9 | 11 | 5 |
| 2026-11-10 | 11 | 12 | 8 | 12 | 7 |
| 2026-11-11 | ∅ | ∅ | ∅ | ∅ | 4 |

- Expected results:
  - `W` gives two bars: `2026-11-02` (∅, ∅, ∅, 12, ∅; `lastTime` 2026-11-03) and `2026-11-09` (10, 13, 8, 12, 16; `lastTime` 2026-11-11).
  - `M` gives one bar: `2026-11-01` (10, 13, 8, 12, 16).
  - `periodKey` for `W`: 2026-11-25 → 2026-11-23; 2026-11-29 (Sunday) → 2026-11-23; 2026-12-07 (Monday) → 2026-12-07.
  - `periodKey` for `M`: 2026-08-31 → 2026-08-01.

**Field joins (`core/join.ts`; no v1 consumer, Q8).** Points are sorted by `t` first (stable sort).

| Function | For each bar time | Where nothing lands |
|---|---|---|
| `joinAsOf(times, points)` | the value of the last point with `point.t ≤ time` | `NaN` before the first point |
| `joinFlow(times, points)` | bar `i > 0`: the sum of the points with `times[i−1] < t ≤ times[i]`; bar 0: only points with `t = times[0]` | `NaN`, never 0; points after the last bar are not joined |

- **Vectors** (times 2026-01-02, 2026-01-05, 2026-01-06):
  - `joinAsOf` with the point {2026-01-03: 5} → [`NaN`, 5, 5];
  - `joinFlow` with the points {01-01: 9, 01-02: 1, 01-03: 2, 01-04: 3} → [1, 5, `NaN`].

**Minor currency units (`data/units.ts`).** `minorUnit(ccy)` is case-sensitive: `GBP` is pounds, `GBp` is pence.

| `ccy` | Result |
|---|---|
| `GBp`, `GBX`, `GBPp` | `{ ccy: 'GBP', k: 0.01 }` |
| `ZAc`, `ZAC` | `{ ccy: 'ZAR', k: 0.01 }` |
| `ILA` | `{ ccy: 'ILS', k: 0.01 }` |
| any other non-empty code | `{ ccy, k: 1 }` |
| `null` or `''` | `null` |

- DES applies it as stated in §4.3.
- **Vector:** a price of 2,345 `GBp` × 1,000,000 shares → `Market Cap` 23,450,000 GBP.

#### 4.4.2 Drawing model (`chart/drawings/model.ts`; pure; A2, audit P-26)

**Point.** `{ t: number /* UTC epoch s */, p: number /* price in the scope's adjustment mode */ }`. Pixels are never stored.

**Bar-index (logical) space.** For the chart's ascending bar times `T` (n bars), the step is `s = (T[n−1] − T[0]) / (n−1)` when n ≥ 2. With one bar, `s` is the nominal interval: 60·m s for m-minute bars, 86,400 (D), 604,800 (W), 2,629,800 (M).

| Function | Case | Result |
|---|---|---|
| `logicalOf(t)` | n = 0 | `null` |
| | `t ≤ T[0]` | `(t − T[0]) / s` |
| | `t ≥ T[n−1]` | `(n−1) + (t − T[n−1]) / s` |
| | otherwise | `lo + (t − T[lo]) / (T[lo+1] − T[lo])`, where `lo` is the last index with `T[lo] ≤ t` |
| `timeOf(l)` (the inverse) | `l ≤ 0` | `T[0] + l·s` |
| | `l ≥ n−1` | `T[n−1] + (l − (n−1))·s` |
| | otherwise | `T[i] + (l − i)·(T[i+1] − T[i])` with `i = floor(l)` |

- Screen x = `timeScale().logicalToCoordinate(logicalOf(t))`, never `timeToCoordinate`, which returns `null` between and beyond bars. Screen y = `priceToCoordinate(p)`.
- **Vectors** (daily weekday bars 2026-11-02 … 2026-11-13, 10 bars):
  - Saturday 2026-11-07 00:00Z → 13/3;
  - Monday 2026-11-16 → 126/11;
  - `timeOf(logicalOf(t))` returns `t` within 1e-6 s for both;
  - on weekly bars [2026-11-02, 2026-11-09], Friday 2026-11-13 → 11/7.

**Edits.**
- **Whole-shape move:** every point shifts by the same Δlogical and Δprice: `t' = timeOf(logicalOf(t) + Δl)`, `p' = p + Δp`.
  - **Vector:** a trend line Thu 2026-11-05 → Fri 2026-11-06 dragged by +1 bar becomes Fri 2026-11-06 → Mon 2026-11-09. A shift in time space would land on a Saturday.
- **Horizontal line / horizontal ray:** moves only in price; `t` is kept. **Vertical line:** moves only in time and snaps to the nearest bar time.
- **Handles:** handles 0 and 1 move one defining point. Rectangle handles 2 and 3 are the other two corners:
  - dragging handle 2 to `(t_d, p_d)` gives points `[(t_d, p_a), (t_b, p_d)]`;
  - dragging handle 3 gives `[(t_a, p_d), (t_d, p_b)]`.
- **Locked drawings** can be selected (to unlock them) but are never moved, edited or removed. "Remove all" skips them and says how many stayed.

**Magnet.**
- Look at the bar `i = round(logical of the cursor)`. The candidates are its non-`NaN` O/H/L/C (on Line/Area/Baseline: its value); take the nearest in pixel y.
- `Weak` snaps only when |Δy| ≤ 8 px; `Strong` always snaps; `Off` keeps the raw point.
- A snapped point takes `T[i]` exactly.

**Fibonacci.**
- **Retracement** (2 points): levels `[0, 0.236, 0.382, 0.5, 0.618, 0.786, 1]`; `price(L) = p₁ + (p₀ − p₁)·L`, so level 0 sits on the second point and level 1 on the first.
  - Each level is labelled `(L·100).toFixed(1) + '%'` plus its price.
  - Its lines run from `min(x₀, x₁)` to the plot's right edge.
  - **Vector:** p₀ = 100, p₁ = 200 → 200, 176.4, 161.8, 150, 138.2, 121.4, 100.
- **Extension** (3 points; Sentinel's own definition, not in PersonalBB): `price(L) = p₂ + (p₁ − p₀)·L` for `L ∈ [0, 0.618, 1, 1.618, 2.618]`.

**Measure.**
- `Δprice = p₁ − p₀`.
- `Δ% = (p₁/p₀ − 1)·100`, shown as `—` when p₀ = 0.
- `bars = round(logicalOf(t₁) − logicalOf(t₀))`.
- `Δtime = |t₁ − t₀|`, shown in days for scope `D` (`730.5 d`) and as `h:mm` for scope `I`.
- **Vector:** (t 0, 100) → (t 63,115,200, 121) gives Δ 21, Δ% 21.00 %, 730.5 d.

**Ray and extended-line clipping.**
- The distance from point (x, y) along (dx, dy) to the edge of the plot box w × h is `k = min(tx, ty)`.
  - `tx = (w − x)/dx` when dx > 0, `−x/dx` when dx < 0, and ∞ otherwise; `ty` is computed the same way with y and h.
  - The result is `max(0, k)`, or 0 when it is not finite.
- **Vectors:** from (10, 10) in a 100 × 50 box, direction (1, 0) → 90 and direction (0, −2) → 5.

**Hit-testing** (pixel space).
- Line-like drawings hit within 6 px of their segment; rays and extended lines use the clipped segment.
- Rectangles and ellipses hit inside or within 6 px of the outline. Text hits within its bounding box.
- Handles have a 5 px radius and take precedence over bodies. The topmost (last drawn) drawing wins.

**Undo/redo entries** (per chart, not persisted).
- An entry is the full snapshot of the scope's items **before** the edit. A push identical (canonical JSON) to the top entry is ignored. The stack is capped at 100, dropping the oldest.
- Any new push clears redo. Undo moves the current snapshot to redo, and redo moves it back.
- A drag pushes one entry at pointer-up, and only if some coordinate changed. A 2- or 3-point drawing pushes one entry when its last point is placed.
- Both stacks clear when the security or the scope changes.
- **Vector:** edits A → B → C; undo → B; redo → C; undo, then a new edit D → redo is empty.

#### 4.4.3 Linked charts (`chart/link/**`; A2, audit P-26)

**Shared axis.**
- `linkSec(time, scope)` = `time + 43,200` for D/W/M bars (midday UTC of the bar's date), and `time` for intraday bars.
- A daily receiver snaps an incoming second with `dayMid(sec) = floor(sec / 86,400)·86,400 + 43,200`. Any intraday time of a day therefore finds that day's daily bar, including 00:00.

**Pure functions** (`link/logic.ts`):

| Function | Rule |
|---|---|
| `nearestIndex(times, sec)` | Binary search for the nearest bar. A tie goes to the earlier bar; before the data → 0; after the data → the last bar; empty `times` or non-finite `sec` → −1. |
| `nearestWithin(times, sec)` | −1 when `sec < first − headGap/2 − 1e-6` or `sec > last + tailGap/2 + 1e-6`, where the gaps are the spacing of the two edge bars (0 with a single bar); otherwise `nearestIndex`. |
| `clampRange(times, r)` | `null` when n < 2, either end is non-finite, or the range does not overlap the data (reversed ranges are reordered first). Otherwise `i0 = nearestIndex(max(a, first))` and `i1 = nearestIndex(min(b, last))`; `null` when `i1 − i0 < 1`; else the bar-snapped range `{ from: T[i0], to: T[i1] }`. |
| `barTolerance(times)` | `max(60, (last − first)/(n − 1))`; 60 when n < 2. `sameRange(a, b, tol)` is true when both ends are within `tol`; two `null`s are the same range. |
| `mountAction(prevKey, key, groupRange)` | `publish` when `prevKey` is defined and differs from `key` (the user changed range or interval in this panel); otherwise `apply` when the group has a range, else `none`. `key = '<range>|<interval>'`. |

- **Vectors.** `days` = Fri 2024-03-01, Mon 2024-03-04 … Fri 2024-03-08 at 00:00Z.
  - `nearestIndex(days, ·)`: 03-05 → 2; Sat 03-02 → 0; Sun 03-03 → 1; 2000-01-01 → 0; 2030-01-01 → 5.
  - `nearestIndex` on other inputs: `([0, 10], 5)` → 0; `([], 1)` → −1; `([7], 1000)` → 0; `(days, NaN)` → −1.
  - `nearestWithin(days, ·)`: 03-08 + 6 h → 5; 03-09 → −1. `nearestWithin([100], ·)`: 100 → 0; 101 → −1.
  - `clampRange(days, ·)`: {03-04, 03-07} → i0 1, i1 4; {2023-01-01, 2025-01-01} → 0, 5; {03-06 − 3,600 s, 2025-01-01} → 3, 5; a reversed range gives the same result as the ordered one.
  - `clampRange` returns `null` for: a range entirely after or before the data; {03-05, 03-05 + 100 s}; a one-bar series.
  - `barTolerance`: 1,700 daily bars → 86,400; [1] → 60; [0, 1, 2] → 60.
  - `nearestIndex(days + 43,200, dayMid(x))` = 2 for x = 03-05 00:00, 13:00 and 23:59:59.

**Hub** (`link/hub.ts`, one module-level instance shared by every `G`/`GIP`/`GIP5` mount of this pack).
- **Membership:** a member's group is read on **every** message from `ctx.tickerGroup`; `None` or `''` = ungrouped. Changing a panel's group therefore takes effect at once.
- **Delivery:** a message never returns to its sender. While a message is being delivered, any publish from a receiver is dropped, so a receiver that reacts by publishing cannot start a loop. The guard is released in `finally`, even when a handler throws.
- **Who takes part:** ungrouped members and members whose Link toggle is off neither send nor receive.
- `lastRange(group)` records the last range published by an enabled, grouped member. `join()` returns an idempotent `leave`.

**Wiring.**
- **Crosshair:** `subscribeCrosshairMove` publishes the `linkSec` of the hovered bar, or `null` when the pointer leaves.
  - A receiver looks up index i with `nearestIndex(own, dayMid(sec))` on D/W/M charts and `nearestWithin(own, sec)` on intraday charts.
  - It calls `setCrosshairPosition(close[i], T[i], mainSeries)`, or `clearCrosshairPosition()` when the message is `null`, i = −1 or `close[i]` is `NaN`.
- **Range:** only user-initiated visible-range changes are published. A range applied from the hub is never re-published.
  - A receiver clamps the range to its own bars with `clampRange` and ignores `null`.
  - It also ignores ranges that are `sameRange` as its current one within `barTolerance`; otherwise it calls `setVisibleRange`.
- **On mount:** the chart follows `mountAction`.
- **Per-panel toggle:** the Settings `Checkbox` "Sync crosshair and range with link group" (default on) is stored in C4 namespace `chart.link`, key = `ctx.panelId`, value `{"on":false}`. The key is stored only while the toggle is off and deleted when it is turned on.
- **S4:** only seconds and ranges travel on the bus, never prices or bars, so it is not a market-data cache.

#### 4.4.4 Indicator conventions (`chart/indicators/**`; A2, audit P-22)

**General rules.**
- Inputs and outputs are `Float64Array`s of equal length, where index i = bar i. An output is `NaN` during the warm-up and wherever a needed input is missing.
- Indicators are computed over **all loaded bars** (not the visible range), so the warm-up consumes history. Panning and zooming never recompute.
- They recompute on a data or parameter change. On `GIP`/`GIP5` they also recompute on each rAF-coalesced forming-bar update. On W/M charts they run on the resampled bars.
- **Registry** (`indicators/registry.ts`): `{ id, label, pane: 'price' | 'own', needs: { hlc, volume }, params: [{ key, label, def, min, max, int }], outputs: [{ key, label, style: 'line' | 'histogram', color: <token name>, dashed? }], levels?, warmup(p) }`. The v1 registry has exactly these seven entries:

| id | Pane | Params (default, bounds) | Outputs | First non-`NaN` index on gap-free input | Definition |
|---|---|---|---|---|---|
| `SMA` | price | `n` 20, int 1–1000 | `sma` | n − 1 | Mean of the last n values; `NaN` when the window holds a `NaN`. |
| `EMA` | price | `n` 9, int 1–1000 | `ema` | n − 1 | k = 2/(n+1). The seed is the mean of the first n non-missing values, and leading `NaN`s are skipped, so EMA can smooth another indicator. After the seed, `e = x·k + e·(1−k)`. A later `NaN` input gives `NaN` and leaves the state unchanged. |
| `BB` | price | `n` 20, int 2–500; `k` 2, real 0.1–10 (step 0.1) | `mid` (dashed), `upper`, `lower` | n − 1 | `mid = SMA(n)`. σ is the **population** standard deviation √(Σ(x − mid)²/n) over the same window. The bands are `mid ± k·σ`. |
| `VWAP` | price | — | `vwap` | first bar of a session with volume > 0 | Session VWAP of the typical price (H + L + C)/3: running Σ tp·v / Σ v, reset when the session key changes. The session key is the bar's exchange-local trading date (MIC time zone; 24 h markets use the UTC date). Rules below the table. |
| `Volume` | own | — | `volume` (histogram) | 0 | Raw volume. The fill is `--up-fill` when close ≥ open and `--down-fill` when close < open. With the open missing, the close is compared with the previous close; with both missing the fill is `--line`. `NaN` → whitespace. |
| `RSI` | own, levels 70 / 30 | `n` 14, int 2–500 | `rsi` | n | `d_i = x_i − x_{i−1}`, `NaN` when either value is missing or i = 0. Gain = max(d, 0), loss = max(−d, 0). Each is a Wilder average: the seed is the mean of the first n non-missing values, then `a = (a·(n−1) + x)/n`; a `NaN` input gives `NaN` and leaves the state unchanged. RSI = 100 − 100/(1 + G/L). When L = 0, RSI = 50 if G = 0, else 100. |
| `MACD` | own | `fast` 12, int 1–500; `slow` 26, int 2–500; `signal` 9, int 1–500; requires fast < slow | `hist` (histogram), `macd`, `signal` | line: slow − 1; signal and hist: slow + signal − 2 | line = EMA(fast) − EMA(slow). signal = EMA(signal) of the line; its leading `NaN`s are skipped, so the seed is the mean of the first `signal` line values. hist = line − signal. |

- **VWAP edge rules:**
  - A bar with a missing H/L/C or a missing or zero volume adds nothing, and shows the running value (`NaN` while Σv = 0).
  - A series without any volume > 0 gives all `NaN`.
  - On D/W/M the entry is disabled with the `Tooltip` "VWAP needs intraday bars".
- **Rejections:** MACD with fast ≥ slow is rejected with an inline statement. Template loading follows §4.4.

**Hand vectors** (exact; tolerance 1e-12 absolute; ∅ = `NaN`). C = [10, 11, 12, 11, 10, 11, 12, 13, 14, 13]:
- `SMA(3)` = [∅, ∅, 11, 34/3, 11, 32/3, 11, 12, 13, 40/3].
- `EMA(3)` = [∅, ∅, 11, 11, 21/2, 43/4, 91/8, 195/16, 419/32, 835/64].
- `BB(3, 2)`:
  - σ² = [∅, ∅, 2/3, 2/9, 2/3, 2/9, 2/3, 2/3, 2/3, 2/9];
  - upper[2] = 12.632993161855 and lower[2] = 9.367006838145;
  - upper[3] = 12.276142374915 and lower[3] = 10.390524291751.
- `RSI(3)` = [∅, ∅, ∅, 200/3, 400/9, 1700/27, 6100/81, 20300/243, 64900/729, 129800/2187].
- `MACD(2, 4, 2)`:
  - line = [∅, ∅, ∅, 1/6, −19/90, 49/1350, 6941/20250, 175969/303750, 3366221/4556250, 20983489/68343750];
  - signal = [∅, ∅, ∅, ∅, −1/45, 34/2025, 7111/30375, 70508/151875, 4423841/6834375, 43102694/102515625];
  - hist = [∅, ∅, ∅, ∅, −17/90, 79/4050, 6601/60750, 11651/101250, 1250981/13668750, −23254921/205031250].
- **Gaps:** Cn = [10, 11, 12, ∅, 10, 11, 12, 13].
  - `SMA(3)` = [∅, ∅, 11, ∅, ∅, ∅, 11, 12].
  - `EMA(3)` = [∅, ∅, 11, ∅, 21/2, 43/4, 91/8, 195/16].
  - `RSI(2)` = [∅, ∅, 100, ∅, ∅, 100, 100, 100]: the 12 → 10 drop across the gap is not a change. An implementation that reads a missing value as 0, or that bridges the gap, fails these vectors.
- **RSI edge cases:** flat [5, 5, 5, 5, 5] with n = 3 → [∅, ∅, ∅, 50, 50]; rising [1, 2, 3, 4, 5] with n = 3 → [∅, ∅, ∅, 100, 100].
- **VWAP:** H = [11, 12, 13, 12, 11], L = [9, 10, 11, 10, 9], C = [10, 11, 12, 11, 10], V = [100, 200, ∅, 100, 0], session = [d1, d1, d1, d2, d2] → [10, 32/3, 32/3, 11, 11]. With every volume ∅ or 0 → all ∅.

**Parity fixture** (`__tests__/fixtures/indicator-golden.v1.json`; class "parity", Q6).
- **Source:** the cases are extracted from the PersonalBB file `apps/desktop/tests/fixtures/indicator-golden.json` at commit `e54af688`. That file records the sha256 of the PersonalBB `indicators.ts`: `df0130e6c514624104d50bcd1514e99db44884759bb2bd3c75e5a83b39f0817a`.
- **Cases extracted:** `sma` n ∈ {5, 20, 50, 200}, `ema` n ∈ {9, 21, 200}, `rsi` n ∈ {2, 14}, `stdev` n = 20, `bollinger` (20, 2) and `macd` (12, 26, 9), for each of the series `walk`, `holed` and `volgap`, together with their inputs.
- **Provenance header:** the file carries `provenance: { source: "PersonalBB (owner's earlier project)", path, commit, source_sha256, extracted_utc, class: "parity", note: "not an independent reference; conventions re-derived independently by the Architect, worst relative error 8.9e-15" }`.
- **What the test does:**
  - It regenerates the inputs with the generator below and asserts that they equal the stored inputs.
  - It compares every output: `null` ↔ `NaN` exactly, otherwise |got − expected| ≤ 1e-9·max(1, |expected|).
  - It prints the number of values compared.
- **If the PersonalBB repository is not readable** on the implementer's machine, STOP and ask the Architect for the file. Never regenerate the expected values from the new code.
- **Input generator** (the owner's own PersonalBB test generator; deterministic on every machine):

```text
rng(seed): s = seed; next() = { s = (s * 48271) % 2147483647; return s / 2147483647 }
walk(n, seed, start = 30): c = start; for i in 0..n-1:
  o  = c * (1 + (r() - 0.5) * 0.02)
  c  = max(1, o * (1 + (r() - 0.5) * 0.05))
  hi = max(o, c) * (1 + r() * 0.015);  lo = min(o, c) * (1 - r() * 0.015)
  open = +o.toFixed(2); close = +c.toFixed(2); high = +hi.toFixed(2); low = +lo.toFixed(2)
  volume = Math.round(1e6 * (0.4 + r() * 1.2) * (r() < 0.05 ? 4 : 1))      // r() calls left to right
walk   = walk(320, 20261110)
holed  = walk(140, 7, 12); every field null at i in {3, 41, 42, 97};
         i in 60..79: open = high = low = close = 13, volume = 500000;
         i in 80..99 except 97: x = 13 + (i - 79) * 0.1; open = high = low = x; close = +x.toFixed(2)
volgap = walk(160, 99, 20); volume null at i in {5, 30, 31, 77, 120}; high and low null at i in {50, 90}
```

#### 4.4.5 Chart colours and theme (`chart/theme.ts`; A2, audit §7 lesson / P-69)

**`toChartColor(raw: string): string | null`.** The input is trimmed first.

| Input form | Output |
|---|---|
| `#rgb` | `#rrggbb` |
| `#rrggbb` | the same, lower-cased |
| `#rrggbbaa` | `rgba(r, g, b, a)` with a = aa/255 rounded to 3 decimals |
| `rgb(…)` / `rgba(…)`, comma or space syntax (`rgb(r g b / a)`); integer channels 0–255; alpha 0–1 or 0–100 %, default 1 | `rgba(r, g, b, a)` |
| anything else (`color-mix(…)`, `var(…)`, `oklch(…)`, `hsl(…)`, named colours, `transparent`, out-of-range channels, empty) | `null` |

- Alpha is printed as `String(Math.round(a·1000)/1000)`.
- **Vectors:**

| Input | Output |
|---|---|
| `' #78AAFF '` | `#78aaff` |
| `#fff` | `#ffffff` |
| `#78aaff80` | `rgba(120, 170, 255, 0.502)` |
| `rgba(76, 195, 138, 0.16)` | `rgba(76, 195, 138, 0.16)` |
| `rgb(1 2 3 / 50%)` | `rgba(1, 2, 3, 0.5)` |
| `rgb(1, 2, 3)` | `rgba(1, 2, 3, 1)` |
| `color-mix(in srgb, #fff 10%, transparent)` | `null` |
| `var(--accent)` | `null` |
| `oklch(70% 0.1 250)` | `null` |
| `''` | `null` |
| `rgb(300, 0, 0)` | `null` |

**`readChartPalette()`.**
- It reads `--bg`, `--surface`, `--line`, `--text`, `--text-muted`, `--accent`, `--up`, `--down`, `--up-fill`, `--down-fill` and `--series-1..8` from `getComputedStyle(document.documentElement)`, through `toChartColor`.
- A token that normalises to `null` falls back: `--series-k` → `--accent`, `*-fill` → `--line`, others → `--text`. The chart logs one `warn` per token per mount through `getLogger`.
- If the fallback is also `null`, the chart passes no colour option for that role and shows the statement "Theme colours unavailable".
- Every colour given to any Lightweight Charts option, series or primitive (drawings and indicators included, their stored token names resolved here) comes from this module.

**Theme change.**
- Each chart (`G`/`GIP`/`GIP5` and the DES price card) listens for three triggers:
  - a `MutationObserver` on `<html>` attributes `class`, `style` and `data-theme`;
  - `matchMedia('(prefers-color-scheme: dark)')` `change`;
  - the `sentinel:themechange` event on `document` (cross-spec (a) in A2).
- On any trigger, once per rAF, the chart:
  - re-reads the palette;
  - calls `chart.applyOptions` and every `series.applyOptions`;
  - re-resolves the drawing and indicator token names;
  - requests a primitive redraw.
- A hidden panel only marks itself dirty and repaints on `setVisible(true)`. `unmount()` disconnects every observer and listener.
- `QM`'s Perspective theme is plain CSS variables (`core.css`) and needs no hook.

### 4.5 `QM` — Quote monitor (`qm/`, prototype `06-monitors-grid.html`, dense quote list)

- **Engine:** FINOS Perspective WASM in the shared SPEC-0020 M2 worker (`acquirePerspective()`, A3.2); `perspective-viewer` with the datagrid plugin, themed exclusively through CSS custom properties mapped to UI 2.0 tokens in `core.css` (`--surface` body, `--surface-2` header, 11 px uppercase headers at 40 %, 20 px rows, 7 % hairline row separators, no zebra, no cell borders, hover `--surface-2`, selection `--accent-dim` + 1 px accent left rule). No HTML `<table>` is created by pack code.
- **Arrow hand-off (A3.2):**
  - Coalesced Arrow `ArrayBuffer`s from `subscribeTopic` go, as received, to `table.update(buffer)` on a table of the leased client. Nothing is JSON-decoded and no row objects are built on the main thread.
  - The Perspective client copies each request into the shared worker (SPEC-0020 A3.1), so the buffer is not detached.
- **Toolbar:** list `Select` (named lists, namespace `qm.lists` via C4), add-security input (canonical FIGI, or a symbol through C5 `resolveIdentity`), `Segmented` `Quote` \| `Performance`, filter input.
- **Columns (Quote view, exact order):** `Symbol` · `Class` (chip text) · `Last` · `Net` · `%` · `Bid` · `Ask` · `Volume` · `Time` · freshness dot. Hidden but present: `figi`, `updated_utc`. **Performance view:** `Symbol` · `Last` · `%` · `5D %` · `1M %` · `YTD %` · `52W range` (position bar via the datagrid's bar style). `Net`/`%` use `prev_close`, and `5D %`/`1M %` use `close_5d`/`close_1m` (A3.3), from `mkt.session_ref` (§4.6).
- Up/down coloring via `--up`/`--down` text; value changes flash `--up-fill`/`--down-fill` for 240 ms (no neon).
- **Interaction:** row click → `ctx.onNavigateSymbol(figi, symbol)` (link-group sync with `DES`/`G`); double-click → C3 `openFunction('DES')`; `↑/↓` move selection, `Enter` = click, `Delete` removes the row from the current list, `/` focuses the filter.
- **States:** empty list → statement "**This list is empty.** Add a security with the field above."; per-row stale → row at `--text-faint`.
- **Grid engine unavailable (A3.4).** If `acquirePerspective()` rejects:
  - the grid area shows the statement "**Grid engine unavailable.** Other panels keep working; restart Sentinel to retry." and the toolbar is disabled;
  - no topic is subscribed, no `<table>` or other DOM grid replaces it, and nothing retries in a loop;
  - exactly one `log.warn("perspective engine unavailable", { panel })` is written, without the error text, and the rejection is handled (never unhandled);
  - `unmount()` still succeeds.
- **Missing values (A2):**
  - `Net`, `%`, `5D %`, `1M %`, `YTD %` and `52W range` without their reference value render `—`, never 0;
  - the change flash fires only when the old and the new value are both present and differ.

#### 4.5.1 Quote lists (`qm/lists/**`; pure; A2, audit P-49)

**Document.**
- C4 namespace `qm.lists`, key = list name; `localStorage` is used only as the C4 fallback of §4.1. Value: `{ v: 1, name, items: [{ figi, symbol }], cols: string[] | null }`, where `cols: null` means the default §4.5 order.
- The key `__order` holds the list names in display order. The first mount seeds one empty list named `MAIN`; in demo mode it holds the demo list instead.

**Names.**
- A name is trimmed, upper-cased and must match `^[A-Z0-9_-]{1,20}$`, otherwise the inline statement "Use 1–20 letters, digits, - or _." appears.
- A taken name becomes the first free name of the form `${base.slice(0, 20 − String(i).length − 1)}_${i}` for i = 2 … 499.
- **Vectors** (taken = {`W`, `W_2`, `ABCDEFGHIJKLMNOPQRST`}): `NEW` → `NEW`; `W` → `W_3`; `ABCDEFGHIJKLMNOPQRST` → `ABCDEFGHIJKLMNOPQR_2`.

**Items.**
- Items are canonical FIGIs only (D1), matching `^[B-DF-HJ-NP-TV-Z]{2}G[B-DF-HJ-NP-TV-Z0-9]{8}[0-9]$`.
- A duplicate FIGI is ignored. A list holds at most **500** items; the 501st gives the statement "This list is full (500 securities)."
- `symbol` is the display label captured when the item was added; it is refreshed from quote metadata.

**Paste** (the add-security input also accepts a pasted block).
- Tokens are split on whitespace, `,`, `;`, `"` and newlines, upper-cased and deduplicated, with at most 500 tokens per paste.
- The header words `TICKER`, `SYMBOL`, `NAME` and `FIGI` are dropped. A token must match `^[A-Z0-9^][A-Z0-9^=.&_-]{0,31}$`; anything else is dropped (e.g. `<SCRIPT>`).
- FIGIs are added directly. Other tokens are resolved through C5 `resolveIdentity`. Without C5, only FIGIs are accepted and the statement names the rest.
- Unresolved tokens are listed as "Not found: X, Y".

**Export and import** (Settings → list management).
- **Export** copies `{ "kind": "sentinel-quote-list", "v": 1, "at": "<ISO UTC>", "lists": [{ "name", "items", "cols" }] }` as 2-space JSON. It also offers a plain-text form: `QM @<NAME> <SYM1> <SYM2> …`, followed by a `# <col keys>` line when `cols` is not null.
- **Import** takes a paste field and accepts three forms:
  - that JSON, a bare JSON array of strings, or a single list object;
  - `QM @NAME …` lines, where each following `#` line sets the columns of the list above it;
  - otherwise, a loose token list named `IMPORT`.
- **Cleaning on import:**
  - names follow the name rules, and collisions take `_n`;
  - items follow the paste rules;
  - unknown column keys are dropped;
  - at most 100 lists are taken per import;
  - malformed JSON imports nothing and shows a statement.
- **Vectors:**
  - an exported file imports back to the same names, items and columns;
  - `QM @BANKS ITUB4 BBDC4 JPM` followed by `# last net` → one list `BANKS` with 3 tokens to resolve and the columns `last`, `net`;
  - `"ticker\npetr4, vale3; PETR4\n"` → one list `IMPORT` with the tokens [`PETR4`, `VALE3`];
  - `"{not json"` → nothing imported;
  - `""` → nothing imported.

**Columns.**
- Settings may hide and reorder the Quote view's columns. `Symbol` and `Last` cannot be hidden, and at most 14 unique keys are visible.
- Reordering uses `placeKey(keys, key, at)`: remove `key`, then insert it at `clamp(at, 0, length)`.
- **Vectors:** in (a, b, c), c → 0 gives (c, a, b) and a → 2 gives (b, c, a); in (a, b), a new x at 1 gives (a, x, b) and x at 99 gives (a, b, x); in (a), a → −3 gives (a).
- The visual acceptance uses the default order.

**Sort.**
- A header click cycles `descending → ascending → list order`. A click on another header starts at descending.
- Rows with a missing value stay last in both directions, and ties keep list order. The Perspective view implements this with a missing-flag expression column sorted first and a hidden list-index column sorted last.
- **Vector:** rows a = 2, b = ∅, c = 5, d = 2 → descending c, a, d, b; ascending a, d, c, b.

**Undo/redo** (per list; the state is name + items + cols as canonical JSON).
- `track(state)` does nothing when the state equals the current one. Otherwise it pushes the previous state to `past` (capped at 40) and clears `future`.
- `undo()` / `redo()` swap through the current state. Tracking the state just restored is not a change.
- **Vector:**
  - `track` 1, 1, 2, 3 → `undo()` = 2;
  - `track(2)` changes nothing and `canRedo` is true;
  - `undo()` = 1, then `undo()` = `null`, then `redo()` = 2;
  - `track(9)` → `canRedo` is false, and `undo()` = 2.
- `Ctrl+Z`, `Ctrl+Shift+Z` and `Ctrl+Y` are consumed only when focus is in the QM grid or toolbar (not in a text input) and the relevant stack is non-empty.

**`Time` column.**
- It shows exchange-local `HH:MM:SS` (24 h) when the quote's exchange-local date equals today's exchange-local date, else `MM/DD`. The clock is the demo instant in demo mode. A missing or unparseable time shows `—`.
- **Time zones** come from the pack-local `MIC_TZ` table (replaced later by `sentinel_core::calendar` from SPEC-0028 M2 once a serving path exists, cross-spec (d) in A2):

| MIC | Time zone |
|---|---|
| `XNYS`, `XNAS`, `ARCX`, `BATS`, `IEXG` | America/New_York |
| `BVMF` | America/Sao_Paulo |
| `XLON` | Europe/London |
| `XETR`, `XFRA` | Europe/Berlin |
| `XPAR` | Europe/Paris |
| `XAMS` | Europe/Amsterdam |
| `XTKS` | Asia/Tokyo |
| `XHKG` | Asia/Hong_Kong |
| crypto, FX, unknown MIC | UTC, with the cell `Tooltip` "UTC" |

- **Vectors** at 2026-12-07T15:45:01Z:

| MIC | Quote time | Shown |
|---|---|---|
| `XNYS` | 2026-12-07T15:44:59Z | `10:44:59` |
| `XNYS` | 2026-12-04T21:00:00Z | `12/04` |
| `XNYS` | 2026-12-07T03:00:00Z | `12/06` |
| `BVMF` | 2026-12-07T13:05:00Z | `10:05:00` |
| any | `null` | `—` |

### 4.6 Data sources, datasets & the DEMO adapter (`data/`)

Every input below is requested through `ctx.dataHub`. The dataset ids are the canonical C1 ids shared with SPEC-0021; the authoritative registry of dataset ids and Arrow schemas is frozen by SPEC-0011 A2 (§4.8.4 there). "SPEC-0006 follow-up" below means the proposed **reference & derived datasets serving Spec** (`fetch_dataset_arrow` in `src-tauri` plus the derived `mkt.*` datasets), which the Architect must commission before these inputs can go live; until then they run on the DEMO adapter.

| Input | Topic / query | Real source (v1 status) | Feeding Spec |
|---|---|---|---|
| Quote strip, QM rows, chart live bar | `market:quote:<FIGI>` | Finnhub WS (US, BYOK free key), Brapi (B3, 15-min delayed), EODHD delayed (BYOK) | SPEC-0007, SPEC-0004, SPEC-0010; live only after gap G1 |
| OHLCV history | `queryArrowBatch({ kind: 'ohlcv', … , interval })` | B3 COTAHIST (free EOD), Tiingo/EODHD EOD (BYOK), recorder | SPEC-0004, SPEC-0010, SPEC-0006 |
| `ref.profile` (name, website, address, CEO, description, employees, identifiers) | C1 dataset, key FIGI | SEC EDGAR submissions (name, address; free), CVM FCA/FRE (BR, free), GLEIF/OpenFIGI (identifiers); **description and CEO: EODHD Fundamentals (BYOK/premium)** | SPEC-0010 (+ amendment for EODHD Fundamentals) |
| `ref.snapshot` (float, holders %, valuation, dividend, beta, short) | C1 dataset, key FIGI | Derived from SEC XBRL / CVM facts × price (P/S, P/B, EV, EV/EBITDA, Trl P/E, shares, market cap; free); dividends from corporate actions (free); beta computed from OHLCV; **float, insiders %, institutions %, Fwd P/E, short interest: BYOK/premium (EODHD Fundamentals)** | SPEC-0010, SPEC-0004, derived-dataset service (future) |
| `est.eps` | C1 dataset, key FIGI | **BYOK/premium only** (EODHD Fundamentals earnings trend). No free source in `docs/architecture/01`. | SPEC-0010 amendment |
| `est.ratings` (per-firm actions) | C1 dataset, key FIGI | **BYOK/premium, not in v1.** No free or BYOK-tier source in `docs/architecture/01` provides per-firm, per-analyst actions; the table runs on DEMO data or shows its empty state. | none in v1 |
| `mkt.session_ref` (prev close, open, YTD base, 52W hi/lo; closes 5 and 21 sessions back, A3.3) | C1 dataset, key FIGI list or universe | derived from stored OHLCV | SPEC-0006 follow-up |

**DEMO adapter (`data/demo-hub.ts`):** `withDemoFallback(hub: DataHubClient, opts): DataHubClient`.
- It forwards every call to the real hub first. It serves a deterministic fixture **only** when (a) the hub is the mock (a `subscribeTopic` frame with `sourceProvider === 'mock'`, or `queryArrowBatch` resolving to a zero-length buffer) or (b) the real hub rejects the request as unknown or unsupported (`InvalidTopic`, unsupported query kind, `NotReady`).
- **Exception: the C2 interval rejection is re-thrown (A3.5).**
  - *Which rejection.* An `ohlcv` query carrying an `interval` other than `'1d'` that the hub rejects with `{ kind: 'not_ready', detail: { component: 'fetch_ohlcv_arrow.interval' } }` (SPEC-0011 §4.8.2).
  - *What happens.* The adapter never serves demo bars for it. It re-throws that rejection unchanged to the chart, which applies the §4.1 C2 fallback: `G` offers only `D`/`W`/`M`, with `W` and `M` aggregated client-side from daily bars.
  - *`GIP`.* `GIP` keeps its explicit DEMO history. It asks the adapter for it directly (`demoOhlcv(figi, '1m')` in `data/demo-hub.ts`), labelled "Demo data", and builds the live bar from quotes.
  - *Everything else.* Every other `NotReady` still falls back as in (b).
- **v0.1 live QM (owner, 2026-12-09).** Outside demo mode (frozen workspace or mock hub), `QM` no longer takes rule (b): it subscribes and reads `mkt.session_ref` on the real hub only, so no demo quote or reference stands in for a live row. A row whose listing resolves reads its stored daily bars (`ohlcv`, split-adjusted with a raw fallback, `as_of` = now, D3) and shows the last stored session's close, its change against the stored session just before it (never a later bar), and its volume, with the `*` badge. It asks the host to sync each row once per mount (`request_ohlcv_sync`, at most 2 in flight per panel) and re-reads on `completed`/`fresh`. A row without stored bars keeps its missing cells, and a failed sync is named in the statement line with the shared plain-language mapping. Demo mode keeps its fixtures. The add field pairs a ticker with the exchange token right after it (`PETR4 B3`, `AAPL US`; the exchanges the v0.1 host routes) and resolves the pair with that exchange, through the C5 `resolveIdentity` the shell now passes to every widget on a real DataHub. The `Time` column of an EOD row shows the session date: the row is stamped at noon UTC of the session date for display, and its freshness keeps the bar's own time.
- Fixtures are Arrow IPC buffers built with `apache-arrow` from a seeded PRNG (`mulberry32`, seed = FNV-1a of `dataset|key`), anchored on the SPEC-0020 demo instant `2026-12-07T15:45:01Z` (NY 10:45:01). Two runs with the same seed produce byte-identical buffers.
- Demo live ticks: a seeded random walk at 2 Hz per subscribed topic, stopped by `setVisible(false)` and frozen when the URL carries `demo=1` (SPEC-0020 demo workspace) or the test flag `freeze=1`. In demo mode C4 state (drawings, templates, lists) is in-memory, seeded with the fixture's 3 `G` drawings (one trend line, one Fib retracement, one text note) under the scope key `<FIGI>|D|SplitAdjusted` (§4.4), and never persisted.
- Every demo-served input reports `{ code: '*', sourceProvider: 'demo', entitlementNote: 'Demo data: deterministic fixture, not market data' }`, and the widget calls `PanelHost.setDemoData(true)` (or renders the ui kit `DemoBadge` when there is no host) while any input is demo-served.
- Demo content uses real public tickers (e.g. NVDA, AVGO, PETR4) with made-up but plausible numbers, synthetic analyst firm names ("Firm A" … "Firm F") and synthetic analyst names ("Analyst 1" …), and never a real person's name.

---

## 5. Performance & RAM Budget

- **12-panel layout, 500 ticks/s coalesced into 16 ms Arrow batches (≈ 8.33 ticks/batch):** main-thread work per batch p95 **< 16.67 ms** (60 Hz hard gate); single focused `G`/`QM` target **< 8.33 ms**.
- **100,000-bar OHLCV in `G`:** Arrow decode **< 8.33 ms**; decode + `setData` **< 50 ms**.
- **Drawings:** 200 drawings on one chart: pan/zoom redraw p95 **< 8.33 ms**; hit-test **< 1 ms**; persistence serialize **< 2 ms**.
- **Indicators:** SMA/EMA/RSI/MACD/Bollinger/VWAP/Volume over 100,000 bars **< 10 ms** each.
- **Chart core (A2):** `resampleBars` of 100,000 daily bars to `W` **< 10 ms**. One crosshair message to 11 linked charts (hub delivery plus each receiver's index lookup, excluding the Lightweight Charts paint) **< 1 ms**. Theme repaint of 12 charts holding 200 drawings each **< 16.67 ms** main-thread (one frame).
- **QM lists (A2):** parsing an import or paste of 500 tokens **< 5 ms**, excluding `resolveIdentity`.
- **DES:** first meaningful render from cached fixtures **< 50 ms**; quote-strip update **< 0.5 ms**.
- **Perspective worker RAM:** **≤ 140 MB** for 10,000 streaming quote rows.
- **Leaks:** zero monotonic growth of listeners, DOM nodes, chart instances or worker views across 20 mount/unmount cycles of each widget.
- **Anti-regression:** recorded metrics MUST NOT regress by more than **+10 %**.

---

## 6. Deterministic Verification Commands

Run from the worktree root and paste literal outputs into `.sentinel/handoff.json`:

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
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx'} and '__tests__' not in p.parts and re.search(r'color-mix', p.read_text(encoding='utf-8'), re.I)]; assert not bad, f'COLOR_MIX:{bad}'; print('CORE_NO_COLOR_MIX_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/core').rglob('*') if p.is_file() and re.search(r'fincept|pw/lean|globalseries', p.read_text(encoding='utf-8', errors='ignore'), re.I)]; assert not bad, f'PROVENANCE:{bad}'; print('CORE_PROVENANCE_OK')"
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
- [ ] QM runs Perspective on the shared SPEC-0020 M2 engine (A3.2): exactly one `acquirePerspective()` lease per mounted QM, released on `unmount()`, and zero `new Worker` calls in pack code. QM passes each Arrow `ArrayBuffer` to `table.update` unchanged (spy), creates zero `<table>` elements in pack code, shows the exact §4.5 column sets, and row click calls `onNavigateSymbol`.
- [ ] DEMO adapter: serves fixtures only under the §4.6 conditions (tested with a fake real hub that serves one dataset and rejects another); same seed ⇒ byte-identical Arrow buffers; demo inputs report `sourceProvider: 'demo'` and call `PanelHost.setDemoData(true)` (or render `DemoBadge` without a host); `demo=1` or `freeze=1` stops ticks; demo-mode drawings never touch `localStorage`.
- [ ] **C2 interval rejection (A3.5):** a fake real hub rejects an `ohlcv` query with `interval: '5m'` with `{ kind: 'not_ready', detail: { component: 'fetch_ohlcv_arrow.interval' } }`. The test proves that:
  - `withDemoFallback` re-throws it unchanged and serves no demo bars for it;
  - `G` then offers exactly the intervals `D`, `W` and `M`, with no intraday option;
  - `GIP` shows its explicit `demoOhlcv` history with the "Demo data" label;
  - a `not_ready` with any other `component` still falls back to demo.
- [ ] `setVisible(false)` stops rAF loops, DEMO ticks and redraws (fake timers + rAF spy); 20 mount/unmount cycles per widget leave zero listener, DOM-node, chart or worker-view growth and every topic unsubscribed.
- [ ] `perf/frame_budget.test.ts` (12 panels: QM, G, GIP, DES; 500 ticks/s in 16 ms batches; initial 100,000-bar load) passes with main-thread p95 **< 16.67 ms** and emits `webview_frame_p95_ms` and `arrow_ipc_100k_ms` for the handoff.
- [ ] **Grid engine unavailable (A3.4):** with `acquirePerspective()` stubbed to reject, QM:
  - mounts and shows exactly the §4.5 statement;
  - subscribes no topic and creates no `<table>`;
  - logs one warning without the error text and raises no unhandled rejection;
  - unmounts cleanly.
- [ ] **Missing values (A2, §4.4.1):** an Arrow OHLCV fixture with nulls at rows 3 and 41 (all columns) and a null volume at row 5 yields `NaN` at exactly those indices of the typed arrays and never 0. The `setData` payload (spied) holds whitespace items at those times. The CSV export has empty fields there. The legend shows `—`. A close-only fixture opens as `Line` with the candle types disabled.
- [ ] **Chart core (A2, §4.4.1):**
  - `resampleBars` reproduces the W and M vectors exactly, including ∅ (`NaN`), volume 16 and `lastTime`;
  - every `periodKey` vector passes, and a non-ascending input throws `RangeError`;
  - `joinAsOf` and `joinFlow` reproduce their vectors;
  - no module outside `chart/core/**` and `__tests__/**` imports `core/join.ts` (asserted by a test that scans the imports);
  - `minorUnit` matches its table, and DES shows `Market Cap` in compact form (`23.45M GBP`) for the `GBp` fixture, with the exact value 23,450,000 GBP and the conversion in its tooltip.
- [ ] **Drawing model (A2, §4.4.2):**
  - the `logicalOf`/`timeOf` vectors (13/3, 126/11, 11/7) hold to 1e-12, and round trips hold to 1e-6 s;
  - the bar-index move vector lands on Mon 2026-11-09;
  - a horizontal line keeps its `t` when dragged, and rectangle handles 2/3 give the stated corners;
  - magnet `Weak` snaps at 8 px and not at 9 px, `Strong` always snaps, and a snapped point takes the bar's exact time;
  - the retracement vector (200 … 100) and the extension formula hold, and the measure (Δ 21, 21.00 %, 730.5 d) and `toEdge` (90, 5) vectors pass;
  - hit-testing respects the 6 px and 5 px radii and handle precedence;
  - a locked drawing ignores move and delete, and "Remove all" reports the locked count.
- [ ] **Drawing scope and undo (A2):**
  - drawings saved on `D` reload after D → W → D and are absent on `1m` (scope `I`, which has its own set); switching `Split adj.` → `Raw` loads the `Raw` set, and the keys are exactly `<FIGI>|D|SplitAdjusted` and `<FIGI>|D|Raw`;
  - undo: the A → B → C vector passes; a 30-event drag pushes exactly one entry and a click without movement pushes none; the 101st push drops the oldest; changing the security clears both stacks.
- [ ] **Linked charts (A2, §4.4.3):**
  - every `nearestIndex`, `nearestWithin`, `clampRange`, `barTolerance`, `dayMid` and `mountAction` vector passes;
  - hub semantics: no echo to the sender; `None` members are isolated from each other; a disabled member neither sends nor receives and does not move `lastRange`; a group change takes effect on the next message; a receiver that re-publishes is dropped (each peer receives once); a throwing handler releases the guard (the second publish also throws rather than being dropped); `leave()` is idempotent;
  - with 3 `G` mounts in groups A, A and B on stubbed charts: a crosshair move on #1 calls `setCrosshairPosition` on #2 only; leaving calls `clearCrosshairPosition`; a daily chart receiving an intraday time of 2024-03-05 13:00Z selects the 2024-03-05 bar; a range applied from the hub is not re-published;
  - turning the Link toggle off writes `{"on":false}` under `chart.link`/`panelId`, and turning it on deletes the key.
- [ ] **Indicators (A2, §4.4.4):**
  - the registry has exactly `SMA`, `EMA`, `BB`, `VWAP`, `Volume`, `RSI`, `MACD`, with the §4.4.4 defaults, bounds and warm-ups (asserted per entry on a gap-free series);
  - every hand vector matches within 1e-12, with `NaN` exactly where ∅ is listed; the gap vectors, the RSI flat (50) and rising (100) cases, and the VWAP vector with its all-∅ case all pass;
  - MACD with fast ≥ slow is rejected; template loading clamps an out-of-range `n` and drops an unknown id with a statement; VWAP is disabled on D/W/M.
- [ ] **Indicator parity (A2):** `__tests__/fixtures/indicator-golden.v1.json` exists with the provenance header of §4.4.4. The regenerated `walk`/`holed`/`volgap` inputs equal the stored inputs. Every stored output of the 12 extracted cases × 3 series matches within 1e-9 relative, with `null` ↔ `NaN` exact. The test output states the number of values compared, which must be > 7,000.
- [ ] **Chart colours and theme (A2, §4.4.5):**
  - every `toChartColor` vector passes;
  - across the chart test suite, every colour passed to `createChart`, `applyOptions`, `addSeries` or a primitive (spied) matches `^#[0-9a-f]{6}$` or `^rgba\(\d{1,3}, \d{1,3}, \d{1,3}, (0|1|0?\.\d{1,3})\)$`;
  - a token set to `color-mix(in srgb, …)` falls back to its fallback token with exactly one `warn`;
  - changing `--up` and mutating `<html>`'s `class` produces `applyOptions` calls with the new colour within one rAF; a hidden chart repaints only on `setVisible(true)`; there are zero calls after `unmount()`; dispatching `sentinel:themechange` also triggers a repaint.
- [ ] **QM lists (A2, §4.5.1):**
  - name validation and the `freeName` vectors pass;
  - the 501st item is refused with the statement, and a duplicate FIGI is ignored;
  - the FIGI regex accepts a valid FIGI and rejects `<SCRIPT>`, the empty string and a 13-character string;
  - the paste and import vectors pass (JSON round trip, `QM @` text with `#` columns, loose list → `IMPORT`, malformed and empty → nothing, more than 100 lists cut to 100);
  - the `placeKey`, sort (c, a, d, b / a, d, c, b) and undo vectors pass, and the QM undo keys are consumed only under the §4.5.1 conditions (spy on a document-level listener);
  - every `Time` vector passes; a missing reference shows `—`; no flash fires when either value is missing.
- [ ] `CORE_NO_COLOR_MIX_OK` and `CORE_PROVENANCE_OK` (§6) print in the handoff.
- [ ] **Visual (DES):** `docs/screenshots/ui-2.0/spec-0008/01-des-1920x1080.png` exists, captured per §6 (compared against `docs/design/ui-2.0/screens/04-des.html` at 1920×1080 for: all §4.3 regions present in the same arrangement, column/row order, 20 px rows, 12 px data, 11 px uppercase labels, tokens only, no monospace, "Demo data" label).
- [ ] **Visual (G):** `02-g-1920x1080.png` exists, captured per §6 (compared against `05-chart.html`: left toolbar, top bar, last-price axis tag and three seeded drawings visible).
- [ ] **Visual (QM):** `03-qm-1920x1080.png` exists, captured per §6 (compared against the dense quote list in `06-monitors-grid.html`).
- [ ] **Visual (GIP):** `04-gip-1920x1080.png` exists, captured per §6 (compared against `05-chart.html` in intraday mode: same chrome, 1-minute bars, session break).
- [ ] Every §6 command exits `0` and its literal output is in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` lists only `apps/desktop/src/widgets/core/**` and `docs/screenshots/ui-2.0/spec-0008/**`.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

**Stage-gate process checks (Architect and reviewer, outside the offline acceptance run).** These block the merge but are not §7 test criteria:
- The branch was pushed with a draft PR from the start, CI is green on the PR, and the review was done on the PR diff; the §6 outputs and all four PNGs are in the PR description.
- For each of the four captures (DES, G, QM, GIP) the reviewer opens it next to its prototype at 1920×1080 and records PASS, or the exact deviations, in the PR review against the checklist in the matching visual item above.

---

## 8. Open Questions (human owner)

- **Q1 — DEMO adapter in release builds.** *Recommendation:* keep it on in v1 builds (every demo input is badged and reports `sourceProvider: 'demo'`), with a Settings switch to hide demo-served panels once providers land. **Decided (owner, 2026-12-09):** as recommended; the demo adapter stays on in release builds, always badged.
- **Q2 — Per-firm analyst ratings.** No free source exists. *Recommendation:* ship the table on DEMO data now and revisit when a BYOK vendor with an upgrades/downgrades endpoint is approved. **Decided (owner, 2026-12-09):** as recommended; analyst ratings stay on DEMO data until a BYOK vendor is approved.
- **Q3 — Lightweight Charts attribution.** *Recommendation:* disable the in-chart logo (`attributionLogo: false`) and carry the Apache-2.0 NOTICE and attribution link in the app's third-party notices (SPEC-0020), consistent with the "no third-party logos in chrome" rule. **Decided (owner, 2026-12-09):** as recommended; `attributionLogo: false`, with the NOTICE in the third-party notices.
- **Q4 — Who adds the widget npm dependencies.** `lightweight-charts`, `@perspective-dev/*` *(A3.1; formerly `@finos/perspective*`)* and `apache-arrow` are declared by no Spec today. *Recommendation:* one Architect chore commit on `main` before Wave 4 (exact versions, licenses checked, lockfile refreshed), shared with SPEC-0021 Q8, so neither widget pack touches `package.json`. **Decided (owner, 2026-12-09):** as recommended; the npm chore is done as PR #57.
- **Q5 — Drawing scope (A2).** PersonalBB kept date and intraday drawings apart. A price anchor also differs between `Raw` and adjusted series after a split or dividend. *Recommendation:* scope drawings by FIGI × `D`/`I` × adjustment mode (§4.4); switching mode shows that mode's set. The alternative (one set per FIGI, re-priced through the adjustment factors) needs SPEC-0006 factors on the client and is deferred. The default chart mode `Split adj.` is taken from the title-suffix example; confirm it. **Decided (owner, 2026-12-09):** as recommended; drawings are scoped per FIGI × `D`/`I` × adjustment mode, and the default `Split adj.` is confirmed.
- **Q6 — Indicator reference values (A2).** The PersonalBB golden file is self-generated: it proves parity, not correctness. The audit suggests regenerating it against TA-Lib (BSD-3).
  - The Architect's independent rational re-implementation agrees with it to 8.9e-15, and the hand vectors of §4.4.4 are independent.
  - *Recommendation:* ship hand vectors + the PersonalBB parity fixture now. Add a TA-Lib comparison as an offline test oracle when the Python side lands (SPEC-0015 / SPEC-0022). Use TA-Lib only as a test tool, never as a runtime dependency. Compare only after the warm-up, because TA-Lib aligns the seeds of the fast and slow MACD averages and its early values may differ. **Decided (owner, 2026-12-09):** as recommended; hand vectors plus the parity fixture now, TA-Lib later as an offline oracle only.
- **Q7 — Link bus location (A2).** The crosshair/range hub is pack-local, because a pack may not import the shell or another pack. *Recommendation:* keep it pack-local in v1. Move it to a SPEC-0020 shell service, exposed through a SPEC-0011 contract item, when a second pack (SPEC-0021 `GRID`) needs to join. **Decided (owner, 2026-12-09):** as recommended; a pack-local link bus in v1.
- **Q8 — Field joins without a consumer (A2).** P-26 lists them, but no v1 widget uses them. *Recommendation:* keep them as ~40 lines of tested primitives (no wiring) so the compare-overlay Spec starts from a verified rule. If the owner prefers zero unused code, drop §4.4.1 "Field joins" and the matching criterion. **Decided (owner, 2026-12-09):** as recommended; keep the tested field-join primitives.
- **Q9 — `WL` and shared lists (A2).** P-49 targets "WL/QM". The UI 2.0 launchpad prototype shows a `WL` "Performance map" panel, but no Spec registers `WL`, and SPEC-0021 keeps its own `grid.lists`. *Recommendation:* do not alias `WL` to `QM`. Assign `WL` (performance map) to SPEC-0021 by amendment, and have SPEC-0011 A2 freeze the §4.5.1 list document so `QM`, `GRID` and the `Watchlist` universes share one `qm.lists` store. **Decided (owner, 2026-12-09):** as recommended; `WL` is not aliased to `QM`, `WL` is assigned to SPEC-0021, and `QM`, `GRID` and the `Watchlist` universes share one `qm.lists` store.
