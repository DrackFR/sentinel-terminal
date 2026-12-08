# SPEC-0017: SQuant Analytics — Look-Ahead-Free Event-Driven Backtesting, Factor Research, Portfolio & Risk Analytics (`PORT`/`PRTU`), Optimization & Native Visualization

- **Spec ID:** `SPEC-0017`
- **Status:** `Draft`
- **Execution Wave:** `Wave 6 (Parallel — SPEC-0013 ∥ SPEC-0016 ∥ SPEC-0017 ∥ SPEC-0018)`
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Claude Opus 5.5 (clean context)`
- **Depends On:** `SPEC-0002`, `SPEC-0005`, `SPEC-0006`, `SPEC-0009`, `SPEC-0015`; renders inside the `SPEC-0016` dot-app host through its frozen `OutputRenderer` contract (no build-time dependency on SPEC-0016 code)
- **Target Subsystem(s):** `crates/sentinel-squant/src/analytics`, `python/squant` (`backtest`, `portfolio`, `risk`, `factors`, `viz`), `apps/desktop/src/squant/analytics`
- **Branch / Worktree Convention:** `feat/spec-0017-squant-analytics-libraries`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (corporate actions, raw-vs-adjusted, backtesting rigor), `docs/architecture/02-engineering-governance-and-ui.md` §7, `crates/sentinel-squant/AGENTS.md`, `apps/desktop/AGENTS.md`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 6 branch. This Spec MUST NOT edit `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`, `python/squant/{pyproject.toml,uv.lock}`, `apps/desktop/src-tauri/**`, `apps/desktop/src/registry/**`, `apps/desktop/src/squant/{index.ts,studio,apps,shared}/**` or `apps/desktop/package.json` — all were pre-wired by `SPEC-0015` / are owned by `SPEC-0016`. Every library used here is already declared in the `analytics`/`viz` layers by SPEC-0015 §4.12.


> **Amendment A1 (2026-12-08, Architect — `PORT`/`PRTU` desktop widget moves to SPEC-0024; requested by SPEC-0024 §4.11 / Q2):**
> 1. **Removed from this Spec.** The `PORT`/`PRTU` desktop widget is now owned by SPEC-0024 (`PORT` function tabs, SPEC-0024 Amendment A1). That means the §4.6 `PRTU` manager UI, the §4.6 `PORT` analytics UI and its tabs, the `codes: ['PORT', 'PRTU']` entry of `SQUANT_REGISTRATIONS`, and the two §7 widget criteria. With two registrations for `PORT`, `findWidget` would depend on discovery order. SPEC-0024 owns the vitest that exactly one discovered registration claims `PORT`.
> 2. **Kept in this Spec, unchanged.** The portfolio project files and `src/analytics/portfolio_store.rs`, the `analytics.portfolio.*` control ops, the `analytics.port.snapshot { portfolio, as_of }` job and its Arrow outputs, and all Python libraries (`backtest`, `portfolio`, `risk`, `factors`, `viz`). SPEC-0024 consumes these as frozen contracts. `SQUANT_REGISTRATIONS` keeps this Spec's other registrations, if any, and must not claim `PORT` or `PRTU`.
> 3. **Math ownership.** This Spec still owns the risk, VaR/CVaR, attribution and optimization math (§4.4, §4.5). SPEC-0024 references it and does not duplicate it. SPEC-0024's cross-spec request X-24-04 (VaR tail and 10-day horizon rules, skewness/kurtosis estimators) is answered by this Spec before SPEC-0024 M2.
> 4. **Boundary.** `apps/desktop/src/squant/analytics/**` stays in this Spec's closed list for the native renderers, charts and `renderers.ts`. SPEC-0024's own `PORT` UI paths are disjoint from it (SPEC-0024 §2). No other contract, vector or milestone of this Spec changes.

---

## 1. Goal

Deliver SQuant's analytics libraries so research on Sentinel's own point-in-time data reaches institutional rigor without look-ahead bias: a deterministic, streaming **event-driven backtest engine** in Rust (corporate actions applied at ex-date, information filtered by `known_at`, fills strictly after decisions, realistic costs and participation limits) driven from Python in vectorized-weights or callback mode; **factor research** (IC, quantile spreads, decay, turnover); **portfolio analytics** (valuation, performance, Brinson attribution, exposures), **risk** (covariance estimators, VaR/CVaR, stress, a transparent user-built fundamental factor model, risk decomposition) and **optimization** (skfolio/clarabel); the **`PORT`/`PRTU`** terminal widgets; and **native visualization** components (Scatter, Heatmap, Histogram, BoxPlot) themed by Obsidian & Brushed Silver tokens and mirrored by a parity-tested notebook theme. Only license-clean dependencies are used (no `vectorbt`, no GPL solvers).

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths below inside an isolated Git Worktree. Parallel Wave 6 boundaries — `SPEC-0013` (`crates/sentinel-extract/**`, `python/sentinel_extract/**`), `SPEC-0016` (`…/studio/**`, `python/squant/src/squant/{studio,apps}/**`, `apps/desktop/src/squant/{index.ts,studio,apps,shared}/**`), `SPEC-0018` (`…/assistant/**`, `python/squant/src/squant/ai/**`) — are disjoint.

### Authorized Paths (Closed List)
- `crates/sentinel-squant/src/analytics/**`
- `crates/sentinel-squant/tests/analytics_*.rs`, `crates/sentinel-squant/tests/fixtures/analytics/**`
- `crates/sentinel-squant/benches/backtest_bench.rs` *(replaces the SPEC-0015 stub)*
- `python/squant/src/squant/backtest/**`
- `python/squant/src/squant/portfolio/**`
- `python/squant/src/squant/risk/**`
- `python/squant/src/squant/factors/**`
- `python/squant/src/squant/viz/**`
- `python/squant/tests/analytics/**`
- `apps/desktop/src/squant/analytics/**` *(incl. `registration.ts` exporting `SQUANT_REGISTRATIONS`, `renderers.ts` exporting `OUTPUT_RENDERERS`)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`
- All other `crates/sentinel-squant/src/**` (SPEC-0009/0015/0016/0018 files), `python/squant/{pyproject.toml,uv.lock,license-allowlist.toml}`, `python/squant/src/squant/{__init__.py,_runtime,query,universe,fields,entities,studio,apps,ai}/**`
- `apps/desktop/src-tauri/**`, `apps/desktop/src/{ipc,registry,shell,command-bar,styles,telemetry,widgets}/**`, `apps/desktop/src/squant/{index.ts,ipc,studio,apps,shared,assistant}/**`, `apps/desktop/package.json`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.*`, `docs/history.jsonl`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Live/paper order routing, broker connectivity, OMS/EMS (Sentinel is a research terminal; no execution).
- Intraday/tick-level backtesting, options/derivatives pricing and Greeks (`OMON`/`OVD`), fixed-income analytics (curves, OAS), multi-currency margin accounting beyond FX translation of NAV.
- Vendor risk models or vendor factor data: the factor model here is built transparently from the user's own Sentinel data.
- `vectorbt`, `riskfolio-lib`, `backtrader`, `ecos`, `quantstats`, `zipline-reloaded` (license/maintenance exclusions, SPEC-0015 §4.12).
- Query language changes (`SPEC-0015`), app publishing and the dot-app host (`SPEC-0016`), AI features (`SPEC-0018`).
- Writing production data: portfolios are user project files (§4.5), never `sentinel-storage` writes.

---

## 4. Contracts & Types

Rules **S1** (no new crate edges; engine is pure Rust over `sentinel-core` types), **S2**, **S3/D4** (all tables via Arrow; > 1,000 rows never JSON), **S5**, **D1** (FIGI-keyed), **D3** (decisions see only `known_at <= decision_ts`; raw prices + dated events, never pre-adjusted history), **D5** (freshness on `PORT`) apply. Registration via the frozen `analytics::register(router, pool, cfg)`; host service name `backtest`; control ops prefix `analytics.`.

### 4.1 Backtest Engine (Rust, `src/analytics/backtest/**`)

```rust
pub enum Execution { NextOpen, NextClose, NextVwapProxy /* (O+H+L+C)/4 of the next bar */ }
pub enum DividendPolicy { CashAtPay, ReinvestAtEx }
pub struct Costs { pub commission_bps: f64, pub min_commission: f64, pub slippage_bps: f64, pub jcp_withholding: f64 /* default 0.15 */, pub dividend_withholding: f64 }
pub struct BacktestConfig {
    pub start: jiff::civil::Date, pub end: jiff::civil::Date,
    pub as_of: jiff::Timestamp,                 // dataset knowledge cutoff (D3); events with known_at > as_of do not exist
    pub initial_cash: f64, pub base_currency: sentinel_core::CurrencyCode,
    pub execution: Execution, pub costs: Costs, pub dividend_policy: DividendPolicy,
    pub max_participation: Option<f64>,         // fraction of bar volume; remainder cancelled & logged
    pub allow_short: bool, pub max_gross_leverage: f64,
    pub delisting: DelistingPolicy,             // LiquidateAtLastClose (default) | MarkToZero
}
pub struct Decision { pub decision_ts: jiff::Timestamp, pub targets: Vec<(sentinel_core::Figi, Target)> }
pub enum Target { Weight(f64), Shares(f64) }

pub struct BacktestSession { /* positions, cash, receivables, pending decisions, pending events */ }
impl BacktestSession {
    pub fn open(cfg: BacktestConfig, events: Vec<sentinel_core::CorporateActionEvent>) -> Result<Self, AnalyticsError>;
    /// Bars MUST arrive in non-decreasing timestamp order across calls (streaming; chunk ≤ 1,000,000 rows).
    pub fn feed_bars(&mut self, bars: &sentinel_core::AnalyticalBatch /* ohlcv + figi */) -> Result<(), AnalyticsError>;
    pub fn submit(&mut self, d: Decision) -> Result<(), AnalyticsError>;
    pub fn snapshot(&self) -> PortfolioState;    // what a strategy may see at the current sim time
    pub fn finish(self) -> Result<BacktestOutputs, AnalyticsError>; // Arrow: equity, positions, trades, ledger
}
```

- **No look-ahead by construction:** a decision with `decision_ts = t` fills only on the first bar with `timestamp > t` (`Execution::*` are all "next bar"); a same-bar fill is unrepresentable. A decision submitted with `decision_ts` earlier than the latest bar already fed fails `AnalyticsError::DecisionInThePast`.
- **Corporate actions at ex-date (economic accounting):** on the ex-date bar, before fills: splits/reverse splits/bonus multiply quantity by `ratio_numerator / ratio_denominator` and divide cost basis; cash dividends/JCP create a receivable (`net = gross × (1 − withholding)`) settled to cash on `pay_date` (or ex-date when unknown) — or reinvested at the ex-date open under `ReinvestAtEx`. `Subscription`/`Spinoff` are not modeled: logged as `UnsupportedCorporateAction` in the ledger, position unchanged. The event set is exactly the events with `known_at <= cfg.as_of`; **strategy-visible** information (`snapshot()`, Python `Context`) is filtered by `known_at <= decision_ts`.
- **Prices:** engine consumes RAW OHLCV only (Rule D3); NAV is continuous across splits and dividends by construction (no adjusted-price shortcuts).
- Determinism: `BTreeMap` state, stable ordering by `(timestamp, figi)`, no wall clock, no randomness; identical inputs → bit-identical Arrow outputs.
- Output schemas (Arrow): `equity(ts_ns, nav, cash, receivables, gross_exposure, net_exposure, turnover)`, `positions(ts_ns, figi, quantity, price, market_value, weight)`, `trades(ts_ns, figi, side, quantity, price, commission, slippage, decision_ts_ns, reason)`, `ledger(ts_ns, figi, kind, amount, quantity_delta, note)`.
- Host service `backtest`: methods `open`, `feed` (Arrow input), `submit`, `snapshot`, `finish` (Arrow outputs); one session per job, dropped at job end.

### 4.2 Python Backtesting API (`python/squant/src/squant/backtest/`)

```python
def run(strategy: "pa.Table | Strategy", *, universe: "U | None" = None, start, end, as_of,
        rebalance: Literal["D", "W", "M", "Q"] = "M", execution: Literal["next_open", "next_close", "next_vwap_proxy"] = "next_open",
        costs: Costs = Costs(), initial_cash: float = 1_000_000.0, currency: str,
        dividend_policy: Literal["cash_at_pay", "reinvest_at_ex"] = "cash_at_pay",
        max_participation: float | None = 0.1, benchmark: str | None = None, seed: int = 0) -> "BacktestResult": ...

class Strategy:
    def on_rebalance(self, ctx: "Context") -> Mapping[str, float]: ...   # FIGI-literal -> target weight

class Context:
    decision_ts: datetime
    def query(self, q, **kw) -> pa.Table: ...      # forces as_of=decision_ts, pit="rolling"; later as_of -> ValueError
    def portfolio(self) -> pa.Table: ...           # engine snapshot (positions, cash)

class BacktestResult:
    equity: pa.Table; positions: pa.Table; trades: pa.Table; ledger: pa.Table
    metrics: dict[str, float]                      # §4.4
    def report(self) -> "SqChart": ...             # equity, drawdown, monthly-returns heatmap
```

- Vectorized mode: `strategy` is a `(decision_ts, figi, weight)` table; `run` validates every `decision_ts` against the PIT query metadata of its producing query when present (`squant.as_of`/`squant.pit`) and refuses tables whose metadata shows `pit = fixed` with `as_of > decision_ts` (`LookAheadInputError`).
- Data feed: raw bars + corporate actions are streamed per calendar year through `sq.query` (`adjust raw`) and fed to the session; peak worker memory is bounded by one year of bars.
- `squant.factors.forward_returns(...)` produces label columns tagged `squant.role = "label"`; `Context.query` and vectorized `run` reject any table carrying label columns.

### 4.3 Factor Research (`python/squant/src/squant/factors/`)

- `ic(factor, fwd_returns, method="spearman"|"pearson", by=None)` per date + summary (mean, t-stat, IR); `quantile_returns(factor, fwd_returns, n=5)` with long-short spread; `decay(factor, horizons=[1,5,21,63])`; `turnover(factor, n)`; `neutralize(factor, by=["sector"])` delegating to SQuant Query functions; `factor_report(...) -> SqChart`. All inputs are Arrow tables produced by `sq.query` with `pit = "rolling"`.

### 4.4 Portfolio, Performance & Attribution (`python/squant/src/squant/portfolio/`)

- `Portfolio.from_ledger(path)` / `.from_holdings(table)`; valuation at `as_of` (raw prices × quantities, FX-translated to base currency via `fx.close` fields when present, else `CurrencyConversionUnavailable`).
- Metrics (daily or periodic returns, annualization factor explicit): total & annualized return, volatility, Sharpe, Sortino, max drawdown + duration, Calmar, beta/alpha vs benchmark, tracking error, information ratio, hit rate, skew, kurtosis, turnover.
- Attribution: Brinson–Fachler (allocation, selection, interaction) by any `ref.*` group, single- and multi-period (geometric linking, Carino); returns-based factor regression (statsmodels OLS with Newey–West errors).
- Exposures: weights by sector/country/currency/asset class from `ref.*` fields at `as_of`.
- Optimization `portfolio.optimize(...)`: skfolio estimators (mean-variance, minimum variance, risk parity, hierarchical risk parity, maximum diversification, CVaR) with constraints (bounds, group caps, turnover, tracking error, budget) solved by `clarabel`; infeasibility returns a typed error, never silently relaxed constraints.

### 4.5 Risk & Factor Model (`python/squant/src/squant/risk/`)

- Covariance: sample, EWMA (half-life), Ledoit–Wolf (scikit-learn); VaR/CVaR: historical, parametric normal, Cornish–Fisher, at 95/99%, 1-day and 10-day; GARCH(1,1) volatility via `arch`.
- Stress: historical window replay (user-chosen date ranges) and hypothetical shocks by factor/group; risk decomposition (marginal, component, % contribution).
- **Sentinel fundamental factor model (transparent):** per-date cross-sectional WLS (`√market_cap` weights) of returns on style factors built with SQuant Query at each date (`size`, `value`, `momentum` 12-1, `quality` ROE, `low_vol` 1y) + sector dummies → factor returns, EWMA factor covariance, specific variances; outputs exposures, factor/specific risk split. Every input query is `pit = "rolling"`, recorded with its `query_hash`.

### 4.6 `PORT` / `PRTU` Widgets (`apps/desktop/src/squant/analytics/**`, `src/analytics/portfolio_store.rs`)

- Portfolios are project files: `portfolios/<name>.toml` (base currency, benchmark FIGI literal, owner notes) + `portfolios/<name>.ledger.csv` (header `trade_date,figi,side,quantity,price,currency,fees,note`; sides `BUY|SELL|DEPOSIT|WITHDRAW|FEE`; deterministic ordering; git-friendly). Ops: `analytics.portfolio.{list,create,read,append_entries,import_csv_preview,import_csv_commit}`; append is atomic and validated (FIGI literal D1, positive quantity, ISO dates). Imports map columns explicitly and show a preview; unresolved tickers are rejected, never guessed.
- *(Superseded by Amendment A1: the `PRTU` UI moves to SPEC-0024.)* `PRTU` (alias, via `invokedCode`): portfolio manager (list, create, ledger editor in a Perspective grid, CSV import).
- *(Superseded by Amendment A1: the `PORT` UI moves to SPEC-0024; the `analytics.port.snapshot` job stays here.)* `PORT`: analytics for the selected portfolio — tabs Holdings (Perspective grid fed by Arrow), Performance (Lightweight Charts equity + drawdown vs benchmark), Attribution, Exposures, Risk (VaR/CVaR, factor split). Historical analytics run as SPEC-0009 jobs (`analytics.port.snapshot { portfolio, as_of }` → Arrow outputs). Intraday P&L subscribes `ctx.dataHub` `market:quote:<FIGI>` per holding (Rule S4, no parallel cache) and reports freshness via `ctx.onFreshnessChange` (Rule D5); holdings without live quotes fall back to last close with `*`.
- *(Amended by A1: `SQUANT_REGISTRATIONS` must not claim `PORT`/`PRTU`.)* `registration.ts` exports `SQUANT_REGISTRATIONS = [{ codes: ['PORT', 'PRTU'], … }]` (discovered by SPEC-0016's `index.ts` glob).

### 4.7 Visualization (`python/squant/src/squant/viz/`, `apps/desktop/src/squant/analytics/renderers.ts`, `…/analytics/charts/**`)

- One declarative spec, two render targets: `SqChart { spec: "squant.chart.v1" JSON (kind, x, y, color, size, facet, formats, title), data: pa.Table }`.
  - Notebook: `SqChart._repr_mimebundle_` renders a Plotly figure using the `sentinel_obsidian` template from `squant/viz/theme.py`, whose colors MUST equal `apps/desktop/src/styles/tokens.css` (parity test parses the CSS).
  - Published apps: `SqChart.to_output()` yields the `OutputKind` + Arrow data consumed by the native renderers.
- Python API: `sq.viz.{line, area, scatter, heatmap, histogram, box, drawdown, correlation_matrix, monthly_returns}`.
- Native renderers implement SPEC-0016's frozen `OutputRenderer` for `Scatter` (≤ 50,000 points, optional OLS line), `Heatmap` (≤ 500×500, sequential silver ramp; signed data uses `--semantic-up`/`--semantic-down` only for sign), `Histogram`, `BoxPlot` — Canvas 2D, colors read via `getComputedStyle` from tokens (zero hex literals), `tabular-nums` axes/tooltips, `ResizeObserver`, render loop paused on `setVisible(false)`, full disposal on `dispose()`. `renderers.ts` exports `OUTPUT_RENDERERS`.

### 4.8 Dependencies & License Audit

No new Rust dependencies (engine uses `sentinel-core`, `arrow-*`, `jiff`, `serde`, `thiserror` already declared). Python libraries are exactly SPEC-0015 §4.12's `analytics` and `viz` layers:

| Package | Code license | Weights | Used for |
|---|---|---|---|
| `scipy` | BSD-3-Clause (⚠ bundled gfortran runtime note) | N/A | stats, optimization helpers |
| `statsmodels` | BSD-3-Clause | N/A | OLS, Newey–West |
| `scikit-learn` | BSD-3-Clause | N/A | Ledoit–Wolf, preprocessing |
| `skfolio` (+ `cvxpy-base`, `clarabel`, `qdldl`, `sparsediffpy`) | BSD-3-Clause / Apache-2.0 | N/A | portfolio optimization |
| `arch` | NCSA | N/A | GARCH |
| `plotly` | MIT | N/A | notebook rendering |
| `altair` | BSD-3-Clause | N/A | optional declarative notebook charts |
| `anywidget` | MIT | N/A | notebook widget bridge |
| `perspective-python` | Apache-2.0 | N/A | notebook grids |

Explicitly excluded: `vectorbt` (Apache-2.0 + Commons Clause), `riskfolio-lib` (depends on vectorbt), `backtrader` (GPL-3.0), `ecos` (GPL-3.0), `quantstats` (yfinance scraping), `empyrical`/`empyrical-reloaded` (unneeded; metrics implemented and reference-tested here). No model weights are used.

---

## 5. Performance & RAM Budget

Fixtures: deterministic synthetic store (seed `20261207`), raw OHLCV + 2,000 corporate actions (splits, reverse splits, bonus, dividends, JCP, delistings).

- **Backtest, engine only** (`benches/backtest_bench.rs`): 10 years daily × 500 assets, monthly rebalance: **p95 < 1.5 s**; host engine memory **< 64 MB**.
- **Backtest end-to-end** (Python `run`, data load + engine + metrics, warm worker): 10 y × 500 assets: **< 6 s**; 20 y × 1,000 assets streamed per year: **< 30 s**, worker **peak RSS < 512 MB**, host engine **< 128 MB**.
- **Callback mode:** 10 y × 50 assets, weekly rebalance (≈ 520 PIT queries): **< 25 s**; per-step host round trip **p95 < 2 ms**.
- **Factor model:** 3,000 assets × 120 monthly dates × 10 factors: **< 10 s**, peak RSS **< 512 MB**.
- **Optimization:** min-variance, 500 assets, sector caps (clarabel): **< 2 s**.
- **`PORT` snapshot** (200 holdings, 5 y history, metrics + exposures + VaR): **warm < 800 ms**; tab switch **< 16.67 ms** frame.
- **Native renderers:** Scatter 50,000 points first paint **< 50 ms**; Heatmap 500×500 **< 40 ms**; Histogram binning of 1,000,000 values **< 30 ms**; hover p95 frame **< 16.67 ms**; zero listener/DOM growth over 20 mount/dispose cycles.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant analytics
cargo bench -p sentinel-squant --bench backtest_bench
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/analytics
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/squant/analytics').rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and '__tests__' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\bconsole\.log\s*\(|<table\b', p.read_text(encoding='utf-8'), re.I)]; assert not bad, f'ANALYTICS_UI_HYGIENE:{bad}'; print('ANALYTICS_UI_HYGIENE_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0`; `cargo deny check` passes unchanged; no new Rust dependency added.
- [ ] **Look-ahead suite (offline, MUST all pass):** (a) a decision at `t` never fills on the bar at `t` for every `Execution` mode; (b) `Context.query(..., as_of=decision_ts + 1s)` raises; (c) a split announced (`known_at`) after `decision_ts` is invisible in `ctx.query`/`snapshot()` at that decision yet applied in accounting at its ex-date; (d) a vectorized weights table produced by a `pit = "fixed"` query with `as_of` later than its decision dates is rejected (`LookAheadInputError`); (e) tables with `squant.role = "label"` columns are rejected by `run` and `Context.query`; (f) feeding a decision earlier than the last fed bar fails `DecisionInThePast`.
- [ ] Corporate-action accounting tests: 2:1 split and 1:10 reverse split keep NAV continuous to `1e-9` relative across ex-date; cash dividend: NAV unchanged at ex-date (receivable), cash on pay date; JCP withholding at the configured rate; bonus shares; `Spinoff` logged as `UnsupportedCorporateAction`; delisting liquidates at last close (or marks to zero).
- [ ] Parity: zero-cost buy-and-hold with `ReinvestAtEx` reproduces the `sentinel_core::compute_adjusted_ohlcv(TotalReturn)` return path within `1e-9` relative; with `CashAtPay` the NAV equals price path + cumulative net dividends exactly.
- [ ] Costs/participation tests: commission (bps + minimum), slippage direction, `max_participation` caps fills and logs cancelled remainder; leverage and short constraints enforced.
- [ ] Determinism: two runs of the reference strategy produce identical SHA-256 over all output Arrow IPC bytes; streaming in yearly chunks equals a single-chunk run bit-for-bit.
- [ ] Metrics/attribution tests against closed-form fixtures (constant-return series, known drawdown path) within `1e-12`; Brinson allocation + selection + interaction equals active return within `1e-12`; Carino-linked multi-period attribution sums to the geometric active return within `1e-10`.
- [ ] Risk tests: Ledoit–Wolf equals scikit-learn reference; historical/parametric/Cornish–Fisher VaR/CVaR match reference values; component risk contributions sum to total risk within `1e-10`; factor-model WLS reproduces a planted factor-return fixture within `1e-8`.
- [ ] Optimization tests: unconstrained min-variance matches the analytic solution within `1e-6`; group caps and bounds respected; infeasible problems return a typed error.
- [ ] *(Moved to SPEC-0024 by Amendment A1; not a criterion of this Spec.)* `PORT`/`PRTU` tests (vitest + mock `SquantClient` + mock `DataHubClient`): `PRTU` opens the manager and `PORT` the analytics via `invokedCode`; ledger append rejects bare tickers; holdings subscribe to exactly the held `market:quote:<FIGI>` topics and unsubscribe on `unmount()`; freshness transitions reported; grids use Perspective (no `<table>`).
- [ ] Viz tests: theme parity (`squant/viz/theme.py` colors equal `tokens.css`); each native renderer renders fixture Arrow data, pauses on `setVisible(false)`, and leaks nothing across 20 cycles; no hex literals in `apps/desktop/src/squant/analytics/**`.
- [ ] License: the resolved environment contains none of the excluded packages (`vectorbt`, `riskfolio-lib`, `backtrader`, `ecos`, `quantstats`, `empyrical*`), verified by the SPEC-0009 license audit command.
- [ ] §5 budgets met; benchmark output recorded.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks across `.await` in production Rust; zero `print(` in `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**`.
- [ ] *(Moved to SPEC-0024 by Amendment A1; not a criterion of this Spec.)* `PORT` (alias `PRTU`) reported for promotion to `Implemented` in the handoff (status edit is an Architect cross-cutting change).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
