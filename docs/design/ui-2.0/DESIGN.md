# Sentinel UI 2.0: Design Direction

Architect, 2026-12-07. This document is binding for SPEC-0020 and for every widget Spec that comes after it.

## 0. Why this exists

The human owner rejected the SPEC-0005 visual layer ("Obsidian & Brushed Silver", JetBrains Mono, placeholder look).

UI 2.0 combines two things:

- **What a professional market terminal does.** Same density, same modular launchpad, same tabbed workspaces, and the same function layouts as the owner's reference screenshots.
- **How the terafab design reference looks and feels.** Its fonts, colors and philosophy.

Inspiration only. No third-party brand names, logos, wordmarks or copy appear anywhere in Sentinel, including welcome pages, attributions and sample data labels.

Tokens: `docs/design/ui-2.0/tokens.css`. It is the single source of truth, and SPEC-0020 copies it into `apps/desktop/src/styles/tokens.css`.

## 1. Philosophy

1. **Black ground, light that means something.** Everything sits on `#000`. Panels are `#0a0a0b` and are separated by 1px hairlines at 12% white. There are no shadows, no gradients and no glass blur. The only glow is the 5px accent halo on a live/focus dot.
2. **One accent.** `#78aaff` marks focus, selection, links, live state and AI provenance. Market up/down colors (`--up`, `--down`) are muted and appear only on data, never on chrome.
3. **Featherweight figures, quiet UI.** Headline numbers use Inter Tight 300 with negative tracking (e.g. a panel's hero stat at 28px). All UI and table data use Inter 400/500 with tabular figures. There is **no monospace font** in the app, and tickers and commands are Inter 500. Unbounded appears only in tiny code chips (`EQ`, `DES`, asset-class tags).
4. **Statements.** Empty states and section intros read as a white lead phrase followed by a dimmed continuation. Example: "**No positions yet.** Import a portfolio or add securities with the command line."
5. **Terminal density.** Data is 12px with 20px rows. Labels are 11px uppercase, tracked +0.06em, at 62% or 40%. Margins are 6–12px inside panels. A screen should hold as much information as the reference screenshots.
6. **Open lists, hairline tables.** Tables have no zebra striping and no cell borders. Rows sit on 7% hairlines, headers are 11px uppercase at 40%, and numbers are right-aligned. Hover goes to `--surface-2` and selection to `--accent-dim` with a 1px accent left rule.
7. **Corners and motion.** Radius is 2px everywhere, or 4px for media frames. Fades run 120–240ms on `cubic-bezier(.2,0,0,1)`. Nothing bounces or slides more than 4px.
8. **Inputs.** Hairline box, `--surface` fill, 62% text. On focus the border becomes `--accent-line` and the value turns white. Dropdowns, segmented controls and checkboxes use the same quiet language: checkbox checked = accent fill with a black tick.

## 2. Application chrome

### 2.1 Custom window titlebar (32px; native decorations off)

Left to right:

- **App mark:** "SENTINEL" in Inter Tight 300, 13px, +0.02em, white at 80%.
- **Workspace tabs.**
  - Each tab is 12px Inter 500, showing an optional function chip and the title. Inactive tabs are 62%. The active tab is white with a 1px accent underline and a glow dot when the tab is live.
  - Each tab has a close `×`. The `+` button opens a new tab (Ctrl+T).
  - Tabs can be dragged to reorder and can be renamed.
- **Drag region:** the free space.
- **Command line, centered:** 360–520px, hairline box, placeholder "Search functions, securities, commands" and a `Ctrl K` hint.
- **Status cluster:** market clock (local and UTC), connection dot (accent glow = live), and a notifications count.
- **Window controls:** Windows style, 46×32 each (minimize, maximize/restore, close). Glyphs are 10px hairline icons. Close hovers to `--down`.

### 2.2 Launchpad toolbar (28px, per tab)

From the left:

- Save screen
- Screens ▾ (saved layouts)
- + Add component (opens the function picker)
- Undo ↶ and Redo ↷
- Page ▾ (Page 1..n)
- Lock layout and Snap-to-grid toggles

From the right:

- Desktop/zoom
- Panel count

### 2.3 Launchpad canvas

Panels are free-floating and snap to an 8px grid. They can be dragged, resized from any edge, and maximized inside the tab.

- **Docking:** panels can be docked into tiles. Double-clicking the header toggles maximize.
- **Overlap:** allowed. The focused panel comes to the front.
- **Layout presets:** a 16:9 notebook and a 32:9 ultrawide.

### 2.4 Panel chrome (header 26px): the exact anatomy from the owner's reference (#09)

`[⠿ drag] [CODE chip] [Function title] ··· [security selector ▾] [⛓ link group] ····· [freshness] [≡ Options] [▢ maximize] [× close]`

- **Header surface:** the header is `--surface-2` with a 1px bottom hairline. A focused panel gets a `--line-strong` border and a 1px accent top rule.
- **Security selector:** a hairline box showing "WDOU1 Curncy ▾" style text (symbol plus yellow-key equivalent asset class, in 62% text). Typing in it re-targets the panel.
- **Link group:** a small colored square (`--link-a..d`). Panels in the same group follow each other's security.
- **Options menu:** export (CSV/PNG), settings, help (F1) and detach to a new window.
- **Function tabs:** many functions have a second row (22px) of tabs or segmented controls, like "Security view | Market view | Broker view". It uses the same tab style as the titlebar.

### 2.5 Status bar (20px)

Shows the panel count, the layout preset, DataHub throughput (ticks/s), memory, and the last error toast entry. All of it is 11px at 40%.

## 3. Screen inventory: owner reference → Sentinel function

The owner's reference screenshots are saved privately in the Architect scratchpad. They contain third-party branding, so they never enter git. Sentinel reproduces their **layout and information density** in the UI 2.0 visual language.

| # | Reference | Sentinel function | Layout notes |
|---|---|---|---|
| 01 | Equity description | `DES` | Top quote strip. Left column: name and asset chip, website, address/CEO, description with "See more", price chart card (1Y/Intraday tabs, G/N/CHAT shortcuts), Stats card (FA/EM/ANR shortcuts), EPS estimates grid, analyst ratings table with "Show all". Right rail: Snapshot key/value groups (Market info, Company stats, Valuation ratios, Dividend & yield, Risk & sentiment). |
| 02 | Ratio analysis | `RATIO` (new) | Controls row: period, regression, correlation, window. Panels: (1) dual-axis price of Y vs X with min/max markers; (2) ratio area chart; (3) rolling-correlation area chart; (4) returns scatter with regression line next to a stats table (β, α, Pearson R, R², std errors). |
| 03 | Chart grid + monitors | `GRID` (new), `MOST`/`MOV`, `TOP` | Mini-chart small multiples (6 × N) with search and pagination. Dense quote list. Market movers tiles with sparkline. News feed with severity rows. AI chat side rail. |
| 04 | Volatility surface | `OVD` | Tabs: Vol table / 3D surface / Term / Skew / Dividends / Prices. 3D WebGL surface, moneyness × term, with a color ramp (UI 2.0 heat ramp, not neon). |
| 05 | Supply chain | `SPLC` | Center company card. Suppliers fan in on the left, customers fan out on the right, peers below. Cards are color-coded by a chosen metric. Chart/Table toggle, as-of date, currency, filters. |
| 06 | Geo map | `MAP` | Dark vector map with point layers. Right rail: dataset browser with layer filters. Map/Table/Chart/News tabs. Draw tool. |
| 07–08 | Launchpad workspace | Shell (SPEC-0020) | Tabs plus multi-panel launchpad: chart with studies, news feed, broker activity, world indices `WEI`, crypto monitor `CRYP`, commodities `GLCO`, performance map. |
| 09 | Panel header | Shell (SPEC-0020) | See §2.4. |
| 10 | Central bank monitor | `CENB` (new) | Left nav tree (policy, members, operations, documents). Center: "Last decision / Next decision" key/value blocks, tabs (Events, News, Research, Speeches, Overview, All banks), news rows, forecast grid. Right: related functions list. Covers BCB/Fed/ECB from our official providers. |
| 11–12 | Relative rotation graph | `RRG` (new) | Four labeled quadrants (Improving / Leading / Weakening / Lagging) with soft quadrant fills and per-security tails or points. Right: security list with show/hide checkboxes. Controls: universe, benchmark, interval, period, tails on/off. |
| 13 | Backtesting | `BT` (new) | Strategy price chart with entry/exit markers, P&L sub-pane, indicator sub-pane. Right rail: statistics (trades, wins/losses, P&L, Sharpe, Sortino, max DD…). Menus: Alert / Parameter optimization / Multi-asset. |
| 14 | Market heatmap | `HMAP`/`IMAP` | Sector-grouped treemap sized by market cap or abs change and colored by % change (UI 2.0 heat ramp). Controls: index, size by, label, sectors show/hide, animate, update interval. |
| 15 | Chart with drawing tools | `G` | Left vertical drawing toolbar (cursor, trend line, channels, fib, shapes, text, measure, zoom). Top bar: interval, chart type, Indicators, undo/redo, save, fullscreen, snapshot. Last-price tag on the axis. |
| 16 | Idea pipeline | `RMS` → `IDEA` (new) | Grouped table by stage (Idea / WIP / Active / Invested) with collapsible group headers. Columns: ticker, name, last, stage chip, days in stage, px chg in stage, rec, px chg since rec, base PT, exp. return. |
| 17 | Document search | `RMS` → `DOCS` (new) | Notebook / Watchlist / Holdings … tabs. Search criteria with boolean query. Filter chips (synonyms, teams, owners, tags, industries, topics). Results table (title, security, matches, type). Create note / templates. |
| 18 | Tearsheet | `RMS` → `TEAR` (new) | Overview & internal recommendation, quant scores grid, ESG, valuation targets (base/bull/bear/consensus), investment thesis text, idea lifecycle chart with event markers, portfolio weight chart. Tabs: Summary / Notes / Factor model / Estimates / Peers / ESG. |
| 19 | Portfolio risk | `PORT` → Risk | Total active risk hero stat. Top contributors by factor group / classification / security with inline bars. Factor exposure table plus idiosyncratic table. |
| 20 | Attribution | `PORT` → Attribution | Outperformance hero, port vs bench bars, attribution effects with inline bars, top buckets, top/bottom contributors with bars. |
| 21 | Optimization | `PORT` → Optimize | Run / Tasks / Settings. Sections: Goals, Trade universes, Constraints, Security properties (editable grid). Tabs: Setup / Frontier / Backtest / Trades. |
| 22 | Scenarios | `PORT` → Scenarios | Scenario navigator. Grouped table by class with Port / Bmrk / Diff triplets for each historical scenario. |
| 23 | Attribution dashboard | `PORT` → Dashboard | Header KPIs (portfolio, benchmark and active return, allocation, selection). Left: parameter rail. Return distribution table, sector donut, attribution effect bars, top/bottom 5 tables. |

## 4. Prototype

The static, high-fidelity HTML prototypes live in `docs/design/ui-2.0/screens/*.html` and use only `tokens.css`, `base.css` and local fonts. They are the visual acceptance reference for SPEC-0020 and the widget Specs, and PNG captures sit next to them in `docs/design/ui-2.0/png/`.

Data in the prototypes is illustrative and labeled "Demo data".
