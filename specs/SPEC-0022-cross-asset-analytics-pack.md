# SPEC-0022: Cross-Asset Analytics Pack — `RATIO`, Relative Rotation (`RRG`), `OVD`, `SPLC`, `MAP` & `BT` Widgets over Pure Rust Kernels

- **Spec ID:** `SPEC-0022`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 — Milestone M1 (Parallel: SPEC-0012 ∥ SPEC-0014 ∥ SPEC-0015 ∥ SPEC-0022, disjoint paths)`; `Milestone M2 (BT engine binding, one follow-up PR on this Spec after SPEC-0017 merges, Wave 6 merge train)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high)` or `Gemini 4 Neon`
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high)`, independent clean context (never the implementing session)
- **Depends On:** `SPEC-0003` (storage reads), `SPEC-0005` (frozen contracts), `SPEC-0006` (+ Amendment request XS-3), `SPEC-0011` (A1 glob = XS-1; A2 Wave 4 pre-flight = XS-2 and the consolidated catalog XS-4), `SPEC-0014` pre-flight **SA-2** (corporate-action reader), `SPEC-0020` (UI 2.0 shell, tokens, UI kit `apps/desktop/src/ui/**`, Panel Host API, `?demo=1&fn=` demo workspace, XS-5), the pre-Wave-4 npm chore (§4.13). **M2 only:** `SPEC-0017` (backtest engine).
- **Blocks:** none.
- **Target Subsystem(s):** `crates/sentinel-core` (new pure module `analytics`), `apps/desktop/src-tauri` (new host module `src/analytics`), `apps/desktop/src/widgets/analytics` (widget pack)
- **Branch / Worktree Convention:** `feat/spec-0022-cross-asset-analytics-pack`, worktree `../sentinel-spec-0022`; M2: `feat/spec-0022-bt-engine-binding`, worktree `../sentinel-spec-0022-m2`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§5 market data and options licensing, §6 alternative/geospatial sources, official filings), `docs/architecture/02-engineering-governance-and-ui.md` (rendering engines, WebGL auto-pause, PIT backtesting rigor), `apps/desktop/AGENTS.md`, `crates/sentinel-core/AGENTS.md`
- **Design References (binding):** `docs/design/ui-2.0/DESIGN.md` (rows 02, 04, 05, 06, 11–12, 13), `docs/design/ui-2.0/tokens.css`, prototypes `docs/design/ui-2.0/screens/09-ratio.html`, `10-vol-surface.html`, `11-supply-chain.html`, `12-geo-map.html`, `13-rrg.html`, `14-backtest.html`

> **Launch prerequisites (Architect, 2026-12-07).** M1 starts only when all of these are on `main`. Each one is a request to another Spec (Appendix A), not work done here:
> - **P1 (SPEC-0011):** `bootstrap.ts` discovers `../widgets/*/index.ts` (XS-1). `contracts.ts` has the additive `AnalyticsArrowQuery` union member (XS-2).
> - **P2 (SPEC-0006 Amendment):** the `fetch_analytics_arrow` binary command, the `desktop_has_analytics` cfg hook and the four new `IpcError` variants (XS-3).
> - **P3 (SPEC-0011 A2, consolidated catalog):** the codes `RATIO` (`GR` alias), `RRG`/`ROT`, `BT` and the `OVD` `CC` asset class (XS-4).
> - **P4 (SPEC-0020 + npm chore):** tokens, panel chrome, the UI kit (`readToken`, `DemoBadge`, `TextInput`, `Slider`, the Panel Host API), the `?demo=1&fn=` demo workspace, and the npm dependencies of §4.13 declared by the pre-Wave-4 Architect chore (XS-5).
> - **P5 (Architect prototypes):** `docs/design/ui-2.0/screens/09-ratio.html` … `14-backtest.html` and their PNGs are committed on `main` (only `09-ratio` exists at critic time).
>
> **GitHub process (human owner):**
> - Create the worktree `../sentinel-spec-0022` on `feat/spec-0022-cross-asset-analytics-pack` from an up-to-date `main`.
> - Push the branch and open a **draft PR** before the first substantive commit.
> - Commit **and push** after every coherent increment. The suggested order is: core kernels → host ops → shared data layer → `RATIO` → `RRG` → `BT` (demo) → `OVD` → `SPLC` → `MAP` → visual captures.
> - Reviews happen on the PR diff, and the merge goes through the PR after the human stage-gate.
> - **Never commit `Cargo.lock`** (this Spec adds no Rust dependency, so the lockfile must not change) or `docs/progress.*`. Never run repo-wide formatters.

---

## 1. Goal

Deliver six professional cross-asset analytics functions as one self-registering widget pack. All of their numerics run in **pure, deterministic Rust kernels** that the desktop host and SQuant can share:

- **`RATIO`:** Y vs X dual-axis prices, a ratio area, rolling correlation, and a returns scatter with an OLS stats table.
- **`RRG`:** relative rotation with RS-Ratio/RS-Momentum quadrants, tails and a show/hide list.
- **`OVD`:** implied-volatility table, a 3D WebGL surface, and term and skew views.
- **`SPLC`:** supplier, customer and peer graph with metric colour coding and a table view.
- **`MAP`:** an offline geospatial map with a dataset browser.
- **`BT`:** a rule-strategy backtest with entry/exit markers, P&L and indicator panes, a statistics rail, parameter optimization and multi-asset runs.

Every widget reads data only through `WidgetMountContext.dataHub` (Rules S1/S4). Analytical payloads travel as binary Arrow IPC (S3/D4), and every query carries `asOfUtc` (D3). Where a real source does not exist yet, the widget switches to a deterministic, clearly badged **"Demo data"** adapter, so the full UI can be shown on the mock DataHub.

When complete:

- the six functions open from the command bar;
- each one matches its UI 2.0 prototype at 1920×1080;
- `RATIO` and `RRG` compute on real stored OHLCV;
- `OVD`, `SPLC` and `MAP` light up automatically once the provider Specs in Appendix A write their datasets;
- after M2, `BT` runs on the SQuant event-driven engine of `SPEC-0017`, with no second backtest engine anywhere.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside the worktree. Wave 5 neighbours own disjoint paths:

- `SPEC-0012` owns `crates/sentinel-llm/**`.
- `SPEC-0014` owns `crates/sentinel-mcp/**`.
- `SPEC-0015` owns `crates/sentinel-squant/**`, `python/squant/**`, `apps/desktop/src-tauri/src/squant/**`, narrow lines of `src-tauri/src/lib.rs`, `src/registry/bootstrap.ts` and `bindings.ts`.

None of them touches `crates/sentinel-core/**` or the paths below, and this Spec touches none of theirs.

### Authorized Paths — Milestone M1 (Closed List)
- `crates/sentinel-core/src/analytics/**` *(new pure module, §4.2)*
- `crates/sentinel-core/src/lib.rs` *(narrow: exactly `pub mod analytics;` plus one module-doc bullet; no re-export changes)*
- `crates/sentinel-core/Cargo.toml` *(narrow: ONLY a `[[bench]] name = "analytics_bench", harness = false` entry; no dependency change)*
- `crates/sentinel-core/tests/analytics_*.rs`, `crates/sentinel-core/tests/fixtures/analytics/**`
- `crates/sentinel-core/benches/analytics_bench.rs`
- `apps/desktop/src-tauri/src/analytics/**` *(new host module, compiled through the pre-wired `desktop_has_analytics` cfg, XS-3)*
- `apps/desktop/src-tauri/tests/analytics_*.rs`
- `apps/desktop/src/widgets/analytics/**` *(widget pack, incl. `index.ts`, assets, generated demo fixtures, colocated tests)*
- `docs/screenshots/ui-2.0/spec-0022/**` *(PNG captures only; the Architect updates `docs/screenshots/index.json` on `main` after merge)*

### Authorized Paths — Milestone M2 (Closed List, separate PR after SPEC-0017 merges)
- `apps/desktop/src-tauri/src/analytics/bt/**`, `apps/desktop/src-tauri/src/analytics/demo_fixtures.rs` *(the BT fixture generator switches to the engine)*
- `apps/desktop/src-tauri/tests/analytics_bt_*.rs`
- `apps/desktop/src/widgets/analytics/demo/fixtures/bt_*.ts` *(regeneration with the real engine)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY)
- `apps/desktop/src/widgets/index.ts` and every other `apps/desktop/src/widgets/<pack>/**`. Packs never edit a shared index.
- `apps/desktop/src/ui/**` (`SPEC-0020`), `apps/desktop/src/squant/**` (`SPEC-0015`–`SPEC-0018`).
- `crates/sentinel-squant/**` (the `SPEC-0017` engine is consumed in M2 and never edited).

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- All other `crates/sentinel-core/**`, including `commands.rs`, `registry.rs`, `command_status.rs` and `datahub.rs` (catalog and status changes are Architect edits, XS-4).
- `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-llm/**`, `crates/sentinel-extract/**`, `crates/sentinel-mcp/**`
- `apps/desktop/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/**,gen/**}`, `apps/desktop/src-tauri/src/{lib.rs,main.rs,state.rs,ipc_error.rs,arrow_ipc.rs,datahub/**,squant/**}`
- `apps/desktop/src/{ipc,registry,shell,command-bar,styles,telemetry,ui,main.ts}/**`, `apps/desktop/{package.json,package-lock.json,tsconfig.json,index.html,vite.config.*,playwright.config.*}`, `apps/desktop/e2e/**`
- `tools/**`, `docs/**` (except the screenshot folder above, including `docs/screenshots/index.json`), `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- **Data writers.** No provider, extraction or storage writer is built here. Every dataset this Spec reads is named in §4.4 together with the Spec that will write it (Appendix A).
- **A second backtest engine.** Fills, costs, corporate actions and NAV accounting belong to `SPEC-0017` (`BacktestSession`). M1 shows `BT` on demo fixtures only.
- **Portfolio-level backtests.** Python strategies, factor research, `PORT`/`PRTU` (`SPEC-0017`) and AI features (`SPEC-0012`/`SPEC-0018`) are out of scope.
- **`OVD` gaps:**
  - local volatility, an SVI/SSVI calibration UI, the Greeks grid (`OMON`/`OVME`) and a dividend schedule (the "Dividends" tab renders disabled);
  - US listed equity/index options (OPRA licensing; BYOK path only, connector not in v1);
  - intraday streaming chain topics.
- **`SPLC` gaps:**
  - vendor supply-chain graphs and estimates-based colour metrics ("sales surprise", BYOK/premium, not in v1);
  - COGS/CAPEX/SG&A counterparty shares, which no free source discloses;
  - the events overlay.
- **`MAP` gaps:**
  - line and polygon layers other than the country choropleth (pipelines, ISO regions);
  - OpenStreetMap-derived data (ODbL share-alike);
  - vessel/AIS and satellite imagery;
  - a news geo-tagging tab (renders disabled);
  - zoom beyond the 1:50m basemap scale (`maxZoom` 8).
- **`BT` gaps:**
  - live alerting (the "Alert" menu item renders disabled until the alerts Spec exists, XS-13);
  - intraday bars, walk-forward automation and genetic search.
- **Frozen contract and catalog edits.** No edits to `registry/contracts.ts`, `bootstrap.ts`, the catalog, `ipc/**`, `IpcError` or `tauri.conf.json`. Each one is a request in Appendix A.
- **Shell features.** Persisting widget parameters across app restarts (needs a shell state API, XS-5) and cross-function navigation (for example opening `KPI_EXT` at a page from an `SPLC` provenance marker, XS-5) are out of scope.

---

## 4. Contracts & Types

Rules **S1–S6** and **D1–D5** apply throughout. Kernels are total functions over finite `f64` with typed errors. The rules below are binding and have no exceptions:

- No `.unwrap()`, `.expect()`, `println!`, `dbg!` or `todo!()` in production code.
- No lock held across `.await`.
- No `console.log` and no hex colour literals in TypeScript or CSS.
- No `fetch(`, `XMLHttpRequest`, `WebSocket` or `EventSource` in the pack.

### 4.0 Where Compute Lives (decision and S1 justification)

| Option | S1 verdict (`tools/check_deps.py`) | Verdict |
|---|---|---|
| **New pure module `sentinel_core::analytics`** (chosen) | Core keeps zero internal edges and adds no dependency (only `std` `f64` math plus the `arrow-schema`/`arrow-array` core already declares). `sentinel-desktop → sentinel-core` and `sentinel-squant → sentinel-core` are existing allowed edges. | Chosen. Interactive host ops run in-process on `spawn_blocking` (sub-ms kernels, no Python spawn). SQuant can expose the same kernels to Python through a host service with zero reimplementation (XS-11c). No Wave 5 Spec edits core, so the paths stay disjoint. Needs a one-line charter note in `crates/sentinel-core/AGENTS.md` (XS-14, human decision Q1). |
| Module in `sentinel-squant` (`src/kernels`) | Allowed edges. | Rejected for Wave 5: `lib.rs`/`build.rs` are owned by `SPEC-0015` in the same wave, and `src/analytics/**` by `SPEC-0017`. |
| New crate `sentinel-analytics` | Requires a closed-map row in `check_deps.py`, a root `Cargo.toml` member and a human ADR (AGENTS.md §2). | Rejected: same purity as core, more process cost. |
| TypeScript kernels in a Web Worker | Allowed. | Rejected: duplicates numerics across TS and Python, makes Rust-side parity testing impossible, and still needs a host door for `BT`/`OVD`/datasets. |
| Rust compiled to WASM for the WebView | New toolchain target, Vite plugin and `rust-toolchain.toml` change. | Rejected for v1 (bundle and CI cost); revisit if offline interactivity without a host becomes a requirement. |

**Non-duplication map:**

- **Backtest:** fills, costs, corporate actions and NAV accounting come from `SPEC-0017` `BacktestSession` (consumed in M2). This Spec owns only *signal generation* (`analytics::signals`) and *trade/performance statistics* (`analytics::perf`). The Python metric definitions of `SPEC-0017` §4.4 are aligned to §4.2.7 through a shared fixture (XS-11a).
- **Options:** `SPEC-0015` and `SPEC-0017` explicitly exclude options analytics, so `analytics::vol` duplicates nothing.
- **Charts:** the `SPEC-0017` native `Scatter` renderer serves published SQuant apps (Wave 6). The widgets here use uPlot directly. Convergence is optional later work.

### 4.1 Data Door, `SXA1` Envelope, Errors and the Live-vs-Demo Rule

**Consumed frozen contract (XS-2, added to `registry/contracts.ts` by SPEC-0011; existing members untouched):**

```ts
export interface AnalyticsArrowQuery {
  readonly kind: 'analytics';
  readonly op: string;                          // ^[a-z]+(\.[a-z0-9_]+)+\.v[0-9]+$  e.g. "xa.ratio.v1"
  readonly args: Readonly<Record<string, unknown>>; // JSON object, serialized size <= 64 KiB; times as RFC 3339 UTC strings
  readonly asOfUtc: string;                     // mandatory knowledge cutoff (Rule D3)
}
// Consolidated union after SPEC-0011 A2 (every member additive; C1 from SPEC-0008, squant_op from SPEC-0024 XS-1):
export type ArrowQueryRequest = OhlcvArrowQuery | MacroPitArrowQuery | DatasetArrowQuery | AnalyticsArrowQuery | SquantOpArrowQuery;
```

**Relation to C1.** SPEC-0008 and SPEC-0021 request a separate item, C1 (`DatasetArrowQuery { kind: 'dataset'; dataset; key; params: Record<string,string>; asOfUtc }`, served by a SPEC-0006 `fetch_dataset_arrow` follow-up), and the two items do different jobs:

| | C1 (`kind: 'dataset'`) | XS-2 (`kind: 'analytics'`) |
|---|---|---|
| Returns | One stored reference table | A computed, multi-part result |
| Arguments | String params | Structured args (universes, parameter grids, axes) |
| Server-side compute | None | Runs the `sentinel_core::analytics` kernels |

The two kinds stay separate, so one never overloads the other's params. This pack uses only `kind: 'analytics'`; every stored dataset it needs is read inside its own host ops (§4.3). If the Architect prefers a single kind, `analytics` folds into C1 as dataset ids `xa.*`, with `params.args` carrying the JSON. The host code is unchanged either way (Q12).

**Consumed host door (XS-3, SPEC-0006 Amendment):**

- The binary command is `fetch_analytics_arrow(args: AnalyticsArrowArgs { op: String, argsJson: String, asOfUtc: String }) -> Result<tauri::ipc::Response, IpcError>`. It sits in `BINARY_COMMANDS` and its argument DTO is specta-exported.
- It dispatches to this Spec's module through the frozen signature below:

```rust
// apps/desktop/src-tauri/src/analytics/mod.rs (owned here; signature frozen by SPEC-0006 A-amendment)
pub(crate) struct AnalyticsHostContext {               // constructed by SPEC-0006 code from AppState
    pub analytical: sentinel_storage::AnalyticalStore,  // cheap clone / Arc inside, read-only use
    pub state: sentinel_storage::StateStore,            // watchlists (read-only)
}
pub(crate) async fn dispatch(ctx: &AnalyticsHostContext, op: &str, args_json: &str, as_of: jiff::Timestamp)
    -> Result<Vec<u8> /* SXA1 bytes */, crate::ipc_error::IpcError>;
```

- When `src/analytics/mod.rs` is absent, the cfg is off and the command returns `IpcError::UnknownOp`.
- The TS client routes `kind: 'analytics'` to this command. A rejection carries the `IpcError` wire shape `{ kind, detail }`.
- New variants requested in XS-3: `UnknownOp { op }`, `DatasetUnavailable { dataset }`, `EngineUnavailable { engine }`, `InsufficientData { needed: u32, got: u32 }`. Existing variants are reused: `InvalidArgument`, `AdjustmentUnavailable`, `NotReady`, `Storage`, `Internal`.

**`SXA1` multi-part envelope (little-endian, owned here):**

```
0   "SXA1"                     4 bytes ASCII magic
4   version: u16 = 1
6   part_count: u16            1..=16
8   repeated part_count times:
      name_len: u16            1..=32, name = ASCII [a-z_], unique within the envelope
      name: [u8; name_len]
      byte_len: u32
      arrow_ipc_stream: [u8; byte_len]   Arrow IPC *stream* format (schema + batches + EOS)
```

- The total size is at most 128 MiB.
- Part `meta` is mandatory and comes first. It is one row: `op: Utf8`, `as_of_utc: Utf8`, `args_sha256: Utf8` (hex of the canonical sorted-key args JSON), `freshness: Utf8` (`A`|`L`|`S`|`*`, the worst of the inputs), `source_provider: Utf8`, `updated_at_utc: Utf8`, `datasets: List<Utf8>` (`<dataset>@<fingerprint>`), `warnings: List<Utf8>`, `demo: Boolean`.
- The host never emits JSON results (S3). Encoding uses `arrow-ipc` through the SPEC-0006 helpers and runs on `spawn_blocking` (S2).

**Live-vs-demo rule (deterministic, tested):** a widget switches to its demo adapter **only** in one of two cases:

- `queryArrowBatch` rejects with `kind ∈ { unknown_op, dataset_unavailable, engine_unavailable, not_ready }` *(superseded by SPEC-0011 A2: A2-a rejects with `not_ready`; `unknown_op` is not emitted)*;
- `queryArrowBatch` resolves a 0-byte buffer (today's mock DataHub).

Any other rejection renders an error statement, and demo data is never mixed with live data in one view. Specific errors render as follows:

- `insufficient_data` renders "**Not enough history.** {needed} observations required, {got} available."
- `adjustment_unavailable` offers an explicit switch to `Raw` and never falls back silently (D3).

In demo mode the widget:

- calls `PanelHost.setDemoData(true)` (SPEC-0020), falling back to the UI-kit `DemoBadge` when there is no host;
- reports freshness `{ code: '*', sourceProvider: 'demo', updatedAtUtc: <fixture generated_at> }`;
- restricts security and universe selectors to the demo instruments.

### 4.2 Core Kernels (`crates/sentinel-core/src/analytics/**`)

**Module layout:**

| File | Contents |
|---|---|
| `mod.rs` | |
| `error.rs` | `AnalyticsError` (thiserror): `InsufficientData { needed, got }`, `InvalidParameter { name, reason }`, `NonFinite { field }`, `Unsorted { field }`. Converted to `CoreError` only at the host. |
| `align.rs` | Alignment and resampling (§4.2.1) |
| `stats.rs` | Regression and rolling statistics (§4.2.2) |
| `ratio.rs` | Ratio analysis (§4.2.3) |
| `rotation.rs` | Relative rotation (§4.2.4) |
| `vol.rs` | Implied-volatility surface (§4.2.5) |
| `signals.rs` | Indicators and rule strategies (§4.2.6) |
| `perf.rs` | Trade and performance statistics (§4.2.7) |
| `schema.rs` | Arrow schemas and dataset contracts (§4.2.8) |

Behaviour rules:

- Inputs are borrowed slices. Timestamps are `i64` nanoseconds UTC, strictly increasing (else `Unsorted`), and non-finite values are rejected.
- Every rolling statistic is **two-pass per window**: mean first, then the sum of squared deviations. No running-sum updates are allowed, which gives bit-stable output and avoids cancellation.
- Determinism: identical inputs on the same binary and platform give bit-identical outputs. Across OSes, results agree within `1e-12` relative, because `exp`/`ln` come from platform `libm`.

#### 4.2.1 Alignment & Returns (`align.rs`)

```rust
pub struct DatedSeries<'a> { pub ts_ns: &'a [i64], pub values: &'a [f64] }
pub struct OwnedSeries { pub ts_ns: Vec<i64>, pub values: Vec<f64> }
pub enum Interval { Daily, Weekly, Monthly }
pub enum ReturnKind { Simple, Log }
pub fn resample_last(s: DatedSeries<'_>, interval: Interval) -> Result<OwnedSeries, AnalyticsError>;
pub fn inner_join_by_period(a: DatedSeries<'_>, b: DatedSeries<'_>, interval: Interval) -> Result<(Vec<i64>, Vec<f64>, Vec<f64>), AnalyticsError>;
pub fn returns_pct(values: &[f64], kind: ReturnKind) -> Vec<f64>; // len n-1
```

- **Period key:**
  - `Daily`: the UTC civil date of the bar.
  - `Weekly`: the ISO year-week of that date, Monday to Sunday.
  - `Monthly`: the calendar month.
- `resample_last` keeps the last observation per period.
- The join keeps periods present in both series. The output timestamp is series `b`'s (the benchmark or X).
- Returns are in percent: `Simple` is `100·(Pₜ/Pₜ₋₁ − 1)`; `Log` is `100·ln(Pₜ/Pₜ₋₁)`.

#### 4.2.2 Statistics (`stats.rs`)

```rust
pub struct Ols { pub n: u32, pub beta: f64, pub alpha: f64, pub pearson_r: f64, pub r_squared: f64,
                 pub std_error_regression: f64, pub std_error_alpha: f64, pub std_error_beta: f64 }
pub fn ols(x: &[f64], y: &[f64]) -> Result<Ols, AnalyticsError>;               // n >= 3, Sxx > 0, Syy > 0
pub fn rolling_pearson(x: &[f64], y: &[f64], window: usize) -> Vec<f64>;       // NaN for t < window-1 or zero variance
pub fn rolling_mean_sd(v: &[f64], window: usize) -> (Vec<f64>, Vec<f64>);      // sample sd (n-1)
```

The regression formulas are exact:

```
x̄ = Σx/n, ȳ = Σy/n, Sxx = Σ(x−x̄)², Syy = Σ(y−ȳ)², Sxy = Σ(x−x̄)(y−ȳ)
β = Sxy/Sxx    α = ȳ − β·x̄    R = Sxy/√(Sxx·Syy)    R² = R·R
s = √(Σ(y − α − β·x)² / (n − 2))        ("Std dev error", standard error of the regression)
SE(β) = s/√Sxx    SE(α) = s·√(1/n + x̄²/Sxx)
```

#### 4.2.3 Ratio Analysis (`ratio.rs`)

```rust
pub struct RatioParams { pub corr_window: u32 /* 5..=1000, default 120 */, pub returns: ReturnKind /* default Simple */,
                         pub display_start_ns: i64 }
pub struct Extremum { pub series: RatioSeriesId /* Y | X | Ratio | Corr */, pub is_max: bool, pub index: u32 }
pub struct RatioOutput { pub ts_ns: Vec<i64>, pub y: Vec<f64>, pub x: Vec<f64>, pub ratio: Vec<f64>,
                         pub rolling_corr: Vec<f64>, pub ret_x: Vec<f64>, pub ret_y: Vec<f64>,
                         pub extrema: Vec<Extremum>, pub ols: Ols }
pub fn ratio_analysis(y: DatedSeries<'_>, x: DatedSeries<'_>, p: &RatioParams) -> Result<RatioOutput, AnalyticsError>;
```

- The series are joined `Daily`. `ratioₜ = Yₜ/Xₜ`.
- `rolling_corr` is the Pearson correlation of the last `corr_window` aligned returns.
- The host loads `corr_window + 1` extra bars before `display_start`, so the correlation pane covers the whole display window.
- `ols` regresses `ret_y` on `ret_x` over the display window only.
- Extrema: for Y, X, the ratio and the correlation, one min and one max over the display window; ties go to the **earliest** index.
- At fewer than `max(3, corr_window + 1)` aligned bars the kernel returns `InsufficientData`.

#### 4.2.4 Relative Rotation (`rotation.rs`)

The original commercial RS-Ratio/RS-Momentum methodology is proprietary and unpublished. Sentinel therefore defines its own open formula, and the UI labels are the generic "RS-Ratio" and "RS-Momentum" (naming: Q2).

```rust
pub struct RotationParams { pub interval: Interval, pub ema_span: u32 /* w */, pub norm_window: u32 /* N */, pub momentum_lag: u32 /* m */ }
impl RotationParams { pub const fn default_for(interval: Interval) -> Self; }
pub enum Quadrant { Leading, Weakening, Lagging, Improving }
pub struct RotationSeries { pub ts_ns: Vec<i64>, pub rs_ratio: Vec<f64>, pub rs_momentum: Vec<f64> }
pub fn rotation(security: DatedSeries<'_>, benchmark: DatedSeries<'_>, p: &RotationParams) -> Result<RotationSeries, AnalyticsError>;
pub fn quadrant(rs_ratio: f64, rs_momentum: f64) -> Quadrant;
pub fn heading_deg(prev: (f64, f64), cur: (f64, f64)) -> f64;   // atan2(ΔRSM, ΔRSR) in [0, 360), 0 = east
pub const fn warmup_periods(p: &RotationParams) -> u32;          // = w + 2N + m − 3
```

**Exact definition**, over the period-joined series (`inner_join_by_period` at `p.interval`) with the security close `P` and the benchmark close `B`:

```
RSₜ   = 100 · Pₜ / Bₜ
Eₜ    = EMA_w(RS): α = 2/(w+1); E_{w−1} = mean(RS₀..RS_{w−1}); Eₜ = α·RSₜ + (1−α)·E_{t−1}
RSRₜ  = 100 + (Eₜ − mean_N(E)ₜ) / sd_N(E)ₜ                 (window E_{t−N+1..t}, sample sd)
ROCₜ  = RSRₜ − RSR_{t−m}
RSMₜ  = 100 + (ROCₜ − mean_N(ROC)ₜ) / sd_N(ROC)ₜ
```

- A zero sd gives `NaN` (the point is omitted).
- The first finite RSM is at index `w + 2N + m − 3`.
- **Quadrants** (a value of exactly 100 counts as "≥"):

  | RS-Ratio | RS-Momentum | Quadrant |
  |---|---|---|
  | ≥ 100 | ≥ 100 | Leading |
  | ≥ 100 | < 100 | Weakening |
  | < 100 | < 100 | Lagging |
  | < 100 | ≥ 100 | Improving |

- Trajectories rotate clockwise: Improving → Leading → Weakening → Lagging.
- **Defaults and bounds** (each parameter is user-editable):

  | Interval | w | N | m | Warm-up (periods) |
  |---|---|---|---|---|
  | Daily | 10 | 63 | 1 | 134 |
  | Weekly (default) | 10 | 26 | 1 | 60 |
  | Monthly | 3 | 12 | 1 | 25 |

  Bounds: `w ∈ 2..=60`, `N ∈ 5..=260`, `m ∈ 1..=12`.

#### 4.2.5 Implied Volatility Surface (`vol.rs`)

```rust
pub enum OptionRight { Call, Put }
pub enum PriceSource { Mid, Bid, Ask, Mark }
pub struct OptionQuote { pub expiry_ts_ns: i64, pub strike: f64, pub right: OptionRight, pub bid: Option<f64>, pub ask: Option<f64>,
                         pub mark: Option<f64>, pub settle: Option<f64>, pub provided_iv: Option<f64>, pub provided_forward: Option<f64> }
pub struct ChainContext { pub valuation_ts_ns: i64, pub spot: f64, pub rate_cc: f64, pub div_yield_cc: f64, pub source: PriceSource }
pub enum StrikeAxis { Moneyness(Vec<f64>) /* % of forward */, Strike }
pub enum TenorAxis { Listed, Fixed(Vec<u32>) /* days */ }
pub enum CellQuality { Quoted, Interpolated, Extrapolated, Missing }
pub struct Surface { pub tenor_days: Vec<f64>, pub expiry_ts_ns: Vec<Option<i64>>, pub axis: Vec<f64>, pub forward: Vec<f64>,
                     pub iv: Vec<f64> /* row-major tenor × axis */, pub quality: Vec<CellQuality>,
                     pub calendar_violations: u32, pub butterfly_violations: u32, pub quotes: Vec<QuoteDiagnostic> }
pub fn black76(f: f64, k: f64, t: f64, sigma: f64, df: f64, right: OptionRight) -> f64;
pub fn implied_vol(price: f64, f: f64, k: f64, t: f64, df: f64, right: OptionRight) -> Option<f64>;
pub fn build_surface(quotes: &[OptionQuote], ctx: &ChainContext, strikes: &StrikeAxis, tenors: &TenorAxis) -> Result<Surface, AnalyticsError>;
```

- **Time and discounting:** `T = (expiry − valuation)/(365·86,400 s)` (ACT/365F). Expiries with `T < 1/365`, or with fewer than 3 usable out-of-the-money quotes, are excluded. `DF = e^{−r·T}`.
- **Forward per expiry**, first match wins:
  1. `provided_forward`;
  2. put–call parity, `Fᵢ = K + (C − P)/DF`, taking the median over the 3 strikes nearest spot that have both sides;
  3. `S·e^{(r−q)T}`.
- **Price used:**
  - `Mid = (bid+ask)/2`, only when `0 < bid ≤ ask` and `(ask−bid)/mid ≤ 0.5`.
  - `Bid`/`Ask` as named.
  - `Mark` uses the vendor mark, or `provided_iv` directly when it is present.
  - EOD chains fall back to `settle`, flagged `eod_settle`.
  - Only OTM quotes are used: puts for `K < F`, calls for `K ≥ F`.
- **Implied-vol solver** (`implied_vol`): Black-76 on the forward, safeguarded Newton–bisection on `[1e-4, 10]`.
  - Starting point: the Brenner–Subrahmanyam estimate, clamped to the bracket.
  - Stop when `|Δσ| < 1e-12` or `|price error| < 1e-12·DF·F`, capped at 100 iterations.
  - Return `None` outside the no-arbitrage bounds (`≤ DF·intrinsic` or `≥ DF·F` for calls / `DF·K` for puts).
  - `Φ` is computed through W. J. Cody's rational `erfc` (relative error < 1e-15).
- **Gridding** (total variance `w = σ²T` in log-moneyness `k = ln(K/F)`):
  - Within an expiry, `w` is interpolated linearly between neighbouring quoted `k`. Outside the quoted range, `σ` is held flat and the cell is marked `Extrapolated`.
  - Across tenors (`Fixed` axis), `w` is interpolated linearly in `T` at fixed `k`. Outside `[T_min, T_max]` the cell is `Missing` (never extrapolated). `σ = √(w/T)`.
- **Default axes:**
  - Moneyness `{80, 85, 90, 95, 97.5, 100, 102.5, 105, 110, 115, 120}` %.
  - Fixed tenors `{7, 14, 30, 60, 91, 182, 273, 365, 547, 730}` days.
  - The `Strike` axis uses the union of listed strikes, capped at 41 evenly chosen nodes.
  - A cell is `Quoted` when it lies within 0.25 % moneyness of a quote.
- **Diagnostics:**
  - `calendar_violations` counts adjacent-tenor pairs where `w` falls by more than `1e-8` at the same `k`.
  - `butterfly_violations` counts strike triples whose Black-76 call prices from the surface are non-convex by more than `1e-8·DF·F`.
  - `quotes` lists each input quote with its IV, `used` flag and exclusion reason (`wide_spread`, `no_bid`, `below_intrinsic`, `itm_side`, `short_expiry`).

#### 4.2.6 Signals & Rule Strategies (`signals.rs`)

```rust
pub fn sma(v: &[f64], n: usize) -> Vec<f64>;            // NaN warm-up
pub fn ema(v: &[f64], n: usize) -> Vec<f64>;            // SMA seed at n−1, α = 2/(n+1)
pub fn macd(close: &[f64], fast: usize, slow: usize, signal: usize) -> (Vec<f64>, Vec<f64>, Vec<f64>); // line, signal (EMA seeded on valid MACD), hist
pub fn rsi_wilder(close: &[f64], n: usize) -> Vec<f64>; // SMA seed of first n changes, then (n−1)/n smoothing
pub fn bollinger(close: &[f64], n: usize, k: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>); // mid, upper, lower; population sd
pub enum RuleStrategy { MacdCross { fast: u16, slow: u16, signal: u16 }, SmaCross { fast: u16, slow: u16 },
                        RsiThreshold { period: u16, enter_below: f64, exit_above: f64 }, BollingerReversion { period: u16, k: f64 }, BuyAndHold }
pub enum Direction { LongOnly, LongShort }
pub fn target_positions(close: &[f64], s: &RuleStrategy, d: Direction) -> Vec<i8>; // −1/0/+1 decided at the CLOSE of bar t
pub fn indicator_lines(close: &[f64], s: &RuleStrategy) -> Vec<(&'static str, Vec<f64>)>; // for the indicator pane
```

**Rules:**

- **Crossovers** (`MacdCross`: MACD vs signal; `SmaCross`: fast vs slow):
  - The line crossing above (`a_{t−1} ≤ b_{t−1}` and `aₜ > bₜ`) gives `+1`.
  - The line crossing below gives `−1` with `LongShort`, or `0` with `LongOnly`.
- **`RsiThreshold`:**
  - Flat and `RSI < enter_below` gives `+1`.
  - Long and `RSI > exit_above` gives `0`.
  - With `LongShort`, flat and `RSI > exit_above` gives `−1`, and a short exits on `RSI < enter_below`.
- **`BollingerReversion`:**
  - `close < lower` gives `+1`, exited at `close ≥ mid`.
  - With `LongShort`, `close > upper` gives `−1`, exited at `close ≤ mid`.
- **`BuyAndHold`** is `+1` from the first valid bar.

`positions[t]` depends only on `close[..=t]` (no look-ahead; property-tested). Fills happen at bar `t+1` in the engine (`SPEC-0017` `Execution::NextOpen | NextClose`).

#### 4.2.7 Trade & Performance Statistics (`perf.rs`)

```rust
pub enum Side { Long, Short }
pub struct Fill { pub ts_ns: i64, pub signed_qty: f64, pub price: f64, pub cost: f64 }
pub struct RoundTrip { pub side: Side, pub entry_ts_ns: i64, pub exit_ts_ns: Option<i64>, pub entry_px: f64, pub exit_px: f64,
                       pub qty: f64, pub pnl: f64, pub pnl_pct: f64, pub bars_held: u32, pub open: bool }
pub fn round_trips(fills: &[Fill], bar_ts_ns: &[i64], last_close: f64) -> Vec<RoundTrip>; // FIFO; an open position is marked at last close, open = true
pub struct TradeStats { /* per Long, Short, Total */ pub trades: u32, pub winners: u32, pub losers: u32, pub pnl: f64, pub pnl_pct: f64,
    pub avg_pnl: f64, pub gross_win: f64, pub gross_loss: f64, pub avg_win: f64, pub avg_loss: f64, pub max_win: f64, pub max_loss: f64,
    pub avg_bars: f64, pub win_ratio_pct: f64, pub loss_ratio_pct: f64, pub best_trade_pct: f64, pub worst_trade_pct: f64 }
pub struct PerfStats { pub total_return: f64, pub sharpe: Option<f64>, pub sortino: Option<f64>, pub max_drawdown: f64,
    pub max_dd_duration_bars: u32, pub max_dd_recovery_bars: Option<u32>, pub max_dd_peak_ts_ns: i64, pub max_dd_recovery_ts_ns: Option<i64>,
    pub max_runup: f64, pub max_runup_duration_bars: u32, pub ann_factor: f64 }
pub fn trade_stats(trips: &[RoundTrip], initial_capital: f64) -> [TradeStats; 3];
pub fn perf_stats(nav: &[f64], ann_factor: f64 /* D 252, W 52, M 12 */, rf_annual: f64, mar_annual: f64) -> Result<PerfStats, AnalyticsError>;
```

**Definitions:**

- **Trade outcomes:**
  - Closed trades only feed `winners` (`pnl > 0`) and `losers` (`pnl < 0`).
  - `trades` counts closed trades. An open trade is reported separately and never counted.
  - `pnl_pct` (summary) is `Σpnl / initial_capital · 100`.
  - `win_ratio_pct = winners/trades·100`.
  - `best_trade_pct` / `worst_trade_pct` are the max/min of the per-trade `pnl_pct` (the reference's "Max/Min return").
- **Return series:** `rₜ = NAVₜ/NAV_{t−1} − 1` over **all** bars, and `rf_p = (1 + rf_annual)^{1/A} − 1`.
- **Sharpe:** `mean(r − rf_p) / sd(r) · √A`, with sample sd. It is `None` if `n < 2` or `sd = 0`.
- **Sortino:** `mean(r − mar_p) / DD · √A`, where `DD = √(Σ min(0, r − mar_p)² / n)` over all `n` periods. It is `None` if `DD = 0`.
- **Drawdown:**
  - `max_drawdown = maxₜ (1 − NAVₜ / max_{s≤t} NAV_s)`.
  - Its duration runs from the peak before that trough to the first later bar with `NAV ≥ peak`, or to the last bar if the drawdown never recovered (then `recovery = None`).
  - `max_runup = maxₜ (NAVₜ / min_{s≤t} NAV_s − 1)`.

These definitions are the shared reference for `SPEC-0017` §4.4 (XS-11a). The fixture `crates/sentinel-core/tests/fixtures/analytics/perf_cases.json` is the single source of expected values.

#### 4.2.8 Schemas (`schema.rs`)

- `schema.rs` defines one `pub fn <name>_schema() -> arrow_schema::Schema` per op part (§4.3) and per canonical dataset (§4.4), plus `pub fn describe_all() -> String` (canonical JSON: part → ordered `(name, type, nullable)`).
- `describe_all()` is committed as `apps/desktop/src/widgets/analytics/data/schemas.generated.json`. The core test `analytics_schema_parity` fails on drift; set `SENTINEL_REGEN_FIXTURES=1` to regenerate it.
- TS decoders reference column names only through that file.
- **Canonical dataset schemas** (storage writes them in XS-6; D1 FIGI/ODI-keyed; D3 `known_at` on every row):

  | Dataset | Columns |
  |---|---|
  | `option_chain_snapshots` | `underlying_figi`, `option_figi?`, `snapshot_ts_ns`, `known_at`, `expiry_ts_ns`, `strike`, `right`, `style` (`E`/`A`), `bid?`, `ask?`, `mark?`, `settle?`, `volume?`, `open_interest?`, `provided_iv?`, `provided_forward?`, `underlying_price`, `source_provider` |
  | `supply_chain_edges` | `supplier_odi`, `customer_odi`, `supplier_figi?`, `customer_figi?`, `share_kind` (`customer_share_of_supplier_revenue`), `share_pct`, `period_end`, `known_at`, `vintage_id`, `source_kind` (`sec_10k`|`cvm_fre`|`user`), `source_file_hash`, `page_number`, `literal_quote`, `review_status` (`auto_extracted`|`human_verified`), `resolution_state` (`verified`|`pending`) |
  | `geo_features` | `dataset_id`, `feature_id`, `lon`, `lat`, `name`, `country_iso3?`, `category?`, `metric_value?`, `metric_unit?`, `figi?`, `observed_at?`, `known_at`, `vintage_id` |
  | `geo_datasets` | `dataset_id`, `title`, `group` (`suggested`|`new`|`all`), `geometry` (`point`|`choropleth`), `metric_name`, `metric_unit`, `license_spdx`, `attribution`, `vintage_date`, `source_provider`, `feature_count` |

### 4.3 Host Ops (`apps/desktop/src-tauri/src/analytics/**`)

Module layout: `mod.rs` (`dispatch`, op table, args size check ≤ 64 KiB, `serde(deny_unknown_fields)`), `envelope.rs` (`SXA1`), `inputs.rs` (OHLCV, adjustment, watchlists), `ratio.rs`, `rotation.rs`, `ovd.rs`, `splc.rs`, `geo.rs`, `bt/**`, plus `#[cfg(test)] demo_fixtures.rs` (§4.12).

**Execution rules:**

- Each op reads through `sentinel-storage` with `known_at ≤ asOf` and `bar ts ≤ asOf` (D3).
- The kernel runs in `tokio::task::spawn_blocking` (S2).
- Logs carry only the op name, duration and row counts, never args, FIGIs or user text (S5).
- **Adjustment:**
  - `Raw` works today.
  - `SplitAdjusted` and `TotalReturn` call `sentinel_core::compute_adjusted_ohlcv` once storage exposes `query_corporate_actions` (XS-6). Until then they return `AdjustmentUnavailable`.

| Op | Args (camelCase JSON) | Parts (after `meta`) | Reads | Status at M1 |
|---|---|---|---|---|
| `xa.ratio.v1` | `yFigi, xFigi, startUtc, endUtc, adjustment, corrWindow, returns` | `series(ts_ns,y,x,ratio,corr,ret_x,ret_y)`, `extrema(series,is_max,ts_ns,value)`, `stats(n,beta,alpha,pearson_r,r_squared,se_regression,se_alpha,se_beta)` | `raw_ohlcv` (+ CA) | Live (Raw) |
| `xa.rotation.v1` | `benchmarkFigi, universe: {figis[]}\|{watchlist}\|{preset}, interval, emaSpan?, normWindow?, momentumLag?, startUtc, endUtc, adjustment` (≤ 500 members) | `members(figi,display,name,status)`, `points(figi,ts_ns,rs_ratio,rs_momentum,quadrant)` | `raw_ohlcv`, watchlists, `entity_map`? | Live (Raw) |
| `xa.ovd.surface.v1` | `underlyingFigi, snapshotUtc, priceSource, strikeAxis, tenorAxis, rateCc?, rateSeriesId?` | `surface(tenor_days,expiry_ts_ns,forward,axis_value,iv,quality)`, `quotes(expiry_ts_ns,strike,right,bid,ask,price,iv,used,reason,volume,open_interest)`, `diagnostics(kind,count)` | `option_chain_snapshots`, `macro_pit` (rate) | Demo (`dataset_unavailable`) |
| `xa.splc.graph.v1` | `figi, metric, peers, currency, filters{domiciles[],sectors[],mcapMin?,mcapMax?}, sortBy, limitPerSide ≤ 50` | `nodes(node_id,role,figi,odi,name,country,share_pct,metric_value,review_status,resolution_state)`, `edges(from,to,share_pct,period_end,source_kind,source_file_hash,page_number,literal_quote)`, `totals(role,count)` | `supply_chain_edges`, `entity_map`, `raw_ohlcv`, `fundamentals_pit`? | Demo |
| `xa.geo.catalog.v1` | `{}` | `datasets(… geo_datasets schema …, status)` | `geo_datasets` | Demo |
| `xa.geo.layer.v1` | `datasetId, bbox?, filters[{field,op,value}], limit ≤ 200000` | `features(feature_id,lon,lat,name,country_iso3,category,metric_value,figi)` or `choropleth(country_iso3,value)` | `geo_features` | Demo |
| `xa.bt.run.v1` | `figi, startUtc, endUtc, strategy, direction, execution, commissionBps, slippageBps, initialCash, annFactor` | `bars(ts_ns,close_display)`, `indicator(ts_ns,name,value)`, `trades(...)`, `equity(ts_ns,nav,pnl,drawdown)`, `stats(side,metric,value)` | `raw_ohlcv`, CA, SPEC-0017 engine | Demo (`engine_unavailable`); M2 live |
| `xa.bt.optimize.v1` | run args + `grid: [{param, values[]}] (1–2 params, ≤ 400 combos)`, `objective`, `holdoutFraction ∈ [0, 0.5]` | `grid(p1,p2,in_sample,holdout,trades)` | as above | Demo; M2 live |
| `xa.bt.multi.v1` | run args + `figis[] ≤ 50` | `results(figi,display,trades,total_return,sharpe,max_drawdown,win_ratio)` | as above | Demo; M2 live |

**Preset universes and defaults:**

- `xa.rotation.v1` resolves presets (`us_sectors`, `us_large_sample`, `b3_large_sample`) to FIGIs through `entity_map` when present, else returns `DatasetUnavailable`.
- `members.status ∈ {ok, insufficient_history, no_data}`.
- The display window is extended back by the warm-up plus the tail length.
- `BT` display prices are split-adjusted (labelled). The engine consumes raw bars plus corporate actions (D3, `SPEC-0017`).

**M2 binding (`src/analytics/bt/**`):**

- `target_positions` decisions become `Decision { decision_ts = bar t close, targets: [(figi, Weight(±1.0 | 0.0))] }`.
- These feed `sentinel_squant::analytics::backtest::BacktestSession` (open → feed_bars → submit → finish) with `Execution` per args, `max_gross_leverage = 1.0`, `allow_short = (direction == LongShort)` and `DividendPolicy::CashAtPay`.
- The engine `trades` output is converted to `Fill`, then `round_trips` and `trade_stats`, and the engine `equity` feeds `perf_stats`.
- Without the corporate-action reader (XS-6) the op returns `DatasetUnavailable { dataset: "corporate_actions" }`. It never runs a split-blind backtest.
- Optimization and multi-asset runs execute sequentially on one `spawn_blocking` task, bounded by §5.

### 4.4 Datasets & Sources (honest status)

| Widget | Dataset / input | v1 real source (license) | Feeding Spec | M1 state |
|---|---|---|---|---|
| `RATIO`, `RRG`, `BT` | `raw_ohlcv` (+ `corporate_actions`) | B3 COTAHIST (official, free), BCB/FRED for rates; EODHD / Tiingo / brapi (BYOK) | SPEC-0004 / SPEC-0010; CA reader XS-6 | Live on Raw |
| `RRG` universes | watchlists; `entity_map`, `index_membership_pit` (optional) | user watchlists; index membership has no writer yet | SPEC-0003 state; SPEC-0015 gap | Watchlists + explicit lists live; presets need `entity_map` |
| `OVD` | `option_chain_snapshots` | **Deribit public API** (BTC/ETH options, free, no key; mark/bid/ask IV, forward); **B3 COTAHIST options** (EOD settle; free official; illiquid strikes, American calls approximated as European, flagged); US equity/index options: OPRA licensing → BYOK only, **not in v1** | New crypto-derivatives provider Spec (XS-8); SPEC-0004 amendment (XS-7) | Demo |
| `SPLC` | `supply_chain_edges` | **SEC 10-K major-customer disclosures** (customers ≥ 10 % of revenue; often anonymised as "Customer A", which stays unresolved); **CVM FRE** customers > 10 % of revenue; peers from SEC SIC / CVM sector + market cap. Commercial supply-chain graphs: **BYOK/premium, not in v1**. Coverage is sparse for companies whose suppliers file abroad (e.g. TWSE/KRX); the widget says so. | SPEC-0010 (filings) + SPEC-0013 KPI_EXT extraction profile (XS-10); storage XS-6 | Demo |
| `SPLC` colour metrics | price change 1D/1M/YTD, market cap (`raw_ohlcv`, `entity_map`), revenue YoY (`fundamentals_pit`) | as above; estimate-based metrics BYOK/premium, not in v1 | SPEC-0015 optional datasets | Demo |
| `MAP` basemap | bundled asset | **Natural Earth 1:50m** (public domain) | this Spec (asset) | Real |
| `MAP` layers | `geo_features`, `geo_datasets` | WRI Global Power Plant Database (CC BY 4.0, frozen 2021 vintage); NGA World Port Index (US Gov, public domain); USGS earthquakes (public domain); FDIC Summary of Deposits branches (public domain); EIA energy infrastructure, US (public domain); NOAA IBTrACS cyclones (public domain); NASA FIRMS fires (free key → BYOK); ISO 10383 MIC + Natural Earth places for exchanges; country macro choropleth from `macro_pit` per-country series when a provider exists. OSM (ODbL) and AIS vessels: **not in v1**. | New public-geo provider Spec (XS-9); storage XS-6 | Demo layers |

### 4.5 Widget Pack (`apps/desktop/src/widgets/analytics/**`)

**Layout:**

| Path | Contents |
|---|---|
| `index.ts` | Exports `WIDGET_REGISTRATIONS` (eager and tiny; each `mount` dynamic-imports its widget chunk and returns the handle synchronously). |
| `shared/` | `theme.ts`, `lifecycle.ts`, `freshness.ts`, `demo-label.ts`, `format.ts`, `linking.ts` |
| `data/` | `query.ts`, `envelope.ts`, `errors.ts`, `ops.ts`, `demo-source.ts`, `schemas.generated.json`, `decode.worker.ts` |
| `demo/fixtures/*.ts` | Generated; lazy-loaded only in demo mode. |
| Widget folders | `ratio/`, `rotation/`, `ovd/` (incl. `webgl/`), `splc/` (incl. `webgl/`), `map/` (incl. `assets/`), `bt/` |
| Tests | `__tests__/` |

**Registrations** (lookup tries `invokedCode` first, then `commandCode`):

| `codes` | `supportedAssetClasses` |
|---|---|
| `['RATIO', 'GR']` | PRICED |
| `['RRG', 'ROT']` | PRICED |
| `['OVD']` | `['OPT','EQ','ETF','IDX','FUT','CC']` |
| `['SPLC']` | `['EQ']` |
| `['MAP']` | `[]` (global) |
| `['BT']` | PRICED |

**Shared rules (every widget):**

- **Data path:** data comes only from `ctx.dataHub.queryArrowBatch({ kind: 'analytics', … })`.
- **Identity:** security inputs (X, benchmark, universe members) resolve through C5 `ctx.resolveIdentity?` when present, else `ctx.dataHub.executeControlCommand('resolve_identity', …)` (D1). Bare tickers never reach an op.
- **Shell integration** (SPEC-0020 Panel Host API, via `getPanelHost(container)`; every call no-ops when the host is `undefined`):
  - `setFunctionTabs` for the 22px function-tab rows of `OVD`, `MAP` and `BT`;
  - `setExportHandler` (CSV of the visible table or series; PNG of the main canvas);
  - `setSettingsRenderer` (advanced parameters: `RRG` `w/N/m`, `BT` costs and execution);
  - `setHelp`, and `setBusy` while a query is in flight.
- **Optional contract items** (feature-detected, SPEC-0008 §4.1):
  - C3 `ctx.openFunction?`: `SPLC` provenance markers open `KPI_EXT`/`CF`; `RATIO` and `RRG` double-click opens `G`. When absent, the link renders as a disabled affordance with a tooltip.
  - C4 `ctx.userState?` persists parameters (namespaces `ratio.params`, `rotation.params`, `ovd.params`, `splc.params`, `map.layers`, `bt.strategy`). When absent, parameters live per mount only. There is no `localStorage` fallback for parameters.
- **Decoding:** `SXA1` and Arrow are decoded in one shared, ref-counted module worker (`decode.worker.ts`, `new Worker(new URL(…), { type: 'module' })`), which posts transferable typed arrays back. The worker terminates when the last analytics panel unmounts.
- **State:** a widget keeps only the latest response for its current parameters (a view model, not a cache, S4). Stale responses are dropped by request sequence number.
- **Chrome and styling:**
  - Chrome comes from the UI kit only (`PanelToolbar`, `Tabs`, `Segmented`, `Select`, `Checkbox`, `Button`, `TextInput`, `Slider`, `openMenu`, `attachTooltip`, `openPopover`, `KeyValue`, `StatFigure`, `Statement`, `Chip`, `InlineBar`, `HeatCell`, `DataTable`, `EmptyState`, `DemoBadge`).
  - Canvas and WebGL colours come from the UI kit's `readToken('--…')` at mount (`clearTokenCache` on theme change), never from literals.
  - Numbers use Inter `tabular-nums`. Rows are 20px, labels 11px uppercase.
- **Freshness (D5):** the `meta.freshness` value goes to `ctx.onFreshnessChange`. EOD-derived views report `*`.
- **Linking:** selecting a security in a list, card or point calls `ctx.onNavigateSymbol(figi, display)` for link-group sync.
- **Lifecycle:**
  - `setVisible(false)` cancels every `requestAnimationFrame` and timer, stops animations and WebGL draws, and defers data application until visible again.
  - `unmount()` disposes charts, WebGL contexts (`WEBGL_lose_context`), MapLibre and observers, and releases the worker reference.
- **Rendering engines** (`apps/desktop/AGENTS.md` §4):
  - Time panes use Lightweight Charts, with `layout.attributionLogo = false`; license attribution goes to the app credits screen (Q8).
  - Scatter, rotation, term, skew and bar charts use uPlot (canvas).
  - The 3D surface and the graph edges use isolated WebGL2. The map uses MapLibre GL (WebGL).
  - Static reference tables use the UI-kit `DataTable`, refreshed at ≤ 1 Hz and never streaming.
- **Region map** (`data-region` attributes, used by the visual acceptance of §7):

  | Widget | Regions |
  |---|---|
  | `RATIO` | `controls`, `pair`, `pane-prices`, `pane-ratio`, `pane-corr`, `scatter`, `stats` |
  | `RRG` | `controls`, `plot`, `list` |
  | `OVD` | `header`, `tabs`, `controls`, `view` |
  | `SPLC` | `toolbar`, `statement`, `suppliers`, `center`, `customers`, `peers` |
  | `MAP` | `toolbar`, `map`, `rail`, `credits` |
  | `BT` | `toolbar`, `pane-price`, `pane-pnl`, `pane-indicator`, `stats` |

  The `demo-label` region is present in every widget while in demo mode.

### 4.6 `RATIO` — Ratio Analysis (prototype `09-ratio.html`, ref layout 02)

- **Controls row:**
  - Period `Select`: `1M 3M 6M YTD 1Y 2Y 5Y 10Y Max Custom`.
  - `Checkbox` Regression and `Checkbox` Correlation.
  - "Corr. window (days)" `TextInput` `kind: "number"` (5–1000, steppers), plus a **Set** `Button`. The window applies only on Set.
  - Adjustment `Segmented` `Raw | Split | Total` (default Total; D3) and an As-of `TextInput` `kind: "date"`.
- **Pair row:** a "Y (buy)" swatch with the panel security (read-only), an "X (sell)" swatch with a security input resolved via `resolve_identity`, and a "Min/Max values" toggle.
- **Panes** (Lightweight Charts; crosshair synced across panes 1–3):
  1. Dual-axis prices: Y on the left scale, X on the right, a last-value chip per series, and ▼/▲ min/max markers.
  2. The Y/X ratio area (fill fading to transparent), with a last-value chip and min/max markers.
  3. Rolling-correlation area with a chip `Corr(Y/X): v` and min/max markers. Hidden when Correlation is off.
- **Bottom row:**
  - A uPlot returns scatter (X returns on the x-axis, Y returns on the y-axis, %), the regression line, the chip `y = βx + α`, and the latest observation highlighted. Hidden when Regression is off.
  - A `KeyValue` stats table: Beta (β), Alpha (α), Pearson R, R-squared, Std dev error, Std error (α), Std error (β), N. Undefined values show "—".
- **Colours:** series colours follow the prototype, tokens only.

### 4.7 `RRG` — Relative Rotation (prototype `13-rrg.html`, ref layouts 11–12)

- **Controls row:**
  - Universe `Select`: presets, watchlists and Custom.
  - Benchmark security input.
  - Interval `Segmented` `D | W | M`.
  - Tail length (0–52; `0` = points) and a `Segmented` `Tails | Points`.
  - As-of `Today | date`, plus a time scrubber (`Slider` over the loaded dates) with a Play/Pause `Button` that steps through them (deterministic; paused when hidden).
  - Labels toggle, and Advanced parameters (`w`, `N`, `m`) with a reset to the defaults.
- **Plot** (uPlot axes and cursor; one `draw` hook paints everything in one pass):
  - x = RS-Ratio, y = RS-Momentum, dashed 100/100 crosshair.
  - Soft quadrant fills at ≤ 8 % alpha, computed from `--up` (Leading), `--series-3` (Weakening), `--down` (Lagging) and `--accent` (Improving) via `color-mix`. These fills are the brief's one permitted gradient-like fill.
  - Quadrant labels sit in the corners: Improving top-left, Leading top-right, Weakening bottom-right, Lagging bottom-left.
  - Tails are polylines with per-period dots, fading with age. The head is a square marker plus a ticker label, placed by greedy collision avoidance.
- **Interaction:**
  - Hover shows a tooltip: ticker, name, date, RS-Ratio, RS-Momentum, quadrant, heading°.
  - Click focuses a security (others dim). Double-click calls `onNavigateSymbol`.
- **Right rail:** a `DataTable` with a `Checkbox` "Show" column (the header toggles all), ticker, name, quadrant `Chip`, RS-Ratio and RS-Momentum, quadrant filter chips, and sorting. Members with `insufficient_history` or `no_data` are greyed and unchecked, with a reason tooltip.

### 4.8 `OVD` — Option Volatility Surface (prototype `10-vol-surface.html`, ref layout 04)

- **Header strip:** underlying name and spot, a price-source `Select` (`Mid | Bid | Ask | Mark`), and an As-of `TextInput` `kind: "date"` with ‹ › stepping `Button`s.
- **Function tabs** (Panel Host): `Vol table | 3D surface | Term | Skew | Prices | Dividends`. "Dividends" is `disabled`, and its help text reads "Dividend schedule: not in v1".
- **Controls row:**
  - Axis `Select` (`Moneyness | Strike`) and Tenor `Select` (`Listed | Fixed tenors`).
  - `Checkbox` Local vol is disabled ("not in v1").
  - `Checkbox` Strikes overlays the quote points; `Checkbox` Match scales locks the vol axes across tabs.
  - A diagnostics `Chip` reads "Calendar arb n · Butterfly n".
- **3D surface:** an isolated WebGL2 renderer with no 3D library.
  - The mesh is at most 64×64 and coloured by the prototype's sequential ramp built from tokens.
  - The axis box has back walls with gridlines, and a 2D overlay carries the tick labels (term dates, moneyness %, vol %).
  - Modes: Track (hover readout of tenor/moneyness/IV), Rotate (drag), Pan (shift-drag), Zoom (wheel), Flat (top-down heat view) and Reset.
  - Options → "Copy image" uses `canvas.toBlob`.
  - On `webglcontextlost` the view shows a `Statement` and restores on `webglcontextrestored`.
- **Vol table:** a `DataTable` (rows are expiries with date and days; columns are axis nodes) with `HeatCell` IV % to 1 decimal. Interpolated cells show at 62 % text and extrapolated cells in ghost text.
- **Term:** uPlot ATM IV and 90 %/110 % IV versus tenor.
- **Skew:** uPlot IV versus moneyness for up to 8 expiries, with legend toggles.
- **Prices:** a `DataTable` of every input quote (bid, ask, price used, IV, used flag, reason, volume, OI), paginated at 200 rows.

### 4.9 `SPLC` — Supply Chain (prototype `11-supply-chain.html`, ref layout 05)

- **Toolbar:**
  - `Segmented` `Chart | Table`, As-of date, Currency `Select` and Source `Select` (`All | Listed only`).
  - A filter input with chips for domiciles, sectors and market-cap range.
  - Sort by (`Exposure % | Market cap | Metric`).
  - Colour coding (`1D % | 1M % | YTD % | Market cap | Revenue YoY % | Relationship share %`).
  - Peers (`Industry peers | None`).
  - "Show events" is disabled (not in v1).
- **Statement** (honest metric semantics): "**{Name}'s exposure to related companies.** Suppliers are sorted by the share of their revenue that comes from {Name}; customers by the share of {Name}'s revenue they represent."
- **Chart view:**
  - Supplier cards sit in a left column and customer cards in a right column, up to 20 each (the rest scroll, with "+N more").
  - Hub nodes are labelled "{n} suppliers" and "{n} customers". The center card shows the company, ticker and disclosed revenue concentration. Peer cards sit below a peers hub.
  - **Edges and hubs** render on an isolated WebGL2 canvas (instanced lines). **Cards** are a positioned DOM layer of UI-kit elements (≤ 61 cards), because text must use Inter.
  - Each card shows its name, "Rev x.xx %" and the metric value, and its fill uses the `HeatCell` ramp for the chosen metric.
  - An info marker (accent, D5) opens a `Tooltip` with the literal quote, document hash, page, period, `review_status` (`auto_extracted` vs `human_verified`) and `resolution_state`. Pending entities are labelled "Unverified match".
- **Table view:** a `DataTable` with relation, name, ticker, country, share %, metric, period, source and review status.
- **Navigation:** click calls `onNavigateSymbol`, and double-click re-centers the graph on that company.

### 4.10 `MAP` — Geo Map (prototype `12-geo-map.html`, ref layout 06)

- **Toolbar:**
  - A local search box over Natural Earth places and the loaded features (no network).
  - "Browse datasets" toggles the right rail.
  - The Actions `Menu` offers "Export in-view features (CSV)", "Export PNG" and "Reset view".
  - Function tabs (Panel Host): `Map | Table | Chart | News`. News is disabled; its help text reads "Geo-tagged news is not in v1".
- **Map:**
  - MapLibre GL JS uses the **CSP build**: the worker is set with `setWorkerUrl` to a same-origin bundled file, so `tauri.conf.json` stays unchanged.
  - The style is built at runtime from tokens: `--bg` water, `--surface` land, `--line-strong` borders, `--line-soft` admin-1, and `--text-faint` uppercase labels.
  - Basemap GeoJSON is imported as JS modules and passed as `data` objects (never URLs, because the CSP has no `connect-src 'self'`).
  - Glyph PBFs (Inter, OFL) are served via `maplibregl.addProtocol('sentinel-glyphs', …)` from bundled base64.
  - The projection is Web Mercator with `maxZoom` 8. There are zoom controls, and the built-in attribution control is replaced by a footer line listing basemap and dataset credits, as each license requires (Q8).
- **Layers:**
  - Point layers render as circles, coloured from `--series-*` and sized by `sqrt(metric)` with a legend popover.
  - The country choropleth joins on ISO3 with the heat ramp.
  - The Draw tool offers rectangle and radius selection, and filters the Table and Chart tabs.
- **Right rail ("Map content"):**
  - Active layers, each with a visibility `Checkbox`, swatch, a field filter (`All` / numeric range) and remove.
  - "Suggested datasets", "New datasets" and "View all datasets" lists come from `xa.geo.catalog.v1`, each with a status `Chip` (`Available`, `Demo`, `BYOK`, `Not in v1`).
- **Table and Chart tabs:**
  - **Table:** a `DataTable` of the features in view, capped at 1,000 rows sorted by metric. A footer reads "Showing 1,000 of N in view".
  - **Chart:** a uPlot bar of the top 20 countries by count or metric sum.

### 4.11 `BT` — Backtest (prototype `14-backtest.html`, ref layout 13)

- **Toolbar:**
  - Date range with a `Today` toggle.
  - **Edit** popover: strategy `Select`, parameter inputs, direction `Segmented` (`Long only | Long/short`), commission and slippage in bps, initial cash, and execution (`Next open | Next close`).
  - **Options** `Menu`.
  - **Run** `Menu` with the items "Alert" (disabled: "Strategy alerts arrive with the alerts Spec"), "Parameter optimization" and "Multi-asset analysis".
  - Function tabs (Panel Host) `Chart | Table | Scatter`.
- **Chart tab** (Lightweight Charts; synced crosshair):
  - The price pane (split-adjusted, labelled) carries entry and exit markers: long entries and short exits as ▲ in `--up`, short entries and long exits as ▼ in `--down`, each with a quantity tooltip.
  - The P&L pane shows cumulative P&L with a last-value chip.
  - The indicator pane shows the strategy indicator from `indicator`, e.g. MACD with its signal line.
- **Table tab:** a `DataTable` of round trips.
- **Scatter tab:** uPlot of trade P&L % against bars held.
- **Statistics rail:**
  - A Summary table with **Long / Short / Total** columns: Trades, Winners, Losers, P&L, P&L %.
  - An Additional block: avg P&L, gross wins, gross losses, avg win, avg loss, max win, max loss, avg bars, Sharpe, Sortino, total return, best trade %, worst trade %, win ratio %, loss ratio %, max DD %, max DD duration, recovery from max DD, max DD period, max run-up %, max run-up duration.
  - Any open trade is shown separately.
- **Parameter optimization:** choose 1–2 parameters with value lists (≤ 400 combinations) and an objective (`Sharpe | Total return | Max DD | Win ratio`).
  - Results appear as a `DataTable` `HeatCell` grid with in-sample and hold-out columns.
  - A `Statement` warns "**In-sample optimization overstates results.** Judge on the hold-out column."
  - Clicking a cell applies the parameters.
- **Multi-asset:** the same strategy runs independently on up to 50 securities, with a `DataTable` of results. Clicking a row loads that security. This is not a portfolio backtest.

### 4.12 Demo Fixtures (deterministic, generated by the real kernels)

- The generator is `#[cfg(test)] apps/desktop/src-tauri/src/analytics/demo_fixtures.rs`, seeded `20261207`, and never compiled into release binaries.
  - It synthesizes inputs (seeded GBM prices; SVI-shaped option chains; graph and geo records sampled near Natural Earth places) and runs the **real kernels and op encoders**.
  - It writes `SXA1` bytes as base64 TS modules: `apps/desktop/src/widgets/analytics/demo/fixtures/<op>__<variant>.ts`, each exporting `{ generatedAtUtc, bytesB64 }`.
  - Every fixture is anchored on the shared UI 2.0 demo instant `2026-12-07T15:45:01Z` (SPEC-0020 §4.14; as-of and `generatedAtUtc`), the same instant SPEC-0008 and SPEC-0021 use.
  - **Why Rust, not TS:** the sibling packs build their demo fixtures in TS with `apache-arrow` and seeded `mulberry32`, because their fixtures are raw datasets. This pack's fixtures are kernel *outputs*. Producing them in TS would duplicate the kernels, so they come from Rust.
  - Regeneration: `SENTINEL_REGEN_FIXTURES=1 cargo test -p sentinel-desktop analytics::demo_fixtures`. The default test run re-encodes in memory and asserts byte equality with the committed files (drift guard).
- **Variants:**

  | Widget | Demo variants |
  |---|---|
  | `RATIO` | NVDA vs SPY; periods `{6M, 1Y, 3Y}` × windows `{60, 120, 250}` |
  | `RRG` | `us_sectors` (11 ETFs vs SPY), `us_large_sample` (60 names vs SPY), `b3_large_sample` (20 names vs IBOV); `{D, W, M}`; full history for tails and scrubbing |
  | `OVD` | TSLA (equity skew) and BTC (crypto smile); Listed and Fixed tenors; Moneyness and Strike axes |
  | `SPLC` | AAPL-centred graph (14 suppliers, 14 customers, 2 peers) |
  | `MAP` | Catalog, 4 point layers (~25,000 points), 1 choropleth |
  | `BT` | SPY-like 2010–2021 daily MACD(12,26,9) long/short, a 9×9 optimization grid, a 10-asset multi run |

- **`BT` in M1:** the fixture uses a `#[cfg(test)]` next-open fill simulator. Its `meta.warnings` contains `"demo: simplified fills"`. M2 regenerates it with the `SPEC-0017` engine.
- Controls that would need an uncomputed variant are disabled in demo mode, with the tooltip "Live compute needs the data host".
- Total fixture size is ≤ 2.5 MB base64, loaded with dynamic `import()` only in demo mode.

### 4.13 Dependencies, Assets & Licenses

- **Rust:** none new. Core uses `std` plus its declared `arrow-*`. The host uses the SPEC-0006 / SPEC-0011 set (`arrow-ipc`, `serde_json`, `jiff`, `tokio`, `tracing`). `cargo deny check` stays unchanged.
- **npm (declared in `apps/desktop/package.json` by the pre-Wave-4 Architect npm chore, XS-5; never edited here):**

  | Package | License | Status |
  |---|---|---|
  | `lightweight-charts` 5.x | Apache-2.0 (NOTICE attribution, Q8) | already planned by SPEC-0008 |
  | `uplot` 1.6.x | MIT | |
  | `maplibre-gl` 5.x | BSD-3-Clause | CSP build used |
  | `apache-arrow` | Apache-2.0 | already planned by SPEC-0008 |

- **Assets committed under `map/assets/`** (each with a `SOURCES.md`: source URL, version, SHA-256, preprocessing command; no runtime network):
  - **Natural Earth v5.1.2 1:50m** (public domain): countries, boundary lines, coastline, lakes, admin-1 where available at 1:50m, and populated places with population ≥ 500k. Preprocessed offline to 5-decimal coordinates, ≤ 6 MB total.
  - **Inter glyph PBFs** (SIL OFL 1.1, with the license text): Regular and Medium, Latin ranges `0-255`, `256-511`, `8192-8447`. Generated offline.

---

## 5. Performance & RAM Budget

Fixtures are seeded `20261207`. Benches: `crates/sentinel-core/benches/analytics_bench.rs` (Criterion) and `apps/desktop/src-tauri/tests/analytics_perf.rs` (recorded, gating), plus vitest and Edge-recorded metrics in the handoff.

| Path | Budget |
|---|---|
| `ratio_analysis`, 10 y daily (2,520 bars), window 120 | p95 **< 2 ms** |
| `rotation`, 500 securities × 10 y weekly | p95 **< 20 ms** |
| `implied_vol` round trip | **< 2 µs** per option |
| `build_surface`, 5,000 quotes → 11 × 12 grid | p95 **< 15 ms** |
| `target_positions` + `round_trips` + `trade_stats` + `perf_stats`, 10 y daily | p95 **< 1 ms** |
| Host `xa.ratio.v1`, warm (storage read + kernel + `SXA1` encode) | **< 40 ms** |
| Host `xa.rotation.v1`, 500 × 2 y daily + warm-up (~ 300k bars) | **< 400 ms** |
| Host `xa.ovd.surface.v1` | **< 80 ms** |
| Host `xa.geo.layer.v1`, 200,000 points | **< 150 ms** |
| M2 `xa.bt.run.v1`, 10 y daily | **< 120 ms** |
| M2 `xa.bt.optimize.v1`, 400 combinations | **< 2 s**, host memory **< 64 MB** |
| `SXA1` decode in the worker, 200,000-row part | **< 15 ms** |
| First paint after data: `RATIO` (4 charts) | **< 60 ms** |
| `RRG`, 500 points with 8-period tails: redraw / hover frame | p95 **< 16.67 ms** / **< 8.33 ms** |
| `OVD` 64 × 64 rotate; `SPLC` 61 cards + 1,000 edges; `MAP` 35,000 points pan/zoom at 1920 × 1080 | frame p95 **< 16.67 ms** each |
| Hidden panel (`setVisible(false)`) | **0** `requestAnimationFrame` callbacks and **0** WebGL draw calls in 5 s |

**Memory:**

- JS heap plus GPU per panel: `MAP` **≤ 160 MB**, `OVD` **≤ 60 MB**, every other widget **≤ 40 MB**.
- All six open together in demo mode add **≤ 350 MB** to the WebView (within the app ceiling of 1,500 MB).
- 20 mount/unmount cycles produce **zero** listener, DOM-node or WebGL-context growth.

**Bundle:**

- The eager pack chunk (`index.ts` plus registrations) is **≤ 15 KB gz**.
- Lazy chunks, excluding shared libraries: **≤ 80 KB gz** for each of `RATIO`, `RRG`, `SPLC` and `BT`; **≤ 60 KB gz** for `OVD`.
- Map assets are **≤ 7 MB**. The Tauri bundle grows by **< 10 MB**.

**Anti-regression gate:** benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run from the worktree root and record literal outputs in `.sentinel/handoff.json` and the PR description:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core
cargo test -p sentinel-desktop
cargo test --workspace
cargo bench -p sentinel-core --bench analytics_bench
cargo deny check
python3 tools/check_deps.py
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src/widgets/analytics'); bad=[str(p) for p in root.rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and '__tests__' not in p.parts and 'fixtures' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bconsole\.(log|debug|info)\s*\(|\bfetch\s*\(|XMLHttpRequest|new\s+WebSocket|EventSource|<table\b|from\s+[\'\"](\.\./)+(ipc|shell|command-bar|registry/(bootstrap|mock))', p.read_text(encoding='utf-8'))]; assert not bad, f'ANALYTICS_PACK_HYGIENE:{bad}'; print('ANALYTICS_PACK_HYGIENE_OK')"
python3 -c "import pathlib, re; root=pathlib.Path('apps/desktop/src/widgets/analytics'); bad=[str(p) for p in root.rglob('*') if p.is_file() and p.suffix in {'.ts','.css','.html'} and '__tests__' not in p.parts and re.search(r'\bhsla?\(|createElement\(\s*[\'\\\"]table|monospace|JetBrains|\bMono\b|bloomberg|\bbbg\b|refinitiv|tradingview|terafab|\bjdk\b|rrg research', p.read_text(encoding='utf-8', errors='ignore'), re.I)]; assert not bad, f'ANALYTICS_DESIGN_BRAND:{bad}'; print('ANALYTICS_DESIGN_BRAND_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('crates/sentinel-core/src/analytics').rglob('*.rs') if re.search(r'\.unwrap\(\)|\.expect\(|println!|dbg!|todo!|unimplemented!|std::fs|std::net|std::time::SystemTime', p.read_text(encoding='utf-8').split('#[cfg(test)]')[0])]; assert not bad, f'CORE_ANALYTICS_PURITY:{bad}'; print('CORE_ANALYTICS_PURITY_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

**Visual capture (local, Windows with Microsoft Edge, recorded; not a CI gate).** The entry point is the SPEC-0020 demo workspace `?demo=1&fn=<url-encoded command line>` (one tab, the function maximized, real UI 2.0 chrome, mock DataHub, frozen instant `2026-12-07T15:45:01Z`); there is no other deep link. The tool is the Playwright CLI from SPEC-0020's `@playwright/test`, Edge channel, exactly as SPEC-0008/SPEC-0021:

```bash
npm --prefix apps/desktop run dev   # background; http://localhost:1420
OUT="$PWD/docs/screenshots/ui-2.0/spec-0022"
shot() { npx --prefix apps/desktop playwright screenshot --channel msedge --viewport-size "1920,1080" --wait-for-timeout 2500 "$1" "$OUT/$2-1920x1080.png"; }
A="http://localhost:1420/?demo=1&fn="
shot "${A}NVDA%20RATIO" ratio;  shot "${A}TSLA%20OVD" ovd;   shot "${A}AAPL%20SPLC" splc
shot "${A}MAP" map;             shot "${A}SPY%20RRG" rrg;    shot "${A}SPY%20BT" bt
```

The WebGL views (`OVD`, `SPLC`, `MAP`) need GPU or SwiftShader rasterization, so captures never disable the GPU. If the owner picks `ROT` as the canonical code (Q2), `fn=SPY%20ROT` is used and the file name stays `rrg`.

---

## 7. Binary Acceptance Criteria

**S1 and boundaries**
- [ ] `python3 tools/check_deps.py` exits `0`. `sentinel-core` has no new dependency, and `cargo tree -p sentinel-core -e normal` is identical before and after. No Rust dependency was added anywhere, and `Cargo.lock` is unchanged.
- [ ] `crates/sentinel-core/src/lib.rs` differs by exactly the `pub mod analytics;` line and one doc bullet. `crates/sentinel-core/Cargo.toml` differs by exactly the `[[bench]]` entry.
- [ ] `apps/desktop/src-tauri/tauri.conf.json`, `registry/**`, `ipc/**` and `widgets/index.ts` are byte-identical to `main`.

**Kernels (offline, `cargo test -p sentinel-core`)**
- [ ] `ols`:
  - The exact line `y = 2x + 1` gives `β = 2`, `α = 1`, `R = R² = 1` and all standard errors `0`, within `1e-12`.
  - Anscombe set I matches `fixtures/analytics/ols_cases.json` within `1e-12` relative.
  - `n < 3` or `Sxx = 0` returns a typed error.
- [ ] `rolling_pearson` with `window = n` equals the full-sample Pearson R within `1e-12`. The warm-up prefix is exactly `window − 1` `NaN`. A zero-variance window gives `NaN`.
- [ ] `ratio_analysis` extrema pick the earliest index on ties. The correlation output covers the full display window when `corr_window + 1` extra bars are supplied, and too little history gives `InsufficientData`.
- [ ] `rotation`:
  - (a) The first finite RS-Momentum index equals `warmup_periods(p) = w + 2N + m − 3` for D, W and M defaults.
  - (b) A security whose relative strength follows a 26-period sinusoid visits quadrants in the order Improving → Leading → Weakening → Lagging, and its trajectory's signed shoelace area is negative (clockwise).
  - (c) Exactly 100/100 maps to Leading.
  - (d) Weekly joining uses ISO weeks, and a security with a missing week drops only that week.
- [ ] `vol`:
  - (a) `implied_vol(black76(σ))` recovers σ within `1e-10` for σ ∈ {0.05, 0.2, 0.6, 1.5, 3.0}, K/F ∈ {0.5, 0.8, 1, 1.25, 2} and T ∈ {7 d, 0.5 y, 5 y} whenever vega > `1e-12·F`.
  - (b) Prices outside no-arbitrage bounds return `None`.
  - (c) A constant-σ chain produces a surface equal to σ in every in-range cell within `1e-12`.
  - (d) Quoted nodes are reproduced exactly, and cells beyond the tenor range are `Missing`, never extrapolated.
  - (e) An injected calendar inversion and a non-convex strike triple are each counted exactly once.
  - (f) The put–call-parity forward recovers a planted forward within `1e-10`.
- [ ] `signals`:
  - EMA, MACD, RSI-Wilder and Bollinger match `fixtures/analytics/signal_cases.json` within `1e-12`.
  - **No-look-ahead property:** for 1,000 seeded random paths and every rule, changing `close[t+1..]` never changes `target_positions[..=t]`.
- [ ] `perf`:
  - The NAV path `[100,120,90,110,130,80,140]` gives `max_drawdown = 1 − 80/130` within `1e-15`, with the duration and recovery bars of `perf_cases.json`.
  - A constant-return NAV gives `sharpe = None`.
  - Sortino uses all `n` periods in its denominator.
  - FIFO `round_trips` pairing matches the fixture, and open trades are excluded from win/loss counts.
- [ ] Determinism: two runs of every kernel on the bench fixtures give bit-identical outputs (SHA-256 over the `f64` bytes).
- [ ] `analytics_schema_parity`: `schema::describe_all()` equals the committed `schemas.generated.json`.

**Host ops (offline, `cargo test -p sentinel-desktop`, temp storage fixture)**
- [ ] `xa.ratio.v1` and `xa.rotation.v1` return a valid `SXA1` envelope with `meta` first and the parts and schemas of §4.3, built from Arrow IPC streams (no JSON anywhere in the result).
- [ ] A bar with `timestamp > asOf` never contributes (D3 leak test).
- [ ] `Raw` works. `TotalReturn` returns `AdjustmentUnavailable` while storage lacks `query_corporate_actions`.
- [ ] Error paths:
  - An unknown op gives `UnknownOp`.
  - Absent datasets for `ovd`, `splc` and `geo` give `DatasetUnavailable { dataset }`.
  - `bt` gives `EngineUnavailable { engine: "squant_backtest" }` in M1.
  - Args over 64 KiB or with unknown fields give `InvalidArgument`.
  - A 600-member universe gives `InvalidArgument`.
- [ ] A 200,000-feature geo fixture round-trips through `SXA1` with every row intact. The logs captured during the tests contain no FIGI, ticker or args text (S5).
- [ ] The demo-fixture drift guard passes: committed `demo/fixtures/*.ts` equal the in-memory regeneration byte-for-byte, and their total size is ≤ 2.5 MB.

**Widgets (vitest + jsdom, fake `DataHubClient`)**
- [ ] `widgets/analytics/index.ts` exports `WIDGET_REGISTRATIONS` with the six registrations and codes of §4.5. Each satisfies `isRegistration`, and the registry discovers them through the `../widgets/*/index.ts` glob.
- [ ] **Live-vs-demo rule:**
  - With the stock mock DataHub (0-byte buffer) every widget renders the "Demo data" label and reports `{ code: '*', sourceProvider: 'demo' }`.
  - With a fake hub returning committed fixture envelopes marked `demo: false`, no widget shows the label.
  - The rejection kinds `unknown_op`, `dataset_unavailable`, `engine_unavailable` and `not_ready` engage demo mode. `invalid_argument`, `storage` and `internal` do not; they render an error `Statement`.
- [ ] Every query carries `asOfUtc`. Security inputs go through `resolve_identity`, and a bare ticker never appears in op args.
- [ ] `setVisible(false)` gives zero `requestAnimationFrame` callbacks for 5 s (spy). `unmount()` releases every listener, observer, chart, worker reference and WebGL context. 20 mount/unmount cycles produce zero growth.
- [ ] Clicking an `RRG` row, an `SPLC` card or a `BT` multi-asset row calls `ctx.onNavigateSymbol` with a FIGI.
- [ ] Per-widget behaviour:
  - `RATIO` hides panes on Regression/Correlation toggles and recomputes only on **Set**.
  - `RRG` tail length 0 renders points only.
  - `OVD` "Dividends" and "Local vol" are disabled.
  - `SPLC` provenance tooltips show the quote, page and review state (D5).
  - `MAP` News is disabled.
  - `BT` "Alert" is disabled.

**Visual acceptance (Microsoft Edge, 1920×1080, demo mode, single-panel layout, §6 capture)**
- [ ] Vitest (jsdom, demo hub) asserts that every `data-region` of the §4.5 region map exists for each widget and that the `demo-label` region is present.
- [ ] Each capture below exists, is non-blank, and is attached to the PR next to its prototype's PNG (`docs/design/ui-2.0/png/`) or a same-size Edge capture of the prototype HTML. The reviewer opens both images, compares layout, regions, density, typography and colour use side by side, and records `visual_review: PASS` with both paths in the handoff.

  | Capture | Prototype |
  |---|---|
  | `docs/screenshots/ui-2.0/spec-0022/ratio-1920x1080.png` | `09-ratio.html` |
  | `docs/screenshots/ui-2.0/spec-0022/ovd-1920x1080.png` | `10-vol-surface.html` |
  | `docs/screenshots/ui-2.0/spec-0022/splc-1920x1080.png` | `11-supply-chain.html` |
  | `docs/screenshots/ui-2.0/spec-0022/map-1920x1080.png` | `12-geo-map.html` |
  | `docs/screenshots/ui-2.0/spec-0022/rrg-1920x1080.png` | `13-rrg.html` |
  | `docs/screenshots/ui-2.0/spec-0022/bt-1920x1080.png` | `14-backtest.html` |
- [ ] No third-party brand name, logo or wordmark appears in any capture except the license-mandated data credit line of `MAP` (Q8).

**Performance, hygiene and process**
- [ ] §5 budgets are met, with benchmark, vitest and Edge-recorded metrics.
- [ ] `ANALYTICS_PACK_HYGIENE_OK`, `ANALYTICS_DESIGN_BRAND_OK` and `CORE_ANALYTICS_PURITY_OK` are printed.
- [ ] The handoff reports `OVD`, `SPLC`, `MAP`, `RATIO`, `RRG` and `BT` as **not** ready for promotion while they run on demo data. Promotion to `Implemented` is an Architect edit in `command_status.rs`, made only after live data (Appendix A).
- [ ] All Section 6 commands exit `0`, with literal outputs recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

**Milestone M2 (separate PR, after SPEC-0017 is on `main`)**
- [ ] `xa.bt.run.v1` drives `sentinel_squant::analytics::backtest::BacktestSession` with no fill/cost/NAV logic in `src-tauri/src/analytics/bt/**`, verified by review plus a grep for `commission`/`slippage` arithmetic outside argument mapping.
- [ ] A signal at bar `t` fills at `t+1`. A split inside the window keeps NAV continuous within `1e-9`, inherited from `SPEC-0017`.
- [ ] Without the corporate-action reader, the op returns `DatasetUnavailable { dataset: "corporate_actions" }`.
- [ ] `trade_stats`/`perf_stats` on engine outputs match `SPEC-0017` Python metrics on `perf_cases.json` within `1e-12` (XS-11a).
- [ ] The optimize and multi budgets of §5 are met.
- [ ] The `BT` demo fixtures are regenerated with the engine and their `"demo: simplified fills"` warning is gone.

---

## Appendix A — Cross-Spec Requests (Architect routes; none are executed by this Spec)

| ID | Owner | Request | Needed by |
|---|---|---|---|
| XS-1 | SPEC-0011 A1 | `bootstrap.ts` discovers `import.meta.glob(['../widgets/index.ts', '../widgets/*/index.ts'], { eager: true })` (already in SPEC-0011 §4.5). | M1 launch |
| XS-2 | SPEC-0011 A2 (Wave 4 pre-flight) | Additive `AnalyticsArrowQuery` member of `ArrowQueryRequest` (§4.1). `mock-datahub.ts` keeps resolving 0-byte buffers. | M1 launch |
| XS-3 | SPEC-0006 Amendment | <ul><li>`build.rs` emits `cfg(desktop_has_analytics)` iff `src/analytics/mod.rs` exists, mirroring SPEC-0015 §4.2.</li><li>`lib.rs` gets `#[cfg(desktop_has_analytics)] mod analytics;`.</li><li>Add the `fetch_analytics_arrow` binary command plus the `AnalyticsArrowArgs` DTO, and `AnalyticsHostContext` built from `AppState` storage handles.</li><li>New `IpcError` variants: `UnknownOp`, `DatasetUnavailable`, `EngineUnavailable`, `InsufficientData`.</li><li>`src/ipc` routes `kind: 'analytics'` and rejects with `{ kind, detail }`.</li></ul>If SPEC-0006 has already merged, the Architect lands this as a narrow follow-up before Wave 5. | M1 launch |
| XS-4 | SPEC-0011 A2 (single consolidated UI 2.0 catalog amendment) | <ul><li>`GR` → canonical **`RATIO`** "Ratio analysis" with alias `GR` (count unchanged).</li><li>`RATIO` asset classes narrowed from ANY to PRICED, scope `security` (unchanged).</li><li>New **`RRG`** (or `ROT`, Q2) "Relative rotation", Charting & Quant Stats, scope `either`, PRICED, alias the other of the pair only if the owner accepts the trademark risk.</li><li>New **`BT`** "Backtest", SQuant & AI Cockpit, scope `security`, PRICED, alias `BACKTEST`.</li><li>`OVD` asset classes `+CC`.</li><li>This Spec's delta: totals +2 (82 → 84), domains `[12,18,11,14,10,10,9]` before the sibling packs' codes; with SPEC-0021 and SPEC-0023 the consolidated total is 92, domains `[12,18,12,16,11,10,13]`.</li><li>Land it in the **single consolidated UI 2.0 catalog amendment** together with the codes of SPEC-0021 (`CRYP`, `GRID`, `BAS`, `CENB`) and SPEC-0023, updating `commands.rs`, `registry.rs`, `command_status.rs`, `catalog.ts`, the parity test, the dashboard tables and the CI `CATALOG_OK` assertion once.</li></ul> | M1 launch |
| XS-5 | SPEC-0020 / SPEC-0011 | <ul><li>UI kit components listed in §4.5, plus `readToken`, `DemoBadge` and the Panel Host API.</li><li>`package.json` deps from §4.13 through the pre-Wave-4 Architect npm chore: `uplot` and `maplibre-gl` are **new** asks beyond SPEC-0008's set.</li><li>Captures use the existing SPEC-0020 `?demo=1&fn=` entry point; no new deep link is requested.</li><li>The shared optional contract items C3 (`openFunction`), C4 (`userState`) and C5 (`resolveIdentity`) already requested by SPEC-0008 §4.1. This pack feature-detects them and adds no new item.</li></ul> | M1 launch (C3–C5 optional) |
| XS-6 | SPEC-0003 Amendment ("cross-asset datasets") | <ul><li>Corporate actions: reuse **SA-2** `AnalyticalReader::query_corporate_actions(figi, as_of, ex_start, ex_end)` (SPEC-0014 hard Wave 5 pre-flight); no second reader is requested.</li><li>Append and PIT query APIs for `option_chain_snapshots`, `supply_chain_edges`, `geo_features` and `geo_datasets`, using the core schemas of §4.2.8.</li><li>A watchlist-by-name read if missing.</li></ul> | Live OVD/SPLC/MAP, adjusted RATIO/RRG, M2 |
| XS-7 | SPEC-0004 Amendment | COTAHIST option fields (`TPMERC` 070/080, `PREEXE`, `DATVEN`, `ESPECI`) → `option_chain_snapshots` EOD rows with `settle`. | Live OVD (B3) |
| XS-8 | New provider Spec (crypto derivatives) | Deribit public options chain for BTC/ETH (mark/bid/ask IV, forward, OI) → `option_chain_snapshots`. Free, no key. | Live OVD (crypto) |
| XS-9 | New provider Spec (public geo datasets) | Ingest each dataset into `geo_features` and `geo_datasets`, with license and attribution metadata: WRI GPPD, NGA WPI, USGS earthquakes, FDIC SOD, EIA infrastructure, NOAA IBTrACS, NASA FIRMS (BYOK free key) and ISO 10383 MIC. | Live MAP layers |
| XS-10 | SPEC-0010 + SPEC-0013 Amendments | <ul><li>A `supply_chain.major_customers` extraction profile over SEC 10-K (customer-concentration notes, Item 1) and CVM FRE (customers > 10 % of revenue).</li><li>Output goes to `supply_chain_edges` with D5 provenance.</li><li>Counterparty names stay `pending` until D1 verification; anonymised customers are kept but never linked.</li></ul> | Live SPLC |
| XS-11 | SPEC-0017 Amendment | <ul><li>(a) Align the Python metric definitions with §4.2.7 and test them against `crates/sentinel-core/tests/fixtures/analytics/perf_cases.json`.</li><li>(b) Keep `BacktestSession` `pub` (no API change).</li><li>(c) Optionally expose `sq.ratio` / `sq.rotation` via a host service calling `sentinel_core::analytics`.</li></ul> | M2 |
| XS-12 | SPEC-0015 / future ingestion | Writers for `entity_map` (presets, peers, names) and `index_membership_pit` ("index members" RRG universe). | RRG presets, SPLC peers |
| XS-13 | Future alerts Spec (`AL`) | Strategy-signal alerts for the `BT` "Alert" menu. | Later |
| XS-14 | Human + Architect | One-line charter note in `crates/sentinel-core/AGENTS.md` §1: "pure, deterministic analytics kernels (`analytics`) over canonical types". | M1 merge |

## Appendix B — Open Questions for the Human Owner (with Architect recommendation)

1. **Core charter.** Should `sentinel-core` host the `analytics` kernels? *Recommendation:* yes. It is the only S1-clean home that is disjoint in Wave 5 and shared by the desktop host and SQuant.
2. **Trademark.** "Relative Rotation Graphs", "RRG" and the commercial RS-Ratio/RS-Momentum names are claimed as trademarks by a third party (verify before release). *Recommendation:* canonical code `ROT`, title "Relative rotation", labels "RS-Ratio"/"RS-Momentum", and no `RRG` alias unless you accept the risk. The pack registers both codes, so either decision needs no code change.
3. **`RATIO` vs `GR`.** *Recommendation:* make `RATIO` canonical and keep `GR` as an alias. They are the same function, and the catalog count stays at 82 for this code.
4. **`OVD` v1 data.** *Recommendation:* approve Deribit (free, live crypto) and B3 COTAHIST options (EOD) as the v1 sources, with US options BYOK later. Add `CC` to `OVD`'s asset classes.
5. **`SPLC` coverage.** A free disclosure-based graph is sparse: Apple-like companies whose suppliers file in Asia show few suppliers, and the COGS-share column is impossible. *Recommendation:* accept it with the coverage statement and provenance markers, and keep vendor graphs BYOK/premium, not in v1.
6. **`MAP` scope.** *Recommendation:*
   - a Natural Earth 1:50m bundled basemap (~6 MB, max zoom 8);
   - OSM excluded for ODbL reasons;
   - v1 datasets from XS-9, all public domain or CC BY;
   - a country choropleth instead of lines and polygons.
7. **M2 timing.** *Recommendation:* a single small follow-up PR on this Spec in the Wave 6 merge train, right after `SPEC-0017` merges. `BT` stays demo-only until then.
8. **License-mandated data credits vs the "no third-party names" rule.** Library notices are already settled by SPEC-0008: `attributionLogo = false`, with the NOTICE shown in HELP/About. Data licenses are a separate matter: CC BY (WRI GPPD) requires visible credit. *Recommendation:* allow one plain-text data-credit footer line in `MAP`, listing only the active layers' licenses. That line is legal attribution, not branding or trade dress.
9. **Visual acceptance method.** Pixel diffs against prototypes are not meaningful because the data differs. *Recommendation:* use structural region checks plus a recorded side-by-side reviewer verdict, as in §7.
10. **Parallelism.** This Spec carries six widgets. *Recommendation:* one implementer and one PR with ordered increments. If you want speed, split into two worktrees with disjoint subpaths (`{ratio,rotation,bt}` + core `ratio/rotation/signals/perf` vs `{ovd,splc,map}` + core `vol/schema`), merging the core-kernel half first.
11. **Demo freshness semantics.** *Recommendation:* demo views report `*` with `sourceProvider: 'demo'` plus the corner label, so they never look live. This is the same convention as SPEC-0008 and SPEC-0021.
12. **One query kind or two.** Should computed analytics fold into C1 `kind: 'dataset'` or keep their own `kind: 'analytics'` (§4.1)? *Recommendation:* keep two kinds. C1 stays a simple stored-table reader with string params, and `analytics` carries structured args, multi-part `SXA1` results and kernel compute. Folding is mechanical if you prefer a single frozen member.
