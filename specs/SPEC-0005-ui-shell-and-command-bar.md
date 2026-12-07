# SPEC-0005: Tauri 2 WebView Shell, Obsidian & Brushed Silver Tokens, Tiling Layout & 82-Command Fuzzy Bar

- **Spec ID:** `SPEC-0005`
- **Status:** `Draft`
- **Execution Wave:** `Wave 2 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Claude Sonnet / Gemini Neon`
- **Model Routing (Reviewer):** `Codex`
- **Depends On:** `SPEC-0001`, `SPEC-0002`
- **Target Subsystem(s):** `apps/desktop` (WebView UI shell, design tokens, tiling workspace, freshness badges, command bar)
- **Branch / Worktree Convention:** `feat/spec-0005-ui-shell-and-command-bar`
- **Architectural References:** `docs/architecture/02-engineering-governance-and-ui.md`, `apps/desktop/AGENTS.md`

---

## 1. Goal

Deliver Sentinel's high-density WebView UI shell inside `apps/desktop/src/` built strictly on the **Obsidian & Brushed Silver** design system (`#000000`, `#07080A`, `#E6EAF0`, mandatory `tabular-nums`, zero hardcoded hex colors outside `tokens.css`): a keyboard-first tiling layout manager with 16:9 and 32:9 presets, standardized widget headers with Noda-style freshness badges (`A`, `L`, `S`/`STALE`, `*`), a universal command bar (`Ctrl+K` / `` ` `` / `§`) providing sub-8ms fuzzy search and grammar parsing over all **82 canonical commands** (mock backend adapter), and frozen TypeScript plugin contracts so Wave 3 (`src/ipc/**`) and Wave 4 (`src/widgets/**`) plug in without touching shell files.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0003` and `SPEC-0004`, and leaves `src/ipc/**`, `src/widgets/**`, and `src-tauri/**` completely untouched.

### Authorized Paths (Closed List)
- `apps/desktop/src/main.ts` *(or `.tsx` / `.svelte` matching the frontend framework finalized in `SPEC-0001`)*
- `apps/desktop/src/styles/**`
- `apps/desktop/src/shell/**`
- `apps/desktop/src/command-bar/**`
- `apps/desktop/src/registry/**`
- `apps/desktop/src/telemetry/**`
- `apps/desktop/src/__tests__/**`
- `apps/desktop/package.json` *(Amendment A1 — ONLY to add a `test` script and test-runner devDependencies)*
- `apps/desktop/package-lock.json` *(Amendment A1 — new npm lockfile for reproducible installs)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY)
- `apps/desktop/src/ipc/**` *(Reserved exclusively for `SPEC-0006`, Wave 3)*
- `apps/desktop/src-tauri/**` *(Reserved exclusively for `SPEC-0006`, Wave 3)*
- `apps/desktop/src/widgets/**` *(Reserved exclusively for `SPEC-0008`, Wave 4)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `apps/desktop/tsconfig.json`, `apps/desktop/index.html` *(bootstrapped in `SPEC-0001`)*
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Amendment A1 (2026-12-07, Architect — Wave 2 pre-flight):** Section 6 runs `npm --prefix apps/desktop run test`, but the SPEC-0001 `package.json` has no `test` script or test runner and was protected. This Spec may therefore add a `test` script plus permissively licensed (MIT/ISC/BSD/Apache-2.0) test devDependencies (e.g. `vitest` with `jsdom` or `happy-dom`, selected per file via `// @vitest-environment`) and commit `package-lock.json`. No other `package.json` changes; `tsconfig.json` stays protected (it already includes `vite/client` types for `import.meta.glob`).

> **Amendment A2 (2026-12-07, Architect — review round 1, frozen Wave 3–4 contracts):**
> - `ArrowQueryRequest` (left undefined above) is frozen in `registry/contracts.ts` as a discriminated union mirroring SPEC-0006's binary endpoints; `asOfUtc` is mandatory (Rule D3) and nanosecond bounds are `bigint` (i64 does not fit a JS `number`):
>   ```ts
>   export type PriceAdjustmentMode = 'Raw' | 'SplitAdjusted' | 'TotalReturn';
>   export interface OhlcvArrowQuery { readonly kind: 'ohlcv'; readonly figi: string; readonly startNs: bigint; readonly endNs: bigint; readonly mode: PriceAdjustmentMode; readonly asOfUtc: string; }
>   export interface MacroPitArrowQuery { readonly kind: 'macro_pit'; readonly seriesId: string; readonly asOfUtc: string; readonly includePreliminary: boolean; }
>   export type ArrowQueryRequest = OhlcvArrowQuery | MacroPitArrowQuery;
>   ```
> - `WidgetMountContext` gains `invokedCode: string`: the code exactly as typed (uppercase alias preserved, e.g. `GIP5`), while `commandCode` stays canonical (`GIP`). Widget lookup tries `invokedCode` first, then `commandCode`, so registrations may list aliases (`['G','GIP','GIP5']`).
> - Exact plug-in exports discovered by `bootstrap.ts`: `src/ipc/index.ts` exports `createDataHubClient(): DataHubClient` (SPEC-0006); `src/widgets/index.ts` exports `WIDGET_REGISTRATIONS: readonly WidgetRegistration[]` (SPEC-0008 §4.1). A present module without the expected export is reported through telemetry and falls back to the mock/placeholder. Tests in `src/__tests__/**` MUST keep passing unchanged when those modules are added (test fallback with explicit empty module maps, never by asserting the files are absent).

---

## 3. Out of Scope

- Any Rust backend code, Tauri IPC handlers, `tauri-specta` bindings, DataHub broker, or Arrow IPC binary decoder (`SPEC-0006`, Wave 3).
- Concrete financial widgets (`DES`, `G`/`GIP`, `QM`), FINOS Perspective WASM Web Worker, or TradingView Lightweight Charts views (`SPEC-0008`, Wave 4).
- Any direct external `fetch()` or `WebSocket` calls from the browser/WebView to market data providers (strictly forbidden by Rules **S1** & **S4**).
- Standard HTML `<table>` rendering for streaming market data grids (strictly forbidden by `apps/desktop/AGENTS.md` §4).
- AI right-rail (`NASK`), `MATRIX` batch extraction UI, or Marimo iframe embedding (later waves).

---

## 4. Contracts & Types

### 4.1 Obsidian & Brushed Silver CSS Tokens (`apps/desktop/src/styles/tokens.css`)

Define CSS custom properties strictly matching `apps/desktop/AGENTS.md` §2 (zero diffuse box-shadows, zero decorative gradients, zero wasted margins):

| Category | CSS Variables | Exact Hex / Value |
| --- | --- | --- |
| Surfaces (Obsidian) | `--bg-canvas`, `--bg-panel`, `--bg-header`, `--bg-elevated` | `#000000`, `#07080A`, `#0E1116`, `#161B22` |
| Hairlines (1px) | `--border-default`, `--border-focus`, `--border-active-indicator` | `#1F242D`, `#384152`, `#C0C8D2` |
| Brushed Silver Text | `--text-primary`, `--text-secondary`, `--text-muted` | `#E6EAF0`, `#9AA4B2`, `#5C6675` |
| Strict Semantics | `--semantic-up`, `--semantic-down`, `--semantic-warn`, `--semantic-ai` | `#18C97E`, `#F2484B`, `#F5A524`, `#4CC9F0` |
| Typography | `--font-ui`, `--font-mono`, `--text-size-ui`, `--text-size-data`, `--line-height-data` | Geometric sans (`11–12px`), Monospace (`11–13px`, `line-height: 1.25`, `font-variant-numeric: tabular-nums`) |

- **Hard Static Lint Invariant:** Zero hardcoded `#RRGGBB`, `#RGB`, `rgb(...)`, or `hsl(...)` literals anywhere in `apps/desktop/src/**` outside `apps/desktop/src/styles/tokens.css` (and test files asserting token values).
- **Hard Production Telemetry Invariant (Rule S5):** Zero `console.log`, `console.debug`, or `console.info` calls anywhere in `apps/desktop/src/**`; route structured logs strictly through `apps/desktop/src/telemetry/logger.ts`.

### 4.2 Tiling Shell, Panel Chrome & Keyboard Ergonomics (`apps/desktop/src/shell/`)

- **Layout Manager:** Binary/grid tiling workspace supporting 16:9 (notebook) and 32:9 (ultrawide up to 12 panels) saved preset layouts, active panel focus indicator (`1px solid var(--border-focus)` + `1px` top/tab accent `var(--border-active-indicator)`), undo stack, and **ticker-group sync** (assigning panels to group `A`/`B`/`C`/`None` propagates canonical `figi`/`symbol` changes across same-group panels).
- **Mandatory Global Keyboard Shortcuts (`apps/desktop/AGENTS.md` §5):**
  - `` ` ``, `§`, or `Ctrl+K` (`Cmd+K` on macOS): open and focus the Universal Command Bar.
  - `Tab` / `Shift+Tab`: autocomplete segments inside Command Bar; cycle active panel focus outside Command Bar.
  - `Enter`: execute parsed command / open panel.
  - `Esc` (double-tap within 350 ms): close active panel (single `Esc` closes Command Bar overlay).
  - `Shift + ArrowKeys` / `Ctrl+Shift + ArrowKeys`: move or snap active panel to grid edges.
  - `Alt/Option + ArrowKeys` (+ `Shift`): incrementally resize active panel or expand to monitor edge.
  - `Ctrl/Cmd + Z`: undo last panel close or tiling layout change.
  - `Ctrl + Alt/Option + ↑/↓`: adjust top command-bar scale step.
  - `F1`: open contextual `HELP` modal for active panel; clickable **Pinned Pills** row in top bar for instant command launch.

### 4.3 Freshness Badge Component (`apps/desktop/src/shell/FreshnessBadge.*` — Rule D5)

```ts
export type FreshnessCode = 'A' | 'L' | 'S' | 'STALE' | '*';

export interface FreshnessMeta {
  code: FreshnessCode;
  sourceProvider: string;
  updatedAtUtc: string;
  entitlementNote?: string;
}
```

- Every panel header renders a compact monospace `tabular-nums` freshness badge using strictly design tokens:
  - `A` (`< 1 min`): `var(--semantic-up)`
  - `L` (`1–20 min`): `var(--text-primary)`
  - `S` / `STALE` (obsolete): `var(--semantic-warn)`
  - `*` (delayed/EOD): `var(--semantic-warn)`

### 4.4 Universal Command Bar & 82-Command Mock Catalog (`apps/desktop/src/command-bar/`)

- Encodes all **82 canonical commands across 7 domains** (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`, identical to `SPEC-0001` §4.4 & `SPEC-0002` §4.6) plus documented aliases (`OWN`, `DIV`, `GIP5`, `MOV`, `HMAP`, `ECO`, `VOMON`, `FXIP`, `FXG`, `CO`, `PERP`, `CALL`, `PRTU`) and semantic search keywords (e.g., `fomc -> MECO`, `jupyter -> QNT`, `vault -> KEYS`).
- Supports all **12 typed asset classes** (`EQ`, `ETF`, `IDX`, `CUR`, `CMD`, `FUT`, `BND`, `CC`, `PERP`, `OPT`, `PM`, `MAC`) with Noda-style contextual discovery (entering `AAPL EQ` prioritizes equity-applicable widgets and filters out FX/macro-only views).
- Parses canonical grammar: `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`, dot-commands (`.CMD`), and AI prefix (`?` / `/`).
- Executes commands against a deterministic **mock catalog/dispatcher** in Wave 2, opening placeholder panels displaying parsed command context, canonical FIGI placeholder, and freshness badge until Wave 3/4 modules are registered.

### 4.5 Frozen Wave 3 & Wave 4 Extension Contracts (`apps/desktop/src/registry/contracts.ts`)

To guarantee **zero file collisions** with `SPEC-0006` (`src/ipc/**`) and `SPEC-0008` (`src/widgets/**`):

```ts
export interface DataHubClient {
  subscribeTopic(topic: string, onArrowBatch: (buffer: ArrayBuffer, meta: FreshnessMeta) => void): Promise<() => Promise<void>>;
  queryArrowBatch(request: ArrowQueryRequest): Promise<ArrayBuffer>;
  executeControlCommand<TRes>(name: string, payload: unknown): Promise<TRes>;
}

export interface WidgetMountContext {
  panelId: string;
  commandCode: string;
  canonicalFigi?: string;
  symbolDisplay?: string;
  modifier?: string;
  tickerGroup: string;
  dataHub: DataHubClient;
  onFreshnessChange: (meta: FreshnessMeta) => void;
  onNavigateSymbol: (figi: string, symbolDisplay: string) => void;
}

export interface WidgetRegistration {
  codes: readonly string[]; // e.g., ['G', 'GIP', 'GIP5']
  title: string;
  supportedAssetClasses: readonly string[];
  mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void };
}
```

- `apps/desktop/src/registry/bootstrap.ts` uses build-time optional module discovery (`import.meta.glob('../ipc/index.ts', { eager: true })` and `import.meta.glob('../widgets/index.ts', { eager: true })`) with clean fallback to the Wave-2 mock `DataHubClient` and placeholder panel renderer whenever `src/ipc/index.ts` or `src/widgets/index.ts` are absent. Waves 3 and 4 plug straight in with zero edits to `apps/desktop/src/shell/**`, `command-bar/**`, `registry/**`, or `main.*`.

---

## 5. Performance & RAM Budget

- **Command bar fuzzy search** across all 82 commands + 1,000 mock symbols: **p95 < 8.0 ms** per keystroke.
- **Tiling shell reflow / focus switch** across 12 open placeholder panels: **< 8.33 ms** (120Hz frame ceiling).
- **Static CSS/JS hygiene:** zero hardcoded hex colors outside `tokens.css`; zero `console.log` calls; zero external CDN fonts/scripts.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root (and `apps/desktop` where applicable) and record literal outputs in `.sentinel/handoff.json`:

```bash
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.svelte','.css'} and p.name!='tokens.css' and '__tests__' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b', p.read_text(encoding='utf-8'))]; assert not bad, f'HARDCODED_HEX:{bad}'; print('TOKENS_ONLY_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.svelte'} and '__tests__' not in p.parts and re.search(r'\bconsole\.log\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, f'CONSOLE_LOG:{bad}'; print('NO_CONSOLE_LOG_OK')"
cargo check --workspace --all-targets
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `apps/desktop/src/styles/tokens.css` defines every exact Obsidian & Brushed Silver token (`#000000`, `#07080A`, `#0E1116`, `#161B22`, `#1F242D`, `#384152`, `#C0C8D2`, `#E6EAF0`, `#9AA4B2`, `#5C6675`, `#18C97E`, `#F2484B`, `#F5A524`, `#4CC9F0`) and `font-variant-numeric: tabular-nums`.
- [ ] Static verification confirms **zero** hardcoded hex colors outside `tokens.css`, **zero** `console.log` calls, and **zero** direct `fetch()`/`WebSocket` calls to market vendors inside `apps/desktop/src/**`.
- [ ] Unit/DOM tests verify the Command Bar opens on `Ctrl+K`, `` ` ``, and `§`, ranks fuzzy matches across all `82` unique canonical commands (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`) in `< 8 ms`, filters contextually by asset class, and parses `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`, `.CMD`, and `?`/`/`.
- [ ] Unit/DOM tests verify tiling panel open/focus/move/resize/double-`Esc`-close/`Ctrl+Z`-undo, 16:9 & 32:9 layout presets, ticker-group propagation, and all 4 freshness badge states (`A`, `L`, `S`/`STALE`, `*`).
- [ ] `apps/desktop/src/registry/contracts.ts` and `bootstrap.ts` compile cleanly without `src/ipc/**` or `src/widgets/**` existing and auto-wire when those modules are added in Waves 3–4.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`) and zero files under `src/ipc/**`, `src/widgets/**`, or `src-tauri/**`.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
