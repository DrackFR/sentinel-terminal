# SPEC-0021: Market Monitors Pack (UI 2.0) — WEI/WEIF, CRYP, GLCO, MOST/MOV, GRID, TOP/N, BAS, CENB & IMAP/HMAP

- **Spec ID:** `SPEC-0021`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — SPEC-0008 ∥ SPEC-0009 ∥ SPEC-0010 ∥ SPEC-0021, disjoint paths)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high) or Gemini 4 Neon`
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high), independent clean context` *(never the implementing session)*
- **Depends On:** `SPEC-0005` *(A2 frozen contracts)*, `SPEC-0006` *(DataHub client, binary endpoints)*, `SPEC-0011` *(A1: pack discovery glob `../widgets/*/index.ts`; **A2 (Wave 4 pre-flight, Architect-routed; SPEC-0011 §4.8)**: contract items C1–C5 (unit A2-a, hard: merged before this branch is cut), the dataset-id registry and the consolidated catalog expansion of §4.0.3 (unit A2-b); C6 is owned by SPEC-0032, A1.3)*, `SPEC-0020` *(M1: C7 `paintSparkline`, UI 2.0 tokens, fonts, ui kit `apps/desktop/src/ui/**` incl. `Radio`, `Slider`, `TreeNav`, Panel Host API, keyboard routing §4.8, demo workspace and Playwright; **M2 (hard: merged before this branch is cut, A1.2)**: shared Perspective engine)*; npm dependencies via the pre-Wave-4 chore (Q8); **Architect precondition P2** *(prototypes `06-monitors-grid.html`, `07-heatmap.html`, `08-central-bank.html` and their PNGs committed on `main` before the branch is cut; none exists at critic time)*
- **Soft data dependencies (served by the DEMO adapter until they land):** `SPEC-0004` (BCB SGS/Focus, FRED/ALFRED, B3 COTAHIST, Brapi), `SPEC-0007` (Binance/Hyperliquid perps, Kalshi, Finnhub WS), `SPEC-0010` (EODHD, SEC EDGAR, CVM), the reference-dataset endpoint `fetch_dataset_arrow` (SPEC-0006 follow-up), gap G1 (out-of-process provider host), and the unspecced providers named in §4.2
- **Target Subsystem(s):** `apps/desktop/src/widgets/monitors`
- **Branch / Worktree Convention:** `feat/spec-0021-market-monitors-pack`, worktree `../sentinel-spec-0021`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `apps/desktop/AGENTS.md`
- **Design References (binding):** `docs/design/ui-2.0/DESIGN.md`, `docs/design/ui-2.0/tokens.css`, prototypes `docs/design/ui-2.0/screens/01-launchpad.html` (the `WEI`, `CRYP`, `GLCO`, `BAS` and `N` panels; their column sets and toolbars are binding), `06-monitors-grid.html` (GRID, MOST, TOP with the intelligence filters), `07-heatmap.html` (IMAP/HMAP), `08-central-bank.html` (CENB). Where a prototype and this text disagree on layout, the prototype wins and the PR notes it; data-honesty statements in this Spec always win. The owner's private reference screenshots #03, #08, #10 and #14 define layout and density; they never enter git.

> **Amendment A1 (2026-12-09, Architect — Wave 4 screens unblock; audited against `main` @ `441e81f`):** the body is corrected in place. This block lists every change and why.
> - **A1.1 — Erratum: Perspective package names (§4.0.1, Q8).**
>   - *Names.* Upstream deprecated `@finos/perspective`, `@finos/perspective-viewer` and `@finos/perspective-viewer-datagrid`. Their successors are `@perspective-dev/client`, `@perspective-dev/viewer` and `@perspective-dev/viewer-datagrid`, version 5.x (5.12.0 on 2026-12-09). §4.0.1 and Q8 now name them.
>   - *API.* The 5.x API notes live in SPEC-0020 §4.15 (its Amendment A3.1). Packs never register WebAssembly binaries or start workers. They create a `<perspective-viewer>` only after `acquirePerspective()` resolves. `table.update(arrowBuffer)` and `table.view({ group_by, sort, expressions })` keep their meaning.
>   - *No embedded agent.* No widget calls the viewer's embedded LLM agent (`agentConfig`, `agentPrompt`).
>   - *License gate.* The license gate of SPEC-0020 A3.1 is decided: the two MPL-2.0 packages pulled by the viewer are accepted per package, and PR #57 pins the 5.12.0 set.
> - **A1.2 — M2 merges first, and every grid uses the shared engine (header, §2, §3, §4.0.1, §4.1; Tech Lead routing decision, 2026-12-09).**
>   - *Why.* This is the same correction as SPEC-0008 A3.2. The old pack-local fallback (`engines/**`) contradicted SPEC-0020 §2 and §4.15.
>   - *Prerequisite.* SPEC-0020 M2 is a hard prerequisite. If `src/ui/engines/perspective.ts` is absent at branch time, the implementer stops with `BLOCKED: pre-flight SPEC-0020 M2`.
>   - *Boundary.* The `engines/**` path is removed from §2, and a pack-local engine or worker is out of scope (§3).
>   - *Data path.* Grids receive Arrow buffers through `table.update` on the leased client, so they are no longer "transferable" buffers posted by the pack.
>   - *Owner question.* This follows the recommendation of SPEC-0020 Q8, which stays open for the owner.
> - **A1.3 — SPEC-0011 A2 now exists (header, §2, §4.0.2, §4.2).**
>   - *SPEC-0011 A2.* SPEC-0011 A2 (§4.8 there) freezes C1–C5 in unit **A2-a**, which must be on `main` before this branch is cut. Its dataset-id registry (§4.8.4 there) freezes the §4.2 schemas by reference and appends the nullable `close_5d` and `close_1m` to `mkt.session_ref` for SPEC-0008; this pack may ignore them.
>   - *Catalog.* The four new codes arrive with the catalog unit A2-b. Until then the harness rule of §4.0.3 applies.
>   - *C6 owner.* C6 moves from "SPEC-0011 A2" to SPEC-0032 §4.3. That schema equals this Spec's §4.8 C6 column for column in its first 15 columns and appends five columns this pack may ignore (SPEC-0032 PF-1/X-21, resolved in SPEC-0011 §4.8.8). The other X-21 requests (text-only rendering, attribution, export exclusions) need a separate SPEC-0021 amendment and are not made here.
> - **A1.4 — Grid engine unavailable and the shared-engine criterion (§4.1, §7; Tech Lead fix round, 2026-12-09).**
>   - *Unavailable state.* This is the same defence in depth as SPEC-0008 A3.4: a deterministic statement when `acquirePerspective()` rejects. It backs the SPEC-0020 A3.4 merge gate.
>   - *Binary §7 criteria.* §7 gains two of them: one for the shared-engine rule of A1.2, one for this state.
> - **A1.5 — C2 interval rejection (§4.2; round 2).**
>   - *The SPEC-0008 exception.* SPEC-0008 A3.5 makes its DEMO adapter re-throw the SPEC-0011 A2-a interval rejection (`not_ready`, `component: 'fetch_ohlcv_arrow.interval'`) so that `G` can fall back to `D`/`W`/`M`.
>   - *Not here.* That exception is for SPEC-0008's charts only. This pack's 15 m sparkline queries (`GRID`, `WEI`, `GLCO`, `CRYP` until `mkt.bars_sparse` exists) have no daily-only fallback, so rule (b) keeps serving their demo closes, badged "Demo data", until C2 is served.
>
> **Amendment A2 (2026-12-09, slice 4 — WEI with real data; branch `feat/monitors-wei`, based on `main` @ `70f8a58`):** WEI/WEIF ship first and alone, with index levels served by the Rust host. This block lists every deviation from the body and why; the body is not edited.
> - **A2.1 — Boundary (§2).** Rust owns the data (S4), so this slice also touches files outside the pack's closed list, all additively:
>   - `crates/sentinel-core/src/shp1.rs` (control op `market.index_snapshot` and its DTOs), `crates/sentinel-providers/src/global/yahoo/**` (batch quote and daily-chart fetches), `crates/sentinel-host/src/market/**` with its runtime and dispatch wiring, and the integration test `crates/sentinel-host/tests/market_wei.rs`;
>   - `apps/desktop/src-tauri/src/commands/{market,storage,mod}.rs` (routing the two datasets to the host) and `apps/desktop/src/ipc/arrow_client.ts` (the two ids join `SERVED_DATASETS`);
>   - the promotion of `WEI` to Implemented (`registry.rs`, `command_status.rs`, the `PROMOTIONS` length assert in `sentinel-core/src/lib.rs`), `docs/run-v01.md` (step 16) and screenshots in `docs/screenshots/v03/` (the run-guide precedent) instead of `docs/screenshots/ui-2.0/spec-0021/`.
> - **A2.2 — Key scheme and universe (§4.2, §4.3).** Indices have no FIGI. A row's `instrument` is `idx:<CODE>` (for example `idx:SPX`, `idx:DAX`, `idx:N225`), stable across sources; the universe id stays `WEI.CASH` (22 indices in the §4.3 DEMO order). The curated manifest lives in the host (`market/catalog.rs`, with each source's own symbol) and mirrors `data/universes/wei.ts`; `universe.members` is not served in this slice.
> - **A2.3 — One snapshot dataset instead of quotes + `mkt.session_ref` + `mkt.realized_vol` (§4.2, §4.3 Inputs).** Index levels do not stream on the DataHub (`market:quote:<FIGI>` needs a FIGI), so the host serves one batched dataset, **`mkt.index_snapshot`** (key `WEI.CASH`, D3 `asOfUtc` cutoff on `known_at`), registered in SPEC-0011 §4.8.4 by its Amendment A3. `mkt.bars_sparse` is served with exactly its §4.2 columns (`instrument`, `ts_ns i64`, `close f64`). `Vol 30D` comes from the snapshot's `vol_30d` (annualised √252 sample deviation of the last 30 daily log returns); `mkt.realized_vol` is not served separately.
> - **A2.4 — Sources (§4.3 Inputs).** EODHD and Brapi index levels are not built in this slice. With the owner's personal-use setting on (`personal_use_sources_enabled`, P-65), the unofficial personal-use source serves 21 of the 22 indices (batch quote every 60 s, 15 m intraday every 5 min, two years of daily closes every 6 h), labelled **Personal use** with `*`. It does not carry TOPIX (no symbol resolves; checked live on 2026-12-09), so that row is `NO_SOURCE` and the statement names it. It has no daily history for the CSI 300, so that row shows its level and change but no YTD, period or volatility bases. With it off, FRED (BYOK key) serves the end-of-day closes of the S&P 500, the Dow and the **Nasdaq-100** (`NASDAQ100`, not `NASDAQCOM`: the universe row is the Nasdaq-100); every other row states why it has no level (`NO_SOURCE`, `MISSING_CREDENTIAL`, `VAULT_LOCKED`, `UPSTREAM`, `RATE_LIMITED`, `NOT_KNOWN_AS_OF`). The host refreshes in the background, one refresh at a time; the UI is never blocked and shows one statement, never a toast per row.
> - **A2.5 — Columns without data (§4.3).** `Δ AVAT` (index volume) and `Adv/Dec` (breadth) need constituent data: on a live row they show `—`, never a fixture. Signed numeric columns are blank when their base is missing; text columns (`Value`, `Time`, `High`, `Low`, `Vol 30D`) show `—`. The `Δ AVAT` window `Select` is kept but has nothing to recompute yet.
> - **A2.6 — Futures (§4.3 Futures mode, DEMO fixture).** No futures source exists and no futures DEMO fixture ships: Futures mode (and `WEIF`) always shows "**Index futures need a licensed feed.** Add a BYOK futures provider in KEYS."
> - **A2.7 — Keyboard (§4.3).** `Enter` (and `Space`) on an index row shows that row's detail line in the footer instead of `onNavigateSymbol`, and `Shift+Enter` does nothing: an index has no FIGI to link or chart. On a group row both collapse or expand the region.
> - **A2.8 — Freshness mode.** WEI registers `freshnessMode: "eod"` and reports `*` for every source (personal use is delayed, FRED is end of day, DEMO is a fixture), so the shell never shows a pending STALE badge for it.
> - **A2.9 — DEMO.** The pack's `withDemoFallback` serves fixtures only for the mock hub (a zero-length result) or a `not_ready`/`invalid_topic` rejection; a host error is a statement ("**Index levels are unavailable.**"), never fixture numbers.
>
> **Amendment A3 (2026-12-09, batch A — GLCO, MOST, IMAP, GRID with real data; branch `feat/monitors-batch-a`, on top of A2):** the four monitors ship on host-served data. This block lists every deviation from the body; the body is not edited.
> - **A3.1 — Boundary (§2).** As in A2.1, Rust owns the data, so this batch also touches, additively: `crates/sentinel-providers/src/personal/tradingview/**` (new personal-use provider), `personal/yahoo` (chart spans), `policy/providers.toml`, `crates/sentinel-core` (`shp1.rs` ops and DTOs, the `GRID` catalog entry), `crates/sentinel-host/src/market/**` (`screener.rs`, `bars.rs`, the GLCO and GRID catalogs), `apps/desktop/src-tauri/src/commands/market.rs`, `apps/desktop/src/ipc/arrow_client.ts` (served dataset list) and the TS catalog.
> - **A3.2 — New C1 datasets.** `mkt.movers` (key `MOST.<universe>`; params `market` ∈ US/BR/EU/ASIA/GLOBAL, `window` ∈ 1D/5D/1M/YTD, `n` ≤ 50), `mkt.heatmap` (key `IDX.SP500` | `IDX.NDX` | `IDX.DJI` | `IDX.IBOV`) and `mkt.grid_bars` (key `GRID.<universe>`; params `ids` ≤ 40, `range` ∈ 1D/5D/1M/3M/6M/YTD/1Y/5Y). GRID uses `mkt.grid_bars`, not C2 OHLCV: indices and futures have no FIGI. Per-answer state (`state`, `reason`, `source`, `personal_use`, `known_at`, plus per-class or per-series entries) rides the Arrow schema metadata key **`sentinel.status`** (JSON); rows carry values only. `mkt.index_snapshot` also serves key `GLCO.DEFAULT` and gains nullable `ma_50`/`ma_200`.
> - **A3.3 — Sources.** Equity movers and the heatmap come from the TradingView scanner (personal use, about 15 min delayed, one POST per refresh, 1 req/s). GLCO front months and GRID bars come from the personal-use Yahoo connector that WEI uses (one shared limiter). With personal use off, GLCO falls back to FRED spot (BYOK) for WTI, Brent and Henry Hub. Every other row, class or series states why it is empty (`NO_SOURCE` maps to "needs personal-use sources").
> - **A3.4 — GLCO (§4.5).** 26 contracts (`cmd:<ROOT>`) in a plain table grouped Energy, Metals, Agriculture and Livestock, with modes Performance, Averages (50/200-session) and Spreads. Spreads need the futures curve (licensed, BYOK): its columns show `—` under the statement "Spreads need the futures curve."
> - **A3.5 — MOST (§4.6).** Adds an **Active** direction (by US$ traded value) next to Gainers/Losers/Both. Classes are Equities (scanner) and Commodities (ranked in the host from GLCO; no Active list). FX, Bonds and Crypto have no source and say so. B3 ranks ordinary stocks and units only (BDRs excluded). Sectors are TradingView's own classification.
> - **A3.6 — IMAP (§4.11, Q4).** A Canvas 2D squarified treemap (`heatmap/layout.ts`, pure). Tiles are sized by market cap (float × last when known, else the scanner's cap) and colored on the 7-step heat ramp by Day %, vs Index or YTD %. TradingView sectors are mapped to 11 Sentinel sectors, so Alphabet and Meta land in Technology, not Communication Services.
> - **A3.7 — GRID (§4.7).** One canvas of mini charts per universe (World indices, Commodities, US mega caps, Ibovespa top 20; host catalog ids `idx:`, `cmd:`, `us:`, `br:`). Each cell's change is against the previous close (1D) or the first bar's open. Unknown ids are never fetched (`UNKNOWN_INSTRUMENT`).
> - **A3.8 — As-of on a cold start.** A capture finished after the request's `asOfUtc` is withheld (`NOT_KNOWN_AS_OF`, Rule D3). The widgets show it as loading and re-ask at the refresh cadence with a fresh cutoff. A failed poll retries after 5 s.
> - **A3.9 — Layout and DEMO.** These four use plain DOM tables (`ui/DataTable`) and canvases, not the Perspective engine. DEMO fixtures exist for all four datasets, served under the same A2.9 rule and badged "Demo data".
>
> **Amendment A4 (2026-12-09, monitors batch B — CRYP, TOP/N, CENB with real data; branch `feat/monitors-batch-b`):** deviations from the body, which is not edited.
> - **A4.1 — Boundary.** Same additive pattern as A2.1: SHP1 ops `market.crypto_snapshot`, `news.backlog`, `cb.snapshot` (`sentinel-core/src/shp1.rs`); `sentinel-host/src/market/{crypto,news,cb,cb_calendar}.rs` with runtime/dispatch wiring and tests `market_cryp.rs`, `news_top.rs`, `cb_cenb.rs`; `sentinel-providers` `stream/perps/rest.rs` (Binance USD-M / Hyperliquid REST) and `news/personal.rs`; `src-tauri/src/commands/monitors.rs`; the catalog gains `CRYP` and `CENB` (85 commands with batch A's `GRID`) and `CRYP`, `TOP`, `CENB` are promoted. `N` stays Planned: no ticker-resolved news source exists yet (its widget is TOP filtered by FIGI).
> - **A4.2 — Polling, not topics.** The DataHub carries no `perp:stats`, `news:stream` or `macro:pit` topics, so each widget polls host snapshots via `fetch_dataset_arrow` (CRYP 15 s, TOP 30 s, CENB 5 min; 2–3 s while the host reports `refreshing`). Appended dataset ids (SPEC-0011 A5): `crypto.snapshot`, `news.sources`, `cb.metrics`, `cb.forecasts`. `crypto.bars`, `crypto.session_ref`, `news.backlog`, `cb.decisions`, `cb.calendar` keep their §4.2 columns.
> - **A4.3 — DOM tables.** CRYP (21 rows) and TOP (≤ 500 rows) use the ui-kit `DataTable` instead of Perspective. No pager, saved feeds/searches, `Sources/Dates/Languages` menus or `Options` sort in v1; severity 3 is a headline fill, not a row fill.
> - **A4.4 — CRYP.** Universe: 15 coins (Binance USD-M spot index as `Last`, tooltip says so) and 6 perpetuals (Binance BTC/ETH/SOL USDT, Hyperliquid BTC/ETH/SOL; mark price). `Quote` is USD only. **Sentinel Crypto 10** = BTC, ETH, XRP, BNB, SOL, DOGE, TRX, ADA, LINK, AVAX; level 1000 at 2026-01-01 00:00 UTC, chained daily equal-weight close-to-close returns, today versus the UTC-day open; any missing member input → `—` (never dropped). `Enter` does not call `onNavigateSymbol` (no FIGI, as A2.7). Binance and Hyperliquid are `export_class = personal_use` in the policy and labelled "Personal use", but are not gated behind `personal_use_sources_enabled` (public keyless market data).
> - **A4.5 — TOP/N.** Sources are the SPEC-0032 official feeds the host runs (Fed press always; ECB, BCB and IBGE press only with the personal-use setting, labelled). Brapi news is not used: its links point to many third-party outlets, which SPEC-0032's fixed `link_hosts` allow-list cannot express (the PF-7 aggregator problem, as EODHD), its payload was not verified against a sample, and raw B3 tickers cannot be emitted without a synchronous FIGI resolver. SEC press is not run (it needs a declared User-Agent). No AI rows. Severity per §4.8 in `news/severity.ts`; the source's `severity_hint` is a floor.
> - **A4.6 — CENB.** BCB: SGS (Selic target/effective, IPCA 12m, PTAX, reserves) and Focus medians; Fed: FRED (BYOK key; `—` with "Requires a FRED key" without it); ECB: DBnomics mirror of ECB SDW (no key). `cb.decisions` is derived from the policy-rate series, so it lists rate changes only (holds are not derivable; vote is null) and Overview titles that block "Last rate change". A value older than 90 days shows its period next to it (DBnomics' Eurostat and ECB ICP HICP mirrors stop at 2025-12). `cb.calendar` is a curated host file from the official schedules (federalreserve.gov FOMC calendar, BCB Copom 2026–27 schedule, ecb.europa.eu meeting calendar). Kalshi (market-implied path), Members, Speeches, Research and Publications show "Not in v1". ECB forecasts are empty (no staff-projection source). `known_at` = capture time (BCB, DBnomics) or ALFRED realtime start (FRED); `asOfUtc` cutoffs apply.
>
> **Amendment A5 (2026-12-09, batch E — derivatives and FX: OMON, OVD, OVME, FX, HYPE, DOM, TAS, ALLQ; branch `feat/derivs-fx-batch-e`):** a new pack `apps/desktop/src/widgets/derivs/` on host-served data. Deviations from the body, which is not edited.
> - **A5.1 — Boundary.** Same additive pattern as A2.1/A4.1: SHP1 ops `market.option_chain`, `market.fx_snapshot`, `market.perp_detail`, `market.all_quotes` with DTOs in `sentinel-core/src/derivs_wire.rs` (Desktop-only); `sentinel-host/src/market/{options,fx,perp,allq}.rs` with runtime/dispatch wiring and test `tests/market_derivs.rs` (`cmd_omon_*`, `cmd_ovme_*`, `cmd_ovd_*`, `cmd_fx_*`, `cmd_hype_*`, `cmd_dom_*`, `cmd_tas_*`, `cmd_allq_*`); `sentinel-providers` Yahoo options parser (`personal/yahoo/options.rs`), 52-week range and currency on batch quotes, Hyperliquid `l2Book` / `fundingHistory` / `recentTrades`; `src-tauri/src/commands/derivs.rs`. No catalog entries are added; the eight codes are promoted to Implemented. `FG` stays Planned (no source chosen).
> - **A5.2 — Datasets (SPEC-0011 A5 list, appended).** `opt.chain` (key underlying, param `expiry` unix s), `opt.overview`, `fx.snapshot` (key `FX.DEFAULT`), `perp.book` / `perp.trades` / `perp.funding` / `perp.context` (key coin, param `venue=hyperliquid`), `allq.quotes` (key symbol, param `class=crypto|equity`). Instants are Float64 `*_ms` columns; the response status rides in the `sentinel.status` schema metadata. D3: values captured after `asOfUtc` are withheld with `NOT_KNOWN_AS_OF`; widgets ask at "now" and re-ask while the host reports `refreshing`.
> - **A5.3 — Options (OMON/VOMON, OVD).** Yahoo `v7/finance/options` (personal use, delayed, off by default → "No source" statement). Chains are cached 60 s, the overview 5 min (nearest expiry plus the expiries nearest 7/14/30/60/90/180/365 days, at most 8); a chain is trimmed to the 1000 contracts nearest spot. OVD's smile keeps strikes within ±30 % of spot; ATM IV is the mean of call and put IV at the strike nearest spot; an IV below 0.1 % (Yahoo's `1e-5` placeholder) is missing, not zero. **B3 options are not covered:** PersonalBB's only B3 options source is the keyed brapi Pro plan, so `.SA` underlyings answer `NOT_COVERED` and the panel says so; no values are shown.
> - **A5.4 — OVME.** Local Black-Scholes-Merton with continuous dividend yield (`widgets/derivs/data/bsm.ts`, unit-tested against Hull's examples): price, delta, gamma, vega per vol point, theta per day, rho per 1 %, and a Newton/bisection IV solver inside the no-arbitrage bounds. Spot, strike, days (ACT/365, to the 16:00 New York close of the expiry date; Yahoo stamps expiries at 00:00 UTC), vendor IV and the market mid are prefilled from `opt.chain` (OMON passes `C<strike>@<expiry>` as the modifier); rate (4 %) and dividend yield (0 %) are editable assumptions, labelled so. No rate curve is fetched.
> - **A5.5 — FX / FXIP / FXG.** 17 pairs: majors, USD/CNY, USD/MXN, USD/INR and BRL crosses (USD, EUR, GBP, CHF, JPY, CNY, ARS) from Yahoo (personal use, delayed, 60 s). Keyless fallback: BCB PTAX (SGS 1 = USD/BRL sell, 21619 = EUR/BRL sell, EUR/USD crossed on the same date), shown as end-of-day with its reference date; a fixing captured after `asOfUtc` is withheld as `NOT_KNOWN_AS_OF`. The cross matrix (FXG opens on it) is derived through the USD legs; a currency without one shows `—`.
> - **A5.6 — HYPE/PERP, DOM, TAS.** Hyperliquid public REST through the host's weight limiter: book 3 s (20 levels per side), trades 5 s, context 15 s, funding history 10 min (7 days). Funding is hourly on Hyperliquid: 8 h = 8 × hourly, APR = 24 × 365 × hourly. TAS shows the venue's last trades with the aggressor side only (no counterparties). DOM and TAS are perp-only in v1 (Hyperliquid); equities have no free depth or tape source. As CRYP (A4.4), venue values are tagged "Personal use · venue public data" without the setting gate, and their freshness badge is classified by age (A/L/S), not `*`.
> - **A5.7 — ALLQ.** Crypto: Binance spot index and USDⓈ-M perp, Hyperliquid perp (`NOT_LISTED` when a venue lacks the coin). Equities: the primary listing and a curated cross-listing table (B3 ↔ NYSE ADRs with their share ratios; US ↔ B3 BDRs with unknown ratio → parity `—`), Yahoo personal use, with USD/BRL from the same batch for the parity per primary share.
> - **A5.8 — UI.** DOM tables in the monitors' shared frame (`createMonitorFrame`, `createPoller`); no Perspective, no DEMO adapter (every value is host data or `—` with a statement). Verified in the built app on a Dev profile through the WebView debugging port; screenshots in `docs/screenshots/v03/`.
>
> **Amendment A6 (2026-12-09, markets batch D — QM, GIP, HP, BETA, GC, WIRP, FOCUS; branch `feat/markets-batch-d`):** deviations from the body, which is not edited.
> - **A6.1 — Boundary.** Additive SHP1 ops `market.intraday` and `market.rates` (`sentinel-core/src/shp1.rs`, Desktop role only); `sentinel-host/src/market/{intraday,rates}.rs`; `src-tauri/src/commands/rates.rs`; widgets in a new pack `widgets/markets/` (HP, BETA, GC, WIRP), GIP in the core chart, FOCUS in the macro pack. Tests: `sentinel-host/tests/markets_batch_d.rs` (`cmd_qm_*`, `cmd_hp_*`, `cmd_beta_*`, `cmd_gip_*`, `cmd_gc_*`, `cmd_wirp_*`) and `macro_sync.rs` (`cmd_focus_*`). The catalog is unchanged; these seven codes are promoted. `WL` stays Planned (QM's lists live in C4/localStorage; no host watchlist path).
> - **A6.2 — `rates.curves`** (key `GC.US`|`GC.BR`|`WIRP.US`|`WIRP.BR`, no params): rows `curve_id`, `label`, `years`, `value?`, `date?`, `change_bp?`; per-curve state, source, `personal_use`, `known_at` and the policy rate ride `sentinel.status`. GC.US = FRED DGS1MO…DGS30 (BYOK key; latest, 1W, 1M, 1Y compares from the stored observations), falling back to personal-use TradingView `TVC:USxxY` yields only when FRED fails. GC.BR = DI1 futures from the personal-use TradingView futures scanner (compares from its `Perf.W/1M/Y` columns). ANBIMA/Tesouro are not used (no keyless verified source).
> - **A6.3 — WIRP is market-implied and labelled so.** BR: Copom meeting rates from DI1 forward rates (CDI ≈ Selic − 0.10) plus the BCB Focus Selic median per meeting (`ExpectativasMercadoSelic`), vs the SGS 432 target. US: FOMC meeting rates from CBOT ZQ fed funds futures (FedWatch-style month chaining), vs the FRED target range. Kalshi is not used (no provider). Probabilities are not shown, only implied levels and bp moves.
> - **A6.4 — HP / BETA** read stored raw daily bars (`fetch_ohlcv_arrow`, D3) and ask the host to sync an empty listing once. BETA = OLS of simple daily returns on common sessions over 6M/1Y/2Y/5Y, benchmark BOVA11 B3 (B3 listings) or SPY US, resolved through C5; fewer than 20 observations → no regression. Both use DOM tables/KV (no Perspective).
> - **A6.5 — FOCUS** is MECO opened on BR Expectations (the Focus annual medians by year for IPCA, GDP, USD/BRL, Selic, IGP-M, with the selected cell's history).
> - **A6.6 — Live-check fixes.** GC scope is `Either` in both catalogs (scope only; nothing added or removed). A curve or survey withheld as `NOT_KNOWN_AS_OF` (D3) is re-asked with a fresh cutoff, and the host reports that reason rather than `NO_DATA`. WIRP US measures moves only from EFFR (FRED), never from an implied level: without the key, "vs now" and the meeting-month level stay `—`. HP/BETA show the sync's own reason (e.g. vault locked) when the store stays empty. BETA joins returns by UTC day and maps `BVMF` listings to BOVA11.
>
> **Amendment A7 (2026-12-09, batch G — news, events and prediction markets: KALSHI, POLY, N, IPO, HALT, TREND; branch `feat/news-events-batch-g`):** a new pack `apps/desktop/src/widgets/events/` on host-served data, and `N` in the monitors pack. Deviations from the body, which is not edited.
> - **A7.1 — Boundary.** Same additive pattern as A5.1: Desktop-only SHP1 ops `market.prediction`, `news.security`, `market.events` (DTOs in `sentinel-core/src/events_wire.rs`); `sentinel-host/src/market/{keyed,prediction,news_security,events}.rs` with runtime/dispatch wiring and test `tests/events_g.rs` (`cmd_kalshi_*`, `cmd_poly_*`, `cmd_n_*`, `cmd_ipo_*`, `cmd_halt_*`, `cmd_trend_*`); providers: `stream/prediction_rest.rs` (Kalshi Trade API v2 and Polymarket Gamma/CLOB REST through their existing registry rows), Yahoo ticker news and trending (`personal/yahoo/news.rs`), a new personal-use `nasdaq` provider (IPO calendar, policy row added, `PERSONAL_USE_PROVIDERS` += `nasdaq`), the official keyless Nasdaq Trader halts RSS (`official/nasdaq_halts.rs`, no registry manifest, one polite bucket like the news feeds); `src-tauri/src/commands/events.rs`. No catalog entries are added; the six codes are promoted to Implemented.
> - **A7.2 — Datasets (SPEC-0011 A5 list, appended).** `pred.markets` (key venue, params `category`, `query`), `pred.book` / `pred.history` (key `<venue>:<book key>`, param `range` = 1D/1W/1M/MAX), `news.security` (key host symbol, params `figi`, `limit`; the C6 schema with the source state in `sentinel.status`), `ipo.calendar`, `halt.list`, `trend.list` (key `*`). D3 as A5.2; a halt or story time after `asOfUtc` is never shown.
> - **A7.3 — Prediction books are polled, not `prediction:book:<venue>:<ticker>` topics.** The host DataHub ops are not wired yet (SPEC-0026 M2), so the book is a polled dataset (5 s) like DOM (A5.6). Categories are a curated map (Kalshi series per category; Polymarket tag slugs), ported from PersonalBB's `predmkt.py`. Displayed probability = bid/ask midpoint when the spread is ≤ 10 points, else the last trade, else the midpoint; never an invented 50 %.
> - **A7.4 — Kalshi is personal use, on demand, never stored.** The Developer Agreement limits its data to a member's own use (SPEC-0036 legal finding, A1). The `kalshi` policy row is unchanged (`forbidden`, `opt_in_download`, off); while `personal_use_sources_enabled` is on, the host grants its opt-in for the session only (never persisted; refused in a `distributed` build; stored opt-in rows are still ignored), and every Kalshi request is made on demand with no host cache (A1 R1/§4.6). The panel labels Kalshi "Display only · never stored" and offers no export. Enabling it this way is the owner's Q1 call; the screenshot of `KALSHI` shows the personal-use-off state only (A1 R2). Polymarket's public data is served always, labelled personal use like CRYP's venue data (A4.4). This is not SPEC-0036's `PRED` board: its analytics, compare and `widgets/predictions/**` pack stay for that Spec.
> - **A7.5 — N.** The linked security's stories from Yahoo search (personal use, 5 min per symbol, at most 40) are merged into TOP's C6 items and story pane; SEC 8-K, CVM fatos relevantes and brapi news are not wired (see A7.7).
> - **A7.6 — IPO, HALT, TREND.** IPO: Nasdaq.com calendar of this month and the next (personal use, 30 min; priced, upcoming, filed, withdrawn; US only). HALT: Nasdaq Trader trade halts RSS (official, keyless, 60 s; New York times converted with DST; reason codes in words). TREND: Yahoo trending US tickers (25) with a quote batch (personal use, 5 min); a ticker without a quote shows `—`.
> - **A7.7 — Not delivered.** `TRAN` (no free transcript source), `GEO` (no free structured geopolitical-events source), the B3 IPO calendar (CVM offerings registry needs a ticker link, deferred), and for `N` the SEC 8-K, CVM fatos relevantes and brapi news feeds (deferred to a later batch).

---

## 1. Goal

Ship the **market monitors pack** (`apps/desktop/src/widgets/monitors/`): nine global market-surveillance functions in the UI 2.0 language, at the information density of the owner's references.

| Code(s) | Function | Reference |
|---|---|---|
| `WEI`, `WEIF` | World equity indices (cash / futures) | #08 |
| `CRYP` *(new)* | Crypto monitor | #08 |
| `GLCO`, `CO` | Global commodities | #08 |
| `MOST`, `MOV` | Market movers tiles | #03 (right) |
| `GRID` *(new)* | Mini-chart small multiples | #03 (left) |
| `TOP`, `N` | News feed with intelligence filters | #03 (center), #08 |
| `BAS` *(new)* | Broker activity summary (B3) | #08 (bottom-left) |
| `CENB` *(new)* | Central bank monitor (BCB, Fed, ECB) | #10 |
| `IMAP`, `HMAP` | Sector treemap heatmap | #14 |

Done means: every widget mounts from `widgets/monitors/index.ts`, runs fully on the mock DataHub through the deterministic DEMO adapter (badged "Demo data"), switches to real DataHub inputs without code changes as providers land, meets the §5 budgets, and matches its prototype in reviewer-inspected 1920×1080 screenshots. Data gaps are stated per dataset, not hidden.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. This Spec runs in parallel with `SPEC-0008` (`apps/desktop/src/widgets/core/**`), `SPEC-0009` (`crates/sentinel-squant/**`, `python/squant/**`) and `SPEC-0010` (`crates/sentinel-providers/src/global/**`).

### Authorized Paths (Closed List)
- `apps/desktop/src/widgets/monitors/**`
  - `index.ts` *(exports `WIDGET_REGISTRATIONS: readonly WidgetRegistration[]`, §4.0)*
  - `wei/**`, `cryp/**`, `glco/**`, `most/**`, `grid/**`, `news/**`, `bas/**`, `cenb/**`, `heatmap/**`
  - `shared/**` *(pack-internal: Perspective grid adapter, sparkline overlay, formatters, keyboard helper, dataset access, freshness aggregation)*
  - `data/**` *(dataset ids and Arrow schemas used by the pack, the DEMO adapter, seeded fixtures, default universe manifests)*
  - `monitors.css` *(pack styles: token variables only)*
  - `__tests__/**`, `__perf__/**`
  - `__visual__/**` *(dev-only single-widget harness for codes not yet in the catalog, never imported by production code, §6)*
- `docs/screenshots/ui-2.0/spec-0021/**` *(PNG captures only; the Architect updates `docs/screenshots/index.json` on `main` after merge)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `apps/desktop/src/widgets/index.ts` *(must NOT be created)*, `apps/desktop/src/widgets/core/**` *(SPEC-0008)* and every other pack
- `apps/desktop/src/ui/**` *(SPEC-0020)*, `apps/desktop/src/styles/**`, `apps/desktop/src/shell/**`, `apps/desktop/src/command-bar/**` *(catalog expansion is SPEC-0011, §4.0.3)*, `apps/desktop/src/registry/**`, `apps/desktop/src/telemetry/**`, `apps/desktop/src/ipc/**`, `apps/desktop/src/main.*`, `apps/desktop/src/__tests__/**`
- `apps/desktop/package.json`, `apps/desktop/package-lock.json`, `apps/desktop/tsconfig.json`, `apps/desktop/vite.config.*`, `apps/desktop/index.html`
- `apps/desktop/src-tauri/**`, `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `crates/**`, `tools/**`, `python/**`
- `docs/architecture/**`, `docs/design/**`, `docs/screenshots/index.json`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`, `docs/ledger.json`
- `specs/**`, `.sentinel/**` *(except the gitignored `.sentinel/handoff.json`)*

> **Worktree, Branch & PR Hygiene (human owner, 2026-12-07):**
> - Create worktree `../sentinel-spec-0021` on `feat/spec-0021-market-monitors-pack` from an up-to-date `main` that already contains SPEC-0006, SPEC-0011 with its A2-a unit (A1.3), and SPEC-0020 M1 **and M2** (A1.2).
> - Push the branch and open a **draft PR** before the first substantive commit.
> - Commit **and push** after every coherent increment (suggested order: pack skeleton + DEMO adapter → shared grid/sparkline → WEI → GLCO → CRYP → MOST → GRID → TOP/N → HMAP → CENB → BAS → perf → screenshots). CI runs on the PR.
> - Reviews happen on the PR diff; the merge goes through the PR after the human stage-gate.
> - Never commit `Cargo.lock` or `docs/progress.*`. Never run repo-wide formatters.

---

## 3. Out of Scope

- Shell, panel chrome, tokens, ui kit, command bar, catalog, registry/bootstrap, `src/ipc/**`, `src-tauri/**` (SPEC-0011, SPEC-0020, SPEC-0006).
- Adding npm dependencies (declared on `main` before Wave 4, §4.0.1 and Q8).
- A pack-local Perspective engine or worker (A1.2): every grid uses the SPEC-0020 M2 engine.
- Any provider, storage, core or DataHub change, including the datasets of §4.2 (they are requests to the owning Specs).
- Promoting command statuses in `crates/sentinel-core` (the Architect does this on `main` after merge).
- Neighbouring functions that the monitors only link to: `G`, `DES`, `QM` (SPEC-0008), `WIRP`, `MECO`, `ECAL`, `GC`, `FX`, `ALLQ`, `HYPE`, `NASK`.
- AI-generated news summaries or LLM tagging (later `NASK` Spec on SPEC-0012); severity in v1 is deterministic (§4.8).
- On-chain "network data" for crypto, CME crypto futures, licensed index futures and licensed B3 broker data (BYOK/premium, not in v1; §4.2).
- Any direct `fetch()`, `WebSocket`, `XMLHttpRequest` or `EventSource` call (S1, S4).

---

## 4. Contracts & Types

All widgets obey the rules of SPEC-0008 §4 verbatim (S1/S4 data path, S3/D4 Arrow, D3 `asOfUtc`, D5 freshness and derived-number provenance, tokens only, Inter tabular figures, no monospace, no `console.*`, no third-party terminal brands). Index, exchange, commodity and company names are data and are allowed; terminal-vendor brands are not.

**Imports:** pack code imports only `../../registry/contracts` (types), `../../ui/**`, `../../telemetry/logger`, its own files and the §4.0.1 npm packages. It never imports `widgets/core/**` or any other pack.

### 4.0 Pack registration, engines and upstream items

#### 4.0.1 Engines & npm dependencies (declared before Wave 4, never by this Spec)

| Package | License | Use |
|---|---|---|
| `@perspective-dev/client`, `@perspective-dev/viewer`, `@perspective-dev/viewer-datagrid` `^5` *(A1.1; successors of the deprecated `@finos/perspective*`)* | Apache-2.0 *(the viewer pulls two MPL-2.0 packages, accepted per package: SPEC-0020 A3.1)* | streaming grids (WEI, GLCO, CRYP, MOST list view, TOP/N, BAS) and the ranking/aggregation engine (MOST tiles, HMAP) |
| `lightweight-charts` `^5` | Apache-2.0 | BAS multi-line chart (`attributionLogo: false`, NOTICE in third-party notices) |
| `apache-arrow` (current major) | Apache-2.0 | decoding Arrow for Canvas/DOM views; building DEMO fixtures |

- **Shared Perspective engine:** SPEC-0020 M2 ships `apps/desktop/src/ui/engines/perspective.ts` (`acquirePerspective()`, `PERSPECTIVE_THEME`) before Wave 4, and every widget here MUST use it. M2 is a hard prerequisite (A1.2). If `src/ui/engines/perspective.ts` is absent from `main` at branch time, STOP with `BLOCKED: pre-flight SPEC-0020 M2`. This pack never creates its own Perspective engine or worker.
- **Lean Canvas** (allowed by `apps/desktop/AGENTS.md` §4 for dense charts): GRID mini charts and the HMAP treemap use pack-owned Canvas 2D renderers (one canvas per panel), because one Lightweight Charts instance per cell (30+ per page) or a DOM/SVG treemap (500+ nodes) would break the frame budget. Sparklines use the ui kit's pure `paintSparkline(ctx2d, values, opts)` (item C7, §4.0.2).
- **Who declares them:** SPEC-0020 adds only fonts and Playwright to `package.json`, and SPEC-0006 forbids new npm dependencies, so these three packages must be added before Wave 4 by an Architect chore commit or a SPEC-0020 amendment (open question Q8). Both widget packs (SPEC-0008, SPEC-0021) then branch from a `main` that has them. If any is absent at branch time, STOP and request an Architect amendment; never edit `package.json`.

#### 4.0.2 Upstream contract items (additive, optional, feature-detected)

C1–C5 are identical to SPEC-0008 §4.1 (dataset query kind, OHLCV `interval`, `openFunction`, `userState`, `resolveIdentity`/`openExternalUrl`/`requestMaximize`).

**Panel Host (SPEC-0020 `ui/panel-host.ts`, already specified there):** every widget calls `getPanelHost(container)` and, when it returns a host, uses `setExportHandler` (CSV for grids and tables, PNG for canvases and charts), `setHelp` (F1 sheet with the widget's key table and data sources), `setSettingsRenderer` (Options → Settings: lists, optional columns, refresh periods), `setTitleSuffix` (e.g. region, feed name, bank), `setFunctionTabs` (BAS views), `setDemoData(true)` while any input is demo-served, and `setBusy` during dataset requests. Without a host (unit tests, the visual harness) the widget renders the ui kit `DemoBadge()` itself and skips the rest.

This pack adds:

| Id | Item | Owner | Behavior while absent |
|---|---|---|---|
| C6 | Canonical **news item** Arrow schema for `news:stream:<CHANNEL>` frames (§4.8) and the `news.backlog` dataset | SPEC-0032 §4.3 (core schema; moved from SPEC-0011 A2 by SPEC-0011 §4.8.2, A1.3) | DEMO adapter serves both |
| C7 | ui kit pure painter `paintSparkline(ctx, values, opts)` exported next to the `Sparkline` component | SPEC-0020 M1 §4.12 (specified there) | not applicable: it ships with the kit the pack depends on |

Keyboard routing follows SPEC-0020 §4.8 (restated in SPEC-0008 §4.1): widgets consume only the keys listed per widget, `stopPropagation()` only for those, and never consume `Ctrl+K`, `` ` ``, `§`, `F1`, `Tab`, `Shift/Alt+Arrows`, `Ctrl+Alt+Arrows` or `Ctrl+Z`.

#### 4.0.3 Registration and catalog

```ts
// apps/desktop/src/widgets/monitors/index.ts
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ['WEI', 'WEIF'], title: 'World equity indices', supportedAssetClasses: [], mount: mountWei },   // WEIF opens in Futures mode
  { codes: ['CRYP'], title: 'Crypto monitor', supportedAssetClasses: [], mount: mountCryp },
  { codes: ['GLCO', 'CO'], title: 'Global commodities', supportedAssetClasses: ['CMD', 'FUT'], mount: mountGlco },
  { codes: ['MOST', 'MOV'], title: 'Market movers', supportedAssetClasses: [], mount: mountMost },
  { codes: ['GRID'], title: 'Chart grid', supportedAssetClasses: [], mount: mountGrid },
  { codes: ['TOP', 'N'], title: 'News', supportedAssetClasses: ANY, mount: mountNews },                  // N with a security filters to it
  { codes: ['BAS'], title: 'Broker activity summary', supportedAssetClasses: ['EQ', 'ETF', 'FUT'], mount: mountBas },
  { codes: ['CENB'], title: 'Central bank monitor', supportedAssetClasses: [], mount: mountCenb },         // modifier BCB | FED | ECB
  { codes: ['IMAP', 'HMAP'], title: 'Market heatmap', supportedAssetClasses: [], mount: mountHeatmap },
];
```

The four new codes must exist in the command catalog before they can be typed. The catalog is frozen at 82 in `crates/sentinel-core/src/commands.rs` (+ `registry.rs` `#[sentinel_cmd]`), `apps/desktop/src/command-bar/catalog.ts` and the parity test, so the expansion lands in the **single consolidated UI 2.0 catalog amendment, SPEC-0011 A2** (Wave 4 pre-flight), together with the codes of SPEC-0022 and SPEC-0023:

| Code | Name | Domain | Aliases | Asset classes | Scope |
|---|---|---|---|---|---|
| `CRYP` | Crypto monitor | Derivatives, FX & Crypto/Perps | — | — (global) | global |
| `GRID` | Chart grid | Charting & Quant Stats | — | — (global) | global |
| `BAS` | Broker activity summary | Market Surveillance & Macro | — | `EQ`, `ETF`, `FUT` | either |
| `CENB` | Central bank monitor | Market Surveillance & Macro | — | — (global) | global |

Until the catalog lands, the four widgets are reachable only through the pack harness and tests; their registrations still compile and are discovered. Domain names follow SPEC-0011's catalog domain rename.

Lifecycle is SPEC-0008 §4.2: `setVisible(false)` stops rAF loops, polls, DEMO ticks and canvas redraws; `unmount()` unsubscribes every topic, cancels every poll, deletes every Perspective view/table it created, and removes every listener and node.

### 4.1 Shared pack infrastructure (`shared/`)

- **Grid adapter (`shared/psp-grid.ts`):** one `perspective-viewer` (datagrid plugin) per grid, fed with Arrow buffers through `table.update` on the leased SPEC-0020 M2 client (A1.2), themed through `monitors.css` custom properties mapped to tokens: header `--surface-2`, 11 px uppercase at 40 %, 20 px rows, `--line-soft` row separators, no zebra, no cell borders, numbers right-aligned tabular, hover `--surface-2`, selection `--accent-dim` + 1 px accent left rule, up/down text `--up`/`--down`, change flash `--up-fill`/`--down-fill` for 240 ms. Group header rows (region, sector, section) show only their label in 11 px uppercase at 62 % on `--surface`, with no aggregate numbers.
- **Sparkline overlay (`shared/sparkline-overlay.ts`):** sparkline columns are an empty placeholder column in Perspective; a single canvas layered over the datagrid's scroll area paints every visible row's sparkline (C7 painter) using the datagrid's row/column geometry, redrawn on scroll, resize and data change (rAF-coalesced). Line color `--up`/`--down` by sign versus the reference close; reference close drawn as a 1 px dotted `--line` baseline.
- **Range bar (`shared/range-bar.ts`):** "Range" columns paint a hairline from low to high with a 3 px dot at the last price, through the same overlay.
- **Dataset access (`shared/datasets.ts`):** typed helpers over C1 (`queryDataset(id, key, params)`) and OHLCV (`queryBars(figi, interval, range)`), each with `asOfUtc` = now (D3), cancellable, and wrapped by the DEMO adapter (§4.2). Polled datasets use a single `setTimeout` chain per widget (no overlapping requests), paused while hidden.
- **DOM vs Perspective rule:** tables fed by live topics (quotes, perps, news streams) use Perspective. The ui kit `DataTable` (DOM, ≤ 1,000-row cap) is allowed only for (a) static or reference snapshots (CENB calendars, forecasts, decision history, "All banks"), (b) aggregated snapshots refreshed no faster than every 5 s with ≤ 200 rows (BAS tables), and (c) lists fed at ≤ 1 row/min with ≤ 200 rows (CENB press-release tabs, CRYP news strip). Pack code never creates a `<table>` itself.
- **Formatting:** the ui kit `format.ts` (`fmtNumber`, `fmtPct`, `fmtSigned`, `fmtCompact`, `fmtDate`, `toneOf`; U+2212 minus; `—` for null) is used everywhere; `shared/format.ts` adds only instrument precision, basis points and exchange-time helpers. Canvas code reads colors with the ui kit `readToken`. Rules: prices by instrument precision (indices 2 dp, FX 4–5 dp, crypto by magnitude); changes signed (`+1.23`, `−0.45`, true minus sign U+2212); percentages 2 dp with `%`; bond moves in basis points (`+4.5 bp`); compact volumes (`213.4M`); time `HH:MM` in the instrument's exchange time zone when the last update is today there, else `MM/DD`.
- **Freshness aggregation:** each widget reports the worst freshness of its live inputs; rows whose input is `S`/`STALE` render at `--text-faint` with a trailing amber `*`/`S` marker. A widget whose every row is stale shows a 20 px `--warn` statement bar: "**Data is stale.** Last update HH:MM."
- **Empty states:** UI 2.0 statements (white lead phrase, dimmed continuation) via `EmptyState`; texts are given per widget.
- **Grid engine unavailable (A1.4).** Every widget backed by Perspective (`WEI`, `GLCO`, `CRYP`, `MOST`, `TOP`/`N`, `BAS`, `IMAP`/`HMAP`) handles a rejecting `acquirePerspective()` the same way:
  - its grid or engine area shows the statement "**Grid engine unavailable.** Other panels keep working; restart Sentinel to retry.";
  - the widget subscribes no topic for that area, creates no DOM grid in its place, and never retries in a loop;
  - it writes exactly one `log.warn("perspective engine unavailable", { panel })`, without the error text, and leaves no unhandled rejection.
  - `CENB` and `GRID` do not use the engine and are unaffected.
- **Keyboard helper (`shared/keys.ts`):** container-scoped handler implementing the per-widget key tables; active only while focus is inside the panel and not in a text input (except the listed input shortcuts).

### 4.2 Data access, datasets and the DEMO adapter (`data/`)

**Topics used (all already canonical or added by SPEC-0011/0007):** `market:quote:<FIGI>`, `perp:stats:<venue>:<symbol>`, `perp:book:<venue>:<symbol>`, `prediction:book:kalshi:<ticker>`, `macro:pit:<SERIES>` (series ids `bcb.sgs.<code>`, `bcb.focus.<IND>`, `fred.<SERIES>`, proposed `ecb.<FLOW>.<KEY>` and `eurostat.<DATASET>.<KEY>`), `news:stream:<CHANNEL>`.

**Datasets (C1 ids; the authoritative registry and Arrow schemas are frozen by SPEC-0011 A2, §4.8.4 there). "SPEC-0006 follow-up (derived)" means the proposed reference & derived datasets serving Spec (`fetch_dataset_arrow` + derived `mkt.*`), which the Architect must commission; until it exists these datasets are DEMO-only:**

| Dataset | Key / params | Arrow columns (all non-null unless `?`) | Real source and v1 status | Feeding Spec |
|---|---|---|---|---|
| `universe.members` | universe id (e.g. `WEI.CASH`, `WEI.FUT`, `GLCO.DEFAULT`, `CRYP.DEFAULT`, `GRID.<id>`, `IDX.SP500`, `IDX.NDX`, `IDX.DJI`, `IDX.IBOV`, `MOST.<universe>`) | `instrument utf8` (FIGI or `venue:symbol`), `symbol utf8`, `name utf8`, `asset_class utf8`, `group utf8` (region / commodity sector / GICS-free Sentinel sector), `subgroup utf8?` (industry), `currency utf8`, `unit utf8?`, `expiry_date utf8?`, `shares_out f64?`, `tz utf8` | Sentinel-curated manifests (WEI, GLCO, CRYP, GRID) are configuration and ship as defaults in `data/universes/*.ts`; **index constituents** are licensed: S&P 500 / Nasdaq-100 / Dow 30 via EODHD Fundamentals (BYOK/premium), Ibovespa via B3's published theoretical portfolio (free download; unspecced provider). Sectors: SEC SIC codes (free) or B3 sector classification (free) mapped to a Sentinel 11-sector taxonomy; EODHD sector (BYOK) | SPEC-0010 amendment; new "B3 reference files" provider |
| `mkt.session_ref` | universe id or FIGI list | `instrument`, `session_date utf8`, `prev_close f64`, `open f64?`, `ytd_base f64`, `hi_52w f64?`, `lo_52w f64?`, `avg_vol_10d f64?` | derived from stored daily OHLCV (B3 COTAHIST free; EODHD/Tiingo BYOK) | SPEC-0006 follow-up (derived) |
| `mkt.movers` | `MOST.<universe>`; params `market`, `window` (`1D`/`5D`/`1M`/`YTD`), `direction`, `n` | `instrument`, `symbol`, `name`, `asset_class`, `last f64`, `chg_pct f64`, `chg_bp f64?`, `rank i32`, `direction utf8` | computed by the backend from quotes + `session_ref` for universes > 200 instruments | SPEC-0006 follow-up (derived) |
| `mkt.heatmap` | `IDX.<id>` | `instrument`, `symbol`, `name`, `sector utf8`, `industry utf8`, `last f64`, `chg_pct f64`, `chg_vs_index_pct f64`, `ytd_pct f64`, `volume f64`, `rel_volume f64`, `mcap f64` | derived (quotes × shares_out); constituents as above | SPEC-0006 follow-up (derived) |
| `mkt.bars_sparse` | universe id; params `interval` (`15m`), `sessions` (`2`) | `instrument`, `ts_ns i64`, `close f64` | batched 2-day sparkline closes (one query instead of N OHLCV queries) | SPEC-0006 follow-up; until then N × C2 OHLCV queries |
| `mkt.breadth` | universe id (`WEI.CASH`) | `instrument`, `advancers u32`, `decliners u32`, `unchanged u32` | needs constituent quotes per index (licensed/BYOK); **not in v1** | SPEC-0006 follow-up (derived) |
| `mkt.realized_vol` | universe id; params `window` (`30D`) | `instrument`, `vol_ann f64` | derived from daily OHLCV | SPEC-0006 follow-up (derived) |
| `mkt.curve_front_next` | `GLCO.DEFAULT` | `instrument`, `front f64`, `next f64`, `spread f64`, `spread_chg f64` | futures curve, licensed (BYOK); **not in v1** | future futures-provider Spec |
| `crypto.bars` | `CRYP.DEFAULT`; params `interval`, `sessions` | `instrument` (`venue:symbol`), `ts_ns i64`, `close f64` | SPEC-0007 recorder + venue REST klines (free) | SPEC-0007 follow-up |
| `crypto.session_ref` | `CRYP.DEFAULT` | `instrument` (`venue:symbol`), `open_utc f64`, `prev_close f64`, `hi_24h f64`, `lo_24h f64`, `close_24h_ago f64` | SPEC-0007 recorder + venue REST klines (Binance, Hyperliquid; free) | SPEC-0007 follow-up |
| `news.backlog` | channel; params `category`, `region`, `coverage`, `sector`, `query`, `limit` (≤ 500) | C6 news schema (§4.8) | Finnhub market & company news (free tier, BYOK key), EODHD news (BYOK), official filings (SEC EDGAR 8-K, CVM IPE fatos relevantes; free), central-bank press releases (Fed, ECB, BCB official feeds; free, unspecced) | new "news providers" Spec; SPEC-0010 for filings |
| `b3.broker_activity` | FIGI, or `*` for market view; params `from`, `to`, `view` (`security`/`market`/`broker`), `broker?` | `broker_code u16`, `broker_label utf8`, `instrument utf8?`, `buy_qty f64`, `sell_qty f64`, `buy_value f64`, `sell_value f64`, `trades u32` | **BYOK/premium, not in v1.** Per-trade buyer/seller agent codes exist only in licensed B3 market data (UMDF / UP2DATA or a licensed vendor; `docs/architecture/01` B3 Market Data policy). No free official source in `docs/architecture/01` provides them. | future licensed B3 provider Spec |
| `b3.broker_activity_ts` | same key/params | `broker_code u16`, `ts_ns i64`, `cum_net_qty f64`, `cum_net_value f64` | same as above (**not in v1**) | same |
| `cb.calendar` | `BCB` \| `FED` \| `ECB` | `event_ts_utc utf8`, `kind utf8` (`decision`, `minutes`, `statement`, `testimony`, `report`, `speech`), `title utf8`, `status utf8` (`scheduled`/`done`) | official calendars published by each bank (free; curated annual file until a provider exists); FRED release dates for the FOMC press-release release (verify the release id at implementation) | SPEC-0004 amendment (BCB/FRED); new ECB/Eurostat SDMX provider |
| `cb.decisions` | bank | `decision_date utf8`, `rate f64`, `change_bp f64`, `lower f64?`, `upper f64?`, `deposit f64?`, `lending f64?`, `vote utf8?` | derived from the policy-rate series (below) + statement metadata | same |

**Policy and macro series used by CENB (`macro_pit` queries and `macro:pit:<SERIES>` topics; verify every code at implementation, never invent one):**

| Bank | Series (canonical id) | Status |
|---|---|---|
| BCB | Selic target `bcb.sgs.432`; Selic daily `bcb.sgs.11`; PTAX `bcb.sgs.1`; IBC-Br `bcb.sgs.24363`; IPCA monthly `bcb.sgs.433` | in SPEC-0004's SGS catalog |
| BCB | IPCA 12-month accumulated (`bcb.sgs.13522`), international reserves (`bcb.sgs.13621`); Focus per-meeting Selic and annual medians (IPCA, PIB, Selic, câmbio) | **requires a SPEC-0004 amendment** (SGS catalog extension; Focus `ExpectativasMercadoSelic` and `ExpectativasMercadoAnuais` endpoints; today only the monthly Focus endpoint exists) |
| Fed | `fred.DFEDTARU`, `fred.DFEDTARL`, `fred.EFFR`, `fred.IORB`, `fred.WALCL`, `fred.RRPONTSYD`, `fred.CPIAUCSL`, `fred.PCEPILFE`, `fred.UNRATE`, `fred.GDPC1`; SEP medians `fred.FEDTARMD`, `fred.GDPC1MD`, `fred.UNRATEMD`, `fred.PCECTPIMD` | SPEC-0004 FRED/ALFRED connector (any series id; free key) |
| Fed | market-implied decision probabilities from Kalshi FOMC markets (`prediction:book:kalshi:<ticker>`), labeled "Prediction market, not a policy forecast" | SPEC-0007 |
| ECB | deposit facility, main refinancing and marginal lending rates (ECB Data Portal `FM` dataflow), €STR (`EST` dataflow), Eurosystem balance sheet (`ILM`), HICP from **Eurostat** (`prc_hicp_manr`; `docs/architecture/01` notes the ECB ICP dataflow was discontinued after Dec 2025); Eurosystem staff projections (verify dataflow, else DEMO) | **unspecced:** new ECB Data Portal + Eurostat SDMX connector (`docs/architecture/01` Phase 2) |

**DEMO adapter (`data/demo-hub.ts`)** — same contract and rules as SPEC-0008 §4.6: `withDemoFallback(hub)` forwards to the real hub and serves a fixture only when the hub is the mock (`sourceProvider === 'mock'` frame or a zero-length query result) or rejects the request as unknown or unsupported; Arrow fixtures are built with `apache-arrow` from `mulberry32` seeded by FNV-1a of `dataset|key`, anchored on the SPEC-0020 demo instant `2026-12-07T15:45:01Z` (NY 10:45:01); live demo ticks are a seeded 2 Hz random walk, stopped when hidden and frozen when the page URL carries `demo=1` (SPEC-0020 demo workspace) or `freeze=1` (pack harness); demo inputs report `{ code: '*', sourceProvider: 'demo', entitlementNote: 'Demo data: deterministic fixture, not market data' }` and the widget calls `PanelHost.setDemoData(true)` (or renders `DemoBadge()` without a host). In demo mode user-state namespaces (C4) use an in-memory store and never touch `localStorage`. The adapter and fixtures are pack-local (they do not import SPEC-0008's adapter). Fixture contents per widget are listed in §4.3–§4.11. Demo fixtures never contain real people's names or real broker names.

### 4.3 `WEI` / `WEIF` — World equity indices (`wei/`, prototype panel `WEI` in `01-launchpad.html`, reference #08)

- **Toolbar (`PanelToolbar`, exactly as the prototype):** `News ▾` (`Select` of regions; picking one calls C3 `openFunction('N', { modifier: <region> })`) · view `Select` `Standard` \| `Session` \| `Performance` · `Checkbox` `+Trading` (default on) · `Checkbox` `Volatility` · `Checkbox` `Index` · `Checkbox` `Futures` (WEIF opens with it checked) · `Checkbox` `Δ AVAT` (default on) + window `Select` `5D` \| `10D` \| `20D` \| `30D` (default `10D`) · search icon (opens a filter input over the name column).
- **Grid:** Perspective, grouped by region in the fixed order **Americas, EMEA, APAC**; group header rows show the region name and the row count (e.g. `AMERICAS 6`), collapsible.
- **Columns, `Standard` view (exact order; the prototype's set):**

| # | Header | Content | Format | Shown when |
|---|---|---|---|---|
| 1 | `Index` | index name; trailing amber `*` when delayed | text, ellipsis | always |
| 2 | `Tkr` | index symbol | text, 62 % | `Index` checked |
| 3 | `2D` | sparkline of 15-minute closes over the last 2 sessions, baseline `prev_close` | 64 px overlay | always |
| 4 | `Value` | last | 2 dp, grouped | always |
| 5 | `Net chg` | last − `prev_close` | signed, up/down color | always |
| 6 | `%Chg` | net / `prev_close` | signed %, up/down color | always |
| 7 | `Δ AVAT` | today's volume vs the N-day average volume | signed % | `Δ AVAT` checked |
| 8 | `Adv/Dec` | advancing / declining constituents | `19 / 11` | `+Trading` checked |
| 9 | `Vol 30D` | 30-day realized volatility, annualized | % 1 dp | `Volatility` checked |
| 10 | `%YTD` | last / `ytd_base` − 1 | signed %, up/down color | always |

- **`Session` view (exact):** `Index` · `2D` · `Value` · `Net chg` · `%Chg` · `Time` (`HH:MM` exchange time, or `MM/DD`) · `High` · `Low` · `%YTD`. **`Performance` view (exact):** `Index` · `Value` · `%Chg` · `5D %` · `1M %` · `3M %` · `%YTD` · `1Y %`.
- **Futures mode:** same views; `Index` header becomes `Contract` (e.g. "S&P 500 fut Mar27") and an `Expiry` column (`MMM YY`) follows it; `Adv/Dec` is hidden.
- **Inputs:** `universe.members` (`WEI.CASH` / `WEI.FUT`), `market:quote:<FIGI>` per row, `mkt.session_ref` (prev close, YTD base, average volume, high/low), sparkline closes (`mkt.bars_sparse` or C2 OHLCV `15m`), `mkt.breadth` for `Adv/Dec` and `mkt.realized_vol` for `Vol 30D` (§4.2). Sources: index levels via EODHD (`INDX`, 15-min delayed, BYOK) and Brapi (Ibovespa, delayed); free EOD fallback for S&P 500, Dow and Nasdaq Composite from FRED (`fred.SP500`, `fred.DJIA`, `fred.NASDAQCOM`, freshness `*`). **Breadth and index volume need constituent data (BYOK/licensed); index futures are exchange-licensed (CME, Eurex, B3): both BYOK, not in v1 — they run on DEMO data or show `—`.**
- **Keyboard:** `↑/↓` move row; `Enter` → `onNavigateSymbol` (link group); `Shift+Enter` → C3 `openFunction('G')`; `Space` on a group row collapses/expands it; `F` toggles Futures; `V` cycles views; `/` opens the filter input.
- **States:** empty filter → "**No indices match.** Clear the filter or change the view."; Futures without data and without DEMO → "**Index futures need a licensed feed.** Add a BYOK futures provider in KEYS."
- **DEMO fixture (names as in the prototype):** Americas 6 (Dow Jones, S&P 500, Nasdaq 100, S&P/TSX, Mexico IPC, Ibovespa), EMEA 8 (Euro Stoxx 50, FTSE 100, CAC 40, DAX, IBEX 35, FTSE MIB, OMX Stockholm 30, Swiss Market Index), APAC 8 (Nikkei 225, TOPIX, Hang Seng, CSI 300, S&P/ASX 200, KOSPI, Nifty 50, Taiex); levels near the prototype's values; front-month futures for each in Futures mode.

### 4.4 `CRYP` — Crypto monitor (`cryp/`, prototype panel `CRYP` in `01-launchpad.html`, reference #08)

- **Header security selector (shell):** shows `SNTL10 IDX` (the derived index) by default.
- **Toolbar (exactly as the prototype):** view `Select` `Standard` \| `Derivatives` · `Radio` `Exchange data` (default) \| `Network data` (rendered disabled with the tooltip "On-chain network data is not in v1") · `Quote: USD ▾` (`USD` \| `USDT`) · `Interval 2D ▾` (sparkline window `1D` \| `2D` \| `5D`).
- **Index header row (DOM `KeyValue`-styled strip, rAF-updated):** `Sentinel Crypto 10` · `IDX` chip · last (Inter Tight 300, `--fs-h3`) · net chg · %chg · `Open` value · `Prev` value. The index is computed in the widget as the equal-weight average of the 10 largest coins' returns versus the UTC-day open, rebased to 1000 at 2026-01-01 00:00 UTC; its tooltip states the formula and inputs (no licensed crypto index is used).
- **Grid (Perspective), sections `COINS <n>` then `FUTURES <n>`, exact columns (the prototype's set):** `Name` · `Tkr` · `Last` · `Net chg` · `%Chg` · `Open` · `Prev` · `2D`. `Derivatives` view (exact): `Name` · `Tkr` · `Mark` · `%Chg` · `Funding 8h` · `APR` · `OI (USD)` · `2D`.
- **Row tooltip (as the prototype):** name, `Ticker <TKR> CRYPTO`, then "Click to load into linked panels", "Double-click to open all quotes `QM`", "Right-click for more options".
- **Crypto news strip:** title `CRYPTO NEWS` + `More` (C3 `openFunction('TOP', { modifier: 'CRYPTO' })`); the 3 latest items (headline, source, time) from `news:stream:crypto` (DOM list; ≤ 1 item/min typical).
- **Inputs:** `perp:stats:<venue>:<symbol>` (`index_price` = the venue's spot composite, used as `Last` for coins and labeled so in the column tooltip; `mark_price`, `open_interest_base`, `funding`), `crypto.session_ref` (`Open` = UTC-day open, `Prev` = previous UTC-day close), sparkline bars (`crypto.bars`). All from SPEC-0007 (free public Binance and Hyperliquid streams; recorder + venue REST klines for history). **The prototype's dated futures ("BTC future Dec 26") are CME-licensed: BYOK, not in v1. In v1 the `FUTURES` section lists perpetuals (`BTC perpetual`, `BTC-PERP`), an accepted difference from the prototype.** On-chain network data: not in v1.
- **Keyboard:** `↑/↓` move row across sections; `Enter` → `onNavigateSymbol(<venue key>, symbol)`; `Shift+Enter` → C3 `openFunction('HYPE')` for perps; `D` toggles `Standard`/`Derivatives`; `M` opens `More` news.
- **States:** venue stream silent > 30 s → rows `S` (SPEC-0006 policy); empty list → "**No coins selected.** Pick a list in Settings."
- **DEMO fixture (as the prototype):** 14 coins (Bitcoin, Ethereum, Solana, XRP, Cardano, Ethereum Classic, Dogecoin, Bitcoin Cash, Litecoin, Monero, Chainlink, Avalanche, Polkadot, Stellar); futures BTC and ETH perpetuals; 3 synthetic headlines; levels near the prototype's values.

### 4.5 `GLCO` / `CO` — Global commodity prices (`glco/`, prototype panel `GLCO` in `01-launchpad.html`, reference #08)

- **Toolbar (exactly as the prototype):** `Radio` `Spreads` \| `Avg` \| `Performance` (default) · `Checkbox` `AVAT vs` (default on) + window `Select` `5D` \| `10D` \| `20D` · last-column `Select` `%Chg YTD` \| `%Chg 1M` \| `%Chg 1Y` · currency `Select` `USD` \| `Native`.
- **Grid:** Perspective grouped by sector in the order **Energy, Metals, Agriculture, Livestock** (`ENERGY 7`, …).
- **Columns, `Performance` mode (exact order; the prototype's set):** `Commodity` · `Exch` (venue code, e.g. `NYM`, `ICE`, `LME`, `CBT`) · `2D` · `Price` · `Net chg` · `%Chg` · `Δ AVAT` (when checked) · `%YTD` (header follows the last-column select: `%YTD`, `%1M`, `%1Y`).
- **`Avg` mode (exact):** `Commodity` · `Exch` · `Price` · `MA 50` · `MA 200` · `% vs MA 200`. **`Spreads` mode (exact):** `Commodity` · `Exch` · `Front` · `Next` · `Spread` · `Spread chg`.
- **Currency:** `USD` converts non-USD contracts with `market:quote:<FX FIGI>` mid rates (derived; tooltip shows the rate and its freshness); `Native` shows the contract currency.
- **Inputs:** `universe.members` (`GLCO.DEFAULT`, with `unit`, `currency`, venue code), `market:quote:<FIGI>` (front-month futures), `mkt.session_ref`, sparkline closes, `mkt.curve_front_next` for Spreads (§4.2). **Exchange futures quotes (CME, ICE, LME) are licensed → BYOK (EODHD/Databento), not in v1.** Free EOD spot via FRED for WTI (`fred.DCOILWTICO`), Brent (`fred.DCOILBRENTEU`) and Henry Hub (`fred.DHHNGSP`) through `macro_pit` (freshness `*`); IMF monthly primary-commodity prices are too stale for a monitor and are not used.
- **Keyboard:** as WEI; `1`–`3` select the mode `Radio`; `A` toggles `AVAT vs`.
- **States:** empty filter → "**No commodities match.** Clear the filter."; `Spreads` without curve data → column statement "Spreads need the futures curve (BYOK)".
- **DEMO fixture (as the prototype):** Energy 7 (WTI crude NYM, Brent crude ICE, Heating oil NYM, Gasoline RBOB NYM, Gasoil ICE, Natural gas HH NYM, Natural gas TTF ICE), Metals (Gold, Silver, Platinum, Copper COMEX, Aluminium LME, Nickel LME, Zinc LME, Iron ore), Agriculture (Corn, Soybeans, Wheat, Coffee, Sugar, Cocoa, Cotton), Livestock (Live cattle, Lean hogs).

### 4.6 `MOST` / `MOV` — Market movers (`most/`, reference #03 right)

- **Toolbar:** universe `Select` (`All asset classes`, `Equities`, `FX`, `Bonds`, `Commodities`, `Crypto`, `Watchlist`) · market `Select` (`Global`, `US`, `Brazil`, `Europe`, `Asia`) · direction `Segmented` `Gainers` \| `Losers` \| `Both` · window `Segmented` `1D` \| `5D` \| `1M` \| `YTD` (crypto uses rolling 24 h for `1D`) · tile size `Segmented` `S` \| `M` \| `L` · view `Segmented` `Tiles` \| `List`.
- **Tiles layout:** section "TOP GAINERS" then "TOP LOSERS" (11 px uppercase at 62 %); each section has asset-class cards in the fixed order **Equity, FX, Bonds, Commodities, Crypto**, laid out in as many columns as fit (min card width 168 px); each card has a 20 px header (class name + count) and up to `n` tiles (default 5).
- **Tile anatomy (size M, 168 × 56 px):** line 1 name (11 px, 62 %) + class `Chip`; line 2 change (Inter Tight 300, 18 px, white: `±x.xx%`, or `±x.x bp` for bonds) with a 64 × 20 sparkline on the right (window series); line 3 last price (12 px, 62 %). Fill by magnitude with the ui kit `heatStep(chg, scale)` on the `--heat-*` ramp, scale 3 % (bonds 15 bp); a zero step is lifted to ±1 so every tile shows its direction. Hover → `--line-strong` outline; focus → 1 px accent outline. Size S drops line 3 and the sparkline; size L adds `Net` and volume.
- **List view:** Perspective grid, exact columns `Rank` · `Name` · `Class` · `Last` · `% chg` (bp for bonds) · `Net` · `Volume` · `2D`, grouped by direction.
- **Engine:** universes ≤ 200 instruments (Watchlist, small universes): subscribe `market:quote:<FIGI>`/`perp:stats:*` and rank in a Perspective table (one view per class × direction, `sort` by change, read rows `0..n`); larger universes: poll `mkt.movers` every 5 s (min 2 s), paused when hidden. Tiles are DOM (≤ 50 nodes), text updated once per rAF; sparklines via C7.
- **Keyboard:** arrows move tile focus in reading order; `Enter` → `onNavigateSymbol`; `Shift+Enter` → `openFunction('G')`; `L` toggles Tiles/List; `G`/`D`/`B` set Gainers/Losers/Both.
- **States:** a card with no members shows "No gainers" / "No losers" (12 px at 40 %); whole universe empty → "**No movers yet.** The session has not opened or the universe is empty."
- **DEMO fixture:** 5 movers per class and direction drawn from a 120-instrument demo universe (US/BR equities such as NVDA, AMD, PETR4, VALE3; FX majors and BRL crosses; US/BR/DE 10-year yields; the GLCO commodities; the CRYP coins), with an empty Bonds-gainers card to exercise the empty tile state.

### 4.7 `GRID` — Chart grid (`grid/`, reference #03 left)

- **Toolbar:** universe `Select` (`Watchlist`, `World indices`, `US mega caps`, `Ibovespa top 30`, `Crypto majors`, `Commodities`, user lists via C4 `grid.lists`) · search input ("Search symbol or name", 120 ms debounce, filters the universe) · range `Segmented` `1D 5D 1M 3M 6M YTD 1Y 5Y` · interval `Select` (`Auto` maps 1D→5m, 5D→15m, 1M→1h, 3M/6M/YTD/1Y→D, 5Y→W; manual override when C2 is present) · chart type `Segmented` `Candles` \| `Line` \| `Area` · `Checkbox` `Normalize` (% from range start) · columns `Select` (`Auto`, 4, 5, 6, 8) · count label (`170 assets`).
- **Cells:** `Auto` columns = ⌊width / 280 px⌋ (6 at 1920 px), 5 rows per page (30 cells at 1920 × 1080). Each cell has a 20 px DOM header (`SYMBOL · class chip`, last price, `% chg` colored, freshness dot, `⤢` open-in-G button) over a plot with a 3-tick right price axis, 2–3 date/time labels, last-price tag, and a "no data" statement when empty. The focused cell gets the accent outline.
- **Footer:** `1–30 of 170 assets` (left) and `‹ Page 1 of 6 ›` (right).
- **Engine:** one Canvas 2D per page, DPR-aware, painting every cell through the pure `drawMiniChart(ctx2d, rect, bars, opts)`; hover crosshair per cell (vertical hairline + value label). Only the visible page queries bars (C2 OHLCV, one query per instrument, at most 4 in flight) and subscribes quotes; leaving a page unsubscribes its topics.
- **Keyboard:** arrows move cell focus; `Enter` → `onNavigateSymbol`; `Shift+Enter` or `⤢` → `openFunction('G')`; `PageUp`/`PageDown` change page; `/` focuses search; `N` toggles Normalize.
- **States:** search with no match → "**No assets match.** Clear the search or pick another universe."; per-cell missing bars → cell statement "No bars".
- **DEMO fixture:** the "World indices" (25), "US mega caps" (40), "Crypto majors" (10) and "Commodities" (24) universes plus a 170-instrument "Watchlist" for pagination; seeded bars per range/interval.

### 4.8 `TOP` / `N` — News with intelligence filters (`news/`, prototype panel `N` in `01-launchpad.html` and the news column of `06-monitors-grid.html`; references #03 center, #08)

- **Toolbar row (exactly as the `01-launchpad.html` `N` panel):** `+ Create feed` (saves the current filters as a named feed, C4 `news.feeds`) · `Options ▾` (sort `Most recent` \| `Severity`; show/hide marker column) · `Open searches ▾` (saved searches, C4 `news.searches`) · `Translate` (rendered disabled: "Translation arrives with the AI copilot") · active filter tags as removable `Chip` tags (e.g. `North America equities ×`, `Top stories ×`) · `Sources ▾` · `Dates ▾` · `Languages ▾` · pager `‹ Pg 1 of 14 ›`. The panel title suffix (`PanelHost.setTitleSuffix`) is the active feed name, e.g. "North America equities".
- **Intelligence row (reference #03; shown by default in `TOP`, collapsed behind an `Intelligence ▾` toggle in `N`):** search input "Search headlines, tickers, topics" · category `Tabs` `All` \| `Breaking` \| `Macro` \| `Alerts` \| `Insider` \| `Earnings` \| `Filings` \| `Central banks` \| `Crypto` · `Select`s region (`All regions`, `Americas`, `EMEA`, `APAC`, `Brazil`), coverage (`All coverage`, `Linked security`, `Watchlist`, `Portfolio`), sector (`All sectors` + the Sentinel 11 sectors) · feed header `Main feed · <n> items` + `Pause`/`Resume` + `Refresh`.
- **Feed grid (Perspective), exact columns (the prototype's set):** marker (8 px dot column) · `Headline` · `Ticker` (first ticker, `+n` when more) · `Source` (generic source class: `Wire`, `Filing`, `PR`, `Flow`, `Blog`, `Central bank`) · `Time` (`HH:MM`, or `MM/DD` before today). Hidden: `id`, `severity`, `category`, `region`, `sector`, `figis`.
- **Marker and weight (as the prototype):** newest unread item of severity ≥ 2 → accent dot with `--glow`; other unread items → `--text-muted` dot and headline in Inter 500 `--text-strong`; read items → no dot, headline `--text`.
- **Severity highlighting (deterministic, no AI in v1; `news/severity.ts`, pure and unit-tested):** `3` critical → row fill `--down-fill` (trading halts, central-bank rate decisions, items the source flags as breaking, material-fact filings and 8-K items 1.01–2.06 / 5.02); `2` important → 2 px `--warn` left rule (earnings releases, guidance, rating actions, scheduled macro releases); `1` relevant → headline `--accent` (mentions a security in the linked group or watchlist); `0` normal.
- **Modes:** `TOP` = all channels; `N` with a security = items whose `figis` contain the panel's FIGI; `N` without a security behaves like `TOP`. Modifiers `CRYPTO`, `MACRO`, `CB`, `EARNINGS` preselect a category tab.
- **Story view:** `Enter` or double-click opens an inline reader pane (right 40 %): headline, source, time, tickers as `Chip`s (click → `onNavigateSymbol`), the provider's summary when present, and "Open source" (C5 `openExternalUrl`, https only; else a copyable URL). No full-text scraping.
- **Pager:** `Pg n of m` is derived from the visible row capacity; `‹ ›` scroll by one page (Perspective stays virtualized).
- **Inputs:** `news:stream:<CHANNEL>` for channels `general`, `company`, `macro`, `crypto`, `filings`, `cb.fed`, `cb.ecb`, `cb.bcb`; `news.backlog` on mount, refresh and filter change (≤ 500 items). The Perspective table keeps the newest 5,000 rows (`limit`).
- **C6 news item schema (requested, core):** `id utf8`, `published_ns i64`, `received_ns i64`, `source utf8`, `source_class utf8`, `headline utf8`, `summary utf8?`, `url utf8?`, `tickers utf8` (comma list), `figis utf8` (comma list), `category utf8`, `region utf8?`, `sector utf8?`, `lang utf8`, `severity_hint u8?`.
- **Accepted difference from the prototype:** the prototype's `Sentinel AI` summary row is out of scope (AI summaries arrive with `NASK`); DEMO fixtures contain no AI items.
- **Keyboard:** `↑/↓` move; `Enter` open story; `Esc` closes the story pane (consumed only while it is open); `/` focuses search; `1`–`9` select category tabs; `Space` pause/resume; `R` refresh; `PageUp`/`PageDown` page.
- **States:** no items → "**No headlines match.** Widen the filters or clear the search."; paused → amber "Paused · <k> new" chip in the feed header; stream silent → freshness `S`.
- **DEMO fixture:** 240 synthetic headlines over 24 h across all categories, regions, sectors and source classes (company items use real tickers with neutral invented events, as in the prototype; central-bank items use generic wording such as "Central bank holds policy rate"), with a seeded 1 item / 5 s live stream (frozen in demo mode); no real people's names.

### 4.9 `BAS` — Broker activity summary, B3 (`bas/`, prototype panel `BAS` in `01-launchpad.html`, reference #08 bottom-left)

> **Data honesty:** per-broker buy/sell activity requires the buyer/seller agent codes carried by licensed B3 market data. No free official source in `docs/architecture/01` provides it, so **`BAS` is BYOK/premium and not in v1**. This Spec ships the complete UI and freezes its datasets so a future licensed B3 provider fills it without UI changes; until then it runs on DEMO data (badged) or shows the entitlement empty state.

- **Function tabs (22 px row via `PanelHost.setFunctionTabs`; in-body `Tabs` when no host):** `Security view` · `Market view` · `Broker view`.
- **Controls row (exactly as the prototype):** `Exchange` `Select` `Brazil (B3)` (single option in v1) · `Interval` `Select` `Period` \| `Intraday` · from `2026-12-01` – to `2026-12-07` `TextInput` `kind: "date"` fields (Period) · `Filter` `Select` `All` \| `Top 6` \| `Selected` · `Chart` `Select` `Net volume` \| `Gross volume` \| `Net value (BRL)` · `Checkbox` `Auto-select top 6` (default on).
- **Body:** left table (≈ 38 % width) | right chart.
- **Security view table (`DataTable`, aggregated snapshot refreshed every 10 s, ≤ 200 rows; §4.1 rule), exact columns (the prototype's set):** selection `Checkbox` tinted with the broker's series color · `Broker` · `Gross vol` (number + `InlineBar`) · `Net vol` (signed number + diverging `InlineBar`, `--up-fill`/`--down-fill`). Rows grouped `SELECTED tracking top 6` then `OTHERS` (collapsible). Optional columns (Settings): `Buy vol`, `Sell vol`, `Avg buy`, `Avg sell`, `Net value`, `% of total`.
- **Market view table (exact):** `Broker` · `Gross value (BRL)` · `Net value (BRL)` · `Securities` · `Top security`. **Broker view:** broker `Select`, then `Security` · `Gross vol` · `Net vol` · `Net value` · `Avg price`.
- **Chart (Lightweight Charts):** title `CUMULATIVE NET VOLUME · CONTRACTS` (unit follows the metric) with `Annotate` (adds a horizontal note line, stored per panel in C4 `bas.notes`) and `Zoom` (box zoom; `0` resets); up to 6 line series in `--series-1..6` matching the checkbox tints; right price axis with one value tag per series; zero baseline `--line`; crosshair legend with every series value.
- **Inputs:** `b3.broker_activity`, `b3.broker_activity_ts` (polled every 10 s intraday, paused when hidden). Net = buy − sell (unit-tested invariant).
- **Keyboard:** `↑/↓` move row; `Space` toggles selection of the focused broker; `T` toggles auto-top-6; `[`/`]` switch views; `+`/`-`/`0` zoom in/out/reset.
- **States:** no entitlement and no DEMO → "**Broker activity needs licensed B3 data.** Connect a BYOK B3 provider in KEYS."; non-B3 security → "**Broker activity covers B3 only.** Choose a B3-listed security."
- **DEMO fixture (as the prototype):** security `WDOZ6 FUT` (mini USD/BRL future) and PETR4; 30 fictional brokers with prototype-style names ("ATLAS CTVM", "VERTICE DTVM", "NORTE INVEST", "PRISMA CV", "MERIDIANO", "SOLAR CORR", "BRASA DTVM", "ORBITA INV", "TERRA CTVM", "CAPITAL SUL", "RIO CORR", "PAMPA DTVM", …), never real broker names; seeded intraday cumulative flows that sum to zero across brokers.

### 4.10 `CENB` — Central bank monitor (`cenb/`, prototype `08-central-bank.html`, reference #10)

- **Header strip (32 px):** bank `Select` `BCB` \| `Fed` \| `ECB` (also via modifier `CENB BCB|FED|ECB`; default BCB) · policy instrument name (e.g. "Selic target", "Fed funds target range", "Deposit facility rate") · current value (Inter Tight 300, `--fs-h3`) · `since <date>` · `Next decision <date> <HH:MM tz>` · freshness.
- **Left navigation (180 px `TreeNav`):**
  - **Policy:** Overview · Decisions history · Statements & minutes · Calendar · Members
  - **Operations:** Open market operations · Balance sheet · Liquidity & reserves · FX reference rates
  - **Expectations:** Survey expectations · Market-implied path · Forecasts
  - **Documents:** Press releases · Speeches · Publications
- **Center, Overview (default):** two `KeyValue` blocks side by side:
  - **Last decision:** Date · Policy rate (or range) · Change (bp) · Vote · Deposit/IORB rate · Lending rate.
  - **Next decision:** Date · Time (tz) · Days to go · Survey median (BCB Focus per-meeting Selic; Fed SEP end-year median; ECB "—" unless a survey series is configured) · Market-implied (Fed: Kalshi FOMC probability of hold/cut/hike; others "—").

  Below them, two blocks: **Operations** (balance sheet total, reserve/repo facility usage, FX reference) and **Expectations** (12-month inflation expectation, end-year policy-rate expectation).
- **Tabs row (22 px):** `Events` · `News` · `Research` · `Speeches` · `Overview` · `All banks`.
  - `Events`: `DataTable` `Date` · `Time` · `Event` · `Status` from `cb.calendar`.
  - `News` / `Research` / `Speeches`: `DataTable` `#` · `Headline` · `Source` · `Date` from `news.backlog` + `news:stream:cb.<bank>` filtered by category (≤ 200 rows, ≤ 1 row/min).
  - `All banks`: `DataTable` `Bank` · `Policy rate` · `Last change (bp)` · `Last decision` · `Next decision` · `CPI y/y` · `Real rate` for BCB, Fed, ECB (others: "Not in v1").
- **Forecast grid (bottom of Overview):** `DataTable` rows `Real GDP (y/y %)`, `CPI (y/y %)` (IPCA / PCE / HICP per bank), `Unemployment (%)`, `Policy rate (end-year %)`; columns = years Y−4 … Y+2; actuals in `--text`, projections in `--text-muted` with headers suffixed `e` (e.g. `2027e`); source line under the grid ("BCB Focus survey medians", "FOMC SEP medians", "Eurosystem staff projections").
- **Right rail (200 px), "Related functions":** code chip + label, each calling C3: `WIRP` Rate probabilities · `MECO` Macro economics · `ECAL` Economic calendar · `GC` Curves (bank's sovereign curve) · `FX` Currency · `N` Central-bank news (`modifier: CB`) · `CENB` other banks.
- **Inputs:** §4.2 policy/macro series via `queryArrowBatch({ kind: 'macro_pit', … })` + `macro:pit:<SERIES>` topics, `cb.calendar`, `cb.decisions`, `prediction:book:kalshi:<ticker>`, `news.backlog` / `news:stream:cb.<bank>`. Members tab: committee roles and the last vote from statement metadata; personal names appear only when an official source provides them, never in DEMO fixtures ("Member A" … "Member L").
- **Engine:** static reference and low-frequency macro data → DOM via the ui kit (`TreeNav`, `KeyValue`, `DataTable`, `Tabs`, `StatFigure`, `Chip`, `Select`); no Perspective needed.
- **Keyboard:** `B` cycles bank; `↑/↓` move in the navigation tree, `←/→` collapse/expand a section, `Enter` selects; `[`/`]` switch tabs; `Enter` on a related function opens it.
- **States:** a series not ingested → value `—` with a provenance tooltip naming the missing provider (e.g. "Requires the ECB/Eurostat SDMX connector"); a bank with no connector at all and no DEMO → "**No data source for this bank yet.** BCB and Fed use official free sources; ECB needs its SDMX connector."
- **DEMO fixture:** plausible 2026 values for the three banks (decision history of the last 12 meetings, calendar of the next 8, 30 press items per bank with generic titles, forecasts Y−4…Y+2), anchored on the demo clock.

### 4.11 `IMAP` / `HMAP` — Market heatmap (`heatmap/`, prototype `07-heatmap.html`, reference #14)

- **Toolbar (exact controls, left to right):** index `Select` (`S&P 500`, `Nasdaq-100`, `Dow 30`, `Ibovespa`, `Watchlist`; the command modifier `SP500` \| `NDX` \| `DJI` \| `IBOV` \| `WL` preselects it, default `SP500`) · `Size by` `Select` (`Market cap`, `Abs % chg`, `Volume`, `Equal`) · `Color by` `Select` (`% chg`, `% chg vs index`, `YTD %`, `Rel. volume`) · `Label` `Select` (`Ticker + value`, `Ticker`, `None`) · `Sectors` `Segmented` `Show` \| `Hide` · `Animate` `Segmented` `On` \| `Off` · `Update` `Slider` 250–5,000 ms (step 250, label e.g. `1000 ms`; real data minimum 1,000 ms) · `Color` `Segmented` `Auto` \| `Manual` (+ `TextInput` `kind: "number"` ±% in Manual).
- **Canvas:** sectors as frames with a 16 px header (11 px uppercase sector name at 62 %); industries as sub-frames with a 12 px header (10 px uppercase at 40 %) when the frame is ≥ 48 px tall; tiles separated by 1 px `--bg`; tile label = ticker (Inter 500, 10–28 px scaled by tile area) and the color-metric value below (12 px); labels hidden when the tile is < 28 × 18 px. `Sectors: Hide` renders one flat treemap.
- **Color mapping:** 7-step `--heat-*` ramp. `Auto` = symmetric scale at the 95th percentile of |metric|, clamped to [1 %, 5 %] (for `Rel. volume`: centered at 1.0×, [0.5×, 2×]); `Manual` = user ±x.
- **Layout:** squarified treemap in the pure `heatmap/layout.ts` (sorted by size descending, ties by instrument id; deterministic), recomputed only when sizes change by > 0.5 % or the frame resizes; colors repainted every update interval.
- **Animate:** `On` → color cross-fade and rectangle tween over `--dur` (240 ms, `--ease`); `Off` → instant. `prefers-reduced-motion` forces `Off`.
- **Interaction:** hover → `Tooltip` (name, last, % chg, % vs index, YTD, market cap, volume, sector › industry); click → `onNavigateSymbol`; double-click → `openFunction('G')`; context `Menu` → `DES`, `G`, `N`, `FA`.
- **Engine:** a Perspective table (shared worker) holds the constituents; a view grouped by `[sector, industry]` provides frame aggregates (market-cap-weighted change for headers); the Canvas renders. Data: `universe.members` (`IDX.<id>`) + `mkt.heatmap` polled at the update interval (or quote topics for `Watchlist` ≤ 200).
- **Keyboard:** arrows move tile focus spatially (nearest centroid in the direction); `Enter` → `onNavigateSymbol`; `Shift+Enter` → `openFunction('G')`; `S` toggles sectors; `A` toggles animate; `I` cycles index.
- **States:** constituents not entitled and no DEMO → "**Index membership is licensed.** Use Watchlist, or connect a BYOK fundamentals provider."; all values flat (pre-open) → tiles at `--heat-0` with a statement "Market closed. Showing last session."
- **DEMO fixture:** a 503-name "S&P 500"-shaped universe across 11 Sentinel sectors and ~60 industries with plausible market caps (real tickers for the largest 100, synthetic `DMxxx` tickers for the tail), a 30-name Dow-shaped set and an 86-name Ibovespa-shaped set; seeded % changes with sector-level correlation.

---

## 5. Performance & RAM Budget

- **Synthetic load:** 12-panel monitors workspace (WEI, WEIF, CRYP, GLCO, MOST tiles, MOST list, GRID, TOP, BAS, CENB, HMAP, HMAP) on the DEMO hub at 500 ticks/s coalesced into 16 ms batches: main-thread work per batch p95 **< 16.67 ms** (hard gate); any single focused monitor **< 8.33 ms**.
- **Grids:** a 200-row Perspective grid applying a 16 ms batch: main-thread handler **< 2 ms** p95; sparkline overlay repaint of 40 visible rows **< 2 ms**.
- **HMAP:** squarified layout of 503 tiles **< 4 ms**; full repaint **< 6 ms**; color-only repaint **< 3 ms**; tween frames **< 6 ms**.
- **GRID:** paint of a 30-cell page (≈ 390 bars per cell) **< 12 ms**; hover crosshair repaint **< 2 ms**.
- **MOST tiles:** re-rank + DOM update of 50 tiles **< 4 ms**.
- **Polling:** never more than one in-flight request per dataset per widget; no polling while hidden.
- **RAM:** the pack adds **≤ 80 MB** WebView heap with all nine widgets open (excluding the shared Perspective worker, whose ≤ 140 MB budget is SPEC-0008's); zero monotonic growth across 20 mount/unmount cycles per widget.
- **Anti-regression:** recorded metrics MUST NOT regress by more than **+10 %**.

---

## 6. Deterministic Verification Commands

Run from the worktree root; paste literal outputs into `.sentinel/handoff.json` and the PR description:

```bash
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/monitors').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.css','.html'} and '__tests__' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(', p.read_text(encoding='utf-8'))]; assert not bad, f'HARDCODED_COLOR:{bad}'; print('MONITORS_TOKENS_ONLY_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/monitors').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx'} and '__tests__' not in p.parts and re.search(r'\bconsole\.\w+\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, f'CONSOLE:{bad}'; print('MONITORS_NO_CONSOLE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/monitors').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx'} and re.search(r'\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest|EventSource', p.read_text(encoding='utf-8'))]; assert not bad, f'NETWORK:{bad}'; print('MONITORS_NO_NETWORK_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/monitors').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.css','.html'} and re.search(r'<table\b|createElement\(\s*[\'\"]table', p.read_text(encoding='utf-8'), re.I)]; assert not bad, f'DOM_TABLE:{bad}'; print('MONITORS_NO_DOM_TABLE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/monitors').rglob('*') if p.is_file() and p.suffix in {'.ts','.tsx','.css','.html'} and re.search(r'monospace|JetBrains|\bMono\b', p.read_text(encoding='utf-8'))]; assert not bad, f'MONOSPACE:{bad}'; print('MONITORS_NO_MONOSPACE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/monitors').rglob('*') if p.is_file() and re.search(r'bloomberg|\bbbg\b|\bbgn\b|refinitiv|tradingview|terafab|galaxy', p.read_text(encoding='utf-8', errors='ignore'), re.I)]; assert not bad, f'BRAND:{bad}'; print('MONITORS_NO_BRANDS_OK')"
python3 -c "import pathlib, re, os; root=pathlib.Path('apps/desktop/src').resolve(); pack=root/'widgets'/'monitors'; ok=[str(pack), str(root/'ui'), str(root/'registry'/'contracts'), str(root/'telemetry'/'logger')]; bad=[f'{p}:{s}' for p in pack.rglob('*.ts') for s in re.findall(r'(?:from|import)\s*\(?\s*[\'\"](\.[^\'\"]+)[\'\"]', p.read_text(encoding='utf-8')) if not any(os.path.normpath(str(p.parent/s)).startswith(o) for o in ok)]; assert not bad, f'IMPORT_BOUNDARY:{bad}'; print('MONITORS_IMPORT_BOUNDARY_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
```

**Visual capture (local, Windows, recorded; not a CI gate).**
- **Entry point:** the SPEC-0020 demo workspace `?demo=1&fn=<url-encoded command line>` (one tab, the function maximized, real UI 2.0 chrome, mock DataHub, frozen clock `2026-12-07T15:45:01Z`). With the mock hub the pack's DEMO adapter serves every input and freezes ticks.
- **Codes not yet in the catalog** (`CRYP`, `GRID`, `BAS`, `CENB` until the §4.0.3 expansion lands) are captured through the pack harness `apps/desktop/src/widgets/monitors/__visual__/harness.html?w=<CODE>[&sym=<symbol>][&mod=<modifier>]&freeze=1`, which mounts one registration full-frame with the DEMO adapter and a test-only hairline frame. Vite serves it in dev only; production code never imports it. Once the catalog lands, recapture through `?demo=1&fn=`.
- **Tool:** the Playwright CLI from SPEC-0020's `@playwright/test`, Edge channel; the Edge headless CLI is the fallback.

```bash
npm --prefix apps/desktop run dev   # background; http://localhost:1420
OUT="$PWD/docs/screenshots/ui-2.0/spec-0021"
shot() { npx --prefix apps/desktop playwright screenshot --channel msedge --viewport-size "1920,1080" --wait-for-timeout 1500 "$1" "$OUT/$2-1920x1080.png"; }
A="http://localhost:1420/?demo=1&fn="
H="http://localhost:1420/src/widgets/monitors/__visual__/harness.html?freeze=1&w="
shot "${A}WEI" 01-wei;            shot "${A}WEIF" 02-weif;           shot "${H}CRYP" 03-cryp
shot "${A}GLCO" 04-glco;          shot "${A}MOST" 05-most;           shot "${H}GRID" 06-grid
shot "${A}TOP" 07-top;            shot "${A}AAPL%20N" 08-n-aapl
shot "${H}BAS&sym=WDOZ6" 09-bas;  shot "${H}CENB&mod=BCB" 10-cenb-bcb
shot "${H}CENB&mod=FED" 11-cenb-fed; shot "${H}CENB&mod=ECB" 12-cenb-ecb
shot "${A}IMAP" 13-imap-sp500;    shot "${A}HMAP%20IBOV" 14-hmap-ibov
# fallback per capture: "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --hide-scrollbars --window-size=1920,1080 --screenshot=<abs png> "<url>"
```

---

## 7. Binary Acceptance Criteria

**Registration & contracts**
- [ ] `apps/desktop/src/widgets/monitors/index.ts` exports `WIDGET_REGISTRATIONS` with exactly the codes of §4.0.3 (`WEI`, `WEIF`, `CRYP`, `GLCO`, `CO`, `MOST`, `MOV`, `GRID`, `TOP`, `N`, `BAS`, `CENB`, `IMAP`, `HMAP`); `apps/desktop/src/widgets/index.ts` does not exist; no file outside the pack is imported except `registry/contracts`, `ui/**` and `telemetry/logger` (§6 scan).
- [ ] **Shared engine (A1.2):**
  - every Perspective-backed widget takes exactly one `acquirePerspective()` lease per mount and releases it on `unmount()` (spy on the engine module);
  - a static scan of `widgets/monitors/**` (tests excluded) finds no `new Worker`, `new SharedWorker`, `?worker`, `init(`, `init_client(`, `init_server(`, `worker(` or `get_worker_url` call on Perspective modules, and no `agentConfig`/`agentPrompt`.
- [ ] **Grid engine unavailable (A1.4):** with `acquirePerspective()` stubbed to reject, each Perspective-backed widget:
  - mounts and shows exactly the §4.1 statement;
  - subscribes no topic for that area and creates no `<table>`;
  - logs one warning without the error text and raises no unhandled rejection;
  - unmounts cleanly.
- [ ] Every widget feature-detects C1–C7 and, with each absent, behaves as specified in SPEC-0008 §4.1 / §4.0.2 (tests with a context lacking each optional member).

**Data path & DEMO**
- [ ] With a spy hub, each widget subscribes exactly the topics and requests exactly the datasets/series listed for it (asserted lists), and `unmount()` releases every subscription and poll.
- [ ] The DEMO adapter serves fixtures only under the §4.2 conditions (fake real hub that serves one dataset and rejects another); identical seeds produce byte-identical Arrow buffers; demo inputs report `sourceProvider: 'demo'` and every demo-fed widget shows the "Demo data" chip; `freeze=1` stops ticks.
- [ ] `setVisible(false)` stops rAF loops, polls, DEMO ticks and canvas redraws for every widget (fake timers + rAF spy); 20 mount/unmount cycles per widget leave zero listener, node, Perspective view or timer growth.

**Per widget (vitest + jsdom on the DEMO hub; column headers asserted against exported constants)**
- [ ] WEI: with the default checkboxes the `Standard` columns are exactly `Index, 2D, Value, Net chg, %Chg, Δ AVAT, Adv/Dec, %YTD` (the prototype's set); each checkbox adds/removes exactly its column; the `Session` and `Performance` views show their exact sets (`Session` includes `Time`); Futures renames `Index` to `Contract`, adds `Expiry` and hides `Adv/Dec`; groups ordered Americas, EMEA, APAC with counts; `WEIF` opens with Futures checked; `F`, `V`, `/`, `Space`, `Enter`, `Shift+Enter` behave per §4.3.
- [ ] CRYP: the `Sentinel Crypto 10` header equals the equal-weight formula on the fixture within 1e-9; `Standard` columns exactly `Name, Tkr, Last, Net chg, %Chg, Open, Prev, 2D` and `Derivatives` columns exactly per §4.4; sections `COINS` then `FUTURES` with counts; `Network data` is disabled with its tooltip; `More` calls `openFunction('TOP', { modifier: 'CRYPTO' })`.
- [ ] GLCO: `Performance` columns exactly `Commodity, Exch, 2D, Price, Net chg, %Chg, Δ AVAT, %YTD` (the prototype's set), `Avg` and `Spreads` exactly per §4.5; the last-column select renames `%YTD` to `%1M`/`%1Y`; `USD` conversion uses the FX quote and shows it in the tooltip; sectors ordered Energy, Metals, Agriculture, Livestock; `CO` alias mounts the same widget.
- [ ] MOST: top-n per class and direction equals a reference sort of the fixture; bonds show bp; tile fills equal `heatStep(chg, 3 %)` (bonds 15 bp, zero lifted to ±1); empty card statement renders; Tiles/List toggle shows the exact list columns.
- [ ] GRID: 30 cells per page at 1920 px, pagination labels `1–30 of 170 assets` / `Page 1 of 6`, search filters with debounce, only the visible page's topics are subscribed, `drawMiniChart` is pure (same inputs → identical canvas call log).
- [ ] TOP/N: feed columns exactly marker, `Headline, Ticker, Source, Time` (the prototype's set); the toolbar renders the prototype's controls with `Translate` disabled; the intelligence row is open in `TOP` and collapsed in `N`; the severity table classifies the fixture's labeled cases correctly; category, region, coverage and sector filters and search narrow the rows; `N` with a security keeps only items whose `figis` contain it; pause/resume and the story pane work; `Esc` is consumed only while the story pane is open.
- [ ] BAS: views are published through `PanelHost.setFunctionTabs` when a host exists (in-body `Tabs` otherwise); Security-view columns exactly checkbox, `Broker, Gross vol, Net vol` with the `SELECTED tracking top 6` / `OTHERS` groups; net = buy − sell for every row; auto-top-6 selects the six largest gross volumes; chart series count equals the selected brokers (≤ 6) with swatch colors matching; the entitlement empty state renders when neither real data nor DEMO is available.
- [ ] CENB: header, navigation tree, Overview blocks, tabs, forecast grid and related-functions rail render for BCB, Fed and ECB; each value maps to the §4.2 series id (asserted table); a missing series renders `—` with the provenance tooltip; related functions call C3.
- [ ] HMAP: `layout.ts` is deterministic, tile areas are proportional to the size metric within 1 %, rectangles do not overlap and fill each frame; Auto color scale matches the 95th-percentile rule; Animate Off and `prefers-reduced-motion` paint without tweening; the update slider changes the poll/repaint period; click, double-click and keyboard navigation behave per §4.11.

**Performance**
- [ ] `__perf__/monitors_frame_budget.test.ts` passes every §5 gate and emits `monitors_main_thread_p95_ms`, `hmap_layout_503_ms`, `grid_page_paint_ms` for the handoff.

**Visual (Playwright/Edge at 1920×1080, §6). For each capture the reviewer opens the PNG next to its prototype rendered at 1920×1080 and records one PASS line in the PR review covering: toolbar controls and column set in the prototype's order, regions in the same arrangement, 20 px rows, 12 px data, 11 px uppercase labels, tokens only, no monospace, "Demo data" label present. Width differences between a maximized widget and a prototype panel are expected; content and density are not.**
- [ ] `01-wei`, `02-weif`, `03-cryp`, `04-glco`, `08-n-aapl` and `09-bas` vs the matching panels of `docs/design/ui-2.0/screens/01-launchpad.html`.
- [ ] `05-most`, `06-grid` and `07-top` vs `docs/design/ui-2.0/screens/06-monitors-grid.html`.
- [ ] `13-imap-sp500` and `14-hmap-ibov` vs `07-heatmap.html`.
- [ ] `10-cenb-bcb`, `11-cenb-fed` and `12-cenb-ecb` vs `08-central-bank.html`.
- [ ] All 14 PNGs exist under `docs/screenshots/ui-2.0/spec-0021/` and are attached to the PR description.

**Process**
- [ ] Every §6 command exits `0` and its literal output is in `.sentinel/handoff.json` and the PR description.
- [ ] `git diff --name-only origin/main...HEAD` lists only `apps/desktop/src/widgets/monitors/**` and `docs/screenshots/ui-2.0/spec-0021/**`.
- [ ] The branch was pushed with a draft PR from the start, CI is green on the PR, and the review was done on the PR diff.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Open Questions (human owner)

- **Q1 — Catalog expansion (82 → 92).** `CRYP`, `GRID`, `BAS`, `CENB` plus the codes of SPEC-0022 (`RRG`/`ROT`, `BT`, `GR` → `RATIO`) and SPEC-0023 (`RMS`, `IDEA`, `DOCS`, `TEAR`) need core + TS catalog changes. *Recommendation:* one consolidated catalog amendment, SPEC-0011 A2, merged as its own PR before Wave 4, not per-widget edits.
- **Q2 — `GRID` vs existing `GG`.** `GG` ("Composite graphs") is security-scoped. *Recommendation:* add `GRID` as the global universe grid and keep `GG` for a later security-centric composite; both reuse `drawMiniChart`.
- **Q3 — `BAS` data.** Real broker activity needs licensed B3 data. *Recommendation:* ship the UI on DEMO data now and decide on a licensed B3 BYOK vendor later; never scrape.
- **Q4 — HMAP rendering.** `apps/desktop/AGENTS.md` §4 lists heatmaps under Perspective. *Recommendation:* accept "Perspective worker as the data/aggregation engine + Canvas treemap renderer", since the Perspective treemap plugin cannot meet the token ramp, labels, animation and 500-tile budget.
- **Q5 — Prototype coverage.** `01-launchpad.html` already draws WEI, CRYP, GLCO, BAS and N. *Recommendation:* `06-monitors-grid.html` must draw GRID, MOST (tiles) and TOP with the intelligence filters of reference #03 before this Spec starts; the prototype's dated crypto futures and `Sentinel AI` news rows are accepted v1 differences (perpetuals; no AI items).
- **Q6 — DEMO adapter in release builds.** *Recommendation:* same as SPEC-0008 Q1 (on in v1, always badged, Settings switch later).
- **Q7 — ECB/Eurostat connector and news providers.** CENB (ECB) and TOP/N need providers that have no Spec yet. *Recommendation:* add a Wave 4/5 provider Spec "ECB Data Portal + Eurostat SDMX" and a "news providers" Spec (Finnhub news REST, EODHD news, official filings and central-bank press feeds) that publish into `macro:pit:*` and `news:stream:*`.
- **Q8 — Who adds the widget npm dependencies.** `lightweight-charts`, `@perspective-dev/*` *(A1.1; formerly `@finos/perspective*`)* and `apache-arrow` are declared by no Spec today (SPEC-0020 adds only fonts and Playwright). *Recommendation:* one Architect chore commit on `main` before Wave 4 (exact versions, licenses checked, lockfile refreshed) that also declares the later packs' `uplot`, `maplibre-gl` (SPEC-0022) and `@codemirror/*`, `@lezer/highlight` (SPEC-0023), so no widget Spec ever touches `package.json`.
