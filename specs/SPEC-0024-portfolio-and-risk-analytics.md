# SPEC-0024: PORT — Portfolio & Risk Analytics (Sentinel Risk Model, Active-Risk/TEV Decomposition, Brinson–Fachler Attribution, Constrained Optimization, Historical Stress Scenarios, CSV Holdings & Benchmarks)

- **Spec ID:** `SPEC-0024`
- **Status:** `Draft`
- **Execution Wave:** `Wave 7 (Parallel — SPEC-0023 ∥ SPEC-0024; boundaries 100% disjoint)`; delivered as milestones M1 → M2 → M3, in sequence (Amendment A1 item 10)
- **Model Routing (Implementer):** `Claude Opus 5.5 (high)` *(or `Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high), independent clean context` *(never the implementing session)*
- **Depends On:**
  - *Hard (pre-flight gate, §2):* `SPEC-0017` merged *(`squant.portfolio` Brinson/Carino, `squant.risk` covariance helpers, `squant.backtest.run`, `analytics.portfolio.*` ledger store)* **with Amendment A1** (its `PORT`/`PRTU` desktop widget moves here, §4.11); `SPEC-0015` *(`squant_control`/`squant_arrow`, SQuant Query compiler, field catalog, `sq.entities.resolve`)*; `SPEC-0009` *(jobs, scratch store)*; `SPEC-0020` *(UI 2.0 shell, tokens, UI kit `apps/desktop/src/ui/**`, demo workspace `?demo=1&fn=`)*; `SPEC-0011` *(A1 widget-pack glob; A2 consolidated contracts incl. XS-1 and the `PORT` keyword update)*; `SPEC-0006` follow-up amendment *(XS-1 ipc routing, XS-2)*; cross-spec contract **XS-1** and **XS-2** (§4.12).
  - *Soft (served fail-closed until they land):* writers for the `fundamentals_pit`, `entity_map` and `index_membership_pit` datasets (SPEC-0015 §4.3 lists them as "no writer yet"; required by the fundamental/hybrid model, sectors and membership benchmarks — see Q6); `fx.close` instruments (multi-currency); SPEC-0023 `rms_idea_events` mirror (idea-based trade universes and expected-return goals); a B3 index-portfolio connector (official IBOV/IBrX weights, Q3).
- **Target Subsystem(s):** `crates/sentinel-squant/src/analytics/port` (op routing, validation, jobs), `python/squant/src/squant/port` (numerical engine), `apps/desktop/src/widgets/port` (widget pack)
- **Branch / Worktree Convention:** `feat/spec-0024-portfolio-and-risk-analytics`, worktree `../sentinel-spec-0024`. Since Amendment A1, each milestone has its own branch: `feat/spec-0024-m1-core-tabs`, `feat/spec-0024-m2-scen-opt-var-stat`, `feat/spec-0024-m3-trend-intraday`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§4–§5 sources, corporate actions, raw-vs-adjusted), `docs/architecture/02-engineering-governance-and-ui.md` (domain 7 `PORT`/`PRTU`), `docs/design/ui-2.0/DESIGN.md` (§3 rows 19–23), `docs/design/ui-2.0/tokens.css`, `specs/SPEC-0017-squant-analytics-libraries.md` §4.4–§4.6, `apps/desktop/AGENTS.md`

> **Amendment A1 (2026-12-08, Architect — PORT function tabs per the owner's UI 2.0 mandate; milestones M1–M3):**
> The owner's UI 2.0 mandate asks for these PORT tabs: Intraday, Trend, Risk, VaR, ESG, Performance, Attribution, Dashboard, Scenarios, Optimize and Statistical summary. The look is professional-terminal density in the discreet Obsidian & Brushed Silver style (`DESIGN.md` §1: Inter/Inter Tight, tokens only), with no third-party branding or copy. The original text specifies six tabs (Holdings, Risk, Attribution, Dashboard, Optimize, Scenarios) and leaves VaR and ESG out of scope. This amendment:
> - fixes the tab set and order;
> - specifies the missing tabs;
> - splits delivery into three milestones;
> - adds acceptance criteria for each tab.
>
> **The §2 closed boundary is unchanged in every milestone.** Every new file below sits under a path §2 already authorizes: `crates/sentinel-squant/src/analytics/port/**`, `python/squant/src/squant/port/**`, `apps/desktop/src/widgets/port/**`, their test paths, and `docs/screenshots/ui-2.0/spec-0024/**`. SPEC-0023 and SPEC-0035 list these paths as this Spec's. SPEC-0017's `crates/sentinel-squant/src/analytics/**` glob also covers `analytics/port/**`; that overlap predates this amendment and is still resolved by order, because SPEC-0017 must merge before this Spec starts (§2 pre-flight). No other Spec's contract changes. Everything this amendment needs from other Specs is a named request in item 12.
>
> 1. **Tab set and order (binding).** Prototypes `18`–`22` and `26` already draw this 12-tab row. Holdings stays first because `PRTU` opens it.
>
>    | # | Tab | Id (= `PORT` modifier) | Prototype | Milestone |
>    |---|---|---|---|---|
>    | 1 | Holdings | `HOLD` (also `PRTU`) | `26-port-holdings.html` | M1 |
>    | 2 | Intraday | `INTRA` | none yet: PT-5 | M3 |
>    | 3 | Trend | `TREND` | none yet: PT-4 | M3 |
>    | 4 | Risk | `RISK` (default) | `18-port-risk.html` | M1 |
>    | 5 | VaR | `VAR` | none yet: PT-2 | M2 |
>    | 6 | ESG | `ESG` | none; the gated state needs none (PT-6 later) | M1, gated state only |
>    | 7 | Performance | `PERF` | none yet: PT-1 | M1 |
>    | 8 | Attribution | `ATTR` | `19-port-attribution.html` | M1 |
>    | 9 | Dashboard | `DASH` | `22-port-dashboard.html` | M1 |
>    | 10 | Scenarios | `SCEN` | `21-port-scenarios.html` | M2 |
>    | 11 | Optimize | `OPT` | `20-port-optimize.html` | M2 |
>    | 12 | Statistical summary | `STAT` | none yet: PT-3 | M2 |
>
>    - **Tab row.** The row is the SPEC-0020 §4.6 function tab row. The pack calls `PanelHost.setFunctionTabs` with all 12 tabs in this order and never draws its own tab row. This replaces "Tab row: …" in §4.10.
>    - **Disabled tabs.** Tabs whose milestone has not merged go in with `disabled: true`. The panel help (`setHelp`) names the milestone that brings each one. `FunctionTab` has no tooltip field, and this amendment requests none.
>    - **Initial tab.** The pack opens the tab named by the modifier, else `PanelHost.initialFunctionTab`, else `RISK`. `PRTU` always opens `HOLD`. An unknown modifier, or the modifier of a disabled tab, opens `RISK` with a one-line kit `Statement`, for example "VaR arrives with SPEC-0024 M2."
>    - **Parsing.** The parser takes the one token after a global command as its modifier (`command-bar/parser.ts`, `modifierAfter`). So `PORT STAT` and `PORT TREND` parse as PORT modifiers, even though `STAT` and `TREND` are also catalog codes. The help text change is X-24-01.
>    - **Header row.** The §4.10 header row (Portfolio, Benchmark, Risk model, As of, Currency, Manage, Export, Settings) is shared by every tab. The As of control gains a `Now` choice, which is the default. `Now` sends the current UTC instant as an RFC 3339 `asOf`. A date is sent as before (§4.9).
>
> 2. **Shared return series (`python/squant/src/squant/port/returns.py`, new, owned here).** Performance, Statistical summary, the VaR backtest and Trend all read one daily series builder. So they agree with each other and with Attribution.
>    - **Model portfolios, and `holdings` and `membership_proxy` benchmarks.** `R_t = Σ_i w_{i,t−1} r^val_it`. Weights are start-of-day and drift buy-and-hold between snapshots (§4.3). Cash returns 0. This is the holdings-based series of §4.6.
>    - **Valuation return.** `r^val_it` is the §4.4.1 total return measured from the holding's last close before `t`, applying, in ex-date order, every corporate action whose ex-date falls in that gap and whose `known_at ≤ as_of`. A holding with no bar on session `t` keeps its last close, so it returns 0 that day. Its move is booked on its next bar, so no move is lost and none is zero-filled. The weight priced from a carried close is reported per date as `stale_weight`. A holding stale for more than 5 sessions is listed in **Exceptions**.
>    - **Ledger portfolios.** The NAV return series of SPEC-0017 `squant.portfolio` valuation, with SPEC-0017's flow convention (math owner: SPEC-0017 §4.4). The §4.6 Trading/unexplained residual stays visible.
>    - **Other benchmarks.** A `single_security` benchmark uses its own §4.4.1 total return. A `b3_official` benchmark returns `DATASET_UNAVAILABLE`.
>    - **Active return and annualization.** `A_t = R^P_t − R^B_t` (arithmetic, as in §4.6). The annualization factor `A` is 252 (daily), 52 (weekly) or 12 (monthly), as in SPEC-0022 §4.2.7. Weekly and monthly returns compound the sessions of each SPEC-0022 §4.2.1 period: `Π(1 + R_t) − 1`.
>    - **API.** `returns.series(portfolio, benchmark, as_of, start, basis)` returns Arrow `(date, port_ret, bmrk_ret, active_ret, stale_weight)`.
>
> 3. **Per-tab summary.** One D3 rule applies to every tab:
>    - every op takes `asOf` and reads only data with `known_at ≤ as_of` (`pit = "rolling"`, with the job `as_of_ceiling`);
>    - the last price session `T` is the last complete session whose bar close is `≤ as_of` (§4.4.1).
>
>    The "D3 addition" column says what each tab adds to that rule. Items 4–9 specify the tabs that have no section yet.
>
>    | Tab | Purpose | Inputs | Computation, math owner | D3 addition | Empty / partial state |
>    |---|---|---|---|---|---|
>    | Holdings | Positions, weights, live P&L, import | Snapshots (§4.3), ledger (SPEC-0017), `raw_ohlcv`, `market:quote:<FIGI>` for visible rows | §4.3; valuation SPEC-0017 §4.4 | Snapshot and ledger rows dated `≤ as_of` | No portfolio: `EmptyState` "No portfolio yet." with Import CSV and Create actions. Unresolved import rows are exceptions (§4.3). |
>    | Intraday | Live session P&L, contributions, movers | Item 8 | Item 8 (owned here) | Item 8 | Item 8 |
>    | Trend | How composition, exposures and characteristics changed over time | Item 7 | Item 7 (owned here; risk via §4.5) | Item 7 | Item 7 |
>    | Risk | Ex-ante TEV decomposition | §4.4 model artifacts, holdings, benchmark | §4.4–§4.5 (owned here); EWMA and Ledoit–Wolf helpers SPEC-0017 §4.5 | Exposures use inputs known at the previous close (§4.4.3) | `DATASET_UNAVAILABLE`: statistical-model notice (§4.2). `ModelNotEstimated`: Estimate action. Exceptions (n) with their weight. Stale artifacts: `S` with Re-estimate. |
>    | VaR | Loss distribution, VaR and expected shortfall, contributions, backtest | Item 5 | SPEC-0017 §4.5 functions; components and backtest owned here (item 5) | Item 5 | Item 5 |
>    | ESG | Portfolio ESG analytics | None exists | None | Item 9 | Always gated (item 9) |
>    | Performance | Realized return and risk-adjusted performance | Item 4 | SPEC-0017 §4.4 metrics with SPEC-0022 §4.2.7 definitions; period table owned here | Item 4 | Item 4 |
>    | Attribution | Brinson–Fachler with a currency term | Item 2 daily weights and returns | §4.6; Brinson and Carino in SPEC-0017 §4.4 | Start-of-day weights; returns `≤ T` | `single_security` benchmark: `EmptyState` "Attribution needs a benchmark with constituents." Performance still works. Unmapped codes go to the `UNCLASSIFIED` bucket. |
>    | Dashboard | Attribution on one screen, with the parameter rail | Same as Attribution | §4.6 | Same as Attribution | Same as Attribution. A KPI is `—` when its effect is switched off. |
>    | Scenarios | Historical and hypothetical stress | §4.8 | §4.8 (owned here) | A window whose `end` is after `T` is `unavailable` | Coverage chips. Unavailable weight is never zero-filled (§4.8). |
>    | Optimize | Constrained rebalancing | §4.7 | §4.7 (owned here), Clarabel | Goals are evaluated at `as_of`. The backtest is PIT at each rebalance date (§4.7.5). | `OptimizationInfeasible` names the groups. If `rms.expected_return` is absent, that goal is disabled and the reason is shown. |
>    | Statistical summary | Distribution statistics of portfolio, benchmark and active returns | Item 6 | SPEC-0017 §4.4 metrics; SPEC-0022 §4.2.2 OLS; extras owned here | Item 6 | Item 6 |
>
> 4. **Performance (`PERF`, M1).** `python/squant/src/squant/port/performance.py`, `widgets/port/performance/**`.
>    - **Inputs.** The item 2 series; `fx.close` for multi-currency portfolios.
>    - **Periods.** Period returns compound as `Π(1 + R_t) − 1` over 1D, MTD, QTD, YTD, 1M, 3M, 6M, 1Y, 3Y, 5Y and since inception. A period starts at the close of the last session before it. Periods longer than one year are annualized as `(1 + R)^{252/n} − 1`, with `n` sessions. Active period return is `R^P − R^B`: the quantity that Carino linking explains in §4.6.
>    - **Metrics.** Volatility, Sharpe, Sortino, max drawdown with duration, Calmar, beta, alpha, tracking error and information ratio come from SPEC-0017 §4.4, which follows the SPEC-0022 §4.2.7 definitions (XS-11a). They are not re-implemented here.
>    - **Other outputs.** Calendar returns (year × month, plus YTD) and the drawdown series.
>    - **Ops.**
>      - `port.perf.summary` (JSON): KPIs, the period table and the metrics.
>      - `port.perf.series` (Arrow): `date, port_ret, bmrk_ret, active_ret, port_cum, bmrk_cum, drawdown, stale_weight`.
>      - `port.perf.calendar` (JSON).
>    - **Layout (no prototype; follows `22-port-dashboard`).**
>      - Top: a KPI strip of `StatFigure`s: Portfolio return, Benchmark return, Active return, Ann. volatility, Sharpe and Max drawdown, for the selected interval.
>      - Left: the Dashboard parameter rail (portfolio, end date, benchmark, currency, interval, return basis, risk-free rate).
>      - Centre top: one Lightweight Charts surface with a shared time axis and three panes: cumulative return (Port vs Bmrk), active return, and drawdown (underwater).
>      - Centre bottom: the period-returns `DataTable` (rows Port, Bmrk and Active; one column per period) and the calendar-returns `DataTable` with `HeatCell` tints.
>      - Right: a `KeyValue` block of risk-adjusted metrics in three columns (Port, Bmrk, Active).
>    - **Empty / partial.**
>      - No holdings at `as_of`: `EmptyState` "No holdings at this date."
>      - No usable benchmark: the Bmrk and Active cells are `—`, with a "No benchmark" `Chip`.
>      - A period that starts before the first return: `—` with the tooltip "Insufficient history". It is never silently shortened.
>      - Fewer than 2 returns: every metric is `—`.
>      - `stale_weight > 0` on any date: a coverage `Chip`.
>      - Mixed currencies without FX: the `CurrencyConversionUnavailable` `EmptyState`.
>    - **D3.** The series ends at `T`. Snapshots and ledger rows are dated `≤ as_of`. Corporate actions and `fx.close` rows have `known_at ≤ as_of`.
>
> 5. **VaR (`VAR`, M2).** `python/squant/src/squant/port/var.py`, `widgets/port/var/**`.
>    - **Inputs.** Current weights at `as_of` (§4.3); `raw_ohlcv` and corporate actions for every holding (and benchmark constituent for relative VaR) over a lookback of `N` sessions ending `T` (250, 500 (default) or 1,000); `fx.close`; and the §4.4.10 model artifacts for the factor method.
>    - **Simulated P&L.** `L_s = −Σ_i w_i r^val_is` (absolute) or `−Σ_i (w^P_i − w^B_i) r^val_is` (relative), for each session `s` of the lookback. Current weights are applied to past returns; the UI labels the result "simulated". A holding with less than 95% bar coverage over the lookback is excluded and listed in **Exceptions** with its weight.
>    - **Methods.** Historical, parametric normal and Cornish–Fisher VaR and CVaR, at 95% and 99%, for 1 day and 10 days. They are computed by the SPEC-0017 §4.5 `squant.risk` functions on `L` and are not re-implemented here. The horizon rule and the tail convention are the ones SPEC-0017 pins (X-24-04). The UI footnote prints the rule the function reports.
>    - **Factor-model parametric VaR (owned here).** `VaR_α = z_α · σ_d`, with `σ_d = σ_P / √252` (or `σ_A / √252` for relative VaR) from §4.5 and a zero mean. `z_95 = 1.6448536269514722` and `z_99 = 2.3263478740408408`.
>    - **Components (owned here).**
>      - Parametric (Euler): `cVaR_i = z_α · w_i (Σ w)_i / σ_d`, where `Σ w` is the daily covariance product. For the factor model it is computed in factor space as `(X(Σ_F(Xᵀw)) + Δw) / 252` (§4.4.10). The components sum to `VaR_α`.
>      - Historical: the tail set `𝒯` holds the `k` worst scenarios under the X-24-04 convention, and `cES_i = (1/k) Σ_{s∈𝒯} (−w_i r^val_is)`. The components sum to the displayed historical ES.
>      - Components roll up by bucket (classification of §4.5).
>    - **Backtest (owned here).** For each of the last 250 sessions `s`, the 1-day historical VaR is computed with the same SPEC-0017 function. It uses only returns dated before `s` and the holdings in force at the close of `s − 1`. An exception is a session where the item 2 realized loss `−R^P_s` exceeds `VaR_s`.
>      - Kupiec's proportion-of-failures statistic, with `x` exceptions in `n` sessions and `p = 1 − α`, is `LR = −2[(n − x) ln(1 − p) + x ln p] + 2[(n − x) ln(1 − x/n) + x ln(x/n)]`, with `0 · ln 0 = 0`.
>      - It is compared with the χ²(1) 95% critical value `3.841458820694124`.
>    - **Ops.**
>      - `port.var.summary` (JSON): all methods, both levels, both horizons, absolute and relative.
>      - `port.var.components`: JSON up to 1,000 rows, Arrow above that.
>      - `port.var.distribution` (JSON, `N ≤ 1,000` values).
>      - `port.var.backtest` (JSON).
>    - **Layout (no prototype; follows the density of `18-port-risk`).**
>      - Top: a KPI strip of `StatFigure`s: VaR 1D 95%, VaR 1D 99%, ES 1D 99% (each as % of NAV and in base currency), Relative VaR 95%, and backtest exceptions (`x / expected`).
>      - Left: a controls rail with `Segmented`s for Method (Historical, Parametric, Cornish–Fisher, Factor model), Confidence (95, 99), Horizon (1D, 10D) and Absolute/Relative, plus a Lookback `Select`.
>      - Centre top: a histogram of `L` with VaR and ES markers (pack-local Canvas 2D `charts/histogram.ts`, colours through `readToken`).
>      - Centre bottom: a method-comparison `DataTable` (rows = methods; columns = VaR 95, VaR 99, ES 95, ES 99).
>      - Right: a component `DataTable` grouped by bucket (Security, Weight, Component, % of total, `InlineBar`).
>      - Bottom: the backtest chart in Lightweight Charts (daily realized P&L histogram, the `−VaR` line, exceptions marked), with a Kupiec `KeyValue`.
>    - **Empty / partial.**
>      - Fewer than 250 usable scenarios: `InsufficientHistory { needed, got }`, a new `PortErrorCode` variant owned here, shown as an `EmptyState`.
>      - Excluded holdings: **Exceptions (n)** with their weight. Below 90% covered weight, a warn `Chip`.
>      - No constituent benchmark: Relative is disabled.
>      - `ModelNotEstimated`: the factor method shows an Estimate action.
>      - Fewer than 250 backtest sessions: the backtest card shows `—` and the count.
>    - **D3.** Scenarios end at `T`. Weights are taken at `as_of`. The backtest forecast for `s` sees no return dated `s` or later.
>
> 6. **Statistical summary (`STAT`, M2).** `python/squant/src/squant/port/stats.py`, `widgets/port/stats/**`.
>    - **Inputs.** The item 2 series at a daily, weekly or monthly frequency, over a window of 1Y, 3Y (default), 5Y, since inception, or custom.
>    - **Statistics from other Specs.** Mean, volatility, Sharpe, Sortino, max drawdown, Calmar, hit rate, skewness, excess kurtosis, beta, alpha, tracking error and information ratio come from SPEC-0017 §4.4, with the estimators SPEC-0017 pins (X-24-04). Correlation, R² and the OLS standard errors use the SPEC-0022 §4.2.2 formulas.
>    - **Statistics owned here.**
>      - Count; min, max, best and worst period.
>      - Percentiles 1, 5, 25, 50, 75, 95 and 99, by linear interpolation: Hyndman–Fan type 7, `h = (n − 1)p`.
>      - Up capture `mean_{U}(R^P) / mean_{U}(R^B)`, with `U = {t : R^B_t > 0}`, and down capture likewise, with `R^B_t < 0`. Each is `—` when its set has fewer than 3 periods or a zero denominator.
>      - Longest winning and losing streaks.
>    - **Ops.**
>      - `port.stats.summary` (JSON).
>      - `port.stats.histogram` (JSON, at most 60 bins of equal width over `[min, max]`).
>      - `port.stats.rolling` (JSON or Arrow): rolling 63-period volatility, beta and tracking error.
>    - **Layout (no prototype).**
>      - Left: a rail with Frequency (`Segmented` D/W/M), Window and Risk-free rate.
>      - Centre: a statistics `DataTable` with columns Port, Bmrk and Active, grouped Return / Risk / Distribution / Relative.
>      - Under it: a return histogram of Port vs Bmrk (Canvas `charts/histogram.ts`) and a percentile strip.
>      - Right: a Port-vs-Bmrk returns scatter with the OLS line (uPlot, as in the frontier), a `KeyValue` with beta, alpha, R² and correlation, and three `Sparkline`s with the rolling statistics.
>    - **Empty / partial.** Fewer than 3 observations: every statistic is `—`. No benchmark: the Active column and the relative statistics are `—`.
>    - **D3.** As Performance.
>
> 7. **Trend (`TREND`, M3).** `python/squant/src/squant/port/trend.py`, `widgets/port/trend/**`.
>    - **Sample dates.** `d_k` are month-end sessions (the last session of each month that is `≤ T`): 12 by default, at most 60. A weekly option gives 52 by default, at most 260. The last point is always `T`.
>    - **Computed at each point.** Each point is a full PIT evaluation at `as_of_k` = the bar close of `d_k`.
>      - Composition: weight and active weight by bucket (§4.4.6 classification at `d_k`), names, cash weight, top-10 weight, effective N `1 / Σ w_i²`, and active share `½ Σ_i |w^P_i − w^B_i|` over the union of holdings and benchmark names.
>      - Risk: `σ_P`, `σ_B`, `σ_A` and `β` from the per-date artifacts of §4.5 "Historical TEV". They are the same artifacts, estimated lazily as one batch job.
>      - Exposures: the active style exposures `x_A,k` for `STY.*` (fundamental and hybrid models) or `STAT.*` (statistical model).
>      - Characteristics: weighted earnings yield and book-to-price from the §4.4.3 descriptors, shown as P/E = `1 / Σ w_i EYLD_i` and P/B likewise; and trailing dividend yield `Σ_i w_i · (Σ_{252 sessions} d_is) / C_i`, which needs only corporate actions.
>    - **Ops.** `port.trend.run` (Batch job, with progress) and `port.trend.result` (JSON; Arrow above 1,000 rows).
>    - **Layout (no prototype; follows `18-port-risk`).**
>      - Top: a KPI strip of current values, each with its change since the first point: Active share, Names, Effective N, TEV and Beta.
>      - Middle left: an "Active weight by sector" `DataTable` (rows = buckets, columns = dates, `HeatCell` tints, and a closing `Sparkline` column).
>      - Middle right: TEV and beta lines (Lightweight Charts).
>      - Bottom left: an active style exposure `DataTable` with one `Sparkline` per factor.
>      - Bottom right: a characteristics table (Port and Bmrk, with a `Sparkline` each).
>    - **Empty / partial.**
>      - Points before the portfolio's first snapshot or ledger row are omitted, and the count is shown.
>      - A point whose model artifacts are still estimating shows `—` and the job progress.
>      - Without `fundamentals_pit` (XS-3; its writers are specified by SPEC-0029), the P/E and P/B rows and the `STY.*` rows are gated with `DATASET_UNAVAILABLE`, and the statistical exposures are shown instead. Dividend yield and composition still work.
>    - **D3.** Point `k` reads only data with `known_at ≤ as_of_k`. Later data never restates it. Holdings are those in force at `d_k`.
>
> 8. **Intraday (`INTRA`, M3).** `widgets/port/intraday/**` and `crates/sentinel-squant/src/analytics/port/**` (the basis op). This tab shows live P&L. It is not intraday risk, which stays out of scope (§3).
>    - **Basis op.** `port.intraday.basis { portfolio, benchmark, asOf }` (JSON up to 1,000 rows, Arrow above that). Per holding, and per benchmark constituent, it returns:
>      - the quantity `q` (ledger quantity, or for a model portfolio `w · NAV / C_T` from the snapshot drifted to `T`);
>      - the last two bars with bar close `≤ as_of`: `(date_T, C_T)` and `(date_{T−1}, C_{T−1})`;
>      - the corporate actions with `known_at ≤ as_of` and an ex-date after `date_{T−1}`, each with its `m` and `d` (§4.4.1);
>      - the currency, the latest `fx.close` `X` with `known_at ≤ as_of`, and the bucket;
>      - `zone`: the listing exchange's IANA timezone, derived from the MIC through `sentinel_core::calendar` (SPEC-0028 M2). If that module is not on `main`, or the MIC is unknown, `zone` is null.
>    - **Live P&L (pure module `widgets/port/intraday/pnl.ts`, owned here).**
>      - Session date: the quote session date is the civil date of `QuoteSnapshot.timestamp_ns` in the row's `zone`, computed with `Intl.DateTimeFormat` (no new dependency). It is never read as UTC (D3). A row whose `zone` is null gets no live P&L: it is valued close-to-close (`P = C_T`, `C_prev = C_{T−1}`), marked `*`, and counted in coverage as "no zone".
>      - Base close: `C_prev = C_T` if the quote session date is after `date_T`; `C_prev = C_{T−1}` if it equals `date_T`.
>      - Price: `P = last` when finite and `> 0`, else the mid `(bid + ask)/2` when both sides are `> 0`, else no price.
>      - Formulas: `ret_i = (P_i m_i + d_i) / C_prev,i − 1` (§4.4.1 with `P` in place of `C_t`), where `m` and `d` come from the actions whose ex-date equals the quote session date. `P&L_i = q_i · X_i · (P_i m_i + d_i − C_prev,i)`. Contribution in bp is `10⁴ · P&L_i / NAV_prev`.
>      - FX: held at the last `fx.close` in v1, labelled "FX at last close".
>      - Benchmark: `Σ w^B_i ret_i` over constituents with a price. Active return is Port % minus Bmrk %.
>    - **Subscriptions.** The tab subscribes `market:quote:<FIGI>` for every holding and benchmark constituent, up to 500 FIGIs (S4: no parallel cache; the newest frame replaces the previous one). Names beyond the cap, and names without a price, count at `C_prev` with P&L 0 and are reported in coverage as "not subscribed" or "no quote". The pack repaints at most 4 times a second and pauses on `setVisible(false)`.
>    - **Past dates.** When As of is a date rather than `Now`, the tab subscribes to nothing. It shows the close-to-close P&L of session `T`, with `P = C_T` and `C_prev = C_{T−1}`, labelled "Session close <date>".
>    - **Session curve.** The intraday session P&L curve needs recorded intraday bars, and no PIT dataset holds them yet (X-24-03). Its card shows the gated `EmptyState` "Intraday curve needs recorded intraday bars." It never plots a curve accumulated in the panel.
>    - **Layout (no prototype; follows the `26-port-holdings` header strip).**
>      - Top: a KPI strip: P&L day (base currency), P&L day %, Bmrk %, Active %, and a coverage line (live / delayed / no quote), as in prototype 26's "Coverage & honesty" block.
>      - Left: Top 10 and Bottom 10 contributors (`DataTable`: Security, Last, Chg %, P&L, Ctb bp, `InlineBar`).
>      - Centre: contribution by bucket, with the bucket return against the benchmark bucket.
>      - Right: the gated session-curve card.
>      - Bottom: the full intraday grid, reusing the Holdings Perspective columns "Position & quote" and "P&L day".
>    - **Empty / partial.**
>      - No quote producer for any holding: the coverage line reads "0 live", and the KPIs show close-to-close values with `*`.
>      - Partial coverage: a coverage `Chip`. Freshness follows D5: `L`, delayed, and `S`/STALE per the broker.
>
> 9. **ESG (`ESG`, gated; ships in M1 as a state only).** Sentinel has no ESG data provider. No Spec writes an ESG dataset, and SPEC-0023 keeps third-party ESG ratings out of v1.
>    - **The op.** `port.esg.summary { portfolio, asOf }` returns `DatasetUnavailable { dataset: "esg_scores_pit" }`, because no such dataset is in the SQuant dataset catalog (SPEC-0015 §4.3).
>    - **What the tab shows.** The kit `EmptyState` with lead "No ESG source configured." and rest "Sentinel has no ESG data provider yet. Portfolio ESG analytics arrive with a BYOK ESG provider Spec. No scores are estimated or shown in the meantime."
>    - **No invented data.** The tab has no numeric cell. The demo adapter ships no ESG fixture: in demo mode the tab shows the same gated state under the panel's "Demo data" badge.
>    - **Later.** A future amendment specifies ESG analytics, and prototype PT-6, once the provider Spec of X-24-02 exists. That future work reads `esg_scores_pit` with `pit = "rolling"`. A date-only publication maps to `known_at` by the AGENTS.md D3 date-only rule. The user's own internal grades in SPEC-0023 could feed it through X-24-05.
>    - **Other data-gated surfaces** follow the same honest-state pattern:
>      - the Intraday session curve (X-24-03);
>      - the Trend fundamentals rows (XS-3);
>      - `b3_official` benchmarks (§4.3);
>      - the `rms.expected_return` goal (§4.7.2).
>
> 10. **Milestones.** These replace the single delivery of §6.1. They run in sequence (M1, then M2, then M3), with one worktree and one compiling agent at a time. The §2 boundary is the same for all three. Each milestone has its own branch, draft PR and handoff, and the §5 budgets and §7 criteria apply to the tabs it ships.
>
>     | Milestone | Branch | Ships | §6.1 increments | Pre-flight (in addition to the §2 gate) |
>     |---|---|---|---|---|
>     | **M1** (Wave 7) | `feat/spec-0024-m1-core-tabs` | The pack shell with all 12 tabs (M2 and M3 tabs disabled), Holdings, Risk, Attribution, Dashboard, Performance, and the ESG gated state | 1–5, plus 8 and 9 for these tabs | PT-1 on `main` |
>     | **M2** | `feat/spec-0024-m2-scen-opt-var-stat` | Scenarios, Optimize, VaR, Statistical summary | 6 and 7, plus 8 and 9 for these tabs | M1 merged; PT-2 and PT-3 on `main`; X-24-04 answered |
>     | **M3** | `feat/spec-0024-m3-trend-intraday` | Trend, Intraday | 8 and 9 for these tabs | M2 merged; PT-4 and PT-5 on `main` |
>
>     - ESG analytics are not a milestone of this Spec (item 9).
>     - SPEC-0023's `TEAR` consumes `port.weight_history` (§4.9). That op ships in M1.
>     - The demo adapter (seed `20261207`, frozen instant `2026-12-07T15:45:01Z`) grows with each milestone: 5 years of performance series, VaR scenarios, a statistics fixture, 12 Trend points, and an intraday quote snapshot at the frozen instant.
>     - Demo names stay neutral. The third-party index and company names in the prototypes are placeholders: captures use demo names, and `PORT_NO_BRANDS_OK` (§6) already rejects them in code.
>
> 11. **Prototype follow-ups (Architect tasks; `docs/design/**` stays read-only for the implementer).** Each prototype keeps the 12-tab row of item 1 and the shell, tokens and density of `18`–`22`, and is committed with its PNG.
>     - PT-1: `27-port-performance` (M1).
>     - PT-2: `28-port-var` (M2).
>     - PT-3: `29-port-statistical-summary` (M2).
>     - PT-4: `30-port-trend` (M3).
>     - PT-5: `31-port-intraday` (M3).
>     - PT-6: `32-port-esg`, only after the X-24-02 provider Spec exists.
>
>     The written layouts of items 4–8 are the brief for each prototype. Where a prototype differs from the text, the prototype wins for visual detail and the text wins for data and math.
>
> 12. **Cross-Spec requests (the Architect routes them; this Spec executes none).** They continue this Spec's XS-1 to XS-3.
>     - **X-24-01 (catalog; Architect catalog edit, as in §4.11).** List the 12 PORT modifiers of item 1 in the `PORT` keywords and help text. No new code, and the command count does not change. Needed by M1.
>     - **X-24-02 (future BYOK ESG provider Spec).** Define an `esg_scores_pit` dataset with these fields: `figi`, `provider_id`, `metric_id`, `value`, `scale`, `observation_date`, `known_at`, `vintage_id`, and a licence class. Register it in the SQuant dataset catalog through a SPEC-0015 amendment. Review its redistribution and caching terms under the SPEC-0028 licence gate. No milestone needs it; until it exists, the ESG tab stays gated.
>     - **X-24-03 (SPEC-0007 recorder with SPEC-0003 storage).** Add a PIT-readable intraday bar dataset built from the recorder roll-ups. SPEC-0007 Amendment A3 notes that persisting bars needs a core dataset that does not exist yet. It unlocks the Intraday session curve and intraday replay at a past As of. No milestone needs it; until then the curve stays gated.
>     - **X-24-04 (SPEC-0017 §4.4–§4.5 clarification).** Pin, in the Spec text and the reference fixtures:
>       - (a) the historical VaR quantile and the ES tail set (the number `k` of worst scenarios, and how ties break);
>       - (b) the 10-day horizon rule of each VaR method;
>       - (c) the skewness and excess-kurtosis estimators.
>
>       Report each choice in the function's result metadata. Needed by M2. If SPEC-0017 has already merged, the Architect records the implemented conventions as a SPEC-0017 amendment, and the M2 tests are written against them.
>     - **X-24-05 (SPEC-0023, soft).** Mirror `rms_custom_values` rows with an ESG key (the internal Leading/Average/Lagging grade) into a bitemporal Parquet dataset, like the existing RMS mirrors. A later PORT ESG amendment could then show the user's own grades weighted by holdings. No milestone needs it.
>     - **XS-3 status.** The writers of `fundamentals_pit`, `entity_map` and `index_membership_pit` are now specified by SPEC-0029. XS-3 stays soft.
>
> 13. **Acceptance per tab** (added to §7; each milestone checks the items tagged with it).
>     - **M1, Shell.**
>       - [ ] `setFunctionTabs` receives exactly the 12 ids of item 1, in order. Before M2 and M3 merge, the M2 and M3 tabs are `disabled`.
>       - [ ] Each modifier opens its tab. `PRTU` opens `HOLD`. An unknown or disabled modifier opens `RISK` with the `Statement`.
>       - [ ] The pack draws no tab row of its own (DOM test).
>     - **M1, Shared series.**
>       - [ ] Port daily returns `[0.01, −0.02, 0.03]` against Bmrk `[0.005, −0.01, 0.02]` give cumulative `0.019494`, `0.014849` and active `0.004645`, within `1e−12`.
>       - [ ] A holding with no bar on day 2 and a +10% move on day 3 contributes 0 on day 2 and the whole two-day move on day 3, and day 2 reports its `stale_weight`.
>       - [ ] Holdings-based `R^P_t` equals the §4.6 attribution total for the same period within `1e−12`.
>     - **M1, Performance.**
>       - [ ] A 504-session series with cumulative return `0.21` annualizes to `0.1` within `1e−12`.
>       - [ ] A 3Y period with 500 sessions of history is `—`.
>       - [ ] Sharpe, Sortino, max drawdown and Calmar equal SPEC-0017's functions on the same series, bit for bit (no re-implementation; source scan).
>       - [ ] Calendar cells compound the sessions of each month.
>       - [ ] D3 trap: a bar whose close is 1 s after `as_of`, and a split with `known_at` 1 s after `as_of`, leave every output byte-identical. At exactly `as_of`, both are included.
>     - **M1, ESG.**
>       - [ ] `port.esg.summary` returns `DatasetUnavailable { dataset: "esg_scores_pit" }`.
>       - [ ] The tab renders the item 9 `EmptyState` text exactly and has no numeric cell.
>       - [ ] Neither the demo fixtures nor the pack source contain ESG values (source scan).
>     - **M2, VaR.**
>       - [ ] Parametric Euler, with `w = [0.5, 0.5]` and daily `Σ = [[0.0004, 0.0001], [0.0001, 0.0009]]`, gives `σ_d = 0.019364916731037084`, `VaR_95 = 0.031852453520659595` and `VaR_99 = 0.04504953286822603`. The components are `[0.010617484506886533, 0.021234969013773065]` at 95% and sum to `VaR_95`. All within `1e−12`.
>       - [ ] The factor-space product equals the dense product within `1e−10` (N = 200).
>       - [ ] Historical component ES sums to the displayed ES within `1e−12` under the X-24-04 convention.
>       - [ ] Kupiec with `n = 250` and `p = 0.01` gives `LR = 1.956809788230622` for `x = 5` and `5.025167926750726` for `x = 0`, within `1e−12`.
>       - [ ] Backtest trap: changing any return dated `s` or later leaves `VaR_s` byte-identical.
>       - [ ] A holding with less than 95% coverage is excluded and listed with its weight.
>       - [ ] Fewer than 250 scenarios return `InsufficientHistory`.
>     - **M2, Statistical summary.**
>       - [ ] For `[0.01, 0.02, −0.01, 0.03, 0.00]`: sample standard deviation `0.015811388300841896`, p25 `0.0`, p50 `0.01`, p95 `0.028`, within `1e−12`.
>       - [ ] Port `[0.02, −0.01, 0.03, −0.02]` against Bmrk `[0.01, −0.02, 0.02, −0.01]` gives up capture `5/3` and down capture `1.0`.
>       - [ ] With fewer than 3 up periods, up capture is `—`.
>       - [ ] Weekly returns compound per ISO week.
>       - [ ] Every SPEC-0017 statistic is called, not re-implemented (source scan).
>       - [ ] The D3 trap is the Performance one.
>     - **M2, Scenarios and Optimize.** The existing §7 criteria apply unchanged.
>     - **M3, Trend.**
>       - [ ] With `w^P = {A: 0.5, B: 0.5}` and `w^B = {A: 0.25, C: 0.75}`, active share is `0.75` and effective N is `2`.
>       - [ ] Point `k`'s risk values equal `port.risk.history` at `d_k` bit for bit.
>       - [ ] D3 trap: a fundamentals row or corporate action whose `known_at` falls between `d_k` and `d_{k+1}` changes only points `k + 1` and later. Points up to `k` are byte-identical.
>       - [ ] Without `fundamentals_pit`, the fundamentals rows show `DATASET_UNAVAILABLE` and dividend yield still computes.
>     - **M3, Intraday.**
>       - [ ] `pnl.ts` vectors, with `q = 100` and `C_prev = 50`:
>         - a 2:1 split on the quote session date, `known_at ≤ as_of`, `P = 25.5`: P&L `100`;
>         - the same split with `known_at > as_of` (absent from the basis): P&L `−2450`;
>         - a dividend `d = 1` on the session date, `P = 49`: P&L `0`;
>         - quote session date equal to `date_T`: `C_prev = C_{T−1}`;
>         - quote session date after `date_T`: `C_prev = C_T`;
>         - `last = 0` with `bid = 49.9` and `ask = 50.1`: `P = 50`.
>         - a row with `zone = null`: no live P&L, valued close-to-close with `*`, and counted as "no zone".
>       - [ ] With a past As of, no subscription is opened and the KPIs equal the close-to-close values.
>       - [ ] Subscriptions are capped at 500, and the surplus is reported in coverage.
>       - [ ] Repaint is at most 4 Hz, and polling and repaint stop on `setVisible(false)`.
>       - [ ] The session-curve card shows the gated state.
>     - **Visual acceptance.**
>       - [ ] The six existing captures of §7 are checked in the milestone that ships their tab.
>       - [ ] New captures go through the same `shot` helper (§6): `PORT%20PERF` → `performance` (M1), `PORT%20ESG` → `esg` (M1), `PORT%20VAR` → `var` (M2), `PORT%20STAT` → `statistical-summary` (M2), `PORT%20TREND` → `trend` (M3), `PORT%20INTRA` → `intraday` (M3).
>       - [ ] Each new capture is compared with its PT prototype (27–31) and a PASS verdict is recorded with both paths. The ESG capture is checked against `DESIGN.md` §1 and the kit `EmptyState` only.
>       - [ ] A DOM test asserts every label named in items 4–9 for the tab.
>       - [ ] Every capture shows the 12-tab row of item 1.
>
> 14. **Budgets** (added to §5; warm worker, the §5 fixtures, 200 holdings and a 500-name benchmark).
>
>     | Path | Budget |
>     |---|---|
>     | `port.perf.summary` + `port.perf.series` (5 years daily) | < 500 ms |
>     | `port.var.summary` + `port.var.components` (historical, 500 scenarios × 700 names) | < 300 ms |
>     | `port.var.backtest` (250 sessions) | < 2 s |
>     | `port.stats.summary` + `port.stats.histogram` | < 200 ms |
>     | `port.trend.run` (12 month-ends, cached artifacts) | < 5 s (a cold point adds the §5 estimate budget) |
>     | `port.intraday.basis` | < 150 ms |
>     | `pnl.ts` recompute for 500 names | < 2 ms |
>     | Tab switch | p95 frame < 16.67 ms (as §5) |
>
> 15. **Text changes.** Only the wording that points to this amendment changes:
>     - the header Execution Wave and Branch lines;
>     - §3: VaR moves into scope in M2; ESG analytics and intraday risk stay out;
>     - §4.9: the new ops of items 4–9 and `InsufficientHistory`;
>     - §4.10: the tab row and routing;
>     - §4.11: the modifiers;
>     - §6.1 and §7: the milestone mapping.
>
>     The risk model, the analytics formulas of §4.4–§4.8, the Arrow contracts already frozen and the §2 boundary are unchanged.

> **Amendment A2 (2026-12-09, Architect — alignment with SPEC-0020 A3.2 "one engine, M2 first"; PR #64 fix round):** two notes, made in place in §4.10 "Engines" and in the §2 pre-flight gate; no other change.
> - **Shared engine.** `PORT`'s Perspective grids (Holdings, Risk → Securities, Attribution → Securities, Trades, the optimizer security source) use the single SPEC-0020 M2 engine (`acquirePerspective()`, SPEC-0020 §4.15). The pack never starts its own worker, never calls the `@perspective-dev/*` `init*`/`worker` functions, and renders the SPEC-0008 A3.4 "Grid engine unavailable" statement if the engine rejects. §4.10 holds the state and §7 its test (round 2).
> - **XS-1 pre-flight.** The pre-flight gate requires both parts of XS-1 on `main`: the `SquantOpArrowQuery` type (SPEC-0011 A2, unit A2-a) **and** its SPEC-0006 `src/ipc` routing to `squant_arrow`. Until the routing lands, A2-a rejects `squant_op` with `IpcError` `not_ready` (SPEC-0011 §4.8.2), which this Spec's demo rule does not recognise, so this pack must not branch on the type alone.

---

## 1. Goal

Turn `PORT` into a full portfolio-and-risk function of professional-terminal depth, built only on Sentinel's own point-in-time prices, corporate actions and fundamentals:

- **Risk:** a transparent **Sentinel Risk Model** (statistical PCA, fundamental-style, and a hybrid of both) with exact, published formulas, windows and shrinkage, and an Euler-exact decomposition of total active risk (TEV) by factor group, factor, classification and security, split into factor and idiosyncratic parts.
- **Attribution:** Brinson–Fachler allocation/selection/interaction (+ an exact currency term), top/bottom contributors, sector breakdown and a dashboard with a parameter rail.
- **Optimization:** goals, trade universes, hard and soft constraints and a security-properties grid, solved as a convex QP/SOCP by **Clarabel** (Apache-2.0); efficient frontier, PIT backtest and a trade list.
- **Scenarios:** a versioned library of historical stress windows, grouped by class, reported as Port / Bmrk / Diff by classification, with explicit coverage instead of silent gaps.
- **Data in:** CSV holdings import, model and ledger portfolios, and honest benchmark definitions.

All numerics run in the SQuant Python worker pool (single execution path, SPEC-0015); the desktop pack `apps/desktop/src/widgets/port/**` talks only to `ctx.dataHub` and ships a deterministic, badged **Demo data** adapter.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below inside `../sentinel-spec-0024`. `SPEC-0023` runs in the same wave and owns `crates/sentinel-rms/**`, `apps/desktop/src/widgets/rms/**`, `apps/desktop/src-tauri/src/{rms,commands/rms.rs}`, `crates/sentinel-mcp/src/tools/research/**` and `python/sentinel_rms_embed/**`; the boundaries are disjoint.

### Authorized Paths (Closed List)
- `crates/sentinel-squant/src/analytics/port/**` *(new)*
- `crates/sentinel-squant/src/analytics/mod.rs` — narrow edit: one `pub mod port;` line and one `port::register(router, pool, cfg)?;` line inside the existing `register` function
- `crates/sentinel-squant/tests/port_*.rs`, `crates/sentinel-squant/tests/fixtures/port/**` *(incl. `contract/*.json` golden DTOs shared with vitest)*
- `python/squant/src/squant/port/**` *(new subpackage, imported as `from squant import port`; incl. `data/scenarios.toml`, `data/classification/*.toml`)*
- `python/squant/tests/port/**`
- `apps/desktop/src/widgets/port/**` *(incl. colocated `__tests__/**`, `fixtures/**`)*
- `apps/desktop/src/squant/analytics/registration.ts` — **only if** SPEC-0017 shipped a `PORT`/`PRTU` entry despite Amendment A1: delete that entry, nothing else
- `docs/screenshots/ui-2.0/spec-0024/**` *(the orchestrator updates `docs/screenshots/index.json`)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `crates/sentinel-squant/{Cargo.toml,build.rs,src/lib.rs}`, every other file in `crates/sentinel-squant/src/**`
- `python/squant/{pyproject.toml,uv.lock,license-allowlist.toml}`, `python/squant/src/squant/{__init__.py,_runtime,query,universe,fields,entities,studio,apps,ai,backtest,portfolio,risk,factors,viz}/**` *(reused, never edited)*
- `apps/desktop/src-tauri/**`, `apps/desktop/src/{ipc,registry,shell,command-bar,styles,telemetry,ui}/**`, every other `apps/desktop/src/squant/**` file, every other `apps/desktop/src/widgets/*/**`, `apps/desktop/package.json`, `apps/desktop/package-lock.json`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-rms/**`, `tools/**`
- `docs/architecture/**`, `docs/design/**`, `docs/progress.*`, `docs/history.jsonl`, `specs/**`, `.sentinel/**`

> **GitHub process & worktree hygiene (human owner, binding):**
> - Create `../sentinel-spec-0024` on `feat/spec-0024-portfolio-and-risk-analytics` from an up-to-date `main` containing the pre-flight items. Push and open a **draft PR** before the first substantive commit.
> - Commit **and push** after every coherent increment (§6.1); CI runs on the PR; review on the PR diff; merge via the PR after the human stage-gate.
> - **Never commit `Cargo.lock`, `uv.lock` or `docs/progress.*`.** This Spec adds **no** Rust, Python or npm dependency (§4.13); if one turns out to be needed, stop with `BLOCKED: deps`.
> - No repo-wide formatters.
>
> **Pre-flight gate (stop with `BLOCKED: pre-flight` if any is missing on `main`):** SPEC-0017 merged with Amendment A1; SPEC-0015's `squant_control`/`squant_arrow` and SQuant Query compiler; SPEC-0020 UI kit and the `../widgets/*/index.ts` glob; XS-1 (the `squant_op` Arrow query type **and** its SPEC-0006 `squant_arrow` routing in `src/ipc`, A2) and XS-2 (`squant_control` in `CONTROL_COMMANDS`); the Architect prototypes `docs/design/ui-2.0/screens/18`–`22-port-*.html` and `26-port-holdings.html` (Holdings manager: ledger editor and CSV import mapping) are committed.

---

## 3. Out of Scope

- Order routing, OMS/EMS, broker connectivity, live trading (Sentinel is a research terminal).
- **Vendor risk models and licensed index data.** No third-party factor model, no licensed index constituent weights; official benchmark weights only where an official free source exists and a connector Spec delivers it (Q3).
- Exact mixed-integer optimization (cardinality, round lots, minimum hold/trade as hard integer constraints). v1 uses a documented **round-and-repair heuristic** (§4.7.4) and says so in the UI (Q5).
- Intraday risk (the Intraday tab of Amendment A1 item 8 is live P&L, not risk), options/derivatives Greeks, fixed-income risk (curves, duration, spread), currency hedging programs, multi-period/dynamic optimization, market-impact cost models beyond linear bps.
- ESG portfolio analytics (the ESG tab is a gated state, Amendment A1 item 9), "Custom" and "Risk change" risk sub-tabs. *(The VaR/CVaR UI moved into scope in M2, Amendment A1 item 5.)*
- Editing SPEC-0017's `squant.portfolio`/`squant.risk`/`squant.backtest` code, the SQuant field catalog, or any storage writer.
- New catalog codes (PORT sub-functions are modifiers, §4.11).

---

## 4. Contracts & Types

Rules: **S1** (no new crate edges; the solver lives in the SQuant Python `analytics` layer; the desktop never links a numerical library), **S2** (Rust op handlers are async and never block; numerics run in SPEC-0009 workers), **S3/D4** (JSON ≤ 1,000 rows; larger tables only as Arrow through XS-1), **S4** (widgets read only via `ctx.dataHub`), **S5** (no holdings, file contents or paths in logs), **D1** (FIGI-keyed everywhere; tickers resolve only through verified `entity_map` rows), **D3** (every op takes a mandatory `as_of`; every input read is `pit = "rolling"` at that instant; job `as_of_ceiling` enforced by SPEC-0009), **D5** (EOD freshness badges; model staleness surfaced).

### 4.1 Placement & Execution Path

| Layer | Path | Responsibility |
|---|---|---|
| Rust (host side, in `sentinel-squant`) | `src/analytics/port/{mod,ops,dto,validate,jobs,arrow_schemas,files}.rs` | registers prefix `port.` on the SPEC-0015 `ControlRouter` (regex `^[a-z]+\.$`, distinct from SPEC-0017's `analytics.`); validates payloads with serde + range checks; submits SPEC-0009 jobs (`Interactive` for reads, `Batch` for estimation/frontier/backtest); returns JSON or Arrow bytes; manages project files (§4.3) with atomic writes |
| Python (worker side) | `python/squant/src/squant/port/{model/,risk.py,attribution.py,optimize/,scenarios.py,holdings.py,benchmarks.py,classification.py,jobs.py}` | all numerics; reuses `squant.portfolio` (valuation, Brinson–Fachler, Carino), `squant.risk` (EWMA helpers, Ledoit–Wolf via scikit-learn), `squant.backtest.run` |
| Desktop | `apps/desktop/src/widgets/port/**` | UI only; `squant_control` (JSON) and `queryArrowBatch({ kind: 'squant_op' })` (Arrow) |

**Solver decision:** `clarabel` (Apache-2.0, interior-point conic solver for QP + SOCP) called through `cvxpy-base` (Apache-2.0); both are already declared and license-audited in SPEC-0015 §4.12's `analytics` layer (`skfolio` + `cvxpy-base` + `clarabel` + `qdldl`). OSQP was considered and rejected because v1 needs a second-order-cone TEV cap. No Rust solver crate is added.

### 4.2 Data Inputs, Coverage & Honesty

| Input | Dataset / field (SPEC-0015 names) | Source Spec / provider | Needed by |
|---|---|---|---|
| Raw daily OHLCV | `raw_ohlcv`, `px.*` | SPEC-0004 B3 COTAHIST (free, official), SPEC-0010 EODHD/Tiingo (BYOK), brapi | everything |
| Corporate actions | `corporate_actions` (`known_at`) | SPEC-0004/0010 | returns, scenarios |
| Shares outstanding, equity, debt, net income | `fundamentals_pit`, `fa.*` | SEC EDGAR CompanyFacts (US, from ~2009), CVM DFP/ITR (BR, from ~2010) via SPEC-0010 — **writer missing** | fundamental/hybrid model, market cap |
| Country, currency, sector | `entity_map` (`ref.country`, `ref.currency`, `ref.sector`) | SEC `sic` + CVM `SETOR_ATIV` mapped by §4.4.6 — **writer missing** | sectors, countries, attribution buckets |
| FX | `fx.close(pair)` | BYOK FX via SPEC-0010; BCB PTAX for USD/BRL once mapped to an instrument | multi-currency portfolios |
| Index membership | `index_membership_pit` | B3 index portfolios (official, free; connector not yet specced) | membership-proxy benchmarks |

- When `fundamentals_pit` or `entity_map` is absent, `port.model.estimate` for `fundamental`/`hybrid` returns `DATASET_UNAVAILABLE { dataset }` and the UI switches to `sentinel.risk.statistical.v1` with a visible notice. The statistical model needs only `raw_ohlcv` + `corporate_actions`.
- Single-currency portfolios never need `fx.close`; mixing currencies without it fails with `CurrencyConversionUnavailable` (SPEC-0017 semantics), never a silent 1:1 rate.
- Data that has no free or official source in v1 — licensed index weights, vendor factor exposures, analyst estimates — is not approximated under a vendor's name.

### 4.3 Portfolios, Holdings Import & Benchmarks (`files.rs`, `holdings.py`, `benchmarks.py`)

Files live in the same project root SPEC-0017's `analytics.portfolio.*` ops use; every write is temp + atomic rename; content is canonical (FIGI-keyed, sorted, LF, fixed float formatting `%.10g`).

- **Ledger portfolios** — SPEC-0017's `portfolios/<name>.toml` + `<name>.ledger.csv`, read through `squant.portfolio` (never re-parsed here).
- **Model portfolios** (new, owned here): `portfolios/<name>.model.toml` (`format = "sentinel.port.model.v1"`, `base_currency`, `benchmark`, `notional` default 1,000,000, notes) + snapshots `portfolios/<name>.holdings/<YYYY-MM-DD>.csv` with header `figi,quantity,weight,currency` (exactly one of `quantity`/`weight` non-empty per row; `CASH:<ISO>` rows allowed). Between snapshots, weights **drift** with total returns (buy-and-hold); the UI labels this.
- **CSV import** (`port.holdings.import_preview` → `port.holdings.import_commit`): input ≤ 5 MiB UTF-8 (BOM tolerated), `,` or `;` delimiter sniffed; explicit column mapping `{ date, identifier, identifier_type ∈ figi|isin|ticker_mic|cnpj|cik, quantity|weight|market_value, currency?, price? }`. Resolution: FIGI literals accepted after `Figi::parse`; ISIN/ticker+MIC/CNPJ/CIK resolved only through `sq.entities.resolve(..., as_of=row date)` rows with `resolution_state = verified`; everything else becomes a row-level exception (`unresolved`, `ambiguous`, `bad_number`, `bad_date`, `duplicate`), **never guessed**. Weights must sum to `1 ± 1e-6` per date or the user must pick `normalize` explicitly. Preview writes nothing and returns ≤ 1,000 rows + exception counts; commit is atomic and idempotent (same canonical bytes → no-op).
- **Benchmarks** `benchmarks/<id>.toml` (`format = "sentinel.port.benchmark.v1"`), kinds:
  - `single_security { figi }` — e.g. an index ETF; returns-based only (no constituent attribution);
  - `holdings { snapshots_dir }` — user-imported constituent weights, same CSV import;
  - `membership_proxy { index_id, weighting = "cap" | "equal", min_mcap? }` — weights from `index_membership_pit` × PIT `mkt.market_cap`; labelled **"Proxy — not official index weights"** everywhere it appears;
  - `b3_official { index_code }` — reserved; returns `DATASET_UNAVAILABLE` until a B3 index-portfolio connector writes official theoretical-portfolio quantities.
  The UI never names a licensed index as if it were the benchmark's source.

### 4.4 The Sentinel Risk Model (`python/squant/src/squant/port/model/**`)

Model ids: `sentinel.risk.hybrid.v1` (default), `sentinel.risk.fundamental.v1`, `sentinel.risk.statistical.v1`. All parameters below are constants of v1 (changing one = new model version).

#### 4.4.1 Calendar, returns, market cap
- Sessions: union of trading days of the markets present in the estimation universe, ending at `T` = last complete session with `bar close ≤ as_of`.
- Local total return (corporate actions with `known_at ≤ as_of` only): `r_it = (C_it · m_it + d_it) / C_i,t−1 − 1`, with `C` the raw close, `m_it = ratio_numerator/ratio_denominator` for splits/bonus with ex-date `t` (else 1), `d_it` the gross cash dividend/JCP per share with ex-date `t` (else 0). No bar at `t` → `r_it` missing (never 0).
- Base-currency return: `r^base_it = (1 + r_it)(X_t / X_t−1) − 1`, `X` = base units per local unit from `fx.close`.
- Estimation clip: returns outside `[−0.5, 1.0]` are clipped for regressions only and flagged.
- `MCAP_it = C_it · SO_it` (latest `fa.shares_outstanding` with `known_at ≤ t`), in base currency.

#### 4.4.2 Estimation universe (ESTU) at `t`
Equities (`ref.asset_class = EQ`) with ≥ 189 valid returns in the last 252 sessions, median 63-session traded value (`close × volume`, base) ≥ `L_min` (default 1,000,000 base units, user setting), known `SO`; the 3,000 largest by `MCAP`. Holdings and benchmark names outside ESTU still receive exposures (§4.4.7).

#### 4.4.3 Style descriptors (fundamental & hybrid; inputs known at the previous session close)
| Factor id | Descriptor(s) | Formula |
|---|---|---|
| `STY.SIZE` | SIZE | `ln MCAP` |
| `STY.VALUE` | BTOP, EYLD | `BTOP = BE / MCAP` (BE = latest quarterly `fa.total_equity`), `EYLD = NI_LTM / MCAP`; factor = `std(0.5·z(BTOP) + 0.5·z(EYLD))` |
| `STY.MOMENTUM` | MOM | `Σ_{s=t−252}^{t−22} ln(1 + r_s)` (missing days contribute 0; ≥ 189 obs) |
| `STY.QUALITY` | ROE, LEV | `ROE = NI_LTM / mean(BE over the last 4 quarters available)`, `LEV = fa.total_debt / BE` (BE ≤ 0 → missing); factor = `std(0.5·z(ROE) − 0.5·z(LEV))` |
| `STY.BETA` | β | weighted OLS of `r_is` on the cap-weighted ESTU return `R_ms`, `s ∈ [t−252, t−1]`, weights `2^{−(t−1−s)/63}` |
| `STY.RESVOL` | RVOL | `√252 ×` weighted std (half-life 42) of the residuals of the β regression; then orthogonalized: residual of WLS(`RVOL ~ 1 + BETA + SIZE`, weights `√MCAP`), re-standardized |
| `STY.LIQUIDITY` | LIQ | `ln(Σ_{s=t−63}^{t−1} volume_s / SO)`; orthogonalized to `1 + SIZE` the same way |

**Standardization operator `std(d)`** over ESTU: (1) winsorize at the equal-weighted 1st/99th percentiles; (2) `z_i = (d_i − Σ_j c_j d_j) / σ_eq`, `c_j = MCAP_j / Σ MCAP`, `σ_eq` = equal-weighted standard deviation of `d − μ_cap`; (3) clip to `[−3, 3]`; (4) missing → 0 with an `imputed` flag reported per exposure. Non-ESTU assets are standardized with the ESTU moments.

#### 4.4.4 Cross-sectional regression (fundamental block)
Factors: `MKT` (exposure 1), `CTY.<ISO-3166>` country-of-listing dummies (only when ESTU spans ≥ 2 countries), `SEC.<code>` sector dummies (§4.4.6, 11 sectors), the 7 styles, and `CCY.<ISO-4217>` (exposure 1 for assets whose trading currency ≠ base; its return is the **observed** FX return, not estimated). For each session `t` in the last **504** sessions, on local returns of ESTU assets with valid `r_it` and exposures `X_{t−1}`:

`min_f Σ_i v_i (r_it − x_iᵀ f)²`, `v_i = √MCAP_i / Σ_j √MCAP_j`, subject to `Σ_s W_s f_s = 0` (sector cap weights) and `Σ_c W_c f_c = 0` (country cap weights).

Solved by reparametrization `f = R g`, where `R` expresses the last sector (and country) return as `−Σ_{others} (W_k/W_last) f_k`: `g = (RᵀXᵀVXR)⁻¹ RᵀXᵀV r` (Cholesky; a sector with no ESTU member that day is dropped and its return set to 0). Residuals `u_it = r_it − x_iᵀ f_t` are kept for every covered asset. Daily cap-weighted R² is reported.

#### 4.4.5 Statistical block (PCA)
- **Hybrid:** `U` = `T_s × N` matrix of fundamental residuals over the last `T_s = 252` sessions for assets with ≥ 189 observations; columns demeaned over observed values; missing entries set to 0. `M = U Uᵀ / N`; symmetric eigendecomposition; `E` = eigenvectors of the `K_s = 5` largest eigenvalues; factor returns `F = √T_s · E` (so `FᵀF / T_s = I`); loadings `B = Uᵀ F / T_s`; **sign rule:** if `Σ_i B_ik < 0`, flip column `k` of `F` and `B`. Factors `STAT.1..5` join the model; specific residuals `ε = U − F Bᵀ`.
- **Statistical-only:** the same procedure on demeaned local returns with `K = 10` and no fundamental block (`MKT`-like structure is captured by `STAT.1`); `CCY.*` factors as above.
- `K` is fixed for determinism; the Bai–Ng `IC_p2` value is computed and reported as a diagnostic only.

#### 4.4.6 Sentinel Sector Classification (`data/classification/*.toml`)
`ssc.v1`, 11 sectors (Energy, Materials, Industrials, Consumer Discretionary, Consumer Staples, Health Care, Financials, Information Technology, Communication Services, Utilities, Real Estate), mapped from SEC 4-digit SIC ranges (`sic_to_ssc.toml`) and CVM `SETOR_ATIV` values (`cvm_setor_to_ssc.toml`), both authored in-repo. It is Sentinel's own mapping of free official codes; unmapped codes → `UNCLASSIFIED` (a bucket, not a factor).

#### 4.4.7 Exposures of non-ESTU and non-equity holdings
ETFs, futures, crypto, FX, bonds and equities without fundamentals get **time-series exposures**: ridge-stabilized OLS (`λ = 1e−6 · tr(FᵀF)/K`) of their daily base returns on the factor returns of `MKT`, `STY.*`, `CCY.*` (fundamental/hybrid) or `STAT.*` (statistical) over the last 252 sessions, requiring ≥ 126 observations. Fewer → exception `insufficient_history`; the position is excluded from risk and its weight is shown in **Exceptions**. Cash has zero risk.

#### 4.4.8 Factor covariance
For factor `k` with returns `f_kt`, `t = 1..T`: EWMA weights `w_t = λ_t / Σ λ`, `λ_t = 2^{−(T−t)/H}`.
- **Variance** (`H_vol = 84`): `μ_k = Σ w_t f_kt`, `σ²_k = Σ w_t (f_kt − μ_k)² / (1 − Σ w_t²)`; Newey–West, `q = 2`, Bartlett: `σ²_NW = σ²_k + 2 Σ_{l=1}^{2} (1 − l/3) γ_kl`, `γ_kl = Σ_{t>l} w_t (f_kt − μ_k)(f_k,t−l − μ_k) / (1 − Σ w_t²)`, floored at `0.5 σ²_k`. Windows: 504 sessions (fundamental and currency factors), 252 (statistical).
- **Correlation** (`H_corr = 252`): EWMA correlation `R_kl` over the pairwise-available window.
- **Shrinkage:** on the common last 252 sessions, `Y_tk = √(252 · w_t) (f_kt − μ_k) / σ_k`; `δ` = Ledoit–Wolf (2004) intensity toward the identity, computed exactly as `sklearn.covariance.ledoit_wolf_shrinkage(Y, assume_centered=True)`; `R* = (1 − δ) R + δ I`; if `λ_min(R*) < 1e−10`, eigenvalues are clipped at `1e−10` and the diagonal re-normalized to 1.
- `Σ_F = 252 · D R* D`, `D = diag(σ_NW)` (annualized).

#### 4.4.9 Specific risk
Residual series `e_i` (hybrid: `ε`; fundamental: `u`; statistical: PCA residual), last 252 sessions. With `n_i ≥ 63` observations: `σ̂_i = √(252 · σ²_NW)` using the same EWMA (`H = 84`) + Newey–West as §4.4.8. **Bayesian shrinkage** by size decile `n` (ESTU MCAP deciles): `σ̄_n = Σ_{i∈n} c_i σ̂_i` (cap-weighted), `Δ_n = √((1/N_n) Σ_{i∈n} (σ̂_i − σ̄_n)²)`, `v_i = q|σ̂_i − σ̄_n| / (Δ_n + q|σ̂_i − σ̄_n|)` with `q = 0.1`, `σ_i = v_i σ̄_n + (1 − v_i) σ̂_i`. `n_i < 63` → `σ_i = σ̄_n` with a `fallback` flag. `Δ = diag(σ_i²)`.

#### 4.4.10 Artifacts & caching
Outputs (Arrow, persisted as Parquet in `<squant_scratch>/_port/risk/<model_id>/<as_of_date>/<universe_hash>/`, inside the SPEC-0009 scratch quota, LRU-evicted at 1 GiB): `exposures(figi, factor_id, exposure, imputed)`, `factor_meta(factor_id, group ∈ Market|Country|Sector|Style|Currency|Statistical, name, vol_ann)`, `factor_cov(factor_i, factor_j, cov)`, `specific(figi, specific_vol_ann, obs, fallback)`, `factor_returns(date, factor_id, ret)`, `model_meta.json` (model id, as_of, ESTU size, descriptor coverage, mean R², `δ`, `K`, half-lives, `IC_p2`, data fingerprint = SHA-256 of the scanned Parquet file names). `universe_hash` = SHA-256 of model id + sorted FIGIs + settings + data fingerprint. A cache hit loads in < 300 ms. Covariance is never materialized as `N × N`; every product is computed in factor space: `Σ a = X(Σ_F (Xᵀ a)) + Δ a`.

### 4.5 Risk Analytics (`risk.py`) — ref TEV view

Union universe `U` = holdings ∪ benchmark constituents; `w_P`, `w_B` weights at `as_of`; active `a = w_P − w_B`; exposures `x_A = Xᵀ a`; `m = X Σ_F x_A + Δ a`.

| Measure | Formula |
|---|---|
| Total active risk (TEV) | `σ_A = √(x_Aᵀ Σ_F x_A + aᵀ Δ a)` (annualized, shown in %) |
| Factor / idiosyncratic share | `x_Aᵀ Σ_F x_A / σ_A²` and `aᵀ Δ a / σ_A²` |
| Factor contribution | `CTEV_k = x_A,k (Σ_F x_A)_k / σ_A`; group = Σ over its factors |
| Idiosyncratic contribution | `aᵀ Δ a / σ_A` |
| Security marginal / contribution | `MCTEV_i = m_i / σ_A`; `CTEV_i = a_i m_i / σ_A` = factor part `a_i (X Σ_F x_A)_i / σ_A` + idio part `a_i² Δ_ii / σ_A` |
| Classification contribution | Σ of `CTEV_i` over securities in the bucket (SSC sector default; country, currency, asset class selectable) |
| Ex-ante beta | `β = (w_Pᵀ Σ w_B) / (w_Bᵀ Σ w_B)` |
| Factor "Vol (%)" | `100 · √(Σ_F)_kk` |
| Total risk | `σ_P`, `σ_B` likewise |

Euler identities hold exactly: `Σ_k CTEV_k + aᵀΔa/σ_A = σ_A = Σ_i CTEV_i`. **Exceptions** list positions excluded (unresolved, no price, insufficient history) with their weight. **Historical TEV**: `σ_A` at the last 12 month-ends (configurable ≤ 60) from per-date artifacts, estimated lazily as one batch job.

### 4.6 Attribution (`attribution.py`, reusing SPEC-0017 `squant.portfolio`)

Daily, holdings-based: start-of-day weights `w^P_g, w^B_g`, bucket returns `R^P_g, R^B_g`, benchmark total `R^B`.
- **Brinson–Fachler:** `A_g = (w^P_g − w^B_g)(R^B_g − R^B)`, `S_g = w^B_g (R^P_g − R^B_g)`, `I_g = (w^P_g − w^B_g)(R^P_g − R^B_g)`; option *selection includes interaction* (`S'_g = S_g + I_g`, default on, matching the reference views).
- **Currency effect (v1, exact by construction):** effects are computed on local returns; `C_g = w^P_g (R^{P,base}_g − R^{P,loc}_g) − w^B_g (R^{B,base}_g − R^{B,loc}_g)`, so `Σ_g (A_g + S_g + I_g + C_g) = R^{P,base} − R^{B,base}` exactly. (Not a Karnosky–Singer decomposition; Q9.)
- **Multi-period:** Carino linking via SPEC-0017 (`k_t = [ln(1+R^P_t) − ln(1+R^B_t)] / (R^P_t − R^B_t)`, `k_t = 1/(1+R^P_t)` when equal).
- **Security level:** contribution to return `c_i = Σ_t w_it r_it` (linked); security selection effect `S_i = w^P_i (r_i − R^B_{g(i)})` (Σ over a bucket = `S_g + I_g`); active contribution `(w^P_i − w^B_i)(r_i − R^B)`.
- **Holdings-based residual:** for ledger portfolios, `R^P(NAV) − R^P(holdings)` is shown as **Trading / unexplained**, never folded into an effect.
- **Parameters (rail):** portfolio, end date, benchmark, currency, classification (sector/country/currency/asset class), interval (`MTD | QTD | YTD | 1M | 3M | 6M | 1Y | custom`), interaction toggle, currency effect toggle.

### 4.7 Optimization (`optimize/**`) — ref optimizer view

#### 4.7.1 Task file
`portfolios/tasks/<slug>.toml` (`format = "sentinel.port.opt_task.v1"`): `name`, `portfolio`, `benchmark`, `model`, `as_of`, `notional?`, `[[goal]]`, `[[universe]]`, `[[constraint]]`, `[[security_property]]`, `[solver]` (read-only defaults). Unknown keys are rejected.

#### 4.7.2 Problem
Variables: weights `w` over trade universe ∪ holdings ∪ (benchmark names when relative bounds apply), cash `w_c`, trade magnitudes `t ≥ |w − w0|`, active exposures `y = Xᵀ(w − b)`, slack `s_m ≥ 0` per soft constraint.

**Goals** (each with action `maximize|minimize` → `σ_j = ±1` and trade-off `λ_j ≥ 0`):
- *Field goal:* any SQuant Query numeric expression (e.g. `fa.eps_diluted(period=LTM) / fa.eps_diluted(period=LTM, offset=-4) - 1`), compiled by SPEC-0015 and evaluated with `pit = "rolling"` at `as_of` over the trade universe; transformed to `g_j = clip(std_eq(winsorize_1_99(v)), −3, 3)`, missing → 0. Also `rms.expected_return` (from the SPEC-0023 idea mirror: `PT_base / P − 1` of the latest PIT idea state) when that dataset exists.
- *Exposure goal:* `exposure:<factor_id>` → `g = X_{·k}` (active).
- *Risk goals:* `risk.active_total` → `ρ(w) = 100² · (‖Lᵀ y‖² + Σ_i Δ_ii (w_i − b_i)²)` with `Σ_F = L Lᵀ`; `risk.total` likewise with `b = 0`.
- *Cost:* `λ_tc · Σ_i c_i t_i`, `c_i` in bps/10⁴ (default 10 bps).

Objective: **maximize** `Σ_j σ_j λ_j g_jᵀ w − Σ_r λ_r ρ_r(w) − λ_tc cᵀ t − Σ_m μ_m s_m`.

**Constraints** (hard unless a trade-off `μ_m` makes them soft via `s_m`):
budget `Σ w + w_c = 1`; cash bounds; long-only `w ≥ 0` (default) or long/short with gross cap; security bounds absolute, relative to benchmark (`b_i + l_i ≤ w_i ≤ b_i + u_i`) or relative to initial portfolio, from the **Default for all** row with per-security overrides; hold-only names `w_i = w0_i`; trade size `t_i ≤ τ_i`; turnover (one-way) `½ Σ t_i ≤ T_max`; group active bounds `L_g ≤ Σ_{i∈g}(w_i − b_i) ≤ U_g`; factor bounds `L_k ≤ y_k ≤ U_k`; **TEV cap** (SOC) `‖[Lᵀ y ; Δ^{1/2}(w − b)]‖₂ ≤ σ_max`.

#### 4.7.3 Solving
cvxpy with `solver="CLARABEL"`, `tol_gap_abs = tol_gap_rel = tol_feas = 1e−8`, `max_iter = 200`, single thread. Status mapping: optimal → result; infeasible → `OptimizationInfeasible { groups }`, where `groups` comes from an **elastic diagnosis** re-solve (every hard constraint group softened with unit penalty; groups with positive slack are named); unbounded → `OptimizationUnbounded`; anything else → `SolverFailed { status }`. Constraints are never silently relaxed.

#### 4.7.4 Round-and-repair (integer-like properties; heuristic, flagged)
1. Continuous solve. 2. Fix `w_i = 0` where `0 < |w_i| < MinHld_i`; fix `w_i = w0_i` where `0 < |w_i − w0_i| < MinTrd_i`; cap `|Δw_i| ≤ MaxTrd_i`; for `max_names = M`, keep the `M` largest `|w_i|` in the trade universe and fix the rest to 0. 3. Re-solve with fixed variables. 4. Shares `Δq_i = round_half_away(Δw_i · NAV / P_i / Lot_i) · Lot_i`; recompute weights; residual to cash. 5. Report `heuristic = true`, objective loss vs the continuous optimum, and every constraint's post-rounding slack. NAV = ledger valuation or the model portfolio's `notional`.

#### 4.7.5 Frontier, backtest, trades
- **Frontier:** risk trade-off `λ ∈ {10^{−3 + 5k/20} : k = 0..20}` (21 independent solves); points `(σ_A, alpha score Σ_j σ_j λ_j g_jᵀ w, turnover)` plus the current portfolio and benchmark.
- **Backtest:** month-end rebalances over `[start, end]` (default 3 years); at each date `d`: model artifacts as of `d` (estimated if missing), goals evaluated at `as_of = d`, `w0` = drifted previous target; resulting weights go to SPEC-0017 `squant.backtest.run` in vectorized mode (`execution = next_open`, task costs). Outputs: equity vs benchmark, active return, ex-ante TEV vs realized rolling-63d tracking error, turnover per rebalance, infeasible dates (previous weights kept, flagged).
- **Trades:** per security side, `Δshares`, `Δweight`, value, cost; totals reconcile to turnover and cash within `1e−9`.

### 4.8 Scenarios (`scenarios.py`, `data/scenarios.toml`) — ref scenario view

Library `scenarios.v1` (user-extendable via `portfolios/scenarios.toml`, same schema: `id`, `name`, `class`, `start` = base close, `end` = last close, `markets`, `description`). Shipped windows (dates are part of the versioned data file and are verified against stored data in the fixture test):

| Class | id: window |
|---|---|
| Equity crises | `gfc_lehman_2008`: 2008-09-12 → 2008-11-20 · `flash_crash_2010`: 2010-05-05 → 2010-05-06 · `euro_debt_us_downgrade_2011`: 2011-07-22 → 2011-10-03 · `china_deval_2015`: 2015-08-10 → 2015-08-25 · `q4_selloff_2018`: 2018-09-20 → 2018-12-24 · `covid_crash_2020`: 2020-02-19 → 2020-03-23 |
| Rates & inflation | `taper_tantrum_2013`: 2013-05-22 → 2013-06-24 · `rate_shock_2022`: 2022-01-03 → 2022-06-16 |
| Volatility & banking | `volmageddon_2018`: 2018-01-26 → 2018-02-08 · `regional_banks_2023`: 2023-03-08 → 2023-03-17 · `yen_carry_unwind_2024`: 2024-07-31 → 2024-08-05 |
| Political & trade | `brexit_vote_2016`: 2016-06-23 → 2016-06-27 · `us_tariff_shock_2025`: 2025-04-02 → 2025-04-08 |
| Brazil | `brazil_joesley_day_2017`: 2017-05-17 → 2017-05-18 · `brazil_fiscal_scare_2024`: 2024-11-27 → 2024-12-18 |
| Recoveries | `rebound_2009`: 2009-03-09 → 2009-06-12 · `covid_rebound_2020`: 2020-03-23 → 2020-06-08 |

Per security, in priority order:
1. **Replay** when ≥ 95% of the window's sessions have bars: `r_i = Π_{t∈(start,end]} (1 + r^base_it) − 1` (raw prices + corporate actions, §4.4.1).
2. **Factor proxy** when the model's factor-return history covers the window: `r̂_i = Σ_k x_ik F^cum_k`, `F^cum_k = Π (1 + f_kt) − 1` (first-order approximation, labelled). History beyond the 504-session estimation window comes from the optional `port.model.backfill { from }` job, which runs the §4.4.4 regression back to the first date where `fundamentals_pit` exists.
3. Otherwise **unavailable** (`—`).

Aggregation with current weights: `Port = Σ_{covered} w^P_i r_i`, `Bmrk` likewise, `Diff = Port − Bmrk`; per classification bucket, within-bucket weighted returns; `Total` row = whole portfolio. Every cell carries coverage (replay / proxy / unavailable weight); coverage < 90% shows a warn chip. Unavailable weight is **never** zero-filled into a return. **Hypothetical shocks:** user-defined `{ factor_id: cumulative return }` → `r̂_i = x_iᵀ shock`.

### 4.9 Ops (prefix `port.`, routed by SPEC-0015's `ControlRouter`)

All payloads are serde-validated camelCase JSON ≤ 256 KiB; every data op requires `asOf` (`YYYY-MM-DD` or RFC 3339) and forwards it as the job `as_of_ceiling`. JSON responses pass the ≤ 1,000-row guard; Arrow responses are Arrow IPC streams with frozen schemas in `arrow_schemas.rs`.

| Op | Kind | Purpose |
|---|---|---|
| `port.model.status`, `port.model.estimate`, `port.model.backfill` | JSON / job / job | cache state; estimation; historical factor returns |
| `port.job.status`, `port.job.cancel` | JSON | polling (≤ 1 call / s while a job is pending) and cancellation |
| `port.holdings.list`, `port.holdings.import_preview`, `port.holdings.import_commit`, `port.holdings.snapshot` | JSON (snapshot: Arrow when > 1,000 rows) | portfolios and import |
| `port.benchmark.list`, `port.benchmark.save`, `port.benchmark.weights` | JSON / JSON / Arrow | benchmarks |
| `port.risk.summary`, `port.risk.factors`, `port.risk.idio`, `port.risk.history` | JSON | §4.5 hero, groups, top-5s, factor table, top-15 idiosyncratic, historical TEV |
| `port.risk.securities` | Arrow | per-security weights, MCTEV, CTEV (factor/idio), total vol, bucket |
| `port.attr.summary`, `port.attr.buckets`, `port.attr.series` | JSON | §4.6 KPIs, return-distribution table, cumulative series |
| `port.attr.securities` | Arrow | per-security contribution, selection, active contribution |
| `port.opt.task.{list,get,save,delete}`, `port.opt.validate`, `port.opt.run`, `port.opt.result` | JSON / job | tasks and solves |
| `port.opt.securities`, `port.opt.trades` | Arrow | properties grid source, trade list |
| `port.opt.frontier`, `port.opt.backtest` | job → JSON (+ Arrow equity) | §4.7.5 |
| `port.scen.library`, `port.scen.save_custom`, `port.scen.run` | JSON | §4.8 |
| `port.security_scores`, `port.weight_history` | JSON | style z-scores and `Triage` for one FIGI; weight history per portfolio (consumed by SPEC-0023 `TEAR`) |

Amendment A1 items 4–9 add `port.perf.{summary,series,calendar}`, `port.var.{summary,components,distribution,backtest}`, `port.stats.{summary,histogram,rolling}`, `port.trend.{run,result}`, `port.intraday.basis` and `port.esg.summary`, and the error code `InsufficientHistory { needed, got }`.

Typed error codes (`PortErrorCode`, mapped into `SQuantError` → `IpcError` per SPEC-0015): `DatasetUnavailable { dataset }`, `CurrencyConversionUnavailable`, `InvalidAsOf`, `UnknownPortfolio`, `UnknownBenchmark`, `ImportRejected { exceptions }`, `ModelNotEstimated`, `OptimizationInfeasible { groups }`, `OptimizationUnbounded`, `SolverFailed { status }`, `TooManyRows`, `JobCancelled`.

### 4.10 Widget Pack (`apps/desktop/src/widgets/port/**`)

```
index.ts                  # WIDGET_REGISTRATIONS = [{ codes: ['PORT', 'PRTU'], title: 'Portfolio', supportedAssetClasses: [] , mount }]
data/port-client.ts       # json(op, payload) -> ctx.dataHub.executeControlCommand('squant_control', { op, payloadJson })
                          # arrow(op, payload) -> ctx.dataHub.queryArrowBatch({ kind: 'squant_op', op, payloadJson })
data/demo.ts, fixtures/   # DemoPortSource (seed 20261207)
shell/ holdings/ risk/ attribution/ dashboard/ optimize/ scenarios/ charts/ shared/
```
- **Tabs and routing (Amendment A1 item 1 supersedes the tab row and the modifier list below):** 12 function tabs through `PanelHost.setFunctionTabs`, in the order Holdings, Intraday, Trend, Risk, VaR, ESG, Performance, Attribution, Dashboard, Scenarios, Optimize, Statistical summary.
- **Routing:** `PRTU` (via `invokedCode`) → Holdings manager (ledger editor and CSV import through SPEC-0017 `analytics.portfolio.*` plus §4.3). `PORT` + modifier → tab: `HOLD`, `RISK` (default), `ATTR`, `DASH`, `OPT`, `SCEN`.
- **Header row:** Portfolio ▾, Benchmark ▾ (proxy label when applicable), Risk model ▾, As of, Currency, **Manage ▾**, **Export ▾** (CSV/PNG), **Settings ▾**. Tab row: `Holdings | Risk | Attribution | Dashboard | Optimize | Scenarios`.
- **Risk (ref TEV):** hero `StatFigure` "Total active risk" (e.g. `5.7%`), Factor % / Idiosyncratic % with `InlineBar`, Beta (ex-ante); three cards "Top 5 CTEV by factor group / by classification / by security" with inline bars; `Exceptions (n)`; sub-tabs `Overview | Factor risk | Idiosyncratic | Securities | Historical`; Overview = Portfolio info and Benchmark info `KeyValue` + "Top 15 CTEV by factor" (Factor, Active exp., Vol %, CTEV) + "Top 15 CTEV by idiosyncratic" (Security, Active wgt, Spec. vol, CTEV).
- **Attribution (ref attribution):** hero "Outperformance", Port vs Bmrk mini bars, attribution effects with inline bars, top buckets by allocation, sub-tabs `Overview | Allocation & selection | Securities`, top/bottom contributors by selection with bars, effects table.
- **Dashboard (ref dashboard):** KPI strip (Portfolio return, Benchmark return, Active return, Allocation effect, Selection effect [+ Interaction, Currency when enabled]); left parameter rail (§4.6); return-distribution table by bucket (Active avg weight, Active contr. to return, Total attribution, Allocation, Selection, Currency); sector breakdown ring with legend; attribution-effects horizontal bars; Top 5 / Bottom 5 securities by selection effect (Active weight, Total return, Selection effect).
- **Optimize (ref optimizer):** toolbar `Run | Tasks ▾ | Settings ▾ | Analyze in PORT`; header Port / Bmrk / Risk model / As of / **Backtest**; tabs `Setup | Frontier | Backtest | Trades`; Setup sections (collapsible, each with **Add**): 1. Goals (Action, Field, Unit, Trade-off), 2. Trade universes (Source ∈ portfolio, benchmark, watchlist, idea stages, SQuant screen; Security list; Rule ∈ trade list, hold only), 3. Constraints (Field, Group, Relative, Unit, Min, Max, Trade-off; **Add frontier**; Long only ▾), 4. Security properties (Security, Relative, Unit, Min, Max, MinHld, MinTrd, MaxTrd, Lot; "Default for all" and cash rows). A `Heuristic` chip appears whenever §4.7.4 changed the solution.
- **Scenarios (ref scenarios):** left scenario navigator (kit `TreeNav` by class, with kit `Checkbox` per scenario), Column set ▾, grouped table: `Total` then collapsible buckets, per scenario a `Port | Bmrk | Diff` triplet under a two-line header (name, window); coverage chips.
- **Engines:** Perspective (the shared SPEC-0020 M2 engine, A2) for Holdings, Risk → Securities, Attribution → Securities, Trades and the optimizer security source (Arrow); UI-kit `DataTable` for factor/idio tables, return distribution, scenario grid, constraint/goal editors (bounded, static); Lightweight Charts for historical TEV, attribution series and backtest equity; uPlot for the frontier; Canvas 2D for the effect bars and the sector ring in pack-local `charts/{bars,ring}.ts` (tokens read through the kit `readToken`; SPEC-0020 ships no ring/bar chart component, and table bars use the kit `InlineBar`). Hidden panels pause rendering and polling.
- **Grid engine unavailable (A2):** if `acquirePerspective()` rejects:
  - each Perspective grid area shows "**Grid engine unavailable.** Other panels keep working; restart Sentinel to retry.";
  - that area subscribes no topic, uses no DOM-table fallback for its grid, and never retries in a loop;
  - the pack writes exactly one `log.warn("perspective engine unavailable", { panel })`, without the error text, and leaves no unhandled rejection;
  - `unmount()` still succeeds;
  - tabs that use only the UI-kit `DataTable` keep working.
- **Freshness:** EOD `*` with `updatedAtUtc` = latest close used; `S`/STALE when model artifacts are older than the latest available session by > 1 session (with a **Re-estimate** action). Holdings intraday P&L keeps SPEC-0017's `market:quote:<FIGI>` subscriptions (visible rows only).
- **Demo adapter:** active only when the hub rejects `squant_control` as not implemented (mock hub) or returns an empty Arrow buffer for `squant_op`; serves seeded fixtures (a 40-name demo portfolio, a 500-name synthetic proxy benchmark, synthetic hybrid-model artifacts, 17 scenarios, one optimization task); freshness `*` / `sourceProvider: "demo"`; every PORT surface shows the kit `DemoBadge` ("Demo data"). Real errors show an `EmptyState`, never demo data.
- **UI kit only (exact SPEC-0020 §4.12 export names), tokens only:** `Button`, `TextInput` (`kind: "number" | "date"` for bounds and As of), `Tabs`, `Segmented`, `Select`, `Checkbox`, `Switch`, `TreeNav`, `openMenu` (the ▾ menus), `attachTooltip`, `openPopover`, `KeyValue`, `StatFigure`, `Statement`, `Chip`, `InlineBar`, `Sparkline`, `EmptyState`, `PanelToolbar`, `DataTable`, `DemoBadge`, `icon`; the pack registers only through `widgets/port/index.ts`; Inter/Inter Tight, 12px data, 20px rows, a single accent, no hex/rgb/hsl literals, no monospace, no DOM tables for data with more than 1,000 rows, no `fetch`/`WebSocket`/`localStorage` caches.

### 4.11 Catalog & SPEC-0017 Amendment A1

- **No new codes.** `PORT` (alias `PRTU`) stays in domain 7; sub-functions are **modifiers** parsed by the existing grammar (`PORT RISK`, `PORT ATTR`, `PORT DASH`, `PORT OPT`, `PORT SCEN`, `PORT HOLD`; Amendment A1 adds `INTRA`, `TREND`, `VAR`, `ESG`, `PERF` and `STAT`, X-24-01). Architect edit: add these modifiers to the `PORT` keywords/help text. `PORT` is reported for promotion to `Implemented`.
- **SPEC-0017 Amendment A1 (Architect, before Wave 6):** remove the `PORT`/`PRTU` desktop widget (§4.6 UI and the `registration.ts` entry) from SPEC-0017; keep `analytics.portfolio.*`, `analytics.port.snapshot`, `portfolio_store.rs` and all Python libraries. Two registrations for `PORT` would make `findWidget` order-dependent; a vitest in this Spec asserts exactly one discovered registration claims `PORT`.

### 4.12 Cross-Spec Contracts Required (pre-flight)

- **XS-1 — Arrow query kind for SQuant ops** (frozen-contract amendment, delivered in SPEC-0011 Amendment A2 together with the SPEC-0008/0021/0022 additions; the adapter mapping goes to the SPEC-0006 follow-up amendment in the `src/ipc` lineage):
  ```ts
  export interface SquantOpArrowQuery { readonly kind: 'squant_op'; readonly op: string; readonly payloadJson: string; }
  // consolidated union after SPEC-0011 A2 (one edit for every UI 2.0 pack):
  export type ArrowQueryRequest = OhlcvArrowQuery | MacroPitArrowQuery | DatasetArrowQuery | AnalyticsArrowQuery | SquantOpArrowQuery;
  ```
  `src/ipc` maps it to `invoke('squant_arrow', { op, payloadJson })` and returns the `ArrayBuffer` as received (zero copy); the mock hub returns an empty buffer.
- **XS-2 (SPEC-0006 follow-up amendment):** `squant_control` is listed in `CONTROL_COMMANDS` so widgets can reach SQuant ops through `ctx.dataHub.executeControlCommand`.
- **XS-3 (soft):** writers for `fundamentals_pit` (SEC CompanyFacts + CVM DFP/ITR with filing `known_at`) and `entity_map` (country, currency, SIC/`SETOR_ATIV`), plus `index_membership_pit`; until then the fundamental/hybrid model and membership benchmarks are `DATASET_UNAVAILABLE`.

### 4.13 Dependencies & License Audit

No new dependencies. Rust: existing `sentinel-squant` dependencies (`serde`, `serde_json`, `toml`, `sha2`, `hex`, `jiff`, `arrow-*`, `tokio`, `tracing`, `thiserror`). Python (SPEC-0015 §4.12 `analytics` layer, already audited): `numpy` (BSD-3-Clause), `scipy` (BSD-3-Clause), `scikit-learn` (BSD-3-Clause; Ledoit–Wolf), `cvxpy-base` (Apache-2.0), `clarabel` (Apache-2.0), `qdldl` (Apache-2.0), `pyarrow` (Apache-2.0). Explicitly not used: OSQP-only formulations without SOC, `riskfolio-lib`, `PyPortfolioOpt` with GPL solvers, `ecos` (GPL-3.0), any commercial solver. No model weights.

---

## 5. Performance & RAM Budget

Fixtures: deterministic synthetic market (seed `20261207`): 3,000 equities in 2 countries and 2 currencies, 11 sectors, 6 years of daily bars with 1,500 corporate actions, quarterly fundamentals with filing `known_at`; portfolio 200 holdings; benchmark 500 names. Warm worker, CI runner class.

| Path | Budget |
|---|---|
| `port.model.estimate`, hybrid, N = 3,000, 504 regressions + PCA + covariance + specific | **< 20 s**, worker peak RSS **< 768 MB** |
| Statistical-only estimate, N = 3,000 | **< 6 s** |
| Artifact cache hit (load) | **< 300 ms** |
| `port.risk.summary` + `factors` + `idio` (union 700 names, warm artifacts) | **< 400 ms** |
| `port.risk.securities` Arrow (3,000 rows) host→WebView | **< 50 ms** encode; Perspective first paint **< 100 ms** |
| Attribution, 1 year daily, 200 + 500 names, 11 buckets | **< 1.5 s** |
| Optimization, 1,000-name universe, 26 factors, TEV SOC + turnover + sector + factor bounds | **< 3 s**; round-and-repair **< 2 s** extra |
| Frontier, 21 points | **< 45 s** (job, progress reported) |
| Backtest, 36 monthly rebalances (artifacts cached) | **< 120 s** (job) |
| Scenarios, 17 windows × 700 names | **< 2 s** |
| CSV import preview, 10,000 rows | **< 1 s** |
| WebView: tab switch, scroll in 3,000-row grids, hover | p95 frame **< 16.67 ms**; pack mount on demo data **< 50 ms** |
| Desktop-process RAM added by the pack (excluding Perspective tables) | **< 40 MB** |

Anti-regression: no metric may regress by more than **+10%** against the first recorded baseline.

---

## 6. Deterministic Verification Commands

```bash
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p sentinel-squant --locked port_
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/port
uv run --project python/squant --frozen python -m pytest python/squant/tests/port -m perf -q   # budgets of §5, literal timings recorded
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/port').rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and '__tests__' not in p.parts and 'fixtures' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\bconsole\.(log|debug|info)\s*\(|\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest|localStorage|<table\b|createElement\(\s*[\'\"]table|\brgba?\(|\bhsla?\(|monospace|JetBrains|\bMono\b', p.read_text(encoding='utf-8'))]; assert not bad, f'PORT_UI_HYGIENE:{bad}'; print('PORT_UI_HYGIENE_OK')"
python3 -c "import pathlib,re; pat=re.compile(r'bloomberg|\bbbg\b|\bindu\b|msci|barra|axioma|refinitiv|factset|s&p 500|spx|tradingview|bquant', re.I); bad=[str(p) for root in ('apps/desktop/src/widgets/port','python/squant/src/squant/port','crates/sentinel-squant/src/analytics/port') for p in pathlib.Path(root).rglob('*') if p.is_file() and p.suffix in {'.ts','.py','.rs','.toml','.json','.css'} and pat.search(p.read_text(encoding='utf-8', errors='ignore'))]; assert not bad, f'BRAND:{bad}'; print('PORT_NO_BRANDS_OK')"
npm --prefix apps/desktop run dev   # background; http://localhost:1420 (SPEC-0020 demo workspace, mock DataHub, frozen instant 2026-12-07T15:45:01Z)
# Visual captures, 1920x1080, through the SPEC-0020 demo entry point ?demo=1&fn=<url-encoded command line> (the only capture entry point):
OUT="$PWD/docs/screenshots/ui-2.0/spec-0024"
shot() { npx --prefix apps/desktop playwright screenshot --channel msedge --viewport-size "1920,1080" --wait-for-timeout 2500 "$1" "$OUT/$2-1920x1080.png"; }
A="http://localhost:1420/?demo=1&fn="
shot "${A}PORT%20RISK" risk;   shot "${A}PORT%20ATTR" attribution;   shot "${A}PORT%20OPT" optimize
shot "${A}PORT%20SCEN" scenarios;   shot "${A}PORT%20DASH" dashboard;   shot "${A}PRTU" holdings
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
git diff --name-only origin/main...HEAD
```
Record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`).

### 6.1 Increments (each = commit + push to the draft PR; Amendment A1 item 10 maps them to milestones M1–M3)
1. Rust `port.` router, DTOs, validation, file store, job plumbing, contract fixtures. 2. Holdings import + benchmarks. 3. Risk model (returns, descriptors, regression, PCA, covariance, specific, artifacts). 4. Risk analytics. 5. Attribution views. 6. Optimizer (problem, solve, diagnosis, round-and-repair, frontier, backtest, trades). 7. Scenarios. 8. Widget pack + demo adapter + vitest. 9. Perf runs, captures, handoff.

---

## 7. Binary Acceptance Criteria

*Amendment A1 item 13 adds per-tab criteria. Each milestone checks the criteria for the tabs it ships, plus the architecture, hygiene and process items.*

**Architecture & hygiene**
- [ ] `python3 tools/check_deps.py` exits `0`; `cargo deny check` passes unchanged; `git diff origin/main...HEAD -- Cargo.lock python/squant/uv.lock apps/desktop/package-lock.json` is empty and no manifest dependency changed.
- [ ] The Rust `port.` handler is registered under its own prefix and SPEC-0017's `analytics.` handler is byte-identical; `analytics/mod.rs` differs by exactly the two authorized lines.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks across `.await` in `src/analytics/port/**`; zero `print(` in `python/squant/src/squant/port/**`; `PORT_UI_HYGIENE_OK` and `PORT_NO_BRANDS_OK` printed.

**Risk model (pytest, offline fixtures)**
- [ ] Returns: a 2:1 split, a 1:10 reverse split and a cash dividend inside the window give total returns equal to hand-computed values within `1e−12`; actions with `known_at > as_of` are ignored.
- [ ] PIT trap: changing a fundamental row whose `known_at` is after `t−1` leaves `X_{t−1}` byte-identical; moving it before `t−1` changes it.
- [ ] Standardization: cap-weighted mean 0 and equal-weighted std 1 (before clipping) within `1e−12`; clip and imputation flags correct on a fixture with missing values.
- [ ] Regression: noise-free returns generated from known `X`, `f` are recovered within `1e−10`; the sector and country cap-weighted constraints hold within `1e−12`; an empty sector is dropped without error.
- [ ] PCA: a planted 5-factor structure is recovered (largest principal angle < `1e−8`); the sign rule makes repeated runs bit-identical; statistical-only uses `K = 10`.
- [ ] Covariance: EWMA, Newey–West and the `0.5σ²` floor match closed-form fixtures within `1e−12`; `δ` equals `sklearn.covariance.ledoit_wolf_shrinkage` on the same `Y` within `1e−12`; `Σ_F` is symmetric PSD.
- [ ] Specific risk: Bayesian shrinkage matches a hand-computed fixture within `1e−12`; `< 63` observations → decile mean with `fallback`.
- [ ] Non-equity exposures: an ETF built as a planted factor mix gets those exposures within `1e−6`; `< 126` observations → `insufficient_history` exception with its weight reported.
- [ ] Without `fundamentals_pit`/`entity_map`, `fundamental`/`hybrid` return `DATASET_UNAVAILABLE` and `statistical` succeeds.
- [ ] Determinism: two estimations on the same inputs produce identical SHA-256 over all artifact Parquet bytes.

**Analytics**
- [ ] Risk: `Σ_k CTEV_k + idio = σ_A = Σ_i CTEV_i` within `1e−10`; group and classification sums match; factor-space products equal dense `N × N` computations (N = 200) within `1e−10`; ex-ante beta matches the dense formula.
- [ ] Attribution: per period `Σ_g (A_g + S_g + I_g + C_g) = R^{P,base} − R^{B,base}` within `1e−12`; Σ of security selection over a bucket equals `S_g + I_g` within `1e−12`; Carino-linked effects sum to the geometric active return within `1e−10`; the holdings-based residual is reported separately for a ledger fixture with intraday trades.
- [ ] Optimization: (a) minimize active risk with budget only → `w = b` within `1e−6`; (b) mean-variance with budget only matches the analytic solution within `1e−6`; (c) each constraint type (bounds absolute/relative, hold-only, trade size, turnover, group, factor, TEV SOC cap) is satisfied with violation ≤ `1e−7` on its fixture; (d) an infeasible task returns `OptimizationInfeasible` naming the offending groups; (e) a soft constraint trades off against its penalty as specified; (f) round-and-repair respects lots, MinHld, MinTrd, MaxTrd and `max_names`, sets `heuristic = true` and reports slacks; (g) three runs give identical result bytes.
- [ ] Frontier: `σ_A` is non-increasing in `λ` within `1e−7`; the 21 `λ` values match §4.7.5.
- [ ] Backtest: a 12-rebalance fixture runs through `squant.backtest.run`, never uses data after each rebalance date (look-ahead trap), and reports infeasible dates without stopping.
- [ ] Scenarios: replay equals the hand-computed cumulative return including a split and a dividend in-window; proxy cells are labelled; unavailable weight is never zero-filled; the shipped `scenarios.toml` parses and every window's `start < end`.
- [ ] Import & benchmarks: ISIN/ticker+MIC rows resolve only through verified `entity_map` rows; unresolved rows are exceptions; weights not summing to 1 are rejected unless `normalize` is chosen; preview writes nothing; commit is atomic, canonical and idempotent; `membership_proxy` weights equal PIT cap weights and every surface shows the proxy label; `b3_official` returns `DATASET_UNAVAILABLE`.
- [ ] Ops: every op rejects a missing or malformed `asOf`; JSON responses never exceed 1,000 rows; Arrow responses match the frozen schemas (golden test); contract JSON fixtures in `tests/fixtures/port/contract/` are produced by Rust tests and consumed unchanged by vitest.

**Widgets (vitest + mock DataHub + demo fixtures)**
- [ ] `index.ts` exports `WIDGET_REGISTRATIONS` claiming `PORT` and `PRTU`; exactly one discovered registration claims `PORT`; `PRTU` opens the Holdings manager and each modifier opens its tab.
- [ ] **Grid engine unavailable (A2):** with `acquirePerspective()` stubbed to reject, `PORT` Holdings:
  - mounts and shows exactly the §4.10 statement;
  - subscribes no `market:quote:*` topic for that grid and creates no `<table>`;
  - logs one warning without the error text and raises no unhandled rejection;
  - unmounts cleanly.
- [ ] JSON goes through `executeControlCommand('squant_control', …)` and tables > 1,000 rows through `queryArrowBatch({ kind: 'squant_op', … })` into Perspective (no DOM table for them); no other data path exists (source scan).
- [ ] Demo mode activates only on the mock hub, every PORT surface shows "Demo data", and a real `SolverFailed`/`DatasetUnavailable` shows an `EmptyState` with the reason.
- [ ] Freshness: `*` for EOD results; `S` with **Re-estimate** when artifacts are stale; polling stops on `setVisible(false)` and `unmount()`.

**Visual acceptance (reviewer must open every pair)**
- [ ] `docs/screenshots/ui-2.0/spec-0024/risk-1920x1080.png` vs `docs/design/ui-2.0/screens/18-port-risk.html`: hero TEV, factor/idio split, beta, three top-5 cards with inline bars, exceptions line, sub-tabs, factor and idiosyncratic tables. Verdict PASS recorded with both paths.
- [ ] `ui-2.0/spec-0024/attribution-1920x1080.png` vs `screens/19-port-attribution.html`: outperformance hero, Port/Bmrk bars, effects with bars, top buckets, top/bottom contributors. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0024/optimize-1920x1080.png` vs `screens/20-port-optimize.html`: toolbar, header, Setup/Frontier/Backtest/Trades tabs, the four Setup sections with their columns. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0024/scenarios-1920x1080.png` vs `screens/21-port-scenarios.html`: navigator, column set, grouped Port/Bmrk/Diff table with two-line scenario headers. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0024/dashboard-1920x1080.png` vs `screens/22-port-dashboard.html`: KPI strip, parameter rail, return-distribution table, sector ring, effect bars, top/bottom 5 tables. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0024/holdings-1920x1080.png` (`PRTU`) vs `screens/26-port-holdings.html`: portfolio header row, Holdings tab active, Perspective holdings grid with intraday P&L, Import CSV action and the column-mapping preview. Verdict PASS recorded.
- [ ] Every capture also passes `DESIGN.md` §1 (tokens only, Inter/Inter Tight, 12px data, 20px rows, 2px radii, no shadows/gradients, a single accent, "Demo data" badge visible).
- [ ] A DOM test asserts that every label listed for each screen above is present in the rendered demo panel.

**Process**
- [ ] §5 budgets met; literal pytest perf output and vitest timings pasted.
- [ ] All commands in §6 exit `0`; literal outputs in `.sentinel/handoff.json`; `PORT` promotion reported for the Architect.
- [ ] Draft PR from the start, pushes per §6.1 increment, green CI, review on the PR diff.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside §2; zero unrelated formatter churn.

---

## Open Questions for the Human Owner (defaults applied until answered)

- **Q1 — Numerical engine.** *Recommendation:* Python in the SQuant worker pool (reuses SPEC-0017's audited stack and tests; Clarabel via cvxpy), not a new Rust linear-algebra/solver stack in the desktop.
- **Q2 — SPEC-0017 Amendment A1.** *Recommendation:* approve now, before Wave 6 starts, so SPEC-0017 never builds a throw-away `PORT` UI. *Resolved (Architect, 2026-12-08):* SPEC-0017 Amendment A1 is written and approved; the `PORT`/`PRTU` widget belongs to this Spec.
- **Q3 — Benchmarks.** *Recommendation:* v1 = user CSV constituents, single-security (e.g. an index ETF) and a clearly labelled membership proxy; add a small provider Spec for B3's free official index theoretical portfolios; never present licensed index weights we do not have.
- **Q4 — Default model.** *Recommendation:* `hybrid` when fundamentals exist, automatic fall-back to `statistical` with a visible notice.
- **Q5 — Integer constraints.** *Recommendation:* ship the flagged round-and-repair heuristic in v1; evaluate SCIP (Apache-2.0, via PySCIPOpt, MIT) for exact MIQP later, after a license and packaging review.
- **Q6 — Fundamentals and reference writers (XS-3).** The fundamental/hybrid model, sectors and membership benchmarks need `fundamentals_pit`, `entity_map` and `index_membership_pit` writers that no Spec owns yet. *Recommendation:* commission one "Reference & fundamentals PIT datasets" Spec (SEC CompanyFacts + CVM DFP/ITR + SIC/`SETOR_ATIV` + B3 index portfolios) in Wave 6.
- **Q7 — Wave.** *Recommendation:* Wave 7, parallel with SPEC-0023, after SPEC-0017 merges.
- **Q8 — Sector taxonomy.** *Recommendation:* Sentinel's own 11-sector `ssc.v1` mapped from free official SIC and CVM codes, rather than a licensed taxonomy.
- **Q9 — Currency attribution.** *Recommendation:* the exact local/base split of §4.6 in v1; a Karnosky–Singer variant with forward premia later if hedged portfolios matter.
