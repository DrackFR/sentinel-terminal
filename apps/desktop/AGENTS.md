# `apps/desktop` — Subsystem Rules

Inherits `/AGENTS.md`. This application owns the **Tauri 2** desktop shell, WebView UI, **Obsidian & Brushed Silver** design system, keyboard command bar, and high-density financial visualizations.

## 1. Layer Isolation & IPC (Rules S1, S2, S3, S4)

- **Zero direct networking or vendor imports:** Frontend code NEVER makes direct HTTP/WebSocket calls to external market providers and NEVER imports `sentinel-providers`.
- **Single DataHub subscription:** Panels subscribe exclusively to canonical DataHub topics (`market:quote:<FIGI>`, `macro:pit:<SERIES>`) and NEVER maintain parallel local caches.
- **Typed IPC:** Control commands MUST use **`tauri-specta`** generated TypeScript bindings.
- **Binary analytical streams:** Datasets exceeding **1,000 rows** MUST arrive via **Apache Arrow IPC**, never JSON.
- **Zero `console.log`:** Use structured telemetry; never log credentials (Rule S5).

## 2. Design System: "Obsidian & Brushed Silver"

No hardcoded hex colors in components—consume centralized CSS/theme tokens exclusively. Remove diffuse shadows, decorative gradients, wasted margins, and non-functional saturated colors:

- **Surfaces (Obsidian):** `#000000` (root canvas), `#07080A` (panel bg), `#0E1116` (widget header / row hover), `#161B22` (elevated panel / Command Palette).
- **Hairlines (1px):** `#1F242D` (default panel border), `#384152` (focused panel border), `#C0C8D2` (active tab/focus indicator).
- **Brushed Silver Text:** `#E6EAF0` (primary / critical values), `#9AA4B2` (secondary labels/headers), `#5C6675` (metadata & chart gridlines).
- **Strict Functional Semantics:** `#18C97E` (up/buy/bid), `#F2484B` (down/sell/ask), `#F5A524` (warning, delayed `*`, human checkpoint), `#4CC9F0` (AI cockpit & verified citations).
- **Typography:** Compact geometric sans-serif (11–12px) for labels; monospace (11–13px, `line-height: 1.25`) with **`font-variant-numeric: tabular-nums`** for all numbers, tickers, and commands.

## 3. Freshness Badges & Inline AI Provenance (Rule D5)

- Every data widget header MUST display its source freshness badge: `A` (green, <1 min), `L` (silver, 1–20 min), `S` / `STALE` (amber, obsolete), `*` (delayed/EOD).
- AI-presented numbers (`NASK` right-rail, `MATRIX`) MUST render clickable `#4CC9F0` provenance markers opening `CF`/`KPI_EXT` at the exact source page or showing the DuckDB SQL + `known_at` vintage. `MATRIX` promotions to `human_verified` require explicit human approval.

## 4. Specialized Rendering Engines & Performance Budgets

NEVER use standard HTML/DOM tables for streaming market data:

- **Streaming Grids, Heatmaps & Pivots** (`QM`, `EQS`, `MOST`, `HMAP`, `FA`, `OMON`): **FINOS Perspective WASM** inside a dedicated Web Worker fed directly by Arrow IPC batches.
- **2D Financial Charts** (`G`, `HMS`, `GG`, `BETA`, `GV`): **TradingView Lightweight Charts** (HTML5 Canvas) + lean Canvas (e.g., `uPlot`) for dense histograms (`HRH`) and long macro series.
- **3D & Complex Graphs** (`OVD`, `SPLC`, `MAP`): Isolated WebGL; MUST auto-pause rendering/timers when hidden.
- **Tick Coalescing:** Rust ring buffer flushes binary batches every **16 ms (60Hz)** or **8 ms (120Hz)** (~8.33 ticks/batch at 500 tps).
- **Hard CI Budgets (12 active ultrawide panels @ 500 tps):** p95 frame time **< 16.67 ms (60Hz)** (and **< 8.33 ms** on 120Hz critical screens); aggregate RAM (Rust + WebView + WASM) **< 1,500 MB** (projected ~1,097 MB); monitor Tauri bundle bloat (< 50 MB threshold).

## 5. Command Bar & Keyboard Ergonomics

- Grammar: `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`, `.CMD` (BQuant), `?` / `/` (AI Copilot).
- Global shortcuts: `` ` `` / `§` / `Ctrl+K` (command bar), `Tab`/`Shift+Tab` (autocomplete/panel focus), `Enter`/`Esc`×2 (open/close), `Shift+Arrows`/`Alt+Arrows` (move/snap/resize), `Ctrl/Cmd+Z` (undo layout), `Ctrl+Alt+↑/↓` (top-bar scale), `F1` (contextual `HELP`).
- Support flexible tiling + native Tauri pop-out windows with saved 16:9 and 32:9 profiles and ticker-group sync.
