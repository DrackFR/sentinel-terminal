# Sentinel UI 2.0: static prototypes

These are high-fidelity static HTML prototypes for UI 2.0. They are the visual acceptance reference for SPEC-0020 and the widget Specs. The binding direction is in `DESIGN.md`, and the only allowed colors, fonts and sizes are in `tokens.css`.

## Files

| Path | What it is |
|---|---|
| `tokens.css` | Design tokens and the single source of truth. Loads the fonts from `./fonts/`. |
| `base.css` | Reusable component primitives, documented block by block (see its index). |
| `fonts/` | Self-hosted Inter, Inter Tight and Unbounded variable fonts (latin subset). `OFL.txt` holds the license and `README.md` the package versions. |
| `screens/*.html` | The prototype screens. Each one links `../tokens.css` and `../base.css` and adds screen-local CSS in a `<style>` block. |
| `png/*.png` | Headless Edge captures of each screen, under the same name. |

Every screen uses the full app chrome: the 32px titlebar with workspace tabs, then the 28px launchpad toolbar or a function tab row, then the content, then the 20px status bar. All data is illustrative, deterministic, and labeled "Demo data" in the bottom-right corner. There are no external URLs or CDNs.

## Screens

| Screen | Size | Shows |
|---|---|---|
| `00-components.html` | 1920×1080 | Kitchen sink of every `base.css` primitive. It covers panel anatomy with numbered callouts, the canvas with snap ghost and focus, toolbar/tabs/window controls, command line, status bar, Screens/Page menus, dense tables (group rows, selection, totals, inline ± bars, sparklines), the `.xs` table variant, heat ramp, key/value list, stat figures, statements, empty panel, buttons, inputs, selects, segmented controls, checkbox/radio/switch, chips/tags/keys, freshness badges, the demo tag, menu, tooltips, function tab row and tool row, command palette, chart primitives, series and link-group colors, the icon set, study panes, and the type scale. |
| `01-launchpad.html` | 1920×1080 | The "Launchpad: Credit PM" workspace (tabs: Credit PM, Macro, Brazil, +) with 9 panels: `G` intraday bars with bands/MA studies and Z-score, RSI and MACD sub-panes; `N` news feed; `BAS` broker activity table plus multi-line net-volume chart; `WEI` world indices (Americas/EMEA/APAC, 2D sparklines); `CRYP` crypto monitor with index strip, futures, crypto news and a hover tooltip; `GLCO` commodities with its Options menu open; `WL` performance map with heat cells; `ECO` economic calendar; and a floating Launchpad toolbar panel. |
| `02-launchpad-ultrawide.html` | 3440×1440 | A 32:9 "Cross-asset" launchpad with 12 panels (the apps/desktop cap): `GRID` 6×7 mini candlestick charts with pagination; `MOST` most-active list; `FX` cross-rate heat matrix; `G` chart; `N` intelligence feed with severity rows; `HMAP` sector treemap; `ECO`; `MOV` top gainers/losers tiles by asset class; `CRYP` (compact); `AI` assistant chat with citations and a contribution chart; and compact `WEI` and `GLCO`. The `ALRT` price-alert form is not a panel: it is a popover (the `.menu` primitive) anchored to the bell control in the `G` panel header. |
| `03-new-tab.html` | 1920×1080 | The New tab start page. It has a market-hours line, the Sentinel statement, a large command input with inline completion and syntax examples, 12 suggested functions, recent screens with layout thumbnails, pinned securities, a market snapshot (hero figures plus a grouped quote table), and a "For you" footer. |
| `23-rms-note.html` | 1920×1080 | `NOTE` (SPEC-0023 §4.4): editor toolbar (H1–H3, bold, italic, list, table, link, security tag, template, attach, AI assist), Markdown editor with split preview, front-matter strip and revision line. |
| `24-rms-journal.html` | 1920×1080 | `NVDA JRNL` (SPEC-0023): chronological feed of idea events, notes and verified extractions, with day separators and kind chips. |
| `25-rms-hub.html` | 1920×1080 | `RMS` hub (SPEC-0023 §4.12), tab row `Ideas \| Notebook \| Search \| Tearsheet \| Journal \| Reports \| Controls`. It opens on Reports (`png/25-rms-hub.png`). The `#controls` fragment opens Controls with the roles matrix, audit verification, retention/legal hold and bundles (`png/25-rms-hub-controls.png`). |
| `26-port-holdings.html` | 1920×1080 | `PRTU` holdings (SPEC-0024 §4.3/§4.10): portfolio header, Holdings tab, holdings grid with intraday P&L, Import CSV and the column-mapping preview. |
| `27-port-performance.html` | 1920×1080 | `PORT PERF` (SPEC-0024 Amendment item 4, PT-1): KPI strip (portfolio, benchmark and active return, volatility, Sharpe, max drawdown, as-of and D3 cutoffs), cumulative/active/drawdown charts from the shared return series, risk-adjusted metrics, drawdown episodes, period and calendar returns, definitions, and the coverage/insufficient-history states. |
| `28-port-var.html` | 1920×1080 | `PORT VAR` (item 5, PT-2): VaR/ES 95% and 99% at 1D and 10D, simulated loss distribution with tail markers, method comparison (historical, parametric normal, Cornish–Fisher, factor model; absolute and relative), components by bucket, the 250-session backtest with Kupiec POF, exceptions and data states. |
| `29-port-statistical-summary.html` | 1920×1080 | `PORT STAT` (item 6, PT-3): return, risk, distribution and relative statistics for portfolio, benchmark and active, the return histogram with percentiles, the percentile strip, the OLS returns scatter and rolling volatility, beta and tracking error. |
| `30-port-trend.html` | 1920×1080 | `PORT TREND` (item 7, PT-4): 12 month-end PIT points of active weight by sector, active statistical exposures (style rows gated as `DATASET_UNAVAILABLE`), TEV and beta history, characteristics and the per-point sample table with cached risk artifacts. |
| `31-port-intraday.html` | 1920×1080 | `PORT INTRA` (item 8, PT-5): live session P&L KPI strip with the coverage line, top/bottom contributors, contribution and return by bucket, the gated session P&L curve, the basis and D3 cutoffs with corporate actions, and the intraday Perspective grid. |

## Re-rendering

```sh
"C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars \
  --force-device-scale-factor=1 --window-size=1920,1080 --virtual-time-budget=3000 \
  --screenshot=<abs>/png/01-launchpad.png file:///<abs>/screens/01-launchpad.html
```

Use `--window-size=3440,1440` for the ultrawide screen. For the Controls capture of `25-rms-hub`, open `25-rms-hub.html#controls`. The capture flag hides real scrollbars, so screens draw a static `.fake-scroll` thumb where a panel would scroll.
