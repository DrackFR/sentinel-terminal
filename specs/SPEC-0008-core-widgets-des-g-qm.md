# SPEC-0008: Core Financial Widgets — DES, G/GIP (Lightweight Charts) & QM (FINOS Perspective WASM Worker)

- **Spec ID:** `SPEC-0008`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Claude Sonnet / Gemini Neon`
- **Model Routing (Reviewer):** `Codex`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0005`, `SPEC-0006`
- **Target Subsystem(s):** `apps/desktop/src/widgets`
- **Branch / Worktree Convention:** `feat/spec-0008-core-widgets-des-g-qm`
- **Architectural References:** `docs/architecture/02-engineering-governance-and-ui.md`, `apps/desktop/AGENTS.md`

---

## 1. Goal

Implement Sentinel's first three production financial terminal widgets inside `apps/desktop/src/widgets/`: **`DES`** (canonical entity & security description), **`G` / `GIP` / `GIP5`** (HTML5 Canvas candlesticks & intraday charts powered by **TradingView Lightweight Charts** over binary Apache Arrow IPC), and **`QM`** (streaming Quote Monitor powered by **FINOS Perspective WASM** inside a dedicated **Web Worker** fed zero-copy by Arrow IPC) — verified by an automated synthetic **500 ticks/sec** 12-panel frame-budget test enforcing **p95 `< 16.67 ms`**.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** files inside `apps/desktop/src/widgets/**` within an isolated Git Worktree. This Spec executes in parallel with `SPEC-0009` (`crates/sentinel-bquant/**`) and `SPEC-0010` (`crates/sentinel-providers/src/global/**`), plugging straight into the Wave-2 shell via `SPEC-0005`'s `import.meta.glob('../widgets/index.ts')` contract with **zero** edits outside `apps/desktop/src/widgets/**`.

### Authorized Paths (Closed List)
- `apps/desktop/src/widgets/**`
  - `apps/desktop/src/widgets/index.ts` *(exports `WIDGET_REGISTRATIONS` implementing `WidgetRegistration` from `../registry/contracts`)*
  - `apps/desktop/src/widgets/des/**`
  - `apps/desktop/src/widgets/chart/**` *(`G`, `GIP`, `GIP5`)*
  - `apps/desktop/src/widgets/qm/**` *(`QM` view + Perspective table adapter)*
  - `apps/desktop/src/widgets/workers/**` *(dedicated FINOS Perspective WASM Web Worker)*
  - `apps/desktop/src/widgets/__tests__/**`
  - `apps/desktop/src/widgets/perf/**` *(500 tps / 12-panel `< 16.67 ms` frame-budget test harness)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `apps/desktop/package.json`, `apps/desktop/tsconfig.json`, `apps/desktop/index.html` *(UI dependencies `lightweight-charts`, `@finos/perspective`, `@finos/perspective-viewer`, `apache-arrow` are pre-declared prior to Wave 4 launch)*
- `apps/desktop/src/main.*`, `apps/desktop/src/styles/**`, `apps/desktop/src/shell/**`, `apps/desktop/src/command-bar/**`, `apps/desktop/src/registry/**`, `apps/desktop/src/telemetry/**`, `apps/desktop/src/ipc/**`
- `apps/desktop/src-tauri/**`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Modifying shell layout, tokens, command-bar logic, or `apps/desktop/src/ipc/**` (`SPEC-0005`, `SPEC-0006`).
- Modifying Rust backend crates (`sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-bquant`, `src-tauri`).
- Implementing remaining 78 terminal commands (e.g., `FA`, `OMON`, `OVD`, `SPLC`, `POLY`, `KALSHI`, `QNT`, `NASK`, `MATRIX`).
- Any direct `fetch()` or `WebSocket` calls to external vendors (Rules **S1**, **S4**) or rendering `QM` via HTML `<table>` / DOM rows (strictly forbidden by `apps/desktop/AGENTS.md` §4).

---

## 4. Contracts & Types

All widgets MUST strictly obey:
- **Rule S1 / S4:** Consume data exclusively through `WidgetMountContext.dataHub` (`DataHubClient` from `../registry/contracts.ts`), subscribing to canonical topics (`market:quote:<FIGI>`, `market:trade:<FIGI>`); zero parallel local caches and zero direct network calls.
- **Rule S3 / D4:** Receive all series/grids >1,000 rows as binary **Apache Arrow IPC** `ArrayBuffer` payloads (never JSON).
- **Rule D3:** Display explicit price adjustment selector (`Raw` / `SplitAdjusted` / `TotalReturn`) and `as_of_date` context on `G`/`GIP` charts.
- **Rule D5:** Report live freshness transitions (`A`, `L`, `S`/`STALE`, `*`) via `ctx.onFreshnessChange(...)`.
- **Design System & Telemetry (Rule S5):** Zero hardcoded hex/rgb colors in CSS/TS (read computed CSS custom properties from `tokens.css` at canvas/chart mount via `getComputedStyle(document.documentElement)`!), mandatory `font-variant-numeric: tabular-nums`, zero `console.log`.

### 4.1 Widget Registry Export (`apps/desktop/src/widgets/index.ts`)

Exports `WIDGET_REGISTRATIONS: readonly WidgetRegistration[]` covering canonical command codes:
- `['DES']`
- `['G', 'GIP', 'GIP5']`
- `['QM']`

Each widget implements clean lifecycle `mount(container, ctx) -> { unmount(), setVisible(visible) }`:
- Calling `setVisible(false)` MUST pause any `requestAnimationFrame` / chart redraw loops and suspend UI-side rendering work until `setVisible(true)`.
- Calling `unmount()` MUST unsubscribe all DataHub topics, dispose chart/Perspective instances, and release Worker memory cleanly.

### 4.2 `DES` — Security & Entity Description (`apps/desktop/src/widgets/des/`)

- Renders compact Obsidian & Brushed Silver high-density layout over `ctx.canonicalFigi`:
  1. **Canonical Identity Header ("Rosetta Stone"):** FIGI, GLEIF LEI (with explicit `"No reported parent (not proof of independence)"` badge when parent is absent), OpenData.org ID, ISIN/CNPJ/CIK, Exchange MIC, typed Asset Class badge, and OpenSanctions compliance indicator.
  2. **Key Market & Fundamental Snapshot:** Monospace `tabular-nums` grid (last price, daily change colored strictly via `--semantic-up`/`--semantic-down`, 52W range, volume, market cap).
  3. **Corporate Actions Timeline:** Chronological dated table of splits, dividends, JCP, and bonuses showing `ex_date`, `pay_date`, and `known_at` without mutating raw history.
  4. **Freshness & Source Provenance Footer:** Displays active provider name, timestamp UTC, and freshness badge (`A`/`L`/`S`/`*`).

### 4.3 `G` / `GIP` / `GIP5` — Financial Charting (`apps/desktop/src/widgets/chart/`)

- Powered by **TradingView Lightweight Charts** (HTML5 Canvas), reading every palette color (`--bg-panel`, `--text-secondary`, `--text-muted`, `--semantic-up`, `--semantic-down`, `--border-default`) dynamically from CSS tokens via `getComputedStyle`.
- **Arrow IPC Binary Ingestion (`arrow_ohlcv_adapter.ts`):**
  - Parses incoming binary **Apache Arrow IPC** `ArrayBuffer` (6×8B columns: `timestamp_ns`, `open`, `high`, `low`, `close`, `volume`) directly into typed numeric arrays with zero JSON intermediates.
  - `G`: Multi-year daily/weekly OHLCV candles with toolbar timeframe selectors (`1M`, `6M`, `1Y`, `5Y`, `MAX`) and mandatory adjustment toggle (`Raw`, `SplitAdjusted`, `TotalReturn`).
  - `GIP` / `GIP5`: 1-minute intraday session (1-day / 5-day) receiving live coalesced ticks from `market:quote:<FIGI>` via `ctx.dataHub.subscribeTopic`.
- Monospace `tabular-nums` OHLCV crosshair legend bar; responsive `ResizeObserver` synced cleanly to tiling layout resizes; full `chart.remove()` cleanup on `unmount()`.

### 4.4 `QM` — Quote Monitor (`apps/desktop/src/widgets/qm/` & `apps/desktop/src/widgets/workers/perspective.worker.ts`)

- Powered by **FINOS Perspective WASM** executing inside a **dedicated Web Worker** (`perspective.worker.ts`) — strictly zero HTML `<table>` streaming rows on the main thread.
- **Zero-Copy Worker Handoff:** Receives coalesced binary **Apache Arrow IPC** `ArrayBuffer` frames from `ctx.dataHub.subscribeTopic` and forwards them to the Perspective Worker using transferable `worker.postMessage({ type: 'arrow_update', buffer }, [buffer])` (zero byte copy on main thread).
- Displays canonical columns (`figi`, `symbol`, `asset_class`, `last`, `chg_pct`, `bid`, `ask`, `volume`, `freshness`, `updated_utc`) formatted with `tabular-nums`, semantic green/red change highlighting via tokens, sorting/filtering inside Perspective WASM, and row-click triggering `ctx.onNavigateSymbol(figi, symbol)` for ticker-group sync with `DES` and `G`.

### 4.5 Automated 500 tps / 12-Panel Frame-Budget Harness (`apps/desktop/src/widgets/perf/frame_budget.test.ts`)

- Mounts a synthetic 12-panel workspace configuration including `QM` (Perspective WASM Worker), `G` / `GIP` (Lightweight Charts), and `DES`.
- Feeds **500 synthetic ticks/sec** coalesced into 16 ms binary Arrow IPC batches (~8.33 ticks/batch) plus an initial 100,000-bar OHLCV Arrow IPC load into `G`.
- Records frame duration histogram (p50, p95, p99) and emits a structured JSON benchmark result compatible with `.sentinel/handoff.json` (`webview_frame_p95_ms`, `arrow_ipc_100k_ms`).

---

## 5. Performance & RAM Budget

- **12-panel layout under 500 tps coalesced Arrow IPC stream:** **p95 frame time < 16.67 ms (60Hz hard CI gate)**; single focused `G`/`QM` panel target **< 8.33 ms (120Hz)**.
- **100,000-bar OHLCV Arrow IPC decode in `G`:** Arrow decode **< 8.33 ms**; total decode + Lightweight Charts `setData` **< 50 ms**.
- **FINOS Perspective WASM Worker RAM:** **<= 140 MB** for 10,000 streaming quote rows (within Sentinel's 1,500 MB total app RAM ceiling).
- **Memory leak check:** Zero monotonic listener or DOM node growth across 20 repeated `mount()`/`unmount()` cycles.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.svelte','.css'} and '__tests__' not in p.parts and 'perf' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b', p.read_text(encoding='utf-8'))]; assert not bad, f'HARDCODED_HEX:{bad}'; print('WIDGET_TOKENS_ONLY_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets').rglob('*.ts*') if '__tests__' not in p.parts and 'perf' not in p.parts and re.search(r'\bconsole\.log\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, f'CONSOLE_LOG:{bad}'; print('WIDGET_NO_CONSOLE_LOG_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/qm').rglob('*') if p.is_file() and re.search(r'<table\b', p.read_text(encoding='utf-8'), re.I)]; assert not bad, f'DOM_TABLE_IN_QM:{bad}'; print('QM_NO_DOM_TABLE_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `apps/desktop/src/widgets/index.ts` exports valid `WidgetRegistration` entries for `DES`, `G`, `GIP`, `GIP5`, and `QM` conforming to `apps/desktop/src/registry/contracts.ts`.
- [ ] `DES` renders canonical entity IDs (`FIGI`, `LEI`, `OpenDataId`), corporate actions timeline, freshness badge, and non-independence warning when GLEIF parent is absent.
- [ ] `G` / `GIP` / `GIP5` render via **TradingView Lightweight Charts** (HTML5 Canvas) fed exclusively by binary **Apache Arrow IPC** buffers (100k-bar test passes with decode `< 8.33 ms`) with explicit `Raw`/`SplitAdjusted`/`TotalReturn` switcher.
- [ ] `QM` runs **FINOS Perspective WASM** inside a dedicated **Web Worker** receiving transferable Arrow IPC `ArrayBuffer` updates with **zero** HTML `<table>` rendering and functional click-to-sync ticker propagation.
- [ ] Automated 500 tps / 12-panel frame-budget test (`src/widgets/perf/frame_budget.test.ts`) passes with **p95 frame time < 16.67 ms** and zero unmount memory leaks across 20 mount/unmount cycles.
- [ ] Static scans verify **zero** hardcoded hex colors, **zero** `console.log`, and **zero** direct `fetch()`/`WebSocket` vendor calls in `apps/desktop/src/widgets/**`.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains **ONLY** files under `apps/desktop/src/widgets/**`.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
