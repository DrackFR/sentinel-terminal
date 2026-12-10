# SPEC-0011: Workspace Expansion (BQuant → SQuant, LLM/Extract/MCP Skeletons, S1 Rows) & Wave 3 Core Pre-Flight Contracts

- **Spec ID:** `SPEC-0011`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 kickoff (Sequential — 1 Agent)`. `SPEC-0006` ∥ `SPEC-0007` branch from `main` only **after** this Spec is merged.
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: Claude Opus 5.5 (high effort), clean context, never the implementing session)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0004`, `SPEC-0005` (all merged); `SPEC-0019` (progress dashboard 2.0, merged as PR #3)
- **Blocks:** `SPEC-0006` (A1), `SPEC-0007` (A1, §4.0), `SPEC-0009` A1 (crate move), `SPEC-0012`, `SPEC-0013`, `SPEC-0014` (crate skeletons + S1 rows)
- **Target Subsystem(s):** `crates/sentinel-core` (+ nested `sentinel-cmd-macro`), `crates/sentinel-squant` (moved from `crates/sentinel-bquant`), `crates/sentinel-llm`, `crates/sentinel-extract`, `crates/sentinel-mcp` (new skeletons), root `Cargo.toml`, `tools/check_deps.py`, `apps/desktop` (catalog/parser rename, registry/shell identity hook, `src-tauri` crate rename only)
- **Branch / Worktree Convention:** `feat/spec-0011-workspace-expansion`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-core/AGENTS.md`, `apps/desktop/AGENTS.md`

> **Pre-flight context (2026-12-07, Architect — audited against `main` @ `dc4fe9e`, after SPEC-0019 PR #3 merged):** this Spec gathers every cross-cutting change that the Wave 3 parallel pair (`SPEC-0006` ∥ `SPEC-0007`) and the Wave 4–6 crates need from protected shared paths. It runs alone, so the parallel Specs keep disjoint boundaries and never edit `crates/sentinel-core/**`, root `Cargo.toml`, `tools/**`, `src/registry/**` or `src/shell/**`.
>
> **Inputs.** (a) The human-owner decision to rename our quantitative module **BQuant → SQuant** (SPEC-0009 A1). (b) The `SPEC-0006` readiness audit (freshness policy, topic table, payload/schema builders, object-safe sink, re-exports, identity hook). (c) The `SPEC-0007` readiness audit (venue-native keys, PERP/PM topics, stream payloads, funding normalization, envelope validation, recorder partitioning and frozen segment schemas). (d) Cheap SPEC-0002 / SPEC-0005 reviewer debt.
>
> **Reconciliation decisions (binding; §4.6 lists every audit request and the delivered name):**
> - **R1 — Payload names follow SPEC-0007 §4.0, which is already binding for its implementer.** The SPEC-0006 audit's proposed `TradePrint` and `PredictionBookDelta` are **not** created. Trades of every asset class use `TradeTick`. Prediction-market books use `OrderBookSnapshot` / `OrderBookDelta` keyed by `InstrumentKey::Venue`. The status-only variant is `Status(StreamStatusUpdate)`; its badge still travels in `envelope.freshness`.
> - **R2 — DataHub frame schemas.** `orderbook_delta_arrow_schema()` renames its `figi` column to `instrument_key` (no consumer exists outside core). The audit's `trade_print_arrow_schema()` / `prediction_book_arrow_schema()` become `trade_tick_arrow_schema()` and `orderbook_snapshot_arrow_schema()` (shared by FIGI and venue instruments), plus `perp_stats_arrow_schema()` and `stream_status_arrow_schema()`. The recorder's `stream_*` schemas are separate and frozen exactly as SPEC-0007 §4.0.4.
> - **R3 — `MarketId` is kept** as a validated type and re-exported, but no topic uses it any more (`PredictionBook` is now keyed by `VenueInstrumentKey`).
> - **R4 — Identity DTOs stay in SPEC-0006.** `IdentityQueryDto` / `ResolvedIdentityDto` are specta wire types and core has no specta; core gains nothing for them. This Spec freezes only the **TypeScript** shapes (`registry/contracts.ts`) and the no-undo plumbing (`registry/bootstrap.ts`, `shell/**`).
> - **R5 — Freshness is per topic.** Core adds `FreshnessPolicy` inside `TopicPolicy` and the shared 30 s silence constant. `FreshnessBadge::from_age`, `LIVE_MAX` and `DELAYED_SHORT_MAX` are byte-for-byte unchanged (SPEC-0014 and the TS `classifyFreshness` depend on them).
> - **R6 — Command status promotion** moves to a single Architect-owned table, `crates/sentinel-core/src/command_status.rs` (§4.4.9).
> - **R7 — No new external dependency anywhere.** Every addition uses crates already in `sentinel-core` (`arrow-array`, `arrow-schema`, `jiff`, `serde`, `thiserror`, `toml`). SPEC-0007 needs no new provider dependency (SPEC-0007 A1 lists the pre-declared set), so `crates/sentinel-providers/Cargo.toml` only gets a comment edit.
> - **R8 — Lockfile.** The rename and the three skeletons change only workspace-member entries of `Cargo.lock`; the external package set stays identical (§7). The implementer never commits `Cargo.lock` (process note below). Because CI runs `--locked` (SPEC-0001 A3), the Architect pushes **one** lockfile-sync commit to the PR branch before review; its diff must pass `LOCK_EXTERNAL_SET_UNCHANGED_OK`.
> - **R9 — Dashboard.** The merged SPEC-0019 generator (`tools/sentinel_progress.py` → `tools/dashboard/**`) still hard-codes `"BQuant & AI Cockpit"` / `"BQuantAiCockpit"` in `tools/dashboard/legacy.py`. After this Spec it logs 8 **non-fatal** registry anomalies (`declared in domain 'SQuantAiCockpit', expected 'BQuantAiCockpit'`). Domain totals stay `[12,18,10,14,10,10,8]`, so the CI `CATALOG_OK` assertion and `python3 -m unittest discover -s tools/tests` keep passing. The Architect updates the dashboard table in a separate one-line commit. This Spec MUST NOT touch `tools/sentinel_progress.py`, `tools/dashboard/**` or `tools/tests/**`.
>
> **GitHub process (human owner, 2026-12-07):**
> - Create the worktree on `feat/spec-0011-workspace-expansion` from an up-to-date `main`.
> - Push the branch and open a **draft PR** before the first substantive commit lands.
> - Commit **and push** often; small, reviewable commits (suggested order: crate move → skeletons → `check_deps.py` → core contracts → desktop).
> - CI runs on the PR. Reviews happen on the PR diff. The merge goes through the PR after the human stage-gate.
> - **Never commit `Cargo.lock`** (see R8) and never commit `docs/progress.*`.
> - Never run repo-wide formatters (`cargo fmt --all`, `prettier` on the tree). Format only the files you edit.

> **Amendment A2 (2026-12-09, Architect — Wave 4 pre-flight contracts; audited against `main` @ `441e81f`):** the Wave 4 pre-flight follow-up of this Spec.
> - **Who cites it.** SPEC-0007, SPEC-0008, SPEC-0012, SPEC-0020, SPEC-0021, SPEC-0022, SPEC-0023 and SPEC-0024 cite "SPEC-0011 A2", and SPEC-0032 PF-1 recorded that no such text existed. SPEC-0036 P5 names the same consolidated catalog amendment. A2 is spec text: the new §4.8 freezes each requested contract and names the unit or Spec that implements it.
> - **What does not change.** Everything SPEC-0011 delivered in PR #5 stays as delivered. The §2 closed list of that change, §5, §6 and §7 are untouched. Each A2 implementation unit has its own closed list, commands and criteria in §4.8.7.
> - **Units.**
>   - **A2-a** freezes the desktop contract types (C1–C5, SPEC-0022 XS-2, SPEC-0024 XS-1, the quote-list document). It is TypeScript only and gates SPEC-0008 and SPEC-0021.
>   - **A2-b** lands the consolidated UI 2.0 catalog (82 → 92 codes) with SPEC-0012's `AiExposure`.
>   - **A2-c** adds the DataHub news carriage (SPEC-0032 X-11) after SPEC-0032 N1.
> - **Owners outside A2.** C6's schema moves to SPEC-0032, and C7 was delivered by SPEC-0020 M1.
> - **Conflicts.** Conflicts between the citing Specs and the choice made for each are listed in §4.8.8.
> - **AI classes.** Decided (owner, 2026-12-09): Never. `N`, `TOP`, `TREND`, `GN`, `POLY`, `KALSHI`, `BAS` and `CENB` stay `Never` (§4.8.6, §4.8.8 item 3).
>
> **Amendment A3 (2026-12-09, SPEC-0021 A2 — WEI slice):** one dataset id is appended to the §4.8.4 registry; nothing else changes.
> - **`mkt.index_snapshot`** (key `WEI.CASH`) is the batched index snapshot SPEC-0021 A2.3 needs, because index rows carry `idx:<CODE>` keys instead of FIGIs and cannot use `market:quote:<FIGI>` + `mkt.session_ref`. Producer: `sentinel-host` `MarketService` (control op `market.index_snapshot`), routed by `fetch_dataset_arrow` in `src-tauri` (`commands/market.rs`). `mkt.bars_sparse` for `WEI.CASH` is served by the same producer with exactly its frozen columns.
>
> **Amendment A4 (2026-12-09, SPEC-0021 A3 — monitors batch A):** three dataset ids are appended to the §4.8.4 registry, and `mkt.index_snapshot` gains a key and two columns; nothing else changes.
> - **`mkt.movers`** (key `MOST.<universe>`), **`mkt.heatmap`** (key `IDX.<INDEX>`) and **`mkt.grid_bars`** (key `GRID.<universe>`): producer `sentinel-host` `ScreenerService` / `BarsService` (control ops `market.movers`, `market.heatmap`, `market.bars`), routed by `src-tauri` `commands/market.rs`. Their columns and the `sentinel.status` schema metadata are listed in SPEC-0021 A3.2.
> - **`mkt.index_snapshot`** also serves key `GLCO.DEFAULT` (commodity front months, `cmd:<ROOT>`) and appends nullable `ma_50 f64?` and `ma_200 f64?`.
>
> **Amendment A5 (2026-12-09, SPEC-0021 A4 — monitors batch B):** four dataset ids are appended to the §4.8.4 registry, and the catalog grows by two commands (85 with batch A's `GRID`).
> - **`crypto.snapshot`** (key `CRYP.DEFAULT`): one row per coin/perp with state, reason, last, index/mark price, funding (rate, interval, 8h, APR), open interest, UTC-day open, previous close, 24 h range, `known_at_ns`, `refreshing`. **`news.sources`** (key channel or `*`): per-feed health (`provider`, `channel`, `state`, `reason`, `personal_use`, `last_ok_ns`, `items`, `refreshing`). **`cb.metrics`** (key `BCB`|`FED`|`ECB`): `key`, `label`, `value?`, `unit`, `date?`, `source?`, `reason?`, `known_at_ns?`, `instrument`, `refreshing`. **`cb.forecasts`** (bank): `row`, `year i16`, `value?`, `projection`, `source?`. Producer: `sentinel-host` (`market.crypto_snapshot`, `news.backlog`, `cb.snapshot`), routed by `src-tauri/src/commands/monitors.rs`, which also serves `crypto.bars`, `crypto.session_ref`, `news.backlog`, `cb.decisions` and `cb.calendar` with their frozen columns. `news.backlog` moves from DEMO to served.
> - **Catalog.** `CRYP` (Derivatives/FX/Crypto/Perps) and `CENB` (Market surveillance & macro) join the canonical list (83 → 85 after batch A's `GRID`); `CRYP`, `TOP` and `CENB` are promoted to Implemented; `N` stays Planned. `CENB` keeps AI class Never.
>
> **Amendment A6 (2026-12-09, equities batch C):** seven dataset ids are appended to the §4.8.4 registry and two Desktop-only control ops to SHP1; the catalog is unchanged (85).
> - **`eq.analyst`**, **`eq.estimates`**, **`eq.earnings`**, **`eq.dividends`**, **`eq.holders`**, **`eq.short`** (key: the panel's FIGI; params `ticker`, `exchange` of the US or B3 listing) and **`eq.screen`** (key `EQS.US`|`EQS.BR`; params `sector`, `mcap_min/max`, `pe_min/max`, `div_yield_min`, `chg_min/max`, `volume_min`, `sort`, `desc`, `limit`). Producer: `sentinel-host` `EquityService` (ops `equity.summary`, `equity.screen`), routed by `src-tauri/src/commands/equity.rs`. Multi-shape datasets carry a `kind` column; state rides `sentinel.status` as for the monitors.
> - **Sources.** Personal use only: Yahoo quote summary (one request per listing serves every section; B3 via `.SA`) and its dividend events, and the TradingView scanner universe for `EQS`. brapi and CVM are not used for these sections. Dividends are stored as traded (later splits reversed). Past-quarter EPS estimates are the source's own record of the consensus at the time, never today's consensus. `SI` on a non-US listing answers `NOT_COVERED` without a request.
> - **UI.** The `widgets/equities` pack mounts `ANR`, `EE`, `EEG`, `ERN`, `DVD`/`DIV`, `HDS`/`OWN`, `SI` on the panel's linked security and `EQS` as a global panel; an `EQS` row links its listing to the panel group (`resolveIdentity` → `onNavigateSymbol`), since the shell does not provide `openFunction`. These eight codes are promoted to Implemented. `RA`, `KPI`, `CF`, `EM`, `EVT` and `STAT` stay Planned.
>
> **Amendment A7 (2026-12-09, SPEC-0021 A6 — markets batch D):** C2 is served for intraday intervals, and one dataset id is appended to the §4.8.4 registry.
> - **C2.** `fetch_ohlcv_arrow` serves `interval` `1m`|`5m`|`15m` when the query carries the additive `listing?: {ticker, exchange}` (`OhlcvArrowArgs` gains optional `interval`, `ticker`, `exchange`): host op `market.intraday`, personal-use Yahoo, D1 listing check, display-only (never stored), `sentinel.status` with `forming`. Any other intraday interval, or a query without a listing, keeps the `not_ready` `fetch_ohlcv_arrow.interval` rejection. Daily behaviour is unchanged.
> - **`rates.curves`** (keys `GC.US`|`GC.BR`|`WIRP.US`|`WIRP.BR`): see SPEC-0021 A6.2.
>
> **Amendment A8 (2026-12-09, core navigation batch F):** five Desktop-only control ops are appended to SHP1 and one storage migration; no dataset id, no catalog change (85).
> - **Ops.** `app.info` (catalog with status, scope and aliases; optional embedded `docs/CHANGELOG.md`), `app.settings` (reads, and writes `personal_use_sources_enabled` to `host.toml`), `user.state` (`get`/`put`/`delete`/`list` JSON values by namespace and key, value ≤ 1 MiB, ≤ 2,000 keys per namespace, namespace `alerts` reserved), `alerts.manage` (`list`/`put`/`delete`/`rearm`, ≤ 200 alerts) and `security.search` (identity resolve, plus Yahoo search under personal use). The desktop reaches them through one allow-listed `host_utility_call` command (with `provider.list_status`). Storage migration `0004_user_state` adds the `user_state` table (C4 user state now lives in the host).
> - **Alerts.** The host evaluates armed alerts every 60 s from the personal-use Yahoo quote batch it already serves; without personal use they are kept and report `NO_SOURCE`. A trigger fires once (re-arm to reuse). The main window announces it as an in-app toast and, when granted, a WebView notification (no Tauri notification plugin in this build).
> - **Settings.** The personal-use switch applies after a data host restart (services are built at boot); SET says so and its **Restart data host** applies it in place: `host_restart` now stops a ready host gracefully and spawns it again (before, it only revived a faulted host). Theme and density are fixed in this build and shown read-only.
> - **UI.** `widgets/nav` mounts `HELP`, `CMD`, `CHANGE`, `SET`, `CONNECT`, `AL`, `NOTE`, `CALC` (pure TS) and `SECF`. `WS` stays the shell's launchpad-controls panel and gains a Workspaces menu (named snapshots in `user.state` ns `ws.layouts`). The shell now provides `ctx.openFunction` (C3) by running the command line. These ten codes are promoted to Implemented. `ENT` (entitlements) stays Planned: it needs a licensing model.

> **Amendment A8 (2026-12-09, equities batch H):** eight dataset ids are appended to the §4.8.4 registry; no new control op (`equity.summary` gains the sections `model` and `events`, `equity.screen` the optional `groups` and `focus` fields, all serde-default); the catalog is unchanged (85).
> - **Stored data** (served by `src-tauri/src/commands/storage.rs`, key: the panel's FIGI): **`cf.filings`** (every stored filing of the issuer, newest first: `vintage_id`, `form`, `source`, period, `known_at_utc` and basis, `facts`, `amendment`), **`cf.view`** and **`ra.ratios`** (params `freq`, `periods`; the `fa_statement` long form with units `%`, `x`, `price`), **`kpi.summary`** (`group`, `metric_id`, `label`, `value`, `unit`, `basis`, `known_at_utc`, `formula`, `note`) and **`stat.returns`** (one `window` row per 1M…MAX plus `split_like` rows). Kernels live in `sentinel-core` (`fundamentals::analytics`, `returns`). Ratios use the latest known values (as restated); valuation multiples are point in time: the last close strictly before the day the source first published a period (its stored `source_known_at` when earlier than `known_at`, so a history captured in one go is not priced at the capture day), with only the figures published then; which facts are visible is still decided by `known_at` (D3). Closes are raw: split-like jumps are left out of the statistics and listed, and KPI withholds its per-share multiples after such a jump. B3 issuers have no cover-page share count, so market-value multiples show `—`.
> - **Host data** (`EquityService`): **`eq.model`** (`EM`: reported quarters/years with the consensus recorded before each report, then today's `0q`/`+1q`/`0y`/`+1y` estimates), **`eq.events`** (`EVT`: earnings window, ex/payment dates, dividend and split history from Yahoo, personal use, merged with the stored filings; filings show even with personal use off) and **`eq.sectors`** (`GICS`, key `GICS.US`|`GICS.BR`, param `focus`: sector and industry aggregates of the TradingView scanner universe).
> - **Deviations.** The catalog names `CF` "Company filings": it shows the filings list plus a cash-flow view. `RA` ("Research analytics") is ratio analysis over time. `GICS` is not GICS-licensed: the tree is the screener's own taxonomy, labelled "Screener taxonomy (TradingView), not GICS". `EVT` has no shareholder meetings (CVM IPE and SEC proxy dates are not stored). `SPLC` is skipped: no free supply-chain source exists (SPEC-0022 needs a 10-K major-customer extraction pipeline). `CF`, `RA`, `KPI`, `STAT`, `EM`, `EVT` and `GICS` are promoted to Implemented; `SPLC` stays Planned.
> - **Dating.** `cf.filings` also carries `source_known_at_utc`; the CF list shows the earlier of it and `known_at_utc` as Published and the capture as Stored when later, so a history captured in one go is not shown as published on the capture day. The UI allowlist (`SERVED_DATASETS`, `ipc/arrow_client.ts`) gains the eight ids.

> **Amendment A9 (2026-12-10, PersonalBB parity catalog):** the catalog grows from 85 to **216** codes for PersonalBB parity (owner decision 2026-12-10; plan `docs/plan/2026-12-10-personalbb-parity-batches.md`, audit `docs/research/2026-12-10-personalbb-parity.md`). No dataset id, no control op, no status change.
> - **Codes.** 131 codes join as `Planned`, in the 7 existing domains (no new domain): Core & Navigation 12 → 23, Equities & Fundamentals 18 → 44, Charting & Quant Stats 11 → 34, Market Surveillance & Macro 15 → 49, Derivatives, FX & Crypto/Perps 11 → 28, News, Events & Predictions 10 → 19, SQuant & AI Cockpit 8 → 19. Each is appended at the end of its domain group in `commands.rs`, `registry.rs`, the `sentinel_cmd` macro list, `catalog.ts` (with a one-line `description`) and the dashboard's `legacy.py`. Two PersonalBB names are taken by other Sentinel functions and are renamed: PersonalBB `G` (saved-chart library) is `GLIB`, PersonalBB `CALC` (macro formula workbench) is `FORM`. The KRNS AI agents are not added. No alias is added (13 aliases, unchanged). Two asset-class sets are added: `INDEX` (`IDX`, `ETF`) and `BND_ONLY` (`BND`).
> - **Search.** The SPEC-0020 A1 ranking is unchanged; with `OWNN` in the catalog, `own` lists `OWNN` (code prefix, 898) before `HDS` (alias `OWN`, 850), as `g` lists `GARCH` before an alias `G`. A complete line `AAPL OWN` still parses to `HDS`.

> **Amendment A10 (2026-12-10, parity batch I — shell and tools):** five Desktop-only control ops are appended to SHP1; no dataset id, no storage migration, no catalog change (216).
> - **Ops.** `fields.catalog` (static field dictionary in `sentinel_core::tools`, accent-insensitive search, each field mapped to the Sentinel function that shows it), `market.clock` (local time, phase and next open/close of the core exchange calendars), `snapshot.manage` (`list`/`put`/`get`/`verify`/`delete`/`export`: a captured panel table stored in `user.state` ns `snapshots` — reserved, not writable through `user.state` — as a canonical JSON document with its SHA-256; ≤ 500 snapshots, ≤ 128 columns, ≤ 50,000 rows), `table.export` (`write`/`list`: CSV or TSV, UTF-8 with BOM, cells starting `= + @` or a non-numeric `-` are prefixed `'`, into `<data_root>/exports`) and `prices.import` (`list`/`run`: reads a B3 `COTAHIST_*.ZIP|TXT` file the owner put in `<data_root>/import`, cash market lots only, through the ingest filters; dates already stored are never replaced). All five pass through `host_utility_call`.
> - **C4 host-backed.** The shell now hands widgets `ctx.userState` on a live host (not in demo, not on the mock path): the batch F `user.state` store, writing through to the old localStorage key and copying a localStorage value to the host the first time a key is read. QM lists (`qm.lists`), chart drawings and the other C4 values are host-owned from here; WL manages the same `qm.lists` documents.
> - **UI.** `widgets/tools` mounts `FAV` (ns `fav`), `RTN` (ns `routines`: command lines and `WAIT n` ≤ 60 s, run through the shell's command line; name or alias), `SNAP`, `CLOCK` (ns `clock`), `IMPORT`, `XL`, `FLDS`, `GLIB` (ns `chart.library`: the chart's command line), `WL` and `MKT` (`mkt.index_snapshot` keys `WEI.CASH` and `GLCO.DEFAULT`). The ten codes are promoted to Implemented.
> - **Deviations.** `XL` has no Excel formula builder: PersonalBB's `WEBSERVICE` formulas call a local HTTP API Sentinel does not run (Rule S4); XL writes Excel-ready files and copies tab-separated text instead. `CLOCK` shows no weather (no weather source in Sentinel). `IMPORT` never downloads (B3's terms forbid automated download); it reads only the import folder. `FAV` hotkeys are the digits 1–9 inside the panel (no global chord, to avoid clashes with the shell's keys). `MKT` has no rates row yet (`rates.curves` stays in GC/WIRP). SNAP and XL capture a panel's own CSV export when it has one, else its table text; a panel with no table cannot be captured.

> **Amendment A11 (2026-12-10, parity batch M — company profile and ownership):** one Desktop-only control op is appended to SHP1 (`company.data`, ControlOp 52); no dataset id, no storage migration, no catalog change (216).
> - **Op.** `company.data {kind, symbols, params, as_of}` answers `{kind, refreshing, source, title, facts, notes, tables}`; tables are typed columns (`text`, `num`, `int`, `money`, `pct`, `mult`, `date`, `bool`) capped at 8 tables × 1,000 rows × 40 columns (Rule S3). Views are host display references kept in memory (6 h, 64 keys; never persisted); raw CVM FCA/FRE archives are kept per year for a day. Rule D3: `known_at` is the capture and an answer captured after `as_of` is withheld.
> - **Sources.** brapi v2 (BYOK): `FDMT`, `COMP` (same-sector peers by market-cap closeness), `SEGM` (company / compare / activities), `OWNN` (network and market controllers), `INS`, `FHLD`. CVM open data: the CVM section of `HDS` (FRE 15.1–15.3 controllers, 5%+ holders, free float) and `MGMT` (FRE 7.3, 7.4, 8.2). `RELS` (FCA securities + brapi prices + the PersonalBB ADR map), `IDS` (FCA, GLEIF, OpenFIGI, SEC CIK when the SEC contact is set), `CNPJ` (BrasilAPI mirror of the Receita registry). No personal-use source. No CPF is ever kept: the FRE parser never reads the column and BrasilAPI partner numbers are kept for legal entities only.
> - **UI.** `widgets/company` mounts the ten panels; HDS adds the CVM section below the source's holders for a B3 listing. `FDMT`, `COMP`, `SEGM`, `OWNN`, `MGMT`, `INS`, `FHLD`, `RELS`, `IDS`, `CNPJ` are promoted to Implemented.
> - **Deviations.** `FH` stays Planned (PersonalBB's highlights come from FactSet, which Sentinel has no licence for). `FHLDU` stays Planned (SEC N-PORT needs a bulk quarterly dataset ingest). `COMP` and `FDMT` have no portfolio source yet (typed tickers only). `CNPJ` answers numeric CNPJs only until BrasilAPI serves alphanumeric ones.

> **Amendment (2026-12-10, parity batch O — valuation; number assigned at merge):** no new op. `company.data` gains the kinds `wacc`, `dcf`, `dcfmc`, `ffld`, `score`, `ernm`, `est`, `modl` and its parameter cap rises from 8 to 24 (DCF overrides). No dataset id, no storage migration, no catalog change.
> - **Maths.** All valuation maths is pure Rust in `sentinel-core::valuation` (WACC/CAPM, FCFF DCF with stub period and mid-year discounting, Gordon or exit-multiple terminal value, residual income and DDM for banks and insurers, bisection reverse DCF, seeded Monte Carlo, Piotroski F, Altman Z / Z''-EMS, Beneish M, event volatility); the host feeds it, the panels only draw the answer (Rule S4).
> - **Sources.** brapi v2 (BYOK): annual and quarterly CVM statements with `filingDate` as the point-in-time date (Rule D3), quote, statistics, analyst targets, weekly history against `^BVSP` (OLS beta), DI1 curve (rf) and option chains (ERNM straddle). User-recorded estimates live in `user_state` ns `estimates`, append-only (revisions name the row they supersede; removals are tombstones). An EST surprise uses only the revision dated strictly before the filing date. No personal-use source.
> - **UI.** `widgets/company` mounts the eight panels with override boxes; FFLD draws a football field, DCFMC a histogram, EST an entry form that writes through `user.state`. `WACC`, `DCF`, `DCFMC`, `FFLD`, `SCORE`, `ERNM`, `EST`, `MODL` are promoted to Implemented.
> - **Deviations.** B3 issuers only (statements come from brapi's CVM data). `KPI_EXT` stays Planned (needs the SPEC-0013 document-extraction pipeline). Piotroski F7 (no new shares) is reported as not computed because the source has no share-issuance line. ERNM's next release date is estimated (+364 days from the matching filing) unless typed. EST/MODL show the user's own and named houses' estimates, never a market consensus.

---

## 1. Goal

Expand the closed workspace for Waves 3–6 and freeze the Wave 3 core contracts in one sequential change:

- rename our quantitative module crate `sentinel-bquant` → **`sentinel-squant`** and the `BQuantAiCockpit` command domain → **`SQuantAiCockpit`** ("SQuant & AI Cockpit"), with catalog parity intact on both the Rust and the TypeScript side;
- scaffold the empty `sentinel-llm`, `sentinel-extract` and `sentinel-mcp` crates as workspace members;
- encode their Rule S1 layer rows in `tools/check_deps.py`, with self-test cases that prove each forbidden edge is rejected;
- add to `sentinel-core` the venue-native instrument keys, PERP/PM topics, stream payloads, envelope validation, per-topic freshness policy, canonical Arrow schemas and builders, recorder partitioning and the object-safe `DataHubSink` that SPEC-0006 and SPEC-0007 consume;
- land the desktop identity-resolution hook so a live identity resolution never creates an undo entry.

When complete, `main` has 9 workspace members, `check_deps.py` passes on the real graph and on 30 synthetic self-test cases, the 82 commands are intact, `cargo deny check` is unchanged, and every SPEC-0006/SPEC-0007 "consumed from SPEC-0011" item exists on `main` with the exact signature given in §4.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths listed below, inside an isolated Git Worktree. Touching any unlisted file is a blocking violation.

### Authorized Paths (Closed List)

**Workspace root**
- `Cargo.toml` *(only `[workspace] members` and the internal entries of `[workspace.dependencies]`; §4.1, §4.2)*

**Crate move (`git mv`, history preserved)**
- `crates/sentinel-bquant/**` → `crates/sentinel-squant/**` *(the whole directory, in one `git mv`)*
  - `crates/sentinel-squant/AGENTS.md`: moved **byte-identical**; its text is edited later by the Architect only.
  - `crates/sentinel-squant/Cargo.toml`: package `name` and `description` only.
  - `crates/sentinel-squant/src/lib.rs`: crate doc heading, `CRATE_ID` literal, doc text.

**New skeleton crates**
- `crates/sentinel-llm/Cargo.toml`, `crates/sentinel-llm/src/lib.rs`
- `crates/sentinel-extract/Cargo.toml`, `crates/sentinel-extract/src/lib.rs`
- `crates/sentinel-mcp/Cargo.toml`, `crates/sentinel-mcp/src/lib.rs`, `crates/sentinel-mcp/src/main.rs`, `crates/sentinel-mcp/tests/bin_smoke.rs`

**Core (`sentinel-core`)**
- `crates/sentinel-core/src/datahub.rs`
- `crates/sentinel-core/src/freshness.rs`
- `crates/sentinel-core/src/error.rs` *(one new variant, §4.4.7)*
- `crates/sentinel-core/src/commands.rs`
- `crates/sentinel-core/src/registry.rs`
- `crates/sentinel-core/src/command_status.rs` *(new)*
- `crates/sentinel-core/src/corporate_actions.rs` *(the `as_of_day` floor fix and its regression test only)*
- `crates/sentinel-core/src/lib.rs`
- `crates/sentinel-core/sentinel-cmd-macro/src/lib.rs` *(the 8 `QNT…JRNL` domain rows only)*
- `crates/sentinel-core/benches/core_bench.rs` *(new bench functions only; existing ones unchanged)*

**Comment / literal-only rename edits outside the moved crate**
- `crates/sentinel-storage/Cargo.toml` *(the S1 comment line only)*
- `crates/sentinel-providers/Cargo.toml` *(the S1 comment line only; no dependency change)*
- `crates/sentinel-providers/tests/wiring.rs` *(the `banned` list literal only, §4.1)*

**Tooling**
- `tools/check_deps.py`

**Desktop**
- `apps/desktop/src-tauri/Cargo.toml` *(the `sentinel-bquant` dependency line and the S1 comment only)*
- `apps/desktop/src-tauri/src/lib.rs` *(`sentinel_squant::CRATE_ID` and the `health_snapshot` test literal only)*
- `apps/desktop/src/command-bar/catalog.ts`, `apps/desktop/src/command-bar/parser.ts` *(rename only, §4.1)*
- `apps/desktop/src/registry/contracts.ts`, `apps/desktop/src/registry/bootstrap.ts`
- `apps/desktop/src/shell/Shell.ts`, `apps/desktop/src/shell/layout.ts`, `apps/desktop/src/shell/PanelView.ts`
- `apps/desktop/src/__tests__/catalog-parity.test.ts` *(the single token `"BQ"` → `"SQ"` in the `abbrev` array; nothing else)*
- `apps/desktop/src/__tests__/identity-hook.test.ts` *(new)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, every `crates/*/AGENTS.md` and `apps/*/AGENTS.md` **content** *(the only allowed operation is the byte-identical `git mv` of `crates/sentinel-bquant/AGENTS.md`)*
- `Cargo.lock` *(never committed by the implementer; R8)*, `deny.toml`, `rust-toolchain.toml`, `.github/**`
- `crates/sentinel-core/Cargo.toml`, `crates/sentinel-core/sentinel-cmd-macro/Cargo.toml` *(no new dependency)*
- every other file under `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**` (including `src/stream/**`, owned by SPEC-0007)
- `apps/desktop/src/ipc/**` *(SPEC-0006)*, every other file under `apps/desktop/src-tauri/**` *(SPEC-0006)*, `apps/desktop/{package.json,package-lock.json,tsconfig.json,index.html}`, `apps/desktop/src/{main.ts,styles,telemetry,widgets}/**`, every other file under `apps/desktop/src/__tests__/**`, `apps/desktop/src/command-bar/**` except the two files above, `apps/desktop/src/registry/mock-datahub.ts`, `apps/desktop/src/shell/FreshnessBadge.ts`
- `tools/sentinel_progress.py`, `tools/dashboard/**`, `tools/tests/**` *(SPEC-0019, merged; dashboard label fix is an Architect edit, R9)*
- `python/**`, `docs/**`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

Each item below is routed to its owner. None may be implemented here.

- **DataHub broker, watchdog, ring buffer, `SNF1` frames, tauri-specta bindings, `src/ipc/**`** — `SPEC-0006`. This Spec adds no `tauri-specta`/`specta` dependency; it only makes `check_deps.py` allow them for the desktop (§4.3).
- **Streaming connectors, WebSocket supervisor and recorder** — `SPEC-0007` (`crates/sentinel-providers/src/stream/**`).
- **Gap G1 (human ADR):** the out-of-process host / composition-root process (a new top-level path outside the closed workspace map) and the cross-process ingest protocol into the desktop DataHub, including bridging vault secrets into `SecretString` / `KalshiCredentials` and injecting `RecorderConfig::parquet_root`. Without it, SPEC-0007 producers never reach the desktop, because S1 forbids the desktop from linking providers. `DataHubSink` + `SinkPublisher` (§4.4.3) are the core seams G1 will use.
- **Storage amendments (SPEC-0003 A2 lineage):**
  - `AnalyticalStore::query_corporate_actions(&self, figi: &Figi, as_of: jiff::Timestamp) -> Result<Vec<CorporateActionEvent>, StorageError>`, reading the existing corporate-actions Parquet with `known_at <= as_of`. Until it lands, SPEC-0006 `fetch_ohlcv_arrow` returns `IpcError::AdjustmentUnavailable` for `SplitAdjusted`/`TotalReturn`.
  - *(optional)* `StateStore::list_secret_metadata(&self) -> Result<Vec<SecretMetadata>, StorageError>`, readable without unlocking the vault (no ciphertext read). Without it, `list_byok_metadata` returns `VaultLocked` in Wave 3.
  - *(future)* an instrument / vendor-ticker mapping table in SQLite and a `sentinel_core::EntityResolver` implementation (e.g. `StateStore` behind `Arc<dyn EntityResolver + Send + Sync>`). In Wave 3 only canonical FIGI input resolves, and no FIGI is ever invented.
  - **SA-5** (requested by SPEC-0014): a read-only API over the `stream_*` datasets under `parquet_root`, using the §4.4.6 schemas and filtering `received_at_ns <= as_of` (e.g. `query_prediction_book(key, as_of, depth)`). Storage never writes `stream_*` datasets.
- **Providers amendment (later):** the SPEC-0004 reviewer follow-ups (token-bucket tolerance `cell.of(1) * capacity`, a per-call maximum `Retry-After` wait, FRED query path filtering with `is_visible_as_of`, 503 + `Retry-After` applying a block) and optional POST support in `HttpGateway`.
- **Architect governance edits (implementers may not make them):**
  - `/AGENTS.md`: BQuant → SQuant wording, the closed workspace map (§2) gains `crates/sentinel-squant`, `sentinel-llm`, `sentinel-extract`, `sentinel-mcp`; D1 and S4 record that `VenueInstrumentKey` is the sanctioned canonical key for PERP/PM.
  - `crates/sentinel-providers/AGENTS.md`: the same D1 note, plus "Hyperliquid snapshot resync comes from WebSocket `l2Book` full snapshots (its info API is POST-only)".
  - `crates/sentinel-squant/AGENTS.md` text, `/CLAUDE.md` subsystem list (`crates/sentinel-bquant/AGENTS.md` → `crates/sentinel-squant/AGENTS.md`).
  - Spec headers: confirm that only Opus 5.5 / Gemini 4 Neon routing remains in the `SPEC-0005` and `SPEC-0009` headers (`SPEC-0006` and `SPEC-0007` are already done).
  - *(Applied 2026-12-07 in the spec set; listed for traceability.)* `SPEC-0006` A2: 11 topic forms, the broker calls `MarketTickEnvelope::validate()` and tracks `sequence` per `(topic, source_provider)`, the ring buffer uses the §4.4.5 builders, and the watchdog's `data_age` / `silence` are defined (§4.4.1 note).
  - *(Applied 2026-12-07 in the spec set; listed for traceability.)* `SPEC-0007` A2: a healthy but quiet stream publishes `Status(StreamState::Live)` keepalives (at most one per topic per 10 s) so the DataHub silence clock does not fire (§4.4.3), and a periodic local `BookSnapshot` carries the venue time of the newest frame on its connection.
  - The dashboard domain label (R9) and any command-status promotion (§4.4.9).
- **Frozen desktop contract gap (SPEC-0005 A2):** `WidgetMountContext` has only `canonicalFigi?: string`. A future widget Spec must request `instrumentKey?: string` for PERP/PM widgets through a `contracts.ts` amendment. Mapping `FreshnessMeta.updatedAtUtc` from `envelope.received_at_ns` and `sourceProvider` from `source_provider` is SPEC-0006's job.
- **Any new external crate, any `deny.toml` change, any command-status promotion, any Python package.**

---

## 4. Contracts & Types

### 4.1 BQuant → SQuant Rename (our module only)

Mentions of Bloomberg's product in `docs/architecture/**` are untouched (Architect, separately). `BQuantError`, `bquant_scratch` and the `bq.` Python API do not exist in code on `main`; the rule "rename everywhere" applies to any occurrence and is proven by the §6 grep gate.

| Path | Exact change |
|---|---|
| `crates/sentinel-bquant/` | `git mv crates/sentinel-bquant crates/sentinel-squant` (one command; `AGENTS.md` moves byte-identical, `R100`). |
| `crates/sentinel-squant/Cargo.toml` | `name = "sentinel-squant"`; `description = "Sentinel SQuant: Rust-supervised uv Python worker pool and Arrow IPC bridge."` The S1 comment line reads: depends ONLY on `sentinel-core`; never on providers, storage, llm, extract, mcp, tauri, HTTP clients or DB drivers. |
| `crates/sentinel-squant/src/lib.rs` | `//! # sentinel-squant`; `pub const CRATE_ID: &str = "sentinel-squant";`; doc text "Sentinel SQuant". The `depends_only_on_core` test stays. |
| `Cargo.toml` (root) | `members`: `"crates/sentinel-squant"` replaces `"crates/sentinel-bquant"`; `[workspace.dependencies]`: `sentinel-squant = { path = "crates/sentinel-squant" }` replaces the bquant line (plus §4.2 entries). |
| `crates/sentinel-core/src/commands.rs` | `Domain::BQuantAiCockpit` → `Domain::SQuantAiCockpit`; `name()` → `"SQuant & AI Cockpit"`; `ident()` → `"SQuantAiCockpit"`; `use Domain::{SQuantAiCockpit as SQ, …}` and the 8 `entry(…, BQ, …)` rows → `SQ`; comment `// 7. SQuant & AI Cockpit (8)`; `ParsedCommand::Dot` doc → "SQuant `.CMD` widget command". |
| `crates/sentinel-core/sentinel-cmd-macro/src/lib.rs` | the 8 rows `("QNT" … "JRNL", "BQuantAiCockpit")` → `"SQuantAiCockpit"`. The macro therefore rejects `domain = "BQuantAiCockpit"` by construction. |
| `crates/sentinel-core/src/registry.rs` | the 8 `#[sentinel_cmd(code = "QNT"…"JRNL", domain = "SQuantAiCockpit", status = "Planned")]` attributes; module doc updated for §4.4.9. |
| `crates/sentinel-core/src/lib.rs` | the mismatching-domain `compile_fail` doc example uses `domain = "SQuantAiCockpit"`. |
| `crates/sentinel-storage/Cargo.toml`, `crates/sentinel-providers/Cargo.toml` | S1 comment: `bquant` → `squant` (and list `llm`, `extract`, `mcp` among the forbidden). |
| `crates/sentinel-providers/tests/wiring.rs` | `banned` = `["sentinel-storage", "sentinel-squant", "sentinel-mcp", "sentinel-extract", "sentinel-llm", "tauri", "chrono"]`. |
| `apps/desktop/src-tauri/Cargo.toml` | `sentinel-squant.workspace = true`; comment: the UI layer may depend on core, storage and squant only, never on providers, llm, extract, mcp or direct HTTP/WS clients. |
| `apps/desktop/src-tauri/src/lib.rs` | `sentinel_squant::CRATE_ID`; test literal `["sentinel-core", "sentinel-storage", "sentinel-squant"]`. Nothing else (SPEC-0006 owns this file afterwards). |
| `apps/desktop/src/command-bar/catalog.ts` | `DOMAINS[6] = "SQuant & AI Cockpit"`; QNT row title `"SQuant Studio"`, keywords `"jupyter notebook marimo python quant squant query backtest"`; WIDGETS row title `"SQuant apps"` (keywords unchanged). |
| `apps/desktop/src/command-bar/parser.ts` | header comment: `` `.CMD` (SQuant) ``. |
| `apps/desktop/src/__tests__/catalog-parity.test.ts` | `abbrev` array: `"BQ"` → `"SQ"` (follows the Rust import alias). |

### 4.2 Skeleton Crates

Each skeleton inherits `version`, `edition`, `rust-version` and `publish` from the workspace, sets `[lints] workspace = true`, and depends **only** on `sentinel-core` (the minimal S1-legal edge; the owning Spec adds its other allowed edges). No external dependency. Root `[workspace.dependencies]` gains internal path entries for every internal crate so later Specs can use `{ workspace = true }` without editing the root manifest:

```toml
sentinel-core = { path = "crates/sentinel-core" }
sentinel-storage = { path = "crates/sentinel-storage" }
sentinel-providers = { path = "crates/sentinel-providers" }
sentinel-squant = { path = "crates/sentinel-squant" }
sentinel-llm = { path = "crates/sentinel-llm" }
sentinel-extract = { path = "crates/sentinel-extract" }
sentinel-mcp = { path = "crates/sentinel-mcp" }
```

| Crate | Owner Spec | Targets | S1 comment in `Cargo.toml` |
|---|---|---|---|
| `crates/sentinel-llm` | SPEC-0012 | lib | may depend on core, providers; never storage, squant, extract, mcp, desktop, tauri, DB drivers |
| `crates/sentinel-extract` | SPEC-0013 | lib | may depend on core, storage, providers, llm, squant; never desktop, mcp, tauri/UI crates |
| `crates/sentinel-mcp` | SPEC-0014 | lib + `[[bin]] name = "sentinel-mcp", path = "src/main.rs"` | may depend on core, storage; never providers, squant, llm, extract, desktop, UI crates, HTTP clients or servers |

`src/lib.rs` of each skeleton (shown for `sentinel-llm`; the other two differ only in names and doc text):

```rust
//! # sentinel-llm
//!
//! Multi-provider LLM gateway (BYOK). `SPEC-0011` only scaffolds the crate boundary;
//! `SPEC-0012` fills it. Rule S1 edges are audited by `tools/check_deps.py`.
#![forbid(unsafe_code)]

/// Stable identifier of this layer.
pub const CRATE_ID: &str = "sentinel-llm";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_links_core() {
        assert_eq!(super::CRATE_ID, "sentinel-llm");
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
```

`crates/sentinel-mcp/src/main.rs` prints nothing (Rule S5: no `println!`):

```rust
//! `sentinel-mcp` stdio server binary. Skeleton: `SPEC-0014` implements the server.
#![forbid(unsafe_code)]

fn main() -> Result<(), std::convert::Infallible> {
    Ok(())
}
```

`crates/sentinel-mcp/tests/bin_smoke.rs` runs `env!("CARGO_BIN_EXE_sentinel-mcp")` with `std::process::Command::output()` and asserts exit status success, empty stdout and empty stderr.

### 4.3 `tools/check_deps.py` — Rule S1 Rows

Python 3 stdlib only. The module docstring table is updated to the 9 rows below.

```python
WORKSPACE_CRATES = frozenset({
    "sentinel-core", "sentinel-cmd-macro", "sentinel-storage", "sentinel-providers",
    "sentinel-squant", "sentinel-llm", "sentinel-extract", "sentinel-mcp", "sentinel-desktop",
})
HTTP_CLIENTS = frozenset({"reqwest", "hyper", "ureq"})
HTTP_SERVERS = frozenset({"axum", "actix-web", "warp", "tiny_http", "poem", "salvo"})
WS_CLIENTS = frozenset({"tokio-tungstenite", "tungstenite"})
DB_DRIVERS = frozenset({"duckdb", "rusqlite"})
UI_CRATES = frozenset({"tauri", "tauri-build", "tauri-specta", "wry", "tao"})

RULES: dict[str, Rule] = {
    "sentinel-core": Rule(frozenset({"sentinel-cmd-macro"}), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-cmd-macro": Rule(frozenset(), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-storage": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS),
    "sentinel-providers": Rule(frozenset({"sentinel-core"}), UI_CRATES),
    "sentinel-squant": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-llm": Rule(frozenset({"sentinel-core", "sentinel-providers"}), UI_CRATES | DB_DRIVERS),
    "sentinel-extract": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm", "sentinel-squant"}),
        UI_CRATES,
    ),
    "sentinel-mcp": Rule(frozenset({"sentinel-core", "sentinel-storage"}), UI_CRATES | HTTP_CLIENTS | HTTP_SERVERS),
    "sentinel-desktop": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-squant"}),
        HTTP_CLIENTS | WS_CLIENTS,
    ),
}
```

- **Internal edges are closed-world:** `forbidden_internal(crate) = WORKSPACE_CRATES − allowed − {crate}` (unchanged), so the desktop forbids `sentinel-providers`, `sentinel-llm`, `sentinel-extract` and `sentinel-mcp` directly and transitively. `UI_CRATES` stay **allowed** for the desktop, so SPEC-0006's `tauri-specta`, `specta` and `specta-typescript` pass.
- **`WS_CLIENTS` on the desktop** makes SPEC-0006 §7 ("zero `tokio-tungstenite`") verifiable by the gate. The pre-flight audit found no tungstenite crate in the desktop graph (`cargo tree -p sentinel-desktop -i …`); the real-workspace run is the arbiter, and a failure there is reported, never worked around by weakening the row.
- **Closed-map self-test helper:** `_fake_metadata(graph, extra_members=())` accepts extra names to mark as workspace members even when they have no `RULES` entry, so case 29 can prove that a leftover `sentinel-bquant` member fails `check_direct` with "not a recognised workspace member (closed map)".
- **`TRANSITIVE_OK` tightened (SPEC-0002 review debt):** the node-level exemption is replaced by an **edge-level** rule. In the transitive pass, an edge `X → sentinel-cmd-macro` is legal only when `X` is `sentinel-core`; every other edge into the macro crate is reported as `[transitive] <member> reaches sentinel-cmd-macro via <path> (only sentinel-core may)`. The check inspects edges, not first-visit parents, so a second path is never masked.
- The real-workspace run prints `CHECK_DEPS_OK 9 workspace members satisfy Rule S1 (direct + transitive)`. A member that is missing from `RULES` (e.g. a leftover `sentinel-bquant`) still fails as "not a recognised workspace member (closed map)".

**Self-test (`--self-test`) — exactly these 30 cases**, printing `CHECK_DEPS_SELF_TEST_OK 30 cases`. The `clean` graph is: core→[cmd-macro]; cmd-macro→[]; storage→[core]; providers→[core, reqwest]; squant→[core]; llm→[core, providers]; extract→[core, storage, providers, llm, squant]; mcp→[core, storage]; desktop→[core, storage, squant, tauri, tauri-specta, specta, specta-typescript]; reqwest→[hyper]; hyper, tauri, tauri-specta, specta, specta-typescript→[].

| # | Case | Expect violation |
|---|---|---|
| 1 | clean graph passes | no |
| 2 | core → storage inversion | yes |
| 3 | core → tauri | yes |
| 4 | core → macro allowed but core → storage still fails | yes |
| 5 | macro → core inversion | yes |
| 6 | macro → reqwest | yes |
| 7 | storage → macro (direct) | yes |
| 8 | desktop → providers | yes |
| 9 | desktop → reqwest | yes |
| 10 | desktop reaches providers transitively (storage → providers) | yes |
| 11 | squant reaches hyper transitively (squant → shim → hyper) | yes |
| 12 | providers → storage | yes |
| 13 | mcp → providers | yes |
| 14 | mcp → llm | yes |
| 15 | mcp → reqwest | yes |
| 16 | mcp reaches hyper transitively (mcp → shim → hyper) | yes |
| 17 | mcp → axum | yes |
| 18 | desktop → sentinel-mcp | yes |
| 19 | desktop → sentinel-llm | yes |
| 20 | squant → duckdb | yes |
| 21 | desktop → sentinel-extract | yes |
| 22 | desktop reaches sentinel-llm transitively (squant → llm) | yes |
| 23 | desktop → tokio-tungstenite | yes |
| 24 | llm → storage | yes |
| 25 | llm → rusqlite | yes |
| 26 | extract → tauri | yes |
| 27 | squant → storage | yes |
| 28 | storage reaches cmd-macro through a non-core shim (storage → shim → cmd-macro) | yes |
| 29 | legacy `sentinel-bquant` marked as a workspace member via `extra_members` (closed map) | yes |
| 30 | desktop with tauri-specta + specta + specta-typescript only (explicit allow) | no |

### 4.4 Core Contracts (`crates/sentinel-core`)

All items below are binding names consumed by SPEC-0006 and SPEC-0007 (whose §4.0 is reproduced exactly). Every new type derives at least `Debug, Clone, PartialEq`; identifier types also derive `Eq, Hash, PartialOrd, Ord`; fieldless enums derive `Copy, Eq, Hash`. No new type implements `serde::Serialize`/`Deserialize` (DataHub payloads travel as Arrow, Rule S3). No `.unwrap()`, `.expect()`, `panic!`, `println!` or `dbg!` in non-test code.

#### 4.4.1 Freshness (`src/freshness.rs`)

`FreshnessBadge::from_age`, `LIVE_MAX` (60 s, exclusive) and `DELAYED_SHORT_MAX` (20 min, inclusive) are unchanged.

```rust
impl FreshnessBadge {
    /// Stream-silence threshold shared by the SPEC-0006 watchdog and the SPEC-0007 supervisor.
    pub const STREAM_SILENCE_STALE_AFTER: Duration = Duration::from_secs(30);
    /// Live(0) < DelayedShort(1) < DelayedEod(2) < Stale(3).
    #[must_use] pub const fn severity(self) -> u8;
    /// The more severe of the two badges (ties keep `self`).
    #[must_use] pub const fn worst(self, other: Self) -> Self;
}

/// Per-topic freshness policy (Rule D5). Age semantics and stream-silence semantics are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FreshnessPolicy {
    pub live_max: Duration,                     // Live iff data_age < live_max
    pub delayed_short_max: Duration,            // DelayedShort iff live_max <= data_age <= delayed_short_max
    pub silence_stale_after: Option<Duration>,  // Stale iff silence > this (None = no silence rule)
    pub is_eod: bool,                           // always DelayedEod unless the silence rule fires
}

impl FreshnessPolicy {
    /// 60 s / 20 min / Some(30 s) / false.
    pub const STREAMING: Self;
    /// 60 s / 20 min / None / false.
    pub const POLLED: Self;
    /// 60 s / 20 min / None / true.
    pub const END_OF_DAY: Self;

    /// 1. `silence_stale_after = Some(l)` and `silence = Some(s)` with `s > l` → `Stale`.
    /// 2. Otherwise: `is_eod` → `DelayedEod`; `data_age < live_max` → `Live`;
    ///    `data_age <= delayed_short_max` → `DelayedShort`; else `Stale`.
    #[must_use]
    pub fn classify(&self, data_age: Duration, silence: Option<Duration>) -> FreshnessBadge;

    /// `live_max > 0`, `live_max <= delayed_short_max`, and `silence_stale_after != Some(0)`;
    /// otherwise `CoreError::InvalidTopicPolicy`.
    pub fn validate(&self) -> Result<(), CoreError>;
}
```

The three constants are written in terms of `FreshnessBadge::LIVE_MAX`, `DELAYED_SHORT_MAX` and `STREAM_SILENCE_STALE_AFTER`. Core only classifies the two durations. Their meaning in the DataHub is fixed by SPEC-0006 §4.2.4: `data_age` is the delivery delay of the last data payload (`received_at_ns − timestamp_ns`, floored at 0), and `silence` is the time since the last receipt of any envelope of the topic, `Status` included. **Invariant (tested):** for each of the three constants, whenever the silence rule does not fire, `classify(age, silence) == FreshnessBadge::from_age(age, is_eod)` at the ages `{0, 59, 60, 1200, 1201, 2_592_000}` s.

#### 4.4.2 Venue-Native Instrument Keys and Topics (`src/datahub.rs`)

```rust
/// Venue-native symbol: 1..=128 bytes of [A-Za-z0-9._:@/-], case preserved, no whitespace.
pub struct VenueSymbol(String);
impl VenueSymbol {
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError>;   // CoreError::InvalidIdentifier { kind: "VenueSymbol", .. }
    #[must_use] pub fn as_str(&self) -> &str;
}
impl fmt::Display for VenueSymbol { /* the symbol verbatim */ }

/// Canonical key for asset classes with no FIGI coverage (PERP, PM). This is the sanctioned
/// Rule D1 canonical identity for those classes; raw vendor tickers of FIGI-covered classes
/// are still rejected by the `market:*` topics.
pub struct VenueInstrumentKey { pub venue: ProviderId, pub symbol: VenueSymbol }
impl VenueInstrumentKey { #[must_use] pub const fn new(venue: ProviderId, symbol: VenueSymbol) -> Self; }
impl fmt::Display for VenueInstrumentKey { /* "<venue>:<symbol>" */ }
impl FromStr for VenueInstrumentKey { type Err = CoreError; /* split at the FIRST ':'; the symbol may contain ':' (Hyperliquid "dex:" names) */ }

pub enum InstrumentKey { Figi(Figi), Venue(VenueInstrumentKey) }
impl fmt::Display for InstrumentKey { /* Figi → the 12-char FIGI; Venue → "<venue>:<symbol>" */ }
impl FromStr for InstrumentKey { type Err = CoreError; /* contains ':' → Venue, else Figi::parse */ }
impl From<Figi> for InstrumentKey;
impl From<VenueInstrumentKey> for InstrumentKey;
```

`DataHubTopic` (11 forms; the 6 unchanged variants keep their exact strings):

| Variant | String form | Key |
|---|---|---|
| `MarketQuote(Figi)`, `MarketBook(Figi)`, `MarketTrade(Figi)` | `market:{quote,book,trade}:<FIGI>` | FIGI only (unchanged) |
| `MacroPit(SeriesId)` | `macro:pit:<SERIES>` | unchanged |
| `NewsStream(NewsChannel)` | `news:stream:<CHANNEL>` | unchanged |
| `ProviderHealth(ProviderId)` | `provider:health:<PROVIDER_ID>` | unchanged |
| `PredictionBook(VenueInstrumentKey)` | `prediction:book:<venue>:<symbol>` | **changed** (was `MarketId`) |
| `PredictionTrade(VenueInstrumentKey)` | `prediction:trade:<venue>:<symbol>` | new |
| `PerpBook(VenueInstrumentKey)` | `perp:book:<venue>:<symbol>` | new |
| `PerpTrade(VenueInstrumentKey)` | `perp:trade:<venue>:<symbol>` | new (liquidations included) |
| `PerpStats(VenueInstrumentKey)` | `perp:stats:<venue>:<symbol>` | new (mark/index/OI/funding) |

```rust
impl DataHubTopic {
    /// Perp* → Some(AssetClass::Perp); Prediction* → Some(AssetClass::Pm); every other topic → None.
    #[must_use] pub const fn asset_class(&self) -> Option<AssetClass>;
}
```

The existing core test string `prediction:book:KXFED-25DEC` becomes `prediction:book:kalshi:KXFED-25DEC`. `MarketId` stays a validated, re-exported type that no topic uses (R3).

#### 4.4.3 Payloads, Envelope Validation and the Object-Safe Sink (`src/datahub.rs`)

```rust
pub struct BookLevel { pub price: f64, pub size: f64 }                      // also Copy
pub struct OrderBookSnapshot {
    pub instrument: InstrumentKey,
    pub timestamp_ns: i64,          // venue event time, UTC ns
    pub sequence: u64,              // venue sequence (0 when the venue has none)
    pub bids: Vec<BookLevel>,       // best first (strictly descending price)
    pub asks: Vec<BookLevel>,       // best first (strictly ascending price)
}
// CHANGED: `figi: Figi` -> `instrument: InstrumentKey`; other fields unchanged (size == 0.0 removes).
pub struct OrderBookDelta { pub instrument: InstrumentKey, pub timestamp_ns: i64, pub sequence: u64,
                            pub side: BookSide, pub price: f64, pub size: f64 }
impl BookSide { #[must_use] pub const fn code(self) -> u8 }                // Bid 0, Ask 1
pub enum TradeSide { Buy, Sell, Unknown }                                   // aggressor side
impl TradeSide { #[must_use] pub const fn code(self) -> u8 }               // Buy 0, Sell 1, Unknown 2
pub struct TradeTick {
    pub instrument: InstrumentKey, pub timestamp_ns: i64,
    pub price: f64,                 // per base unit (perps) / probability 0..=1 (PM) / per share (EQ)
    pub size: f64,                  // base-asset units (perps) / contracts (PM) / shares (EQ)
    pub aggressor: TradeSide, pub is_liquidation: bool, pub trade_id: Option<String>,
}
pub struct FundingRate { pub raw_rate: f64, pub interval_secs: u32, pub rate_8h: f64, pub apr: f64,
                         pub next_funding_ns: Option<i64> }                 // also Copy
impl FundingRate {
    /// rate_8h = raw * 28_800 / interval_secs ; apr = raw * 31_536_000 / interval_secs (simple, 365 d).
    /// `CoreError::InvalidPayload` on interval_secs == 0 or a non-finite raw_rate.
    pub fn normalize(raw_rate: f64, interval_secs: u32, next_funding_ns: Option<i64>) -> Result<Self, CoreError>;
}
pub struct PerpStatsUpdate { pub instrument: VenueInstrumentKey, pub timestamp_ns: i64,
    pub mark_price: Option<f64>, pub index_price: Option<f64>,
    pub open_interest_base: Option<f64>, pub funding: Option<FundingRate> }
pub enum StreamState { Live, Stale, Resyncing, Closed }
impl StreamState { #[must_use] pub const fn code(self) -> u8 }             // Live 0, Stale 1, Resyncing 2, Closed 3
/// Status-only update. Its badge travels in `envelope.freshness`. A `Status` envelope counts as a
/// receipt for the DataHub silence clock but never changes the data age (SPEC-0006 §4.2.4); producers
/// send `Status(Live)` keepalives on quiet topics (SPEC-0007 §4.1).
pub struct StreamStatusUpdate { pub instrument: InstrumentKey, pub state: StreamState, pub silent_for_ms: u64 }

#[non_exhaustive]                   // consumers outside core keep a wildcard arm
pub enum MarketTickPayload {
    Quote(QuoteSnapshot),           // unchanged (FIGI-keyed)
    BookDelta(OrderBookDelta),
    BookSnapshot(OrderBookSnapshot),
    Trade(TradeTick),
    PerpStats(PerpStatsUpdate),
    Status(StreamStatusUpdate),
}
```

`MarketTickEnvelope` keeps its fields. Doc comments become binding: `sequence` is stamped **by the producer** per `(source_provider, topic)`, strictly increasing, never reset by a reconnect or resync; `received_at_ns` is the local capture instant (first capture, the stream analogue of `known_at`); venue event time lives in the payload's `timestamp_ns`.

```rust
impl MarketTickEnvelope {
    /// Topic family ↔ payload kind and topic key ↔ payload instrument (table below);
    /// mismatch → `CoreError::InvalidTopic(<topic Display>)`. Value checks → `CoreError::InvalidPayload`.
    pub fn validate(&self) -> Result<(), CoreError>;
}
```

| Topic | Accepted payloads (instrument must equal the topic key) |
|---|---|
| `MarketQuote(f)` | `Quote` (`figi == f`), `Status` (`Figi(f)`) |
| `MarketBook(f)` | `BookDelta`, `BookSnapshot`, `Status` — all `Figi(f)` |
| `MarketTrade(f)` | `Trade`, `Status` — `Figi(f)` |
| `PredictionBook(k)`, `PerpBook(k)` | `BookDelta`, `BookSnapshot`, `Status` — all `Venue(k)` |
| `PredictionTrade(k)`, `PerpTrade(k)` | `Trade`, `Status` — `Venue(k)` |
| `PerpStats(k)` | `PerpStats` (`instrument == k`), `Status` (`Venue(k)`) |
| `MacroPit`, `NewsStream`, `ProviderHealth` | none (no `MarketTickPayload` is valid on them) |

Value checks (`InvalidPayload`; the reason names the field, never a value): every `f64` and every `Some(f64)` is finite; book and trade sizes are `>= 0.0`; snapshot level sizes are `> 0.0`; snapshot bids are strictly descending and asks strictly ascending by price; on `Prediction*` topics every book/trade price is within `0.0..=1.0`. Sequence monotonicity is stateful and stays with the broker (SPEC-0006).

```rust
/// Object-safe, non-async producer port (`Arc<dyn DataHubSink>` is legal in a composition root).
/// Implementations MUST NOT block or await, MUST call `envelope.validate()`, and return
/// `CoreError::Provider` when the hub is closed or the topic ring rejects the envelope.
pub trait DataHubSink: Send + Sync {
    fn try_publish(&self, envelope: MarketTickEnvelope) -> Result<(), CoreError>;
}

/// Adapts a `dyn DataHubSink` to the generic `DataHubPublisher` (returns `std::future::Ready`),
/// so producers generic over `P: DataHubPublisher` (SPEC-0007) can run against a sink (gap G1).
#[derive(Clone)]
pub struct SinkPublisher(pub Arc<dyn DataHubSink>);
impl DataHubPublisher for SinkPublisher { /* std::future::ready(self.0.try_publish(envelope)) */ }
```

A compile-time item (`const _: Option<&dyn DataHubSink> = None;`) proves object safety. `DataHubPublisher` and `DataHubSubscriber` are unchanged.

#### 4.4.4 Topic Policy (`src/datahub.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopicPolicy {
    pub coalesce_window_ms: u16,
    pub ring_capacity: usize,
    /// On overflow drop the oldest entry. `false` on book topics means overflow forces a
    /// resync (SPEC-0006), never a silent coalesce.
    pub drop_oldest: bool,
    pub freshness: FreshnessPolicy,                 // NEW
}
impl TopicPolicy {
    /// ring_capacity > 0 and `freshness.validate()`.
    pub fn validate(&self) -> Result<(), CoreError>;
    /// The single default table shared by SPEC-0006, SPEC-0007 and SPEC-0014.
    #[must_use] pub fn for_topic(topic: &DataHubTopic) -> Self;
}
impl Default for TopicPolicy { /* == for_topic(MarketQuote): 16, 1024, true, STREAMING */ }
```

| Topic | `freshness` | `coalesce_window_ms` | `ring_capacity` | `drop_oldest` |
|---|---|---|---|---|
| `MarketQuote`, `MarketTrade` | `STREAMING` | 16 | 1024 | true |
| `MarketBook`, `PredictionBook`, `PerpBook` | `STREAMING` | 16 | 4096 | **false** |
| `PredictionTrade`, `PerpTrade` | `STREAMING` | 16 | 1024 | true |
| `PerpStats` | `STREAMING` | 16 | 256 | true |
| `MacroPit` | `END_OF_DAY` | 0 | 64 | true |
| `NewsStream` | `POLLED` | 0 | 256 | true |
| `ProviderHealth` | `POLLED` | 0 | 16 | true |

The SPEC-0002 test literal in `topic_policy_defaults_and_validation` gains `freshness: FreshnessPolicy::POLLED`.

#### 4.4.5 DataHub Frame Schemas and `AnalyticalBatch` Builders (`src/datahub.rs`)

Every time column is `Int64` UTC ns; `instrument_key` is `Utf8` holding `InstrumentKey` `Display`; columns are non-nullable unless marked `?`. `ohlcv_arrow_schema()`, `macro_pit_arrow_schema()` and `quote_snapshot_arrow_schema()` are unchanged.

| Function | Columns |
|---|---|
| `orderbook_delta_arrow_schema()` *(changed: `figi` → `instrument_key`)* | `instrument_key`, `timestamp_ns`, `sequence: UInt64`, `side: UInt8` (0 bid, 1 ask), `price: Float64`, `size: Float64` |
| `orderbook_snapshot_arrow_schema()` | `instrument_key`, `timestamp_ns`, `sequence: UInt64`, `side: UInt8`, `level: UInt16` (0 = best), `price: Float64`, `size: Float64` |
| `trade_tick_arrow_schema()` | `instrument_key`, `timestamp_ns`, `price: Float64`, `size: Float64`, `aggressor: UInt8` (0 buy, 1 sell, 2 unknown), `is_liquidation: Boolean`, `trade_id: Utf8?` |
| `perp_stats_arrow_schema()` | `instrument_key`, `timestamp_ns`, `mark_price: Float64?`, `index_price: Float64?`, `open_interest_base: Float64?`, `funding_raw_rate: Float64?`, `funding_interval_secs: UInt32?`, `funding_rate_8h: Float64?`, `funding_apr: Float64?`, `next_funding_ns: Int64?` |
| `stream_status_arrow_schema()` | `instrument_key`, `state: UInt8` (0 live, 1 stale, 2 resyncing, 3 closed), `silent_for_ms: UInt64` |

```rust
impl AnalyticalBatch {
    pub fn from_quotes(quotes: &[QuoteSnapshot]) -> Result<Self, CoreError>;
    pub fn from_book_deltas(deltas: &[OrderBookDelta]) -> Result<Self, CoreError>;
    /// Bids then asks, `level` 0 = best; > 65_535 levels per side → `CoreError::InvalidPayload`.
    pub fn from_book_snapshot(snapshot: &OrderBookSnapshot) -> Result<Self, CoreError>;
    pub fn from_trades(trades: &[TradeTick]) -> Result<Self, CoreError>;
    pub fn from_perp_stats(updates: &[PerpStatsUpdate]) -> Result<Self, CoreError>;
    pub fn from_stream_status(updates: &[StreamStatusUpdate]) -> Result<Self, CoreError>;
    /// Inverse of `from_ohlcv`: the batch's field names and types must equal `ohlcv_arrow_schema()`
    /// and no column may contain nulls, else `CoreError::Arrow`. Bit-exact round trip.
    pub fn to_ohlcv_bars(&self) -> Result<Vec<RawOhlcvBar>, CoreError>;
}
```

Builders pre-size every column, reuse one cached `SchemaRef` per schema (as `from_ohlcv` does), and format each `instrument_key` once per run of equal consecutive keys (no per-row `Display` for single-instrument batches). Each builder's output schema equals its schema function exactly. `AnalyticalBatch` stays non-serializable (compile-time guard unchanged).

#### 4.4.6 Recorder Partitioning and Frozen Segment Schemas (`src/datahub.rs`)

```rust
pub enum StreamDataset { BookSnapshots, BookDeltas, Trades, PerpStats }
impl StreamDataset {
    pub const ALL: [Self; 4];
    /// "stream_book_snapshots" | "stream_book_deltas" | "stream_trades" | "stream_perp_stats"
    #[must_use] pub const fn dir_name(self) -> &'static str;
    /// The matching `stream_*_arrow_schema()`.
    #[must_use] pub fn arrow_schema(self) -> Schema;
}
/// <parquet_root>/<dataset>/asset_class=<CODE>/venue=<provider_id>/date=<YYYY-MM-DD>  (UTC date,
/// rendered by `jiff::civil::Date`'s ISO 8601 `Display`). Exactly 4 components below the root;
/// `ProviderId` admits only [a-z0-9_-], so no component can be `..` or contain a separator.
#[must_use]
pub fn stream_partition_path(parquet_root: &Path, dataset: StreamDataset, asset_class: AssetClass,
                             venue: &ProviderId, utc_date: jiff::civil::Date) -> PathBuf;
```

`parquet_partition_path` (`asset_class=/region=/year=`) is unchanged; storage keeps using it and the recorder never does. Frozen segment schemas (exactly SPEC-0007 §4.0.4):

| Function | Columns |
|---|---|
| `stream_book_snapshot_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64`, `sequence: UInt64`, `side: UInt8`, `level: UInt16`, `price: Float64`, `size: Float64` |
| `stream_book_delta_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64` (base snapshot), `sequence: UInt64`, `side: UInt8`, `price: Float64`, `size: Float64` (0 removes) |
| `stream_trade_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `price: Float64`, `size: Float64`, `aggressor: UInt8`, `is_liquidation: Boolean`, `trade_id: Utf8?` |
| `stream_perp_stats_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `mark_price: Float64?`, `index_price: Float64?`, `open_interest_base: Float64?`, `funding_raw_rate: Float64?`, `funding_interval_secs: UInt32?`, `funding_rate_8h: Float64?`, `funding_apr: Float64?`, `next_funding_ns: Int64?` |

**Invariant (tested):** removing `received_at_ns` (and `snapshot_id` for the book schemas) from a `stream_*` schema yields exactly the matching §4.4.5 DataHub schema.

#### 4.4.7 Error (`src/error.rs`)

One new variant; no existing variant changes (no exhaustive `CoreError` match exists outside core):

```rust
/// A DataHub payload violated a value invariant (non-finite number, ordering, PM range, ...).
#[error("invalid datahub payload: {0}")]
InvalidPayload(String),
```

#### 4.4.8 `ParsedCommand::invoked_code` (`src/commands.rs`, TS parity)

`ParsedCommand::Security` and `ParsedCommand::Global` gain `invoked_code: String`: the command token exactly as typed, ASCII upper-cased, alias preserved (identical to the TS parser's `invokedCode`). Example: `AAPL OWN` → `command.code == "HDS"`, `invoked_code == "OWN"`. This lets SPEC-0006 `parse_and_resolve_command` return both `commandCode` and `invokedCode`. `Dot` and `Copilot` are unchanged.

#### 4.4.9 Command Status Table (`src/command_status.rs`, new)

```rust
//! Single Architect-owned command-status table. Implementers never edit it; after a widget or
//! backend Spec merges, the Architect promotes its commands here in one commit.
use crate::commands::CommandStatus;

/// Commands whose status differs from `Planned`, sorted by code, each code at most once.
/// Empty at SPEC-0011 and after Wave 3 (SPEC-0006/0007 promote nothing).
pub const PROMOTIONS: &[(&str, CommandStatus)] = &[];

/// Status of a canonical code (`Planned` when absent). Const, allocation-free.
#[must_use]
pub const fn status_of(code: &str) -> CommandStatus;
```

- `commands.rs` `entry()` takes its status from `crate::command_status::status_of(code)` instead of hard-coding `Planned`, so `CANONICAL_COMMANDS` reads the table.
- The `#[sentinel_cmd(status = "...")]` attribute literals in `registry.rs` stay, because the progress dashboard scans them and this Spec cannot touch the dashboard (R9). The existing test `registry_has_82_unique_codes_matching_the_catalog` turns any drift into a test failure.
- **Promotion procedure (documented in the `registry.rs` module doc):** one Architect commit that changes exactly two coupled lines, the `PROMOTIONS` row and the matching attribute literal. Once the dashboard reads `command_status.rs`, a later Architect amendment may drop the attribute's `status` and make it truly one line.
- Tests: every `PROMOTIONS` code is canonical, unique and sorted, and none is `Planned`; for all 82 codes, `REGISTERED[i].status == status_of(code).as_str()`. The SPEC-0001 test `every_command_starts_planned` becomes `every_command_status_comes_from_the_table`.

#### 4.4.10 Corporate-Action Cutoff Fix (`src/corporate_actions.rs`, SPEC-0002 review debt)

`build_schedule` computes `as_of_day` with flooring semantics: `secs = as_of_date.as_second() - i64::from(as_of_date.subsec_nanosecond() < 0)`, then `secs.div_euclid(86_400)`. `Timestamp::as_second()` truncates toward zero, so the old code mapped the last second before 1970-01-01 to day 0. Regression test: with `as_of = 1969-12-31T23:59:59.5Z`, an ex-date `1970-01-01` split is **not** applied; with `as_of = 1970-01-01T00:00:00Z` it is.

#### 4.4.11 Crate-Root Re-Exports (`src/lib.rs`)

`pub mod command_status;` is added. The `datahub` and `freshness` re-exports become exactly:

```rust
pub use datahub::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, orderbook_delta_arrow_schema,
    orderbook_snapshot_arrow_schema, parquet_partition_path, perp_stats_arrow_schema,
    quote_snapshot_arrow_schema, stream_book_delta_arrow_schema, stream_book_snapshot_arrow_schema,
    stream_partition_path, stream_perp_stats_arrow_schema, stream_status_arrow_schema,
    stream_trade_arrow_schema, trade_tick_arrow_schema, AnalyticalBatch, AssetClass, BookLevel,
    BookSide, DataHubPublisher, DataHubSink, DataHubSubscriber, DataHubTopic, FundingRate,
    InstrumentKey, MarketId, MarketTickEnvelope, MarketTickPayload, NewsChannel, OrderBookDelta,
    OrderBookSnapshot, PerpStatsUpdate, QuoteSnapshot, SinkPublisher, StreamDataset, StreamState,
    StreamStatusUpdate, SubscriptionId, TopicPolicy, TradeSide, TradeTick, VenueInstrumentKey,
    VenueSymbol, ARROW_ONLY_ROW_THRESHOLD,
};
pub use freshness::{FreshnessBadge, FreshnessPolicy};
```

### 4.5 Desktop Identity-Resolution Hook (D1; no undo entry) and SPEC-0005 Follow-Ups

**`registry/contracts.ts` (additive only; existing shapes untouched):**

```ts
export interface IdentityQuery { readonly symbol: string; readonly exchange?: string; readonly assetClass?: string; }
export interface CanonicalIdentity {
  readonly figi: string;
  readonly symbolDisplay: string;
  readonly exchange?: string;
  readonly assetClass?: string;
  readonly resolution: 'canonical_input' | 'deterministic_verified';
}
export type ResolveIdentityFn = (query: IdentityQuery) => Promise<CanonicalIdentity | undefined>;
```

These names do not clash with `command-bar/dispatcher.ts` `ResolvedIdentity` (the synchronous mock-path resolver, unchanged).

**`registry/bootstrap.ts`:**

```ts
export function pickIdentityResolver(modules: ModuleMap): ResolveIdentityFn | undefined;
export interface Registry { /* existing fields */ resolveIdentity?: ResolveIdentityFn; }
```

- `pickIdentityResolver` reads the optional `resolveIdentity` export of `../ipc/index.ts`. An absent export is **silent**. A present non-function export logs one `log.warn("ipc module resolveIdentity export is not a function; identity resolution disabled", { module })` and is ignored.
- `buildRegistry` calls it **only** when a real DataHub was picked (`usingMockDataHub === false`) and sets the property only when defined (`exactOptionalPropertyTypes`). The existing `"registry bootstrapped"` log call and its fields are unchanged, so existing registry tests pass unchanged.
- **Widget-pack discovery (Architect A1, UI 2.0 — 2026-12-07).** Change the widget glob from `import.meta.glob("../widgets/index.ts", { eager: true })` to `import.meta.glob(["../widgets/index.ts", "../widgets/*/index.ts"], { eager: true })`. Parallel widget Specs (`SPEC-0008` `widgets/core/`, `SPEC-0021` `widgets/monitors/`, `SPEC-0022` `widgets/analytics/`, `SPEC-0023` `widgets/rms/`, `SPEC-0024` `widgets/port/`) then each own their own `index.ts` and never edit a shared file. `pickWidgetRegistrations` concatenates the `WIDGET_REGISTRATIONS` arrays of every matched module in ascending path order (deterministic). A code claimed by two registrations keeps the first one and logs one `log.warn("duplicate widget code ignored", { code, module })`. A module without a valid `WIDGET_REGISTRATIONS` array keeps the existing warning behaviour. No packs exist today, so the observable boot behaviour is unchanged.

**`shell/Shell.ts` — `executeInput` live path:**
- The signature stays synchronous: `executeInput(line: string): string | undefined`. The mock path (`mockIdentityResolver`) is unchanged.
- On the live path (`usingMockDataHub === false`), the panel opens **unresolved** through `layout.openPanel(...)`, which pushes the only undo entry. If the parsed line is a security command and `registry.resolveIdentity` is defined, the Shell starts a detached resolution with `{ symbol, exchange?, assetClass? }` from the parsed line. When it settles, the Shell calls `layout.applyResolvedIdentity(panelId, symbol, identity)`.
- A rejected promise or an `undefined` result changes nothing. Rejections are logged as `log.warn("identity resolution failed", { panel })`; the symbol and the command text are never logged (S5).
- A test seam `whenIdentityResolved(): Promise<void>` resolves once every in-flight resolution has settled.

**`shell/layout.ts`:**

```ts
export interface PanelIdentity { readonly symbol: string; readonly figi: string; readonly exchange?: string; readonly assetClass?: string; }
/** Applies a live resolution WITHOUT pushUndo(). No-op (false) if the panel is gone or its symbol changed. */
applyResolvedIdentity(panelId: string, expectedSymbol: string, identity: CanonicalIdentity): boolean;
```

- `applyResolvedIdentity` sets `symbol = identity.symbolDisplay`, `figi`, and `exchange`/`assetClass` from the identity, falling back to the panel's typed values when the identity omits them. For a non-`None` group it records the full identity in `groupSymbols` and propagates it to every member. It then calls `notify()`. It **never** calls `pushUndo()`.
- **`layout.ts:515` fix (SPEC-0005 reviewer):** the private `applyIdentity(panel, identity: PanelIdentity)` takes the full identity. It sets `symbol`, `figi`, `exchange` and `assetClass` exactly from it (deleting an absent optional field), so a navigated symbol no longer keeps the exchange and asset class of the originally typed line. Freshness resets to pending iff `symbol` or `figi` changed (D5, unchanged rule). `groupSymbols` stores `PanelIdentity`, and `propagate`, `setGroup`, `setSymbol` and `openPanel` pass full identities. `setSymbol(id, figi, symbol)` keeps its public signature (a navigation carries no exchange or asset class).

**`shell/PanelView.ts:152` fix (SPEC-0005 reviewer):** `unmountCurrent()` keeps the generation bump before `unmount()`, wraps `old?.unmount()` in `try/catch`, and on a throw logs `log.warn("widget unmount threw; remount continues", { panel, commandCode })` through `getLogger`. The error message is not logged. The remount then proceeds.

**New test file `src/__tests__/identity-hook.test.ts`** covers every bullet above (§7). No other existing test file changes, except the one-token parity edit (§4.1).

### 4.6 Audit Request Reconciliation (traceability)

| Requested by | Request | Delivered here |
|---|---|---|
| SPEC-0006 audit | `FreshnessPolicy { live_max, delayed_short_max, silence_stale_after, is_eod }` + `STREAMING`/`POLLED`/`END_OF_DAY` + `classify` | As requested (§4.4.1), plus `validate()` |
| SPEC-0006 audit | `FreshnessBadge::severity` / `worst` | As requested (§4.4.1) |
| SPEC-0006 audit | `TopicPolicy.freshness` + `TopicPolicy::for_topic` default table | As requested, extended to the 4 new PERP/PM topics (§4.4.4) |
| SPEC-0006 audit | `Trade(TradePrint)`, `PredictionBook(PredictionBookDelta)`, status-only `Status` | `Trade(TradeTick)`, `BookSnapshot`/`BookDelta` keyed by `InstrumentKey::Venue`, `Status(StreamStatusUpdate)` (R1) |
| SPEC-0006 audit | `trade_print_arrow_schema()`, `prediction_book_arrow_schema()` | `trade_tick_arrow_schema()`, `orderbook_snapshot_arrow_schema()` + renamed `orderbook_delta_arrow_schema()` (R2) |
| SPEC-0006 audit | `MarketTickPayload` `#[non_exhaustive]` | As requested |
| SPEC-0006 audit | `AnalyticalBatch::to_ohlcv_bars`, `from_quotes`, `from_book_deltas` (+ trade/prediction builders) | As requested, plus `from_book_snapshot`, `from_trades`, `from_perp_stats`, `from_stream_status` (§4.4.5) |
| SPEC-0006 audit | object-safe `DataHubSink` | As requested, plus the `SinkPublisher` adapter (§4.4.3) |
| SPEC-0006 audit | crate-root re-exports (`SubscriptionId`, `MarketId`, `NewsChannel`, `BookSide`, `ARROW_ONLY_ROW_THRESHOLD`, new types) | §4.4.11 |
| SPEC-0006 audit (optional) | `invoked_code` on `ParsedCommand::{Security, Global}` | Delivered (§4.4.8) |
| SPEC-0006 audit | identity hook shapes, bootstrap discovery, no-undo apply, `layout.ts:515`, `PanelView.ts:152` | §4.5 |
| SPEC-0006 audit | `check_deps.py` allows `tauri-specta`/`specta` for the desktop, forbids providers/llm/extract/mcp/HTTP | §4.3 (UI crates allowed; `WS_CLIENTS` added) |
| SPEC-0007 audit | `VenueSymbol`, `VenueInstrumentKey`, `InstrumentKey` | As requested (§4.4.2) |
| SPEC-0007 audit | `PredictionBook(VenueInstrumentKey)` + `PredictionTrade`/`PerpBook`/`PerpTrade`/`PerpStats` + `asset_class()` | As requested; `MarketId` kept unused (R3) |
| SPEC-0007 audit | `BookLevel`, `OrderBookSnapshot`, `OrderBookDelta.instrument`, `TradeSide`, `TradeTick`, `FundingRate::normalize`, `PerpStatsUpdate`, `StreamState`, `StreamStatusUpdate`, extended payload enum | As requested (§4.4.3) |
| SPEC-0007 audit | `MarketTickEnvelope::validate` + `sequence`/`received_at_ns` semantics | As requested, plus value checks (§4.4.3) |
| SPEC-0007 audit | `FreshnessBadge::STREAM_SILENCE_STALE_AFTER` | As requested (§4.4.1) |
| SPEC-0007 audit | `StreamDataset`, `stream_partition_path`, four frozen `stream_*` schemas | As requested (§4.4.6) |
| SPEC-0007 audit | `orderbook_delta_arrow_schema` `figi` column: rename or document | Renamed to `instrument_key` (R2) |
| Wave 3 inputs | `command_status.rs` promotion table | §4.4.9 |
| SPEC-0002 review | `as_second()` truncation; `TRANSITIVE_OK` exemption | §4.4.10; edge-level macro rule (§4.3) |
| Routed elsewhere | storage amendments, SA-5, G1, providers follow-ups, governance edits, spec-header routing | §3 |

### 4.7 Rule Compliance Summary

- **S1:** core still imports zero workspace crates and no UI/HTTP/DB crate; the 9-row gate proves every layer edge. **S2/S5:** no panics, prints or secret/user-text logging in new code; `sentinel-mcp` prints nothing. **S3/D4:** new payloads have Arrow schemas and no serde. **S4/D1:** `market:*` topics stay FIGI-only; PERP/PM use `VenueInstrumentKey`; no FIGI is ever synthesized on the live path. **D2:** `DataHubSink`/`SinkPublisher` keep one pub/sub flow. **D3:** the cutoff floor fix; `received_at_ns` is first capture. **D5:** per-topic `FreshnessPolicy`, `worst()` composition. **S6:** zero new external crates; `deny.toml` untouched.

### 4.8 Wave 4 Pre-Flight Contracts (Amendment A2)

This section is spec text. It names, for every contract that a later Spec requested from "SPEC-0011 A2", the frozen shape and the unit or Spec that implements it. Nothing here changes what SPEC-0011 delivered in PR #5.

#### 4.8.1 Implementation units and order

| Unit | Content | Implemented by | Must be on `main` before |
|---|---|---|---|
| **A2-a** desktop contract types | C1–C5 types (§4.8.2), SPEC-0022 XS-2 `AnalyticsArrowQuery`, SPEC-0024 XS-1 `SquantOpArrowQuery`, `QuoteListDocV1` (§4.8.5), and the "not served yet" rejections in `src/ipc/arrow_client.ts` | one narrow SPEC-0011 A2 PR on `feat/spec-0011-a2a-wave4-contracts` | SPEC-0008 and SPEC-0021 branch (SPEC-0022, SPEC-0023 and SPEC-0024 come later). Its paths are disjoint from SPEC-0020 M2, so the two may run in parallel. |
| **A2-b** consolidated catalog and AI exposure | §4.8.6 | one SPEC-0011 A2 PR on `feat/spec-0011-a2b-catalog` | **Hard gate** for three Specs: SPEC-0012 (its pre-flight), SPEC-0022 (launch prerequisite P3) and SPEC-0023 (its §2 pre-flight gate lists the `RMS`/`IDEA`/`DOCS`/`TEAR` rows and the `NOTE`/`JRNL` change). **Soft** for SPEC-0021 only: it may branch before A2-b and reach `CRYP`, `GRID`, `BAS` and `CENB` through its pack harness until then (SPEC-0021 §4.0.3). Not needed by SPEC-0008: `DES`, `G`, `GIP`, `GIP5` and `QM` are already in the catalog. Planned to land before Wave 4 (SPEC-0020 §3, SPEC-0021 Q1). |
| **A2-c** news carriage | SPEC-0032 X-11 (§4.8.3) | one SPEC-0011 A2 PR, after SPEC-0032 N1 merges | SPEC-0026 X-26 publishes live news. Not on the Wave 4 screens path. |
| Architect governance commit (lands with A2-b) | the hard-coded "82" wording becomes count-neutral ("the canonical catalog", consistent with SPEC-0023 Q4), so it never needs editing again when the catalog grows. It applies to `/AGENTS.md` (§2 workspace map, line ~20), `crates/sentinel-core/AGENTS.md` (lines ~3 and ~31), and the `description` of `crates/sentinel-core/Cargo.toml` and `crates/sentinel-core/sentinel-cmd-macro/Cargo.toml` | the Tech Lead, in one owner-approved governance PR; never an implementer (AGENTS.md §5.3–5.4), and not this amendment | merged together with A2-b, so the governance text never disagrees with the catalog on `main` |
| Recorded, not implemented by A2 | SPEC-0007 X1 (`StreamDataset::TradeBars`; SPEC-0007 keeps `stream_trades` until then); SPEC-0007 A4 note N1 option (B), the replay API (open owner decision); a shell-level link bus (SPEC-0008 Q7, decided pack-local in v1, owner 2026-12-09) | a later amendment, when its owner decision or requester needs it | — |

Routing for every unit follows this Spec's header. Each PR follows the GitHub process above: a draft PR first, no `Cargo.lock` commit, and no repo-wide formatter.

#### 4.8.2 Widget contract items C1–C7

| Id | Frozen shape | Type lands in | Runtime provider (implements the behaviour) | While absent |
|---|---|---|---|---|
| C1 | `DatasetArrowQuery` (below); ids and schemas in §4.8.4 | A2-a | `fetch_dataset_arrow` and its `src/ipc` routing: the SPEC-0006 follow-up "reference & derived datasets serving Spec" (not yet commissioned). Data comes from the producers named in §4.8.4. | A2-a rejects `kind: 'dataset'` with `IpcError` `not_ready`, and packs fall back to their DEMO adapters (SPEC-0008 §4.6, condition (b)) |
| C2 | `OhlcvArrowQuery.interval?` (default `'1d'`) | A2-a | interval support in `fetch_ohlcv_arrow`: the same SPEC-0006 follow-up | A2-a rejects an `interval` other than absent or `'1d'` with `IpcError` `not_ready` (`component: 'fetch_ohlcv_arrow.interval'`). The SPEC-0008 DEMO adapter re-throws that one rejection (SPEC-0008 §4.6, A3.5), so `G` applies the SPEC-0008 §4.1 C2 fallback (`D`/`W`/`M` only) and `GIP` keeps its explicit DEMO history. SPEC-0021's 15 m sparkline queries keep demo service (SPEC-0021 A1.5). |
| C3 | `WidgetMountContext.openFunction?` | A2-a | shell wiring: a SPEC-0020 follow-up amendment (the shell belongs to SPEC-0020; not part of M2) | member absent; SPEC-0008 §4.1 C3 fallback |
| C4 | `WidgetMountContext.userState?` | A2-a | SQLite `StateStore` control commands: SPEC-0006 follow-up; shell wiring: SPEC-0020 follow-up | `localStorage` adapter (SPEC-0008 §4.1 C4) |
| C5 | `resolveIdentity?` (hands on `Registry.resolveIdentity`, §4.5), `openExternalUrl?` (https only), `requestMaximize?` | A2-a | shell wiring: SPEC-0020 follow-up. `openExternalUrl` also needs a host opener capability (SPEC-0006 follow-up). | SPEC-0008 §4.1 C5 fallbacks |
| C6 | news item Arrow schema (§4.8.3) | **SPEC-0032 §4.3**, milestone N1 (`news_item_arrow_schema()`); ownership moves from "SPEC-0011 A2" to SPEC-0032 (§4.8.8, conflict 1) | frame encoding for `news:stream:*` and the `news.backlog` endpoint: SPEC-0006 follow-up (SPEC-0032 X-06); DataHub carriage: A2-c | DEMO adapter (SPEC-0021 §4.2) |
| C7 | `paintSparkline(ctx, values, opts)` | SPEC-0020 M1 §4.12, **delivered** (PR #19; exported from `apps/desktop/src/ui/index.ts`) | — | — |

**A2-a, `registry/contracts.ts` (additive only):**

```ts
export type OhlcvInterval = '1m' | '5m' | '15m' | '30m' | '1h' | '4h' | '1d' | '1w' | '1mo';
export interface OhlcvArrowQuery { /* existing members unchanged */ readonly interval?: OhlcvInterval; }            // C2; absent = '1d'
export interface DatasetArrowQuery { readonly kind: 'dataset'; readonly dataset: string; readonly key: string;
  readonly params: Readonly<Record<string, string>>; readonly asOfUtc: string; }                                     // C1
export interface AnalyticsArrowQuery { readonly kind: 'analytics'; readonly op: string;
  readonly args: Readonly<Record<string, unknown>>; readonly asOfUtc: string; }                                      // SPEC-0022 XS-2 (§4.1 there)
export interface SquantOpArrowQuery { readonly kind: 'squant_op'; readonly op: string; readonly payloadJson: string; } // SPEC-0024 XS-1
export type ArrowQueryRequest = OhlcvArrowQuery | MacroPitArrowQuery | DatasetArrowQuery | AnalyticsArrowQuery | SquantOpArrowQuery;
export interface OpenFunctionTarget { readonly figi?: string; readonly symbolDisplay?: string; readonly modifier?: string; }
export interface UserStateStore {
  get(ns: string, key: string): Promise<string | undefined>;
  put(ns: string, key: string, json: string): Promise<void>;
  delete(ns: string, key: string): Promise<void>;
}
export interface WidgetMountContext {
  /* existing members unchanged */
  openFunction?(code: string, target?: OpenFunctionTarget): void;   // C3
  userState?: UserStateStore;                                        // C4 (SQLite StateStore)
  resolveIdentity?: ResolveIdentityFn;                               // C5
  openExternalUrl?(url: string): void;                               // C5, https only
  requestMaximize?(): void;                                          // C5
}
export interface QuoteListDocV1 {                                    // §4.8.5
  readonly v: 1; readonly name: string;
  readonly items: readonly { readonly figi: string; readonly symbol: string }[];
  readonly cols: readonly string[] | null;
}
```

- **Shapes.** Every shape is exactly what its requester wrote: SPEC-0008 §4.1 for C1–C5, SPEC-0022 §4.1 for XS-2 (including the `op` pattern, the 64 KiB `args` limit and the mandatory `asOfUtc`), and SPEC-0024 §4.12 for XS-1. `MacroPitArrowQuery`, `DataHubClient` and `WidgetRegistration` stay byte-identical.
- **Not-served rejections.**
  - In `src/ipc/arrow_client.ts`, the exhaustive `switch` gains the cases `dataset`, `analytics` and `squant_op`. Each rejects with an existing `IpcError` value (fix round 2026-12-09), not an `Error`:
    - `dataset` → `{ kind: 'not_ready', detail: { component: 'fetch_dataset_arrow' } }`;
    - `analytics` → `{ kind: 'not_ready', detail: { component: 'fetch_analytics_arrow' } }`;
    - `squant_op` → `{ kind: 'not_ready', detail: { component: 'squant_arrow' } }`.
  - The `ohlcv` case rejects with `{ kind: 'not_ready', detail: { component: 'fetch_ohlcv_arrow.interval' } }` when `interval` is present and not `'1d'`. With `interval` absent or `'1d'`, it sends exactly today's `fetch_ohlcv_arrow` arguments.
  - **Why `not_ready`.** It is the one kind that every existing demo rule already accepts:
    - SPEC-0008 §4.6 condition (b) lists `NotReady`, and SPEC-0021 §4.2 uses the same rule;
    - SPEC-0022 §4.1 switches to demo on `kind ∈ { unknown_op, dataset_unavailable, engine_unavailable, not_ready }`, and only `not_ready` of those exists in today's `IpcError`;
    - SPEC-0024's demo rule recognises neither form. So SPEC-0024 now requires the SPEC-0006 `squant_arrow` routing at pre-flight, not only the type (SPEC-0024 A2), and never sees this rejection.
  - The values carry no user data. The SPEC-0006 follow-ups replace these cases, and SPEC-0024 XS-1's `squant_arrow` mapping belongs to them too.
- **Mock DataHub.** `registry/mock-datahub.ts` is unchanged: it resolves a 0-byte buffer for every kind (SPEC-0022 XS-2).
- **Feature detection.** Packs detect C3–C5 by presence (`ctx.openFunction?.(…)`). They detect C1, C2, XS-1 and XS-2 by the rejections above. For C2 in SPEC-0008's charts, detection works because the DEMO adapter re-throws the interval rejection instead of serving demo bars (round 2).
- **C1 and `analytics` stay separate kinds.** This is SPEC-0022's default; its Q12 stays with the owner.

#### 4.8.3 C6 — news item schema and carriage

- **Schema.** The schema is SPEC-0032 §4.3. Columns 1–15 are SPEC-0021 §4.8 C6, column for column and in order: `id`, `published_ns`, `received_ns`, `source`, `source_class`, `headline`, `summary?`, `url?`, `tickers`, `figis`, `category`, `region?`, `sector?`, `lang`, `severity_hint?`. Columns 16–20 (`provider`, `version`, `published_basis`, `export_class`, `attribution?`) are appended, and SPEC-0021 consumers may ignore them.
- **A2-c.** In `crates/sentinel-core/src/datahub.rs`, A2-c adds `MarketTickPayload::News(NewsFrame)`, using `sentinel_core::news::NewsFrame` from SPEC-0032 N1. `MarketTickEnvelope::validate` accepts `News` on `NewsStream(ch)` only when `frame.channel == ch` and every item passes `NewsItem::validate`. `Status` stays accepted there too (SPEC-0032 X-11). Every other topic rejects `News`.
- **Not in A2-c.** The broker frame encoding, the `news.backlog` endpoint (SPEC-0032 X-06), host publishing and `DataHubEnvelopeDto` (SPEC-0026 X-26) are out of A2-c. Until they land, a `News` payload never reaches the desktop.

#### 4.8.4 Dataset-id registry (C1)

**Rules (every id):**
- **Ids.** Ids are lowercase and dotted (`^[a-z][a-z0-9_]*(\.[a-z0-9_]+)+$`).
- **Keys.** The key is what the table says: a FIGI, a FIGI list (canonical FIGIs joined by `,`, sorted, deduplicated, at most 500), a universe id, a news channel or a bank code.
- **D3 cutoff.** `asOfUtc` is mandatory. A producer returns only rows whose `known_at` is at or before `asOfUtc`. A dataset without a per-row `known_at_utc` applies the same cutoff to its own publication time.
- **Missing values.** A missing value is null, never 0 (SPEC-0008 A2 rule).
- **Transport.** Responses are always Arrow IPC (S3/D4).
- **Schema evolution.** A schema may change only by appending nullable columns, which consumers ignore. Any other change takes a new id ending in `.v2`.
- **DEMO fixtures.** Pack DEMO fixtures build exactly these schemas.

| Id | Key / params | Arrow columns (`?` = nullable) | Requested by | Producer (implements) | v1 status |
|---|---|---|---|---|---|
| `ref.profile` | FIGI | one row: `figi utf8`, `name utf8`, `asset_class utf8`, `exchange_mic utf8?`, `currency utf8?`, `website utf8?` (https), `address utf8?`, `ceo utf8?`, `description utf8?`, `employees u32?`, `fiscal_year_end_month u8?`, `isin utf8?`, `lei utf8?`, `lei_parent_reported bool?`, `cik utf8?`, `cnpj utf8?`, `opendata_id utf8?`, `source utf8`, `known_at_utc utf8` | SPEC-0008 `DES` | serving: SPEC-0006 follow-up. Data: SPEC-0010 (EDGAR, CVM), SPEC-0025 (identifiers), and a SPEC-0010 amendment for EODHD Fundamentals (description, CEO; BYOK) | partial; DEMO |
| `ref.snapshot` | FIGI | one row per field: `figi utf8`, `field utf8`, `value f64?`, `text utf8?`, `unit utf8?`, `source utf8`, `known_at_utc utf8?`, `formula utf8?`. `field` ∈ {`float_shares`, `insiders_pct`, `institutions_pct`, `shares_out`, `revenue_ttm`, `book_value`, `ebitda_ttm`, `net_debt`, `eps_ttm`, `eps_fwd`, `dps_ttm`, `dps_fwd`, `yld_5y_avg_pct`, `payout_ratio_pct`, `ex_div_date`, `div_date`, `beta`, `short_pct_float`, `short_ratio_days`}. Amounts are in the major unit named by `unit`; dates go in `text` as `YYYY-MM-DD`. | SPEC-0008 `DES` (Snapshot rail, Stats card) | SPEC-0006 follow-up (derived) over SPEC-0010 facts; the BYOK fields come from the SPEC-0010 EODHD amendment | DEMO |
| `est.eps` | FIGI | `figi utf8`, `period utf8` (`2027Q1`, `FY2027`), `period_end utf8`, `report_date utf8?`, `eps_mean f64?`, `currency utf8`, `analysts u16?`, `source utf8`, `known_at_utc utf8` | SPEC-0008 `DES` | SPEC-0010 amendment (BYOK) | DEMO |
| `est.ratings` | FIGI | `figi utf8`, `firm utf8`, `analyst utf8?`, `rating utf8`, `target_prev f64?`, `target_new f64?`, `currency utf8?`, `action_ts_utc utf8`, `source utf8` | SPEC-0008 `DES` | none in v1 (no free or BYOK source) | DEMO or empty |
| `mkt.session_ref` | universe id or FIGI list | the SPEC-0021 §4.2 columns, then the appended `close_5d f64?` and `close_1m f64?` (the closes 5 and 21 sessions before `session_date`) | SPEC-0008 `QM`, SPEC-0021 | SPEC-0006 follow-up (derived) | DEMO |
| `universe.members`, `mkt.movers`, `mkt.heatmap`, `mkt.bars_sparse`, `mkt.breadth`, `mkt.realized_vol`, `mkt.curve_front_next`, `crypto.bars`, `crypto.session_ref`, `b3.broker_activity`, `b3.broker_activity_ts`, `cb.calendar`, `cb.decisions` | as SPEC-0021 §4.2 | exactly the SPEC-0021 §4.2 columns, frozen here by reference | SPEC-0021 | the "Feeding Spec" column of SPEC-0021 §4.2 | as SPEC-0021 §4.2 states |
| `news.backlog` | channel; params as SPEC-0021 §4.2 | C6 (§4.8.3) | SPEC-0021 `TOP`/`N` | endpoint: SPEC-0006 follow-up (SPEC-0032 X-06), with SPEC-0032 §4.10 `select_backlog` semantics | DEMO |
| `mkt.index_snapshot` *(A3)* | universe id (`WEI.CASH`); no params | `instrument utf8` (`idx:<CODE>`), `source utf8?` (`yahoo`, `fred_alfred`), `use_class utf8` (`personal_use` \| `official`), `state utf8` (`live` \| `eod` \| `pending` \| `unavailable`), `reason utf8?`, `last f64?`, `last_ns timestamp[ns, UTC]?`, `session_date utf8?`, `prev_close f64?`, `open f64?`, `day_high f64?`, `day_low f64?`, `ytd_base f64?`, `close_5d f64?`, `close_1m f64?`, `close_3m f64?`, `close_1y f64?`, `vol_30d f64?` (annualised), `delay_min u32?`, `known_at_ns timestamp[ns, UTC]?`, `spark_interval utf8?`, `refreshing bool`. Schema metadata `sentinel.use_class = personal_use` when any row is personal use. | SPEC-0021 `WEI`/`WEIF` (A2) | `sentinel-host` `MarketService` via `src-tauri` `commands/market.rs` | served (personal-use source; FRED EOD fallback for 3 rows) |

`DES` computes the price-mixed rows (Market Cap, EV, P/Sales, P/Book, EV/R, EV/EBITDA, Trl P/E, Fwd P/E, Trl Yld, Fwd Yld) from the `ref.snapshot` amounts and the live price, applying the minor-unit rule of SPEC-0008 §4.3. EV is market cap plus `net_debt`. Every other row is shown as served, and `formula` carries the derivation of server-derived fields such as `beta`.

#### 4.8.5 Quote-list document (SPEC-0008 A2 cross-spec need (c))

- A2-a freezes `QuoteListDocV1` in `registry/contracts.ts`. Its semantics (names, 500-item cap, FIGI-only items, column keys) stay SPEC-0008 §4.5.1.
- Whether SPEC-0021 reads the same `qm.lists` namespace instead of `grid.lists` is SPEC-0008 Q9, decided by the owner on 2026-12-09 (one shared `qm.lists` store; `WL` assigned to SPEC-0021). A2 freezes only the document shape.

#### 4.8.6 Consolidated UI 2.0 catalog and AI exposure (A2-b)

**Row changes.** These are the requesters' rows. Every new code is `Planned` in `command_status.rs`, and the Architect promotes it after the owning pack merges.

| Code | Name | Domain | Aliases | Asset classes | Scope | Keywords | AI exposure | Requested by |
|---|---|---|---|---|---|---|---|---|
| `CRYP` *(new)* | Crypto monitor | Derivatives, FX & Crypto/Perps | — | — | global | crypto bitcoin perpetuals funding monitor | `Public` | SPEC-0021 §4.0.3 |
| `GRID` *(new)* | Chart grid | Charting & Quant Stats | — | — | global | chart grid small multiples sparkline | `Public` | SPEC-0021 §4.0.3 |
| `BAS` *(new)* | Broker activity summary | Market Surveillance & Macro | — | `EQ`, `ETF`, `FUT` | either | broker activity flow b3 | `Never` (licensed B3 data, terms not recorded) | SPEC-0021 §4.0.3 |
| `CENB` *(new)* | Central bank monitor | Market Surveillance & Macro | — | — | global | central bank policy rate fed ecb bcb | `Never` (shows central-bank press releases, i.e. news) | SPEC-0021 §4.0.3 |
| `RRG` *(new; `ROT` if the owner so answers SPEC-0022 Q2)* | Relative rotation | Charting & Quant Stats | — (the other code only if the owner accepts the trademark risk, SPEC-0022 Q2) | PRICED | either | relative rotation momentum sector | `Public` | SPEC-0022 XS-4 |
| `BT` *(new)* | Backtest | SQuant & AI Cockpit | `BACKTEST` | PRICED | security | backtest strategy signals rules | `Personal` (user-authored strategy rules) | SPEC-0022 XS-4 |
| `RATIO` *(renamed from `GR`)* | Ratio analysis | Charting & Quant Stats | `GR` | PRICED *(was ANY)* | security | spread ratio relative | `Public` | SPEC-0022 XS-4 |
| `OVD` *(changed)* | Option volatility surface | Derivatives, FX & Crypto/Perps | — | existing set plus `CC` | security | unchanged | `Public` | SPEC-0022 XS-4 |
| `RMS`, `IDEA`, `DOCS`, `TEAR` *(new)* | as SPEC-0023 §4.14 | SQuant & AI Cockpit | — | as SPEC-0023 §4.14 | as SPEC-0023 §4.14 | as SPEC-0023 §4.14 | `Personal` | SPEC-0023 §4.14, SPEC-0012 §4.14.3 |
| `NOTE`, `JRNL` *(changed)* | as SPEC-0023 §4.14 | unchanged | — | ANY *(was none)* | either *(was global)* | as SPEC-0023 §4.14 | `Personal` | SPEC-0023 §4.14 |

**Totals after A2-b.**
- Codes: 92, by domain `[12, 18, 12, 16, 11, 10, 13]` (from 82 and `[12, 18, 10, 14, 10, 10, 8]`), matching SPEC-0021 Q1, SPEC-0022 XS-4 and SPEC-0023 §4.14.
- Aliases: 15, from 13 (`GR` and `BACKTEST` are added).
- `OPOS` and `PRED` (SPEC-0036 P5) are not in A2-b (§4.8.8, conflict 2).

**AI exposure (SPEC-0012 §4.14.3, delivered here).**
- **Type.** `pub enum AiExposure { Public, Personal, Never }` (`Debug, Clone, Copy, PartialEq, Eq, Hash`, no `Default`) lives in `crates/sentinel-core/src/commands.rs` and is re-exported at the crate root.
- **Mandatory field.** `CommandDescriptor` gains the mandatory `ai_exposure: AiExposure`, and `const fn entry(..)` takes it as an explicit argument, so an unclassified row does not compile.
- **Golden file.** `crates/sentinel-core/tests/fixtures/ai_exposure.golden.txt` lists one `CODE class` line per canonical code, sorted.
- **Meta-tests.** `ai_exposure_required_sets` and `ai_exposure_matches_golden` (in `crates/sentinel-core/tests/ai_exposure.rs`) assert the classes below.
- **Initial classes:**
  - `Never`: `KEYS`, `SET`, `CONNECT`, `ENT`, `MCP`, `NASK`, `MATRIX` (SPEC-0012), plus `N`, `TOP`, `TREND`, `GN` (news default-deny, SPEC-0032 §4.8.3), `POLY` and `KALSHI` (SPEC-0036 X-6, plus its A1 owner decision for Kalshi, issue #45), and the new `BAS` and `CENB`;
  - `Personal`: `PORT`, `WL`, `AL`, `NOTE`, `JRNL`, `WS`, `QNT`, `WIDGETS`, `FOCUS`, `KPI_EXT` (SPEC-0012), plus `RMS`, `IDEA`, `DOCS`, `TEAR` and `BT`;
  - every other code is `Public`.
- **Owner question (this is where it lives). Decided (owner, 2026-12-09): Never.** The fail-closed `Never` classes of `N`, `TOP`, `TREND`, `GN`, `POLY`, `KALSHI`, `BAS` and `CENB` were a default, and the owner has now decided them (given to the Tech Lead in the TECHLEAD thread). This amendment is the single home of that owner question (§4.8.8, item 3). SPEC-0012 Q11 covers the other ambiguous classes (`KPI_EXT`, `FOCUS`/`WS`, `MATRIX`, `WIDGETS`) and should point here for these eight. A different answer changes only the golden file and these lists, in a reviewed diff.

**Protected tests.** SPEC-0020 keeps `apps/desktop/src/__tests__/search.test.ts` byte-identical. If that test, or any SPEC-0020 test outside the list in §4.8.7, fails because of the new rows, A2-b stops with `BLOCKED: protected test` and does not edit the test.

#### 4.8.7 Closed boundaries, commands and criteria per unit

**A2-a — authorized paths (closed list):**
- `apps/desktop/src/registry/contracts.ts` *(the additive members of §4.8.2 and §4.8.5 only)*
- `apps/desktop/src/ipc/arrow_client.ts` *(the four rejection cases of §4.8.2 only)*
- `apps/desktop/src/__tests__/wave4-contracts.test.ts` *(new)*

**A2-a commands:** `npm --prefix apps/desktop ci --no-audit --no-fund`, `npm --prefix apps/desktop run typecheck`, `npm --prefix apps/desktop run test`, `npm --prefix apps/desktop run build`, `git diff --name-only origin/main...HEAD`.

**A2-a criteria:**
- [ ] `wave4-contracts.test.ts` builds one object of every new type with `satisfies`. With a mocked `invoke`, it proves:
  - `queryArrowBatch` rejects `dataset`, `analytics` and `squant_op` requests, and an `ohlcv` request with `interval: '1m'`, with exactly the §4.8.2 `IpcError` values (`kind: 'not_ready'` and the named `component`);
  - an `ohlcv` request with `interval: '1d'` or no `interval` calls `fetch_ohlcv_arrow` with exactly today's arguments.
- [ ] Every pre-existing vitest file passes unchanged. `typecheck` and `build` exit 0.
- [ ] The diff lists only the three A2-a paths.

**A2-b — authorized paths (closed list):**
- `crates/sentinel-core/src/commands.rs`, `crates/sentinel-core/src/registry.rs`, `crates/sentinel-core/src/command_status.rs` *(rows, `AiExposure`, counts and their tests)*
- `crates/sentinel-core/src/lib.rs` *(the `AiExposure` re-export and the catalog-count doc line only)*
- `crates/sentinel-core/sentinel-cmd-macro/src/lib.rs` *(the `CANONICAL` table and its count messages only)*
- `crates/sentinel-core/tests/ai_exposure.rs`, `crates/sentinel-core/tests/fixtures/ai_exposure.golden.txt` *(new)*
- `apps/desktop/src/command-bar/catalog.ts` *(rows and the header comment)*
- `apps/desktop/src/__tests__/catalog-parity.test.ts`, `apps/desktop/src/__tests__/perf.test.ts` *(count literals only)*
- `tools/dashboard/legacy.py` *(fix round: its hard-coded `CATALOG` rows, which take the §4.8.6 row changes including the `GR` → `RATIO` rename and the `GR`/`BACKTEST` aliases, plus `EXPECTED_DOMAIN_TOTALS` and count literals)*
- `tools/dashboard/build.py`, `tools/dashboard/charts.py`, `tools/tests/test_build.py`, `tools/tests/test_merge_detection.py` *(count literals and domain totals only)*
- `.github/workflows/ci.yml` *(the `CATALOG_OK` assertion line only)*

**A2-b commands:**
- **Rust and policy:** `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `python3 tools/check_deps.py`.
- **Tooling and desktop:** `python3 -m unittest discover -s tools/tests`, then the four `npm --prefix apps/desktop` commands of A2-a.
- **Catalog count:** `python3 tools/sentinel_progress.py --local`, then `python3 -c "import json; d=json.load(open('docs/progress.json')); assert d['summary']['functions_total']==92; assert [x['total'] for x in d['domains']]==[12,18,12,16,11,10,13]; print('CATALOG_OK', 92)"`, then `git checkout -- docs/progress.json docs/history.jsonl docs/progress.html`.
- **Protected file and diff:** `git diff --exit-code origin/main...HEAD -- apps/desktop/src/__tests__/search.test.ts`, then `git diff --name-only origin/main...HEAD`.

**A2-b criteria:**
- [ ] The Rust and TS catalogs agree: 92 codes, domains `[12,18,12,16,11,10,13]`, 15 aliases, the §4.8.6 rows, parity tests green, and `CATALOG_OK 92` printed.
- [ ] Parsing:
  - `parse_command_input("AAPL GR")` yields `Security { command.code == "RATIO", invoked_code == "GR", .. }`;
  - `parse_command_input("AAPL BACKTEST")` yields `BT` with `invoked_code == "BACKTEST"`.
- [ ] Every new code is `Planned`, and `PROMOTIONS` is empty.
- [ ] `AiExposure` and `CommandDescriptor::ai_exposure` are exactly as §4.8.6. `ai_exposure_required_sets` and `ai_exposure_matches_golden` pass, and the golden file has exactly 92 lines.
- [ ] `cargo deny check` passes with `deny.toml` byte-identical, and no external crate is added.
- [ ] `search.test.ts` is byte-identical, and the diff lists only A2-b paths.

**A2-c — authorized paths (closed list):** `crates/sentinel-core/src/datahub.rs` *(the `News` variant, its `validate` arm and their tests)*. `crates/sentinel-core/src/lib.rs` may change only if the Architect asks for the `news` re-export (SPEC-0032 X-11).

**A2-c commands and criteria:**
- **Commands:** `cargo test -p sentinel-core`, `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] Accepted: `News` on `NewsStream(ch)` with `frame.channel == ch` and valid items.
- [ ] Rejected with `InvalidTopic`/`InvalidPayload`: a channel mismatch, an invalid item, and `News` on any other topic.
- [ ] Unchanged: the existing 11-topic × payload matrix.

#### 4.8.8 Conflicts between citing Specs (resolved here)

1. **C6 owner.**
   - *Conflict.* SPEC-0021 §4.0.2 assigned C6 to "SPEC-0011 A2 (core schema)". SPEC-0032 PF-1 and X-21 ask that SPEC-0032 own it.
   - *Chosen.* SPEC-0032 owns the schema (§4.8.3). Its columns 1–15 already equal SPEC-0021's C6, and the appended columns are ignorable. SPEC-0021 A1.3 records the change. DataHub carriage is A2-c.
2. **Catalog total.**
   - *Conflict.* SPEC-0021 Q1, SPEC-0022 XS-4 and SPEC-0023 §4.14 fix the consolidated total at 92. SPEC-0036 P5 asks the same consolidated amendment to add `OPOS` and `PRED`.
   - *Chosen.* A2-b has 92 codes. `OPOS` and `PRED` depend on the owner's SPEC-0036 Q3 and land in a later catalog amendment. P5 counts relative to `main` ("rises by exactly 2"), so it still holds then.
3. **AI class of news and prediction codes.**
   - *Conflict.* SPEC-0012 §4.14.3 makes "every other current code" `Public`. SPEC-0032 §4.8.3 denies news text to every LLM path, and SPEC-0036 X-6 marks Kalshi `never` and Polymarket `never` pending review.
   - *Decided (owner, 2026-12-09): Never (this item was the owner question's home; the former default is now the decision).* Fail closed. `N`, `TOP`, `TREND`, `GN`, `POLY`, `KALSHI` and the new `CENB` are `Never`. `BAS` is `Never` too, because its licensed data has no recorded AI terms. Loosening any of them takes a reviewed golden diff.
4. **`mkt.session_ref` columns.**
   - *Conflict.* SPEC-0008's `QM` Performance view (`5D %`, `1M %`) had no source column in SPEC-0021's schema.
   - *Chosen.* Append the nullable `close_5d` and `close_1m`. SPEC-0021 consumers ignore them.
5. **SPEC-0008 header.**
   - *Conflict.* The header said "C1–C7", but its §4.1 lists C1–C5; C6 and C7 are SPEC-0021's.
   - *Chosen.* Corrected by SPEC-0008 A3.3, which also points C5's `resolveIdentity` at this Spec's §4.5 instead of "SPEC-0006 §4.5".
6. **SPEC-0007 X1 deferred.**
   - *Conflict.* SPEC-0007 A3 expected `StreamDataset::TradeBars` in "SPEC-0011 A2".
   - *Chosen.* A2 records X1 but does not freeze it (§4.8.1). The schema needs the recorder's D3 rules, which no Wave 4 screen depends on. Until a later amendment freezes it, SPEC-0007 keeps its stated fallback: `stream_trades` is never dropped.
7. **Left to the owner (not decided here).**
   - `RRG` or `ROT` (SPEC-0022 Q2): A2-b uses `RRG`, and only the code string changes.
   - One query kind or two (SPEC-0022 Q12): two stay.
   - Shared quote lists (SPEC-0008 Q9): the document shape only is frozen.
   - Link bus (SPEC-0008 Q7): not in A2.

---

## 5. Performance & RAM Budget

Benchmarks live in `crates/sentinel-core/benches/core_bench.rs` (Criterion 0.8, existing harness). New functions are added; the existing four are unchanged and MUST NOT regress by more than **`+10%`** against their `main` baseline (recorded in the handoff from the same machine):

| Bench (new) | Fixture | Ceiling (Criterion point estimate) |
|---|---|---|
| `analytical_batch_from_trades_100k` | 100,000 `TradeTick`, one venue key, 10% with `trade_id` | **< 5.0 ms** |
| `analytical_batch_from_book_deltas_100k` | 100,000 `OrderBookDelta`, one venue key | **< 5.0 ms** |
| `analytical_batch_to_ohlcv_bars_100k` | `from_ohlcv` of 100,000 bars, then `to_ohlcv_bars` only | **< 1.5 ms** |
| `envelope_validate_trade` | one `PerpTrade` envelope | **< 100 ns** |
| `envelope_validate_book_snapshot_2x50` | one `PerpBook` snapshot, 50 bids + 50 asks | **< 1.0 µs** |
| `instrument_key_parse_display` | `"hyperliquid:xyz:TSLA"` parse + `to_string` | **< 250 ns** |
| `freshness_policy_classify` | `STREAMING.classify` over the boundary ages | **< 20 ns** per call |

Existing gates that stay binding: `ohlcv_record_batch_100k` **< 2.0 ms**, `parse_command_input` **< 10 µs** p95 (now includes the `invoked_code` allocation), `compute_adjusted_ohlcv_100k_50ca` **< 5.0 ms** p95, `select_pit_series_50k` **< 3.0 ms** p95.

No hot-path heap growth: builders allocate only their pre-sized columns. `envelope.validate()` allocates only on the error path. Desktop changes are O(panels) per resolution (≤ 12 panels): N/A for benchmarking. `check_deps.py --self-test` must finish in **< 2 s** (synthetic graphs only, no cargo call).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`; a worktree-local file that is never committed). Local commands run without `--locked`, because the lockfile sync is an Architect commit (R8). CI runs `--locked` after that sync.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p sentinel-core
cargo test -p sentinel-mcp
cargo bench -p sentinel-core --no-run
cargo bench -p sentinel-core --bench core_bench
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 -m unittest discover -s tools/tests
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import json,subprocess; m=json.loads(subprocess.run(['cargo','metadata','--no-deps','--format-version','1'],capture_output=True,text=True,check=True).stdout); ids=set(m['workspace_members']); names=sorted(p['name'] for p in m['packages'] if p['id'] in ids); exp=sorted(['sentinel-core','sentinel-cmd-macro','sentinel-storage','sentinel-providers','sentinel-squant','sentinel-llm','sentinel-extract','sentinel-mcp','sentinel-desktop']); assert names==exp, names; print('WORKSPACE_MEMBERS_OK', len(names))"
python3 -c "import re,subprocess; ext=lambda t: set(re.findall(r'name = \"([^\"]+)\"\nversion = \"([^\"]+)\"\nsource = ', t)); a=ext(subprocess.run(['git','show','origin/main:Cargo.lock'],capture_output=True,text=True,check=True).stdout); b=ext(open('Cargo.lock',encoding='utf-8').read()); assert a==b, sorted(a^b); print('LOCK_EXTERNAL_SET_UNCHANGED_OK', len(b))"
python3 -c "import subprocess; r=subprocess.run(['git','grep','-n','-i','bquant','--','.',':(exclude,glob)docs/**',':(exclude,glob)specs/**',':(exclude,glob)**/AGENTS.md',':(exclude)CLAUDE.md',':(exclude)Cargo.lock',':(exclude)tools/sentinel_progress.py',':(exclude,glob)tools/dashboard/**',':(exclude,glob)tools/tests/**'],capture_output=True,text=True); assert r.returncode==1 and not r.stdout, r.stdout; print('NO_BQUANT_OK')"
python3 -c "import subprocess; r=subprocess.run(['git','grep','-n','-w','BQ','--','crates','apps/desktop/src'],capture_output=True,text=True); assert r.returncode==1 and not r.stdout, r.stdout; print('NO_BQ_ALIAS_OK')"
python3 tools/sentinel_progress.py --local
python3 -c "import json; d=json.load(open('docs/progress.json')); assert d['summary']['functions_total']==82; assert [x['total'] for x in d['domains']]==[12,18,10,14,10,10,8]; print('CATALOG_OK', d['summary']['functions_total'])"
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff -M --name-status origin/main...HEAD
git diff -w --name-only origin/main...HEAD
git diff --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

**Rename and workspace**
- [ ] `git diff -M --name-status origin/main...HEAD` shows `crates/sentinel-bquant/{Cargo.toml,src/lib.rs}` as renames into `crates/sentinel-squant/`, and `R100 crates/sentinel-bquant/AGENTS.md crates/sentinel-squant/AGENTS.md` (byte-identical).
- [ ] `WORKSPACE_MEMBERS_OK 9`, `NO_BQUANT_OK` and `NO_BQ_ALIAS_OK` are printed.
- [ ] `sentinel_desktop_lib::health_snapshot()` reports `layers == ["sentinel-core", "sentinel-storage", "sentinel-squant"]` and `commands_total == 82` (existing test, renamed literal).

**82 commands and catalog parity**
- [ ] `cargo test -p sentinel-core` passes `registry_has_82_unique_codes_matching_the_catalog` and `registry_domain_counts_are_12_18_10_14_10_10_8`. `Domain::SQuantAiCockpit.name() == "SQuant & AI Cockpit"` and `.ident() == "SQuantAiCockpit"`. A `compile_fail` doctest proves `domain = "SQuantAiCockpit"` is rejected for `HELP`.
- [ ] `npm --prefix apps/desktop run test` passes `catalog-parity.test.ts` with the single `"SQ"` token change: 82 codes, 12/18/10/14/10/10/8, 13 aliases, and Rust/TS parity of codes, aliases, domains, scopes and asset classes.
- [ ] `CATALOG_OK 82` is printed (totals unchanged). The dashboard's 8 domain-label anomalies are expected and non-fatal (R9).
- [ ] Every `CommandStatus` equals `command_status::status_of(code)`, and `PROMOTIONS` is empty at merge.
- [ ] `parse_command_input("AAPL OWN")` yields `Security { command.code == "HDS", invoked_code == "OWN", .. }`, and `parse_command_input("most")` yields `Global { invoked_code == "MOST", .. }`.

**Skeletons and S1**
- [ ] `sentinel-llm`, `sentinel-extract` and `sentinel-mcp` each compile with exactly one dependency (`sentinel-core`), `[lints] workspace = true`, `#![forbid(unsafe_code)]`, and a passing smoke test. `tests/bin_smoke.rs` proves the `sentinel-mcp` binary exits `0` with empty stdout and stderr.
- [ ] `python3 tools/check_deps.py --self-test` prints exactly `CHECK_DEPS_SELF_TEST_OK 30 cases`, every §4.3 row passing as specified (including cases 13–23 requested for Wave 3 and case 28 for the tightened `sentinel-cmd-macro` edge rule).
- [ ] `python3 tools/check_deps.py` prints `CHECK_DEPS_OK 9 workspace members satisfy Rule S1 (direct + transitive)` on the real graph.
- [ ] `cargo deny check` exits `0` with `deny.toml` byte-identical, and `LOCK_EXTERNAL_SET_UNCHANGED_OK` is printed (zero external crates added, removed or re-versioned).

**Core contracts (all offline unit tests in `crates/sentinel-core`)**
- [ ] Topics: the 11 forms round-trip, including `prediction:book:kalshi:KXFED-25DEC`, `prediction:trade:polymarket:7132`, `perp:book:binance:BTCUSDT`, `perp:trade:binance:1000PEPEUSDT`, `perp:stats:hyperliquid:kPEPE` and `perp:book:hyperliquid:xyz:TSLA` (symbol `xyz:TSLA`). These are rejected: `prediction:book:KXFED-25DEC`, `perp:book:BTCUSDT`, `perp:book:Binance:BTCUSDT`, `perp:book:binance:BTC USDT`, `perp:book:binance:`, `market:quote:binance:BTCUSDT`, `perp:quote:binance:BTCUSDT`, and a 129-byte symbol. All pre-existing accept/reject strings still behave as before. `asset_class()` maps Perp* → `PERP`, Prediction* → `PM`, others → `None`.
- [ ] `VenueSymbol`, `VenueInstrumentKey` and `InstrumentKey` validate exactly as §4.4.2, and `Display`/`FromStr` round-trip.
- [ ] `MarketTickEnvelope::validate` is tested over the full 11-topic × 6-payload matrix: accepted exactly per §4.4.3, a key mismatch gives `InvalidTopic`, and NaN, negative size, unordered snapshot and PM price > 1 each give `InvalidPayload`.
- [ ] `FundingRate::normalize(0.0001, 28_800, None)` gives `rate_8h == 0.0001` and `apr ≈ 0.1095` (|Δ| < 1e-12). `normalize(0.0000125, 3_600, None)` gives the same `rate_8h` and `apr` within 1e-12. Interval `0`, `NaN` and `±inf` are rejected.
- [ ] Freshness: `STREAM_SILENCE_STALE_AFTER == 30 s`; `STREAMING.classify(1 s, Some(31 s)) == Stale` and `classify(1 s, Some(30 s)) == Live`; the §4.4.1 equivalence invariant holds for all three constants; severity order is `Live < DelayedShort < DelayedEod < Stale`; `worst` is commutative up to ties. The existing `from_age` tests are unchanged and pass.
- [ ] `TopicPolicy::for_topic` returns exactly the §4.4.4 table for all 11 topics, every entry passes `validate()`, and `TopicPolicy::default() == for_topic(MarketQuote)`.
- [ ] Every schema function has the exact columns, types and nullability of §4.4.5–§4.4.6. The stream ↔ DataHub derivation invariant holds. Each builder's output schema equals its schema function. `to_ohlcv_bars(from_ohlcv(bars)) == bars` bit-exactly. A wrong schema and a null column each give `CoreError::Arrow`.
- [ ] `stream_partition_path(Path::new("data"), StreamDataset::Trades, AssetClass::Perp, &ProviderId::new("binance")?, date(2026, 12, 7))` equals `data/stream_trades/asset_class=PERP/venue=binance/date=2026-12-07`. Every result has exactly 4 normal components below the root and no `ParentDir`. `StreamDataset::dir_name` returns the four frozen names.
- [ ] `DataHubSink` is object-safe (compile-time item). A test sink collecting into a `Mutex<Vec<_>>` receives an envelope through `SinkPublisher`, polled once with `std::task::Waker::noop()`.
- [ ] The §4.4.10 regression test passes, and every `corporate_actions` test passes unchanged.
- [ ] Every §4.4.11 name compiles as `sentinel_core::<Name>` (one `use` test listing them all). `MarketTickPayload` is `#[non_exhaustive]`.

**Desktop**
- [ ] `identity-hook.test.ts` proves each of the following:
  1. `pickIdentityResolver` is silent when the export is absent, warns once and returns `undefined` for a non-function, and returns a function export.
  2. The resolver is wired only when `usingMockDataHub === false`.
  3. On the live path, `executeInput("AAPL US EQ DES")` opens one unresolved panel with exactly one undo entry. After `whenIdentityResolved()`, the panel carries the FIGI, exchange and asset class, and one `undo()` removes the panel.
  4. A panel closed, or re-symboled, before settlement is left untouched (`applyResolvedIdentity` returns `false`).
  5. A rejecting or `undefined` resolver changes nothing and logs no symbol.
  6. Group members adopt the resolved identity without an undo entry.
  7. `setSymbol` navigation clears a stale exchange and asset class (`layout.ts:515` fix).
  8. A widget whose `unmount()` throws does not abort the remount, and the throw is logged once without the error text.
  9. The mock path never calls `resolveIdentity`.
  10. Widget-pack discovery: two fake pack modules (`../widgets/b/index.ts`, `../widgets/a/index.ts`) are merged in path order. A duplicate code keeps the first registration and warns once. A pack exporting a non-array is skipped with the existing warning.
- [ ] Every pre-existing vitest file passes **unchanged** (only `catalog-parity.test.ts` differs, by the single `"SQ"` token). `npm --prefix apps/desktop run typecheck` and `npm --prefix apps/desktop run build` exit `0`.

**Benchmarks, hygiene and process**
- [ ] The literal Criterion output shows every §5 ceiling met, and the four existing core benches stay within `+10%`.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `eprintln!` or `dbg!` in non-test Rust code, and zero `console.*` in changed TS files.
- [ ] All commands in Section 6 exit with code `0`, and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` lists only Section 2 paths (plus `Cargo.lock`). `git log --format=%H origin/main..HEAD -- Cargo.lock` lists exactly one commit (the Architect lockfile sync), `docs/progress.*` never appears, and `tools/sentinel_progress.py`, `tools/dashboard/**`, `tools/tests/**`, `apps/desktop/src/ipc/**` and `crates/sentinel-providers/src/stream/**` are untouched.
- [ ] `git diff -w --name-only origin/main...HEAD` lists exactly the same files as `git diff --name-only origin/main...HEAD`, so no file is changed by whitespace or formatting only.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): the branch was pushed with a draft PR from the start, CI (guards, rust `--locked` after the lockfile sync, desktop) is green on the PR, and the review was done on the PR diff by a clean-context reviewer.
