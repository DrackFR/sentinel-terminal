# SPEC-0035: Point-in-Time Fundamental Scores (Piotroski, Altman, Beneish), B3 Market Breadth and Paper-Sourced SQuant Strategy Templates

- **Spec ID:** `SPEC-0035`
- **Status:** `Approved`
- **Execution Wave:** `Wave 7 proposal (final milestone wave). Three milestones, each a separate PR: M1 (scores) ∥ M2 (breadth) in wave 6 once SPEC-0009, SPEC-0015, SPEC-0028 M1 and SPEC-0029 are merged and PF-35-6 (daily-bar storage convention, CS-35-13) passes; M3 (templates) in wave 7 after SPEC-0017, M1 and M2 are merged.`
- **Model Routing:** `Implementer: Claude Opus 5.5 (high) or Antigravity Gemini 4 Neon; Reviewer: Claude Opus 5.5 (high)` *(the reviewer is always a clean context, never the implementing session; Codex is not used)*
- **Depends On (hard):** `SPEC-0009` *(worker pool, read-only data paths, `squant._runtime.job.context().as_of_ceiling`, §4.6)*, `SPEC-0015` *(`python/squant` package and its frozen `uv.lock`, the `raw_ohlcv`/`corporate_actions` read contract §4.3, canonical literals §4.4; M3 also uses `sq.query`)*, `SPEC-0028` M1 *(provider policy registry `crates/sentinel-providers/src/policy/providers.toml`, §4.3: `export_class`, `share_alike`, `attribution`)*, `SPEC-0029` *(read-only datasets `fundamentals_accounts_pit`, `cvm_capture_log`, `share_counts_pit`, `br_listing_pit`, `index_snapshots`, `index_snapshot_members`, `index_membership_pit`; PIT selection rule §4.3.3, Strict identity rule §4.1/§4.6.2, membership reader §4.7, published-generation CTE §4.9, capture commit §4.3.3/§4.8/§4.9 (`capture_committed`, the commit subquery, `outcome = 'committed'`), frozen `order_by` §4.8; baseline: SPEC-0029 **as merged on `main` @ `f407a18`** (PR #16). Against the earlier branch baseline `37a855b` it adds rule (a) for late first captures (`known_at = max(source_known_at, captured_at, floor + 1 ns)`), the capture commit and its capture-key invariant (with the §4.5.2 re-inference exception), the removal of `effective_date_floor` (B3 snapshots without a declared date are known from `effective_date_next_day`), and the revised E1, E2 (stores A–I) and E6 vectors (store I, the writer-only interleaving guard, is deliberately not mirrored by G-PIT, which covers A–H); it keeps the generation CTE with the `(ingest_generation, ingested_at)` pair join, every mirrored `order_by` and the "absent or no `*.parquet`" rule. Every rule this Spec mirrors is re-checked against `main` by PF-35-5; a difference stops the milestone with `BLOCKED: pre-flight` and is fixed by amending this Spec, never by the implementer)*. M3 also needs `SPEC-0017` *(`squant.backtest.run`, `squant.portfolio.optimize`; fill rule "first bar with `timestamp > decision_ts`", §4.1, applied as stated in §4.5.1)*. Every milestone also needs CS-35-13 *(every `raw_ohlcv` writer stores a daily bar at `00:00:00Z` of its exchange trade date; checked by PF-35-6)*. No milestone depends on the unmerged SPEC-0015 amendment CS-4 of SPEC-0029. This Spec asks for no SPEC-0028 amendment: it adds no provider path, so the joint SPEC-0028 Amendment A4 (SPEC-0033 PF-3, SPEC-0034 P5, SPEC-0036 P7) does not concern it.
- **Consumers (soft):** `SPEC-0016` *(template discovery, CS-35-4)*, `SPEC-0021` *(`mkt.breadth` request, CS-35-6)*, `SPEC-0022`, `SPEC-0024`.
- **Target Subsystem(s):** `python/squant` only (new subpackages `squant.scores`, `squant.breadth`, `squant.strategies`). **No Rust, no TypeScript, no provider module, no storage writer.**
- **Branch / Worktree Convention:** `feat/spec-0035-m1-fundamental-scores`, `feat/spec-0035-m2-b3-breadth`, `feat/spec-0035-m3-strategy-templates`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-squant/AGENTS.md`, `specs/SPEC-0015-squant-sdk-and-query.md` §4.3–§4.8, `specs/SPEC-0017-squant-analytics-libraries.md` §4.2–§4.4, `specs/SPEC-0028-providers-hardening.md` §4.3 and §4.4.7, `specs/SPEC-0029-fundamentals-pit.md` §4.1–§4.11, `specs/SPEC-0010-global-providers-eodhd-filings.md` Amendment A1, `docs/research/2026-12-07-fincept-functional-inventory.md` §12–§17.

> **Clean-room provenance (binding).** The author of this Spec never opened FinceptTerminal source, any fork of it, or any PersonalBB path the inventory lists as Fincept-derived. The only inputs were the facts-only inventory, the official documentation and terms of each source, the original papers and public methodologies (§4.0), and this repository's own files. Every `[obs]` item of the inventory was either confirmed against an official source or replaced by an explicit Sentinel decision (Appendix A). No constant, threshold, identifier or schema that the inventory says was omitted on purpose appears here. The legacy terminal's own strategies (value-on-Ibovespa, covered call, the US100 Magic Formula variant) and all their parameters are **not** ported.
>
> **Implementer clean-room rule.** The implementer is bound by the same rule. Never open FinceptTerminal, its forks, or the Fincept-derived PersonalBB paths, not even to "check a detail". QuantConnect LEAN may be read only in its official repository and only as documentation; no LEAN code is copied (its Apache-2.0 notice obligations would then apply).

---

## 1. Goal

Sentinel has point-in-time fundamentals and prices (SPEC-0029, SPEC-0015) but no analytics that turn them into the classic public-methodology signals researchers expect. This Spec delivers three pure-Python SQuant libraries that run inside SPEC-0009 workers and never write production data: (M1) **fundamental scores** computed from the original papers (Piotroski F-score 2000; Altman Z 1968, Z′, Z″ and EM-score; Beneish M-score with 8 variables, 1999), plus the three value ratios the templates need (earnings yield and return on capital after Greenblatt, book-to-market after Piotroski) and a FIGI → issuer lookup, from CVM DFP and SEC XBRL inputs, point-in-time with `known_at` ≥ every input's publication instant, explicit partial and undefined states and per-input provenance; (M2) **B3 market breadth** (advance/decline counts and line, McClellan oscillator and summation index, Arms/TRIN, % above moving average, net new highs, Zweig breadth thrust) over a point-in-time index membership; and (M3) **nine Marimo strategy templates**, each built from a public paper or book, with its look-ahead risks enforced in code. When complete, every formula has hand-computed golden vectors that pass offline, and every output table carries `known_at`, `vintage_id`, provenance, D5 flags and the SPEC-0028 `export_class`/`share_alike` of its inputs.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths of the milestone it executes, inside an isolated Git Worktree. The three milestone path sets are disjoint from each other and from every other Spec.

### 2.1 Authorized Paths (Closed List)

**M1 — Fundamental scores**
- `python/squant/src/squant/scores/**` *(new subpackage: `__init__.py`, `_model.py`, `_guard.py`, `_time.py`, `inputs.py`, `pit.py`, `periods.py`, `piotroski.py`, `altman.py`, `beneish.py`, `value.py`, `mve.py`, `identity.py`, `engine.py`, `loaders.py`, `schema.py`, `licence.py`)*
- `python/squant/tests/scores/**` *(tests, `conftest.py`, `fixtures/synthetic_*.json`)*

**M2 — B3 breadth**
- `python/squant/src/squant/breadth/**` *(new subpackage: `__init__.py`, `_guard.py`, `_time.py`, `kernel.py`, `membership.py`, `loaders.py`, `schema.py`, `licence.py`)*
- `python/squant/tests/breadth/**`

M1 and M2 run in parallel, so neither imports the other. The three small helpers that both need (`_guard.py`, `_time.py`, `licence.py`) exist once per package and are pinned to the same golden vectors (G-TIME, G-LIC), so they cannot drift.

**M3 — Strategy templates**
- `python/squant/src/squant/strategies/**` *(new subpackage: `__init__.py`, `manifest.toml`, `lint.py`, `risks.py`, `signals/**`, `notebooks/*.py`)*
- `python/squant/tests/strategies/**`

**Every milestone**
- `.sentinel/handoff.json` *(gitignored worktree artifact)*

### 2.2 Architect Pre-Flight (landed on `main` before the milestone branch is cut; registration and verification only)

No `build.rs`, `lib.rs`, `Cargo.toml`, provider manifest or catalog change is needed: this Spec adds **no Rust module** and **no provider module**, so `crates/sentinel-providers/build.rs` (hooks `sentinel_has_stream`, `sentinel_has_global`) and `crates/sentinel-squant/build.rs` stay untouched.

| ID | Milestone | File(s) | Exact change |
|---|---|---|---|
| **PF-35-1** | M1, M2, M3 (soft) | `python/squant/src/squant/__init__.py` (SPEC-0015 file) | Add `"scores"`, `"breadth"`, `"strategies"` to the tuple of lazily resolved subpackage names used by the module `__getattr__` (SPEC-0015 §4.2 item 6). One line. Without it `from squant import scores` still works (Python imports the submodule), but `sq.scores` attribute access raises `AttributeError`. Tests use `from squant import scores` and do not depend on PF-35-1. |
| **PF-35-2** | M1 | this Spec, §4.3.2 and §4.3.7 | Verify every CVM account literal and sign convention marked *(PF-35-2)* against the official DFP dictionary (`https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/META/`) and one inspection of a public DFP ZIP (no figure is copied). Literals that SPEC-0029 §4.3.2 already freezes must be byte-identical there and here. Confirm the bank and insurer DFP plan labels of the plan-sentinel codes `1.01` and `3.05` (§4.3.6): each of these plans must mismatch at least one of them. Also confirm, against the merged SPEC-0029 schema constants, the column literals this Spec reads: `share_counts_pit.kind` (`issued_paid_in`, `outstanding_ex_treasury`), `share_class` (`on`, `pn`), `br_listing_pit.level` (`security`), `resolution_state` (`verified`), `cvm_capture_log.source` (`dfp`), `cvm_capture_log.outcome` (`committed`), the capture-key columns `capture_source`, `capture_year`, `captured_at`, `ingested_at` of the three capture-committed datasets, `fundamentals_accounts_pit.dataset` (`dfp`), `statement` as stored (`BPA`, `BPP`, `DRE`, `DFC_MD`, `DFC_MI`, `DVA`: exact case and spelling), `consolidation` (`con`, `ind`), `source` (`own_filing`, `comparative`), and `index_snapshots.kind` (the stored literal for a preview, written `preview` here). A mismatch makes the implementer stop and ask; it never edits the table to fit. |
| **PF-35-3** | M1, M2, M3 | this Spec, Appendix A | Confirm the four items still marked "Architect verifies": the Altman (1968) original text for the 2.99 upper bound; Zweig (1986) original thrust definition (EMA vs SMA smoothing); Brock, Lakonishok & LeBaron (1992) Table II rule list; the lookback grid tested in Faber (2010). Record the page numbers in Appendix A. |
| **PF-35-4** | all | `docs/ledger.json` | Add SPEC-0035 (status `drafting`), its three milestones and CS-35-1..CS-35-13. Record that B3 breadth moves from SPEC-0029's future-port pointer "FP-8 breadth/pairs (P-61, SPEC-0021/0022)" to SPEC-0035 M2 (pairs stay with FP-8). |
| **PF-35-6** | M1, M2, M3 | read-only check of every `raw_ohlcv` writer on `main` | Confirm the daily-bar storage convention of §4.2 for each writer that can write `raw_ohlcv` (`b3_cotahist`, `brapi`, `eodhd`, `tiingo`): (1) a daily bar is stored with `timestamp_ns` = `00:00:00Z` of its exchange trade date; (2) no non-daily bar is stored in `raw_ohlcv` at a `timestamp_ns` that is a multiple of `86_400_000_000_000`. On the drafting date `b3_cotahist` meets (1) (`parser.rs`: "Trade date at midnight UTC"), but `brapi` does not: `src/brapi/mod.rs` stores the vendor epoch unchanged (`b.date.saturating_mul(1_000_000_000)`); the repository fixture `tests/fixtures/brapi_petr4_1d.json` has daily `date` values at `13:00:00Z`, the official brapi docs show `03:00:00Z`, and the 5m fixture has a bar at the same instant as a daily bar. Record "meets" or the failing rule per writer in the milestone PR description. Any failing writer ⇒ `BLOCKED: pre-flight` until CS-35-13 lands. |
| **PF-35-5** | M1, M2 | this Spec, §4.2, §4.3.2, §4.3.4, §4.4.4, §4.7.1, §4.7.3, §4.8 G-PIT/G-FIGI/G-MEM | Diff the mirrored SPEC-0029 rules (baseline `main` @ `f407a18`) against the SPEC-0029 text on `main` when the milestone branch is cut: (1) the §4.9 generation CTE (`ORDER BY s.ingest_generation DESC, s.ingested_at DESC LIMIT 1`, `known_at <= ?` inside it) and the join on both `ingest_generation` and `ingested_at`; (2) the §4.8 frozen `order_by` and natural key of `fundamentals_accounts_pit`, `share_counts_pit`, `br_listing_pit`, `index_snapshots`, `index_snapshot_members`, `index_membership_pit`; (3) the §4.9 "absent or holds no `*.parquet` file" rule, including the `index_snapshots/` check for the three `index_*` datasets and the `cvm_capture_log/` check for capture-committed datasets; (4) §4.6.2 Strict (latest identity state first, then the test); (5) §4.11 E1 (B3 snapshot `known_at`), E2 (stores A–H) and E6 fixtures and the generation-atomicity fixture; (6) **the capture-commit rule**: §4.8 `capture_committed = true` for `fundamentals_accounts_pit`, `share_counts_pit` and `br_listing_pit`, the §4.8 capture-key invariant with its §4.5.2 re-inference exception, the §4.9 commit subquery (`c.known_at <= $as_of`, `c.outcome = 'committed'`, the four-column capture key `source`/`year`/`captured_at`/`ingested_at`), and coverage (`Captured`) from `committed` capture-log rows only (§4.3.3). Record "identical" or the exact differing line for each in the PR description of the milestone. Any difference ⇒ the milestone stops with `BLOCKED: pre-flight` until this Spec is amended. |

If a hard pre-flight item (PF-35-2 for M1, PF-35-5 for M1 and M2, PF-35-6 for every milestone, PF-35-3 for the item a milestone uses) is missing, the implementer stops with `BLOCKED: pre-flight`. There is no implementer fallback hunk. No pre-flight item adds logic: the job ceiling is read from the existing SPEC-0009 surface (§4.1), never from a new `_runtime` helper.

### 2.3 Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- `python/squant/src/squant/{__init__.py,_runtime,query,universe,fields,entities}/**`, `python/squant/{pyproject.toml,uv.lock,license-allowlist.toml}` (SPEC-0009, SPEC-0015)
- `python/squant/src/squant/{studio,apps}/**` including `studio/templates/**` (SPEC-0016)
- `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**` (SPEC-0017), `python/squant/src/squant/port/**` (SPEC-0024), `python/squant/src/squant/ai/**` (SPEC-0018)
- `crates/**` (every crate, including `crates/sentinel-squant/**` and `crates/sentinel-providers/{build.rs,src/lib.rs}`), `apps/**`
- **Sibling topics, disjoint by construction:** fundamentals ingestion and the CVM universe (SPEC-0029), BR rates and fixed income (SPEC-0030), official economic calendars (SPEC-0031), news providers (SPEC-0032). This Spec reads SPEC-0029 datasets and writes none; it defines no calendar, rate, curve or news type.

### 2.4 Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `.github/**`
- `tools/**`, `docs/**` (including `docs/architecture/**`, `docs/research/**`, `docs/progress.*`, `docs/history.jsonl`, `docs/ledger.json`), `specs/**`, `.sentinel/**` *(except `.sentinel/handoff.json`)*

> **Worktree, Branch & PR Hygiene (human owner, binding):** one worktree and one draft PR per milestone, opened before the first substantive commit. Commit and push after every coherent increment; CI runs on the PR; review happens on the PR diff; merge goes through the PR after the human stage-gate. Never commit `Cargo.lock`, `uv.lock` or `docs/progress.*`. Never run repo-wide formatters. Never use `[skip ci]`. This Spec adds **no** Python, Rust or npm dependency; if one turns out to be needed, stop with `BLOCKED: deps`.

---

## 3. Out of Scope

- **Persisting scores or breadth as production datasets** (a `derived_scores_pit` or `b3_breadth_pit` writer). Results are computed on demand in workers and returned as Arrow; a future storage Spec may persist them using the `known_at`/`vintage_id` columns defined here (CS-35-7).
- **Any ingestion, connector or writer**, including the SEC XBRL facts dataset (a future SEC EDGAR fundamentals Spec, SPEC-0029 FP-4; SPEC-0029 itself puts SEC fundamentals out of scope) and any B3 download. US scores run on fixtures until that dataset exists; live calls fail `DatasetUnavailable`.
- **Re-implementing SPEC-0029's Rust core in production paths beyond what §4.3.4 and §4.7.3 state.** This Spec mirrors only the PIT selection rule, the capture-commit visibility rule (commit subquery and committed-only coverage), the Strict identity rule (latest row first, then the test), the published-generation CTE with its pair join, the frozen orders it reduces with, and the membership completeness verdict, each pinned to the worked examples of SPEC-0029 as merged on `main` @ `f407a18` (G-PIT, G-FIGI (e), G-MEM, G-MEM-GEN) and re-checked by PF-35-5.
- **Desktop widgets, IPC commands, DataHub topics, MCP tools** for scores or breadth (a later UI Spec; CS-35-6 lists the requests).
- **Beneish 5-variable model** (no primary source; excluded by the inventory). **Altman zones that the papers do not state** (unconfirmed upper zones for Z″ and EMS are not used; Sentinel reports only documented boundaries and the Table 7 rating equivalent).
- **IFRS (`ifrs-full`) XBRL** for 20-F filers and non-USD units. Only `us-gaap` facts in `USD` (and `shares`) are scored; the single exception is the MVE share-count fallback `dei:EntityCommonStockSharesOutstanding` (§4.3.3).
- **Bank and insurer statement plans** (CVM) and SIC 6000–6799 issuers for Altman, Beneish and the two Greenblatt models: reported as `not_applicable` (§4.3.6).
- **Templates excluded** (Appendix B): intraday FX reversal, triangular FX arbitrage, leveraged-ETF rebalancing (need licensed intraday data), penny-stock shorting (no paper, no borrow data), B3 covered call and value-on-Ibovespa (legacy terminal's own strategies with `[obs]` parameters; options belong to an options Spec), lunchtime reversal (student thesis, intraday).
- **Interpretive alert signals** on breadth (zero crossings, overbought/oversold, ±500 summation regimes). Only the Zweig thrust event, which is definitional, is emitted.
- Editing SPEC-0015/0016/0017 code, the field catalog, the template list of SPEC-0016, or any shared registration file.

---

## 4. Contracts & Types

Rules **S2** (no `print(`; structured `logging` only; no blocking call in host code because there is none), **S3/D4** (results are `pyarrow.Table`; anything above 1,000 rows leaves the worker only as Arrow), **S5** (logs carry model ids, counts, durations and SHA-256 prefixes; never issuer names, values or literals), **S6** (no new dependency; SPEC-0028 export class propagated, §4.6), **D1** (issuers are keyed by official registry identifiers `CNPJ:<14>` and `CIK:<10>`, instruments by FIGI; no ticker is ever a key), **D3** (§4.2), **D5** (§4.7) apply. Allowed imports in production code: Python stdlib (including `zoneinfo`; on Windows the zone data comes from the `tzdata` wheel that SPEC-0015 §4.12 already pins as a transitive of its `data` group; if the frozen lock does not provide it, the implementer stops with `BLOCKED: deps`), `pyarrow`, `numpy`, `duckdb` (core layer, SPEC-0015 §4.12), `squant._runtime.job` (read only, for the ceiling), and in M3 only `squant.query`/`squant.universe`/`squant.backtest`/`squant.portfolio` (consumed, never edited). Forbidden: `socket`, `subprocess`, `ctypes`, `multiprocessing`, `requests`, `urllib.request`, `http.client`, `pandas` (in notebooks too), any network access. M1 and M2 never import `squant.query`, `squant.universe`, `squant.backtest` or `squant.portfolio` (§4.4.4, §4.7.1).

### 4.0 Sources and what was verified (2026-12-07)

| Topic | Primary source used | Verified facts |
|---|---|---|
| Piotroski F-score | Piotroski (2000), *JAR* 38 Suppl.: 1–41, doi:10.2307/2672906; reprint read at `https://tevgeniou.github.io/EquityRiskFactors/bibliography/ValueInvestingReview.pdf` | §2.3.1–2.3.4 and Table 1 definitions quoted in §4.4.1; ROA and CFO scaled by beginning-of-year total assets; ΔLEVER = change in total long-term debt *including the current portion* / **average** total assets; ΔTURN = sales / beginning-of-year assets in §2.3.3 vs average assets in Table 1; returns from the beginning of the fifth month after fiscal year-end; high-BM quintile from the prior fiscal year's distribution; low = 0–1, high = 8–9. |
| Altman Z, Z′, Z″, EMS | Altman (2000), "Predicting Financial Distress of Companies: Revisiting the Z-Score and ZETA Models" (mirror of the NYU Stern PDF); Altman (2002), NYU archive `02-41.pdf`; later author material (storyblok, abi.org) for 2.99 | Z = 1.2X1 + 1.4X2 + 3.3X3 + 0.6X4 + 1.0X5; 1.81 lower bound of the zone of ignorance; 2.675 lowest-error cutoff; Z′ coefficients and "gray area = 1.23 to 2.90" (Table 6 also prints "Z′ < 1.21" — a misprint, §4.4.2); Z″ = 6.56X1 + 3.26X2 + 6.72X3 + 1.05X4, "below 1.10 indicate a distressed condition"; EMS = Z″ + 3.25 with 0 ≡ D; Table 7 rating equivalents (AAA 8.15 … D 0). |
| Beneish M-score | Beneish, Lee & Nichols (2013), *FAJ* 69(2), Exhibit A1 and appendix text, which replicate Beneish (1999) *FAJ* 55(5) Table 3 | M = −4.84 + 0.920 DSR + 0.528 GMI + 0.404 AQI + 0.892 SGI + 0.115 DEPI − 0.172 SGAI + 4.679 Accruals − 0.327 LEVI; cutoff −1.78 (Type I:II cost 20:1–30:1); variable definitions (§4.4.3); Exhibit A1 scales Accruals by total assets *t*, the appendix prose by average total assets (§4.4.3 decision). |
| Breadth | StockCharts ChartSchool pages: advance-decline-line, mcclellan-oscillator, mcclellan-summation-index, arms-index-trin, percent-above-moving-average, net-new-52-week-highs; Zweig thrust via the inventory's [doc] citations (StockCharts/Arthur Hill; McClellan Financial) | RANA = (A−D)/(A+D) ×1000; EMA multipliers .10 and .05; "The first EMA calculation is a simple average"; SI = previous SI + oscillator, "The very first Summation Index is simply the value of the McClellan Oscillator"; AD line first value = net advances of the first period; TRIN = (A/D)/(UV/DV), Richard W. Arms, 1967; a 10-day SMA appears only as an example on a Nasdaq chart and the volume unit is not stated, so `trin_sma = 10` and `volume_measure = "shares"` are **Sentinel defaults**, not verified facts; % above SMA uses simple averages (50/150/200) and divides by the total number of index members (Sentinel divides by qualified members, a stated deviation, §4.7.2 and Appendix A); new highs/lows over 52 weeks, close-vs-intraday not specified. |
| OLMAR | Li & Hoi (2012), ICML, arXiv:1206.4626 | x̃ₜ₊₁ = MAₜ(w)/pₜ; λ = max{0, (ε − bₜ·x̃)/‖x̃ − x̄1‖²}; projection onto the simplex; "we empirically set the parameters, that is, ϵ = 10 and w = 5". |
| IBS | Pandey & Joshi (2023), arXiv:2306.12434 (HTML v1) | IBS = (C − L)/(H − L); min-max strategy (long the min-IBS ETF, short the max-IBS ETF); "We enter at close of the current day and exit at the close of the next day"; 15 country ETFs, 2009–2019. |
| Greenblatt EY + ROC | magicformulainvesting.com "How it works"; AAII article (inventory [doc]); Greenblatt (2005) | keep at least 20 stocks; hold about one year; EY = EBIT/EV, ROC = EBIT/(net working capital + net fixed assets) per AAII. The official page states neither a market-cap floor nor sector exclusions. The AAII article uses a $50M minimum market cap, excludes financials and utilities, and defines EV as equity (including preferred) plus interest-bearing debt minus *excess* cash. **Sentinel approximations (deviations, §4.4.6):** EV = MVE + LTD_TOTAL − CASH (all cash, preferred only through MVE), ROC capital = CA − CL + PPE_NET, no market-cap floor, utilities not excluded (no sector source, CS-35-2). |
| Faber rotation | Faber (2010), SSRN 1585517 (abstract via secondary pages; SSRN returned 403); Faber (2007), SSRN 962461 | monthly ranking on trailing total return, top 1–3 equal weight, trend filter on a 10-month SMA. Lookback grid: Architect verifies (PF-35-3). |
| Licences | SPEC-0028 §4.3.3 policy registry (the authority); CVM dataset pages (ODbL); `https://opendatacommons.org/licenses/odbl/summary/`; `https://www.sec.gov/privacy`; SPEC-0029 `redistributable = false` for B3 portfolio imports | §4.6. |
| Knowledge time of a daily bar | `/AGENTS.md` D3 (date-only field → start of the next day in the source zone); `crates/sentinel-providers/src/official/b3_cotahist/parser.rs` ("Trade date at midnight UTC"); `crates/sentinel-providers/src/brapi/mod.rs` (stores the vendor epoch unchanged: `13:00:00Z` in `tests/fixtures/brapi_petr4_1d.json`, `03:00:00Z` in the official brapi history docs, so it does **not** meet the convention yet: PF-35-6, CS-35-13); SPEC-0015 §4.3 (`raw_ohlcv` has no interval or source column); SPEC-0028 §4.4.7 vectors | §4.2. |

### 4.1 Package layout and public surface

```
python/squant/src/squant/scores/      M1: public API in __init__.py
python/squant/src/squant/breadth/     M2: public API in __init__.py
python/squant/src/squant/strategies/  M3: public API in __init__.py; notebooks/*.py are Marimo apps
```

```python
# squant.scores
def score_at(issuers: Sequence[str], *, model: Model, as_of: datetime, variant: AltmanVariant | None = None,
             mode: Mode = Mode.LATEST_KNOWN, fiscal_period_end: date | None = None,
             turnover_base: TurnoverBase = TurnoverBase.BEGINNING,
             eq_offer_min_increase: float = 0.0,       # BR: relative share-count increase (fraction)
             eq_offer_min_proceeds_usd: float = 0.0,   # SEC: absolute proceeds in USD
             mve_figis: Mapping[str, Mapping[str, str]] | None = None,
             profiles: Mapping[str, IssuerProfile] | None = None) -> ScoreResult: ...
def score_vintages(issuer: str, *, model: Model, fiscal_period_end: date, as_of: datetime, **same_kwargs) -> ScoreResult: ...
def recommend_altman_variant(profile: IssuerProfile) -> tuple[AltmanVariant, str]: ...   # never applied implicitly
def compute(model: Model, inputs: ScoreInputs, **kernel_kwargs) -> ScoreResult: ...       # pure, no I/O (tests, notebooks)
def issuers_of(figis: Sequence[str], *, on: date, as_of: datetime) -> pa.Table: ...      # FIGI → issuer, Strict (§4.2)

class Model(StrEnum):
    PIOTROSKI = "piotroski"; ALTMAN = "altman"; BENEISH = "beneish"
    GREENBLATT_EY = "greenblatt_ey"; GREENBLATT_ROC = "greenblatt_roc"; BOOK_TO_MARKET = "book_to_market"  # §4.4.6

# squant.breadth
def breadth(universe: str | Sequence[str], *, start: date, end: date, as_of: datetime,
            params: BreadthParams = BreadthParams(), session_reference: str | None = None,
            allow_incomplete: bool = False) -> pa.Table: ...
# universe: "IDX:<index_id>" (PIT membership, §4.7.1) or a sequence of "FIGI:<figi>" literals (static, flag static_universe)
def compute(panel: pa.Table, *, params: BreadthParams = BreadthParams(), sessions: pa.Table | None = None,
            genesis: str) -> pa.Table: ...  # pure; sessions = (session_date, session_known_at, session_flags)

# squant.strategies
def list_templates() -> pa.Table: ...                    # from manifest.toml
def template_source(template_id: str) -> str: ...        # notebook text; copying into a project is SPEC-0016's job (CS-35-4)
```

`as_of` is mandatory everywhere (keyword-only, no default). A call without it raises Python's own `TypeError` (missing keyword-only argument). A naive `datetime` raises `ValueError("as_of must be timezone-aware")`.

**Job ceiling (`_guard.py`, one copy per package).** `job_ceiling() -> datetime | None` reads `squant._runtime.job.context()` (SPEC-0009 §4.6) and returns its `as_of_ceiling`. An `as_of` later than the ceiling raises `ValueError("as_of beyond job ceiling")`. **Outside a job** (unit tests, a notebook opened outside a SPEC-0009 job) there is no ceiling, by explicit decision: the ceiling is a job-level guard, and `as_of` stays mandatory regardless. "Outside a job" means `context()` returns `None` or raises `LookupError`; any other exception propagates. The output metadata then records `squant.job_ceiling = "none"`, otherwise the ceiling's RFC 3339 UTC string. SPEC-0009 does not yet document `context()` outside a job; CS-35-9 asks it to fix that behaviour to one of these two signals. No new `_runtime` function is added.

### 4.2 Knowledge time, vintages and identity (Rules D1, D3)

- **Inputs keep their source `known_at`.** CVM rows carry the `known_at` written by SPEC-0029 §4.3.3 rule (a): `max(source_known_at, captured_at, floor + 1 ns)`, i.e. the SPEC-0010 A1 connector instant (e.g. `DT_RECEB 2024-03-28` → `2024-03-29T03:00:00Z`) only when Sentinel captured the content no later than that instant, and otherwise the capture instant (basis `capture_time` or `capture_floor`). `source_known_at` is never read by this Spec. SEC rows carry the `known_at` of the future SEC EDGAR fundamentals dataset (CS-35-1), which must follow SPEC-0010 A1: the filing's acceptance instant when the accession appears in Submissions, otherwise the start of `filed + 1 day` in `America/New_York`. Corporate actions carry their stored `known_at` (Int64 ns). Membership rows use SPEC-0029's `PIT = greatest(known_at, coalesce(identity_known_at, known_at))`, never `known_at` alone. This Spec never reads a period end as a knowledge time.
- **Knowledge instant of a daily bar (Sentinel decision, D3).** `raw_ohlcv` has no publication, interval or source column (SPEC-0015 §4.3). This Spec relies on one **storage convention**: every daily bar is stored with `timestamp_ns` = `00:00:00Z` of its exchange trade date, and no non-daily bar is stored at a whole-UTC-day instant. `b3_cotahist` meets it (`parser.rs`: "Trade date at midnight UTC"). `brapi` does not yet meet it: it stores the vendor epoch unchanged (`13:00:00Z` or `03:00:00Z` for a daily bar), and a 5m bar can share that instant, so no query can tell its daily rows from its intraday rows. The convention is therefore a hard pre-flight (PF-35-6) and a cross-spec need (CS-35-13); this Spec never guesses a session from a non-midnight timestamp. Under the convention the timestamp is a date, not a close instant, so the bar is a **date-only field**: `session_date = UTC civil date of timestamp_ns`, and `bar_known_at(session_date, zone) = the first instant of civil day session_date + 1 in zone` (`_time.date_known_at`, DST-aware, the same rule and vectors as SPEC-0028 §4.4.7). Zones: `America/Sao_Paulo` for B3 instruments (every breadth input; MVE of `cnpj` issuers) and `America/New_York` for MVE of `sec_cik` issuers. Rows whose `timestamp_ns` is not exactly `00:00:00Z` are not daily bars under the convention; every bar query excludes them in SQL (`timestamp_ns % 86400000000000 = 0`). This filter is a guard, not a discriminator: it is correct only because PF-35-6 holds. The bar bound, Q-MVE-BAR, Q-BARS and the §4.5.1 `F(d)` derivation all assume daily rows at `00:00:00Z`, so they are unchanged by this decision. If a later Spec also adds an explicit interval column to `raw_ohlcv`, an amendment may replace the `%` filter with that column; the `00:00:00Z` rule stays. No count of excluded rows is kept or reported: counting them would read rows beyond the visibility bound and break pruning invariance. No source in v1 supplies a close instant for `raw_ohlcv`; using one needs an amendment. `zoneinfo` failing to load a zone raises `TimezoneDataUnavailable(zone)`; there is never a UTC fallback.
- **Bar visibility in SQL.** `bar_known_at(D, zone) <= as_of` ⇔ `D <= local_date(as_of, zone) − 1 day`. Loaders therefore bind `timestamp_ns <= ?` with the epoch-ns of `00:00:00Z` on `local_date(as_of, zone) − 1 day`. A bar is invisible at every `as_of` inside its own session and evening (G-TIME, G-BAR).
- **Every load filters knowledge in SQL** with bound parameters (no string interpolation): `known_at <= ?` for every dataset that has it, the identity predicate `(identity_known_at IS NULL OR identity_known_at <= ?)` for `br_listing_pit`, `index_snapshot_members` and `index_membership_pit`, the SPEC-0029 §4.9 **commit subquery** `COMMIT(t)` (§4.4.4) for the three capture-committed datasets this Spec reads (`fundamentals_accounts_pit`, `share_counts_pit`, `br_listing_pit`), `outcome = 'committed'` for every `cvm_capture_log` read, the SPEC-0029 §4.9 published-generation CTE and its `(ingest_generation, ingested_at)` pair join for the three `index_*` datasets (§4.7.1), and the bar bound above for `raw_ohlcv`. Selection rules (§4.3.4, §4.7.1) run in Python on the returned rows. Every pure function that takes `as_of` raises `FutureRowInInput` when given a row whose determining knowledge time (below) is after `as_of` (SPEC-0029 PIT invariant).
- **Capture commit and determining knowledge time (SPEC-0029 §4.3.3, §4.8, §4.9 @ `f407a18`).** A row of `fundamentals_accounts_pit`, `share_counts_pit` or `br_listing_pit` is visible at `as_of` only when its own knowledge filter holds **and** a `committed` `cvm_capture_log` row with the same capture key `(capture_source, capture_year, captured_at, ingested_at)` has `known_at <= as_of`. Every read of these datasets (in `score_at`, `score_vintages` and `issuers_of`) carries `COMMIT(t)`, so rows of a capture that crashed before its commit, and rows of a failed attempt that a retry superseded, are never read, at any `as_of` (G-PIT store H). The **determining knowledge time** `k(r)` of such a row is the first instant at which it is visible: `k(r) = max(known_at, captured_at)` for `fundamentals_accounts_pit` and `share_counts_pit`, and `k(r) = max(PIT, captured_at)` for `br_listing_pit`, because the committing row's `known_at` equals its `captured_at` (SPEC-0029 §4.8). SPEC-0029's capture-key invariant (`captured_at <= known_at` on every row of a capture-committed dataset) makes `k(r) = known_at` (or `PIT`) for every such row **except** a SPEC-0029 §4.5.2 re-inference row of `share_counts_pit` and the class-2 rows recomputed from it (`outstanding_ex_treasury`): such a row keeps the original filing's `known_at` but carries the capture key of the later capture that wrote it, so `k(r)` is that capture's `captured_at`, the instant of its commit, which is later than `known_at` (G-FIGI (e)). The loader therefore never trusts the invariant: it computes `k(r)` from the row's own `captured_at` for every row. Wherever this Spec uses the knowledge time, `known_at` or `PIT` of a row of these three datasets as a determining knowledge time (score `known_at`, `determined_by_known_at`, `identities.pit_ns`, `provenance.known_at`, `issuers_of.known_at`, the `score_vintages` breakpoints), it means `k(r)`. Selection orders are unchanged: they rank by the stored columns exactly as SPEC-0029 §4.8 freezes them. One stored `known_at` can thus belong to two rows of one key with different `k(r)`; they never share a score `vintage_id` (their `row_sha256` differs, §4.2 `inputs`), and each score row's `known_at` is the `k(r)` of the rows it used.
- **Determining rows.** For a score row, the determining rows are: every chosen input fact; every `committed` `cvm_capture_log` row that made an input `not_visible_captured`; the share-count rows used (EQ_OFFER, MVE); the **class-FIGI candidate set** of every class looked up (below), whatever its outcome (resolved, `class_figi_unavailable` or `class_figi_ambiguous`); every corporate-action event that entered a split factor or caused the US MVE refusal; the MVE bar (its knowledge instant is `bar_known_at`); for a CVM score, the visible DFP row of period *t* with the minimum `known_at` among the rows that decided the `con`/`ind` choice (§4.3.2: the first visible `con` row when `con` is used; none when `ind` is used, because that choice rests on absence); and, for every `Unresolved` caused by visible rows (`not_visible_captured`, `ambiguous`, `not_reported`, `unit_unsupported`, `class_figi_unavailable` with a non-empty candidate set, `class_figi_ambiguous`, `invalid_corporate_action`, `sign_anomaly`, `plan_mismatch`), the max knowledge time of those rows, carried in `Unresolved.determined_by_known_at`. Only these reasons are absence-only and contribute nothing: `not_visible_pre_capture`, `not_visible`, `period_unmatched`, and `class_figi_unavailable` with an **empty** candidate set (no visible `br_listing_pit` row of that `(issuer, share_class)` at all). The reason is that a visible row can *cause* `class_figi_unavailable` (a newer version that sets `valid_to` before the date, or an identity transition to an unresolved state, SPEC-0029 "Transition to unresolved"); if such a row contributed nothing, the output would get a `known_at` earlier than the information that produced it (D3).
- **Score row `known_at`** = the max knowledge time over its determining rows (for rows of `fundamentals_accounts_pit`, `share_counts_pit` and `br_listing_pit`, their determining knowledge time `k(r)` above; under the capture-key invariant this is `known_at`, or `PIT` for `br_listing_pit`). Because the stores are append-only, this is the first instant at which that exact output became visible. It is never earlier than any determining row's publication.
- **Score `vintage_id`** = `"sha256:" + hex(SHA-256(canonical JSON))` of `{"series_id", "model_version", "issuer_scheme", "issuer_id", "observation_date", "mode", "variant", "turnover_base", "eq_offer_min_increase", "eq_offer_min_proceeds_usd", "profile", "inputs", "unresolved", "events", "identities", "mve_bar"}` (keys sorted, no whitespace, UTF-8, floats as `float.hex()`):
  - `profile`: `[sic, source_plan]` of the caller-supplied `IssuerProfile` of this issuer (`sic` may be null), or null when `profiles` is `None` or has no entry for the issuer. A profile carries no knowledge time (it is caller input, like `mve_figis`), so it never enters `known_at`; when one is supplied the row gets flag `profile_caller_supplied`;
  - `inputs`: sorted `[input_name, period_end, source_provider, source_vintage_id, source_row_key, value]`; `source_row_key` is the CVM `row_sha256` hex (so a CVM silent revision with an unchanged version gets a new id) or the SEC `accn|tag|unit`;
  - `unresolved`: sorted `[input_name, period_end, reason]`;
  - `events`: sorted `[figi, kind, ex_date, known_at_ns, ratio_numerator, ratio_denominator]` of every event used for the split factor or the MVE refusal;
  - `identities`: sorted `[issuer_id, share_class, ticker, valid_from, valid_to, resolution_state, figi, pit_ns, row_sha256]` of every row of every class-FIGI candidate set looked up (§4.2 Class → FIGI), whatever the outcome; a caller-supplied FIGI is `[issuer_id, share_class, null, null, null, "caller_supplied", figi, null, null]`;
  - `mve_bar`: `[figi, session_date, close]` or null.
  
  Two outputs that differ in any determining row never share a `vintage_id`; recomputing the same rows reproduces it.
- **Series ids (D1, neutral naming):** `score:piotroski:f9`, `score:altman:z1968`, `score:altman:zprime`, `score:altman:zdoubleprime`, `score:altman:ems`, `score:beneish:m8`, `score:greenblatt:ey`, `score:greenblatt:roc`, `score:value:bm`; breadth `breadth:<index_id>:<indicator>` (e.g. `breadth:IBOV:mcclellan_ra`). These are SQuant output ids, not series addresses: they are outside the SPEC-0033 §4.2.1 `PREFIX:CODE` grammar, are never on its reserved list, and no `PrefixHandler` may claim them.
- **Model versions (frozen constants in `_model.py`):** `piotroski2000.v1`, `altman1968.v1`, `altman2000.zprime.v1`, `altman2002.zdoubleprime.v1`, `altman2002.ems.v1`, `beneish1999.table3.v1`, `greenblatt2005.ey.v1`, `greenblatt2005.roc.v1`, `piotroski2000.bm.v1`. A coefficient change needs a new constant and a Spec amendment.
- **Issuer literals:** `CNPJ:<14 chars>` (scheme `cnpj`, as in SPEC-0029 §4.1 and its CS-4) and `CIK:<10 digits>` (scheme `sec_cik`; the literal is new and SPEC-0015 is asked to own it next to `CNPJ:`, CS-35-12). Bare tickers, names or unpadded CIKs raise `NonCanonicalIdentifier`.
- **`observation_date`** of a score = the fiscal period end of year *t*. Breadth `observation_date` = the B3 session date (`session_date` above).
- **Class → FIGI (Strict, SPEC-0029 §4.5.3/§4.6.2 @ `f407a18`).** Share counts are issuer-level facts with no FIGI (SPEC-0029 §4.5.1). The FIGI of class `c` of issuer `i` on date `d` at `as_of` is taken, in this order: (1) `mve_figis[i][c]` when the caller passes it (recorded with `pit_ns = null` in `identities` and flag `figi_caller_supplied`); (2) otherwise, in exactly these three steps:
  1. **Load:** the `br_listing_pit` rows with `level = 'security'` and `issuer_id = i`, filtered in SQL by `known_at <= as_of`, `(identity_known_at IS NULL OR identity_known_at <= as_of)` and the commit subquery `COMMIT(t)` (§4.4.4). No other predicate is applied before step 2; in particular `resolution_state`, `figi`, `valid_from` and `valid_to` are **not** filtered in SQL.
  2. **Reduce:** keep, per SPEC-0029 natural key `(issuer, level, share_class, ticker, valid_from)`, the first row under SPEC-0029's frozen order for `br_listing_pit`: `known_at DESC`, `identity_known_at DESC NULLS LAST`, `ingested_at DESC`, `row_sha256 ASC`. (`PIT DESC` leads only in `index_membership_pit`; here several rows of one key can share a `PIT`.) The **candidate set** of `(i, c)` = the reduced rows with `share_class = c`.
  3. **Test:** a candidate qualifies iff `resolution_state = 'verified'`, `figi` is not null and `valid_from <= d < coalesce(valid_to, +∞)`. Exactly one distinct qualifying FIGI ⇒ resolved. Two or more ⇒ `class_figi_ambiguous`. Zero ⇒ `class_figi_unavailable`, with detail `no_candidate` (empty candidate set; absence-only), `identity_unresolved` (some candidate has `valid_from <= d < coalesce(valid_to, +∞)` but none is verified with a FIGI) or `no_listing_on_date` (otherwise).
  
  Filtering on `verified` before step 2 is forbidden: it would pick a stale verified identity after a transition to unresolved, against SPEC-0029 Strict. Every row of the candidate set, whatever the outcome, enters `identities` (the 9-tuple defined in the vintage payload above, `figi` null allowed) and `provenance` (`kind = identity`), and its `PIT = greatest(known_at, coalesce(identity_known_at, known_at))` is a determining knowledge time; for a non-resolved outcome with a non-empty candidate set, `determined_by_known_at` = the max `PIT` of the candidate set. `entity_map` is never used for this, and no ticker is ever matched. US issuers have no `br_listing_pit` rows, so their FIGI comes only from `mve_figis` (CS-35-2). `mve_figis` keys: issuer literal → `{"on": "BBG…", "pn": "BBG…"}` for `cnpj` issuers, `{"common": "BBG…"}` for `sec_cik` issuers; any other key raises `ValueError`.
- **FIGI → issuer (`issuers_of`, `identity.py`; the reverse of Class → FIGI, for M3 universes).** `issuers_of(figis, on = d, as_of = X)` uses the same three steps with one change: step 1 loads **every** `br_listing_pit` row with `level = 'security'` (no `issuer_id` predicate; same SQL knowledge filter, `COMMIT(t)` included, nothing else), and step 2 reduces per natural key under the same frozen order. For each FIGI `f`, the **key set** of `f` = every natural key with at least one loaded row (before reduction) whose `figi = f`; the **candidates** of `f` = the reduced rows of those keys. Test: a candidate qualifies iff `resolution_state = 'verified'`, `figi = f` and `valid_from <= d < coalesce(valid_to, +∞)`. Exactly one distinct `(issuer_scheme, issuer_id, share_class)` among qualifying candidates ⇒ `state = resolved`; two or more ⇒ `ambiguous`; none ⇒ `unresolved`. Output columns: `figi` (utf8, `FIGI:` literal), `issuer?` (`CNPJ:<14>` literal), `share_class?`, `state`, `known_at?` (timestamp[ns, UTC]: the max `PIT` over the candidates of `f`; null when `f` has no candidate, the only absence-only case), `evaluated_as_of`. A key whose latest row drops the FIGI (a transition to unresolved, SPEC-0029 Strict) keeps the key in the key set, so the lookup turns `unresolved` at that row's `PIT`. US FIGIs have no `br_listing_pit` row and return `unresolved` (CS-35-2). Schema metadata as in §4.4.5; the only provider is `cvm_dados_abertos`. A non-`FIGI:` literal raises `NonCanonicalIdentifier`; `br_listing_pit` unavailable raises `DatasetUnavailable` (§4.4.4 rule).

### 4.3 Score inputs (M1, `inputs.py`, `pit.py`, `periods.py`, `loaders.py`)

#### 4.3.1 Canonical score inputs

```python
class ScoreInput(StrEnum):
    TOTAL_ASSETS = "total_assets"; CURRENT_ASSETS = "current_assets"; CURRENT_LIABILITIES = "current_liabilities"
    TOTAL_LIABILITIES = "total_liabilities"; BOOK_EQUITY = "book_equity"; RETAINED_EARNINGS = "retained_earnings"
    REVENUE = "revenue"; GROSS_PROFIT = "gross_profit"; SGA = "sga"; EBIT = "ebit"
    INCOME_BEFORE_EXTRAORDINARY = "income_before_extraordinary"; CFO = "cfo"; DEPRECIATION = "depreciation"
    RECEIVABLES = "receivables"; PPE_NET = "ppe_net"; CASH = "cash"
    LTD_TOTAL = "ltd_total"            # long-term debt incl. current portion (Piotroski ΔLEVER)
    LTD_NONCURRENT = "ltd_noncurrent"  # long-term debt excl. current portion (Beneish LEVI, with current liabilities)
    EQUITY_ISSUANCE = "equity_issuance"  # SEC: proceeds from issuance of common stock (flow)
    SHARES_ISSUED_ON = "shares_issued_on"  # BR: issued paid-in ON shares (stock; SPEC-0029 share_counts_pit)
    SHARES_ISSUED_PN = "shares_issued_pn"  # BR: issued paid-in PN shares

@dataclass(frozen=True)
class Resolved:
    value: float; known_at: datetime; vintage_id: str; source_ref: str   # "cvm:dfp:con:3.01" | "us-gaap:Revenues:USD"
    source_provider: str; source_row_key: str                            # §4.2 vintage payload
    flags: frozenset[str]                                                 # e.g. {"ebit_proxy", "approx"}

class UnresolvedReason(StrEnum):
    NOT_VISIBLE_PRE_CAPTURE = "not_visible_pre_capture"  # CVM: SPEC-0029 NotVisible { coverage: PreCapture }
    NOT_VISIBLE_CAPTURED = "not_visible_captured"        # CVM: SPEC-0029 NotVisible { coverage: Captured }
    NOT_VISIBLE = "not_visible"                          # SEC facts, share counts: no visible row for the key
    NOT_REPORTED = "not_reported"                        # SEC: the period's filing is visible but lacks the tag
    SIGN_ANOMALY = "sign_anomaly"; PLAN_MISMATCH = "plan_mismatch"; UNIT_UNSUPPORTED = "unit_unsupported"
    AMBIGUOUS = "ambiguous"; PERIOD_UNMATCHED = "period_unmatched"
    CLASS_FIGI_UNAVAILABLE = "class_figi_unavailable"; CLASS_FIGI_AMBIGUOUS = "class_figi_ambiguous"
    INVALID_CORPORATE_ACTION = "invalid_corporate_action"   # non-positive or kind-inconsistent ratio (SPEC-0002 rule)

@dataclass(frozen=True)
class Unresolved:
    reason: UnresolvedReason; detail: str
    determined_by_known_at: datetime | None   # e.g. the capture row behind NOT_VISIBLE_CAPTURED; None for absence

@dataclass(frozen=True)
class AnnualInputs:
    issuer: str; period_end: date; period_start: date | None
    values: Mapping[ScoreInput, Resolved | Unresolved]

@dataclass(frozen=True)
class EventRef:  # one corporate_actions row used by the score (§4.2 vintage payload)
    figi: str; kind: Literal["split", "reverse_split", "bonus"]; ex_date: date; known_at: datetime
    ratio_numerator: float; ratio_denominator: float

@dataclass(frozen=True)
class SplitFactor:  # per share class, ex-date in (end t−1, end t], known_at <= as_of
    share_class: Literal["on", "pn"]; figi: str | None
    factor: float | Unresolved               # Π ratio_numerator/ratio_denominator (new shares per old share)
    events: tuple[EventRef, ...]

@dataclass(frozen=True)
class ScoreInputs:  # what every kernel receives
    t: AnnualInputs; t1: AnnualInputs | None; t2: AnnualInputs | None
    mve: Resolved | Unresolved | None; profile: IssuerProfile | None
    split_factors_t1_to_t: tuple[SplitFactor, ...]   # BR only; empty for SEC

@dataclass(frozen=True)
class IssuerProfile: issuer: str; sic: int | None; source_plan: Literal["cvm_general", "cvm_financial", "unknown"]
```

#### 4.3.2 CVM input map (DFP only; `fundamentals_accounts_pit` of SPEC-0029)

An input matches only when **both** the account code and the normalized description (case-folded, accents stripped, whitespace collapsed; the same normalization as SPEC-0029 §4.3.2) match. Only `dataset = 'dfp'` rows are used (annual model). Rows whose literal is shared with SPEC-0029's frozen metric map must be byte-identical to it. All literals and signs are *(PF-35-2)*.

| Input | Stmt | Code(s) | Normalized description | Value used | Flags always set |
|---|---|---|---|---|---|
| `total_assets` | BPA | `1` | `ativo total` | as reported | — |
| `current_assets` | BPA | `1.01` | `ativo circulante` | as reported | — |
| `cash` | BPA | `1.01.01` | `caixa e equivalentes de caixa` | as reported | — |
| `receivables` | BPA | `1.01.03` | `contas a receber` | as reported | — |
| `ppe_net` | BPA | `1.02.03` | `imobilizado` | as reported | — |
| `current_liabilities` | BPP | `2.01` | `passivo circulante` | as reported | — |
| `total_liabilities` | BPP | `2.01` + `2.02` | `passivo circulante` + `passivo nao circulante` | sum | `derived` |
| `ltd_total` | BPP | `2.01.04` + `2.02.01` | `emprestimos e financiamentos` (both) | sum | `ltd_includes_short_term_borrowings` |
| `ltd_noncurrent` | BPP | `2.02.01` | `emprestimos e financiamentos` | as reported | — |
| `book_equity` | BPP | `2.03` | `patrimonio liquido consolidado` \| `patrimonio liquido` | as reported | — |
| `retained_earnings` | BPP | `2.03.04` + `2.03.05` | `reservas de lucros` + `lucros/prejuizos acumulados` | sum | `re_br_reserves_proxy` |
| `revenue` | DRE | `3.01` | `receita de venda de bens e/ou servicos` | as reported | — |
| `gross_profit` | DRE | `3.03` | `resultado bruto` | as reported | — |
| `sga` | DRE | `3.04.01` + `3.04.02` | `despesas com vendas` + `despesas gerais e administrativas` | `−(v1 + v2)` | `expense_sign_normalized` |
| `ebit` | DRE | `3.05` | `resultado antes do resultado financeiro e dos tributos` | as reported | — |
| `income_before_extraordinary` | DRE | `3.09` | `resultado liquido das operacoes continuadas` | as reported | `ib_continuing_ops_incl_nci` |
| `cfo` | DFC (MD or MI) | `6.01` | `caixa liquido atividades operacionais` | as reported | — |
| `depreciation` | DVA | `7.04.01` | `depreciacao, amortizacao e exaustao` | `−v` | `dep_includes_amortization`, `approx` |
| `shares_issued_on` / `shares_issued_pn` | — | SPEC-0029 `share_counts_pit`, `kind = 'issued_paid_in'`, `share_class = 'on'` / `'pn'`, `reference_date` = period end exactly, `value_shares` not null | — | `value_shares` | propagate `approx` |

- **Sign rule.** Rows marked `−v` or `−(v1 + v2)` are expense or retention lines that CVM reports as negatives. The check runs on **each addend**: for `sga`, `3.04.01` and `3.04.02` are each sign-checked; for `depreciation`, `7.04.01`. A strictly positive source value in any checked addend yields `Unresolved(SIGN_ANOMALY)`; zero is accepted. No other input is sign-transformed.
- **Consolidation.** If any DFP row of the issuer for period *t* visible at `as_of` is consolidated (`con`), every input of every period of that score uses `con`; otherwise every input uses `ind` (flag `individual_statements`). Never mixed.
- **Sum inputs** require every addend from the same filing (`dt_refer`, `version`); otherwise `Unresolved(AMBIGUOUS)`. An addend that is not visible makes the sum carry that addend's reason.
- **Share counts** (`share_counts_pit`, issuer-level, no FIGI): candidates are the rows of `(issuer, share_class, kind, reference_date)` visible at `as_of`, i.e. `known_at <= as_of` **and** a committed capture known at `as_of` (`COMMIT(t)`, §4.4.4); the chosen row is the first under SPEC-0029's frozen order (`known_at DESC`, `version DESC`, `ingested_at DESC`, `row_sha256 ASC`), and its determining knowledge time is `k(r) = max(known_at, captured_at)` (§4.2). A SPEC-0029 §4.5.2 re-inference row (same `known_at`, later `ingested_at`, the capture key of the later capture) is therefore a candidate only from its capture's commit, ranks first from then on, and gives the score a `known_at` no earlier than that commit (G-FIGI (e)). No row ⇒ `not_visible`. A chosen row with `value_shares` null (SPEC-0029 `ScaleUnresolved`) ⇒ `unit_unsupported` with detail `scale_unresolved`; the raw value is never used.

#### 4.3.3 SEC XBRL input map (`us-gaap`, unit `USD`; `shares` for share counts)

Input table contract (the dataset of the future SEC EDGAR fundamentals Spec, CS-35-1; until it exists, fixtures only, read from `<root>/sec_xbrl_facts_pit/**/*.parquet`): `issuer_id` (CIK, 10 digits), `taxonomy`, `tag`, `unit`, `period_start?` (date), `period_end` (date), `value` (f64), `accn`, `form`, `fy?`, `fp?`, `known_at` (timestamp ns UTC, SPEC-0010 A1), `vintage_id` (= `accn`, SPEC-0010 §4.3), `source_provider` (`sec_edgar`). The dataset name is a placeholder that CS-35-1 confirms; a rename is a one-line amendment. Accepted forms: `10-K`, `10-K/A`, `20-F`, `20-F/A`, `40-F`, `40-F/A`. Only `taxonomy = 'us-gaap'` facts are read, with one exception: `taxonomy = 'dei'` is read for the single tag `EntityCommonStockSharesOutstanding` (the MVE shares fallback below). The first tag in each list that resolves for **every period the kernel needs** is used for all of them (so ratios never mix tags); a lower-ranked tag sets `tag_fallback:<tag>`.

| Input | Tags in preference order | Notes |
|---|---|---|
| `total_assets` | `Assets` | instant |
| `current_assets` / `current_liabilities` | `AssetsCurrent` / `LiabilitiesCurrent` | instant |
| `total_liabilities` | `Liabilities`; else `Assets − StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest` | fallback flag `liabilities_derived` |
| `book_equity` | `StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest`, `StockholdersEquity` | |
| `retained_earnings` | `RetainedEarningsAccumulatedDeficit` | |
| `revenue` | `Revenues`, `RevenueFromContractWithCustomerExcludingAssessedTax`, `SalesRevenueNet` | duration |
| `gross_profit` | `GrossProfit`; else `revenue − CostOfRevenue`; else `revenue − CostOfGoodsAndServicesSold` | fallback flag `gross_profit_derived` |
| `sga` | `SellingGeneralAndAdministrativeExpense` | |
| `ebit` | `OperatingIncomeLoss` | always `ebit_proxy` |
| `income_before_extraordinary` | `IncomeLossFromContinuingOperationsIncludingPortionAttributableToNoncontrollingInterest`, `IncomeLossFromContinuingOperations`, `ProfitLoss`, `NetIncomeLoss` | `IncomeLossFromContinuingOperationsAttributableToParent` does not exist (inventory: 404) and is never queried. The fallbacks break the Q2 perimeter (consolidated, continuing operations, including NCI), so each adds a specific flag besides `tag_fallback:<tag>`: `IncomeLossFromContinuingOperations` → `ib_parent_only`; `ProfitLoss` → `ib_includes_discontinued`; `NetIncomeLoss` → `ib_parent_only`, `ib_includes_discontinued` |
| `cfo` | `NetCashProvidedByUsedInOperatingActivities` | |
| `depreciation` | `Depreciation`; `DepreciationDepletionAndAmortization`, `DepreciationAndAmortization` | the two fallbacks set `dep_includes_amortization` |
| `receivables` | `AccountsReceivableNetCurrent`, `ReceivablesNetCurrent` | |
| `ppe_net` | `PropertyPlantAndEquipmentNet` | |
| `cash` | `CashAndCashEquivalentsAtCarryingValue` | |
| `ltd_total` | `LongTermDebt`; else `LongTermDebtNoncurrent + LongTermDebtCurrent`; else `LongTermDebtNoncurrent` | last fallback flags `ltd_noncurrent_only`, `approx` |
| `ltd_noncurrent` | `LongTermDebtNoncurrent`; else `LongTermDebt − LongTermDebtCurrent` | |
| `equity_issuance` | `ProceedsFromIssuanceOfCommonStock` | absent ⇒ `Unresolved(NOT_REPORTED)` when `total_assets` of the same period resolves at `as_of`, else `NOT_VISIBLE` (never read as zero) |
| MVE shares | `CommonStockSharesOutstanding` (instant at period end); else `dei:EntityCommonStockSharesOutstanding` | fallback flag `shares_cover_date`, `approx`; refused (`mve_unavailable`, detail `split_after_period_end`) if a `split`, `reverse_split` or `bonus` of the FIGI with ex-date in (period end, cover date] has `known_at <= as_of`; every such event enters the vintage payload and `known_at` (§4.2) |

Facts in any other unit raise `Unresolved(UNIT_UNSUPPORTED)`. Two facts with the same `(tag, unit, period_start, period_end, accn)` and different values raise `Unresolved(AMBIGUOUS)`. No visible fact for a key ⇒ `NOT_VISIBLE` (a statement about `as_of`, never a claim that no filing exists).

#### 4.3.4 Point-in-time selection (`pit.py`)

```python
class Mode(StrEnum): LATEST_KNOWN = "latest_known"; FIRST_REPORTED = "first_reported"
@dataclass(frozen=True)
class CvmFactKey:   # one (issuer, account or input, period, consolidation)
    issuer_id: str; statement: str; account_code: str; normalized_description: str
    period_start: date | None; period_end: date; consolidation: Literal["con", "ind"]
def select_cvm(facts: pa.Table, captures: pa.Table, key: CvmFactKey, as_of: datetime, mode: Mode) -> Resolved | Unresolved: ...
def select_xbrl(facts: pa.Table, key: XbrlFactKey, as_of: datetime, mode: Mode) -> Resolved | Unresolved: ...
```

- **CVM: the SPEC-0029 §4.3.3 rule, restated (baseline: SPEC-0029 as merged on `main` @ `f407a18`).** The key mirrors SPEC-0029's natural key with `equity_column` null (no DMPL line is a score input, so the loader adds `equity_column IS NULL` to its SQL). `facts` are `fundamentals_accounts_pit` rows filtered in SQL by `known_at <= as_of` **and** the commit subquery `COMMIT(t)` (§4.4.4); `captures` are `cvm_capture_log` rows filtered in SQL by `source = 'dfp' AND outcome = 'committed' AND known_at <= as_of`; neither gets a latest-per-key reduction (SPEC-0029 §4.9 requires `latest_per_key = false` for `FirstReported` and coverage). Any fact whose determining knowledge time `max(known_at, captured_at)` (§4.2) is after `as_of`, or any capture row with `known_at > as_of`, raises `FutureRowInInput`; a capture row whose `outcome` is not `committed` raises `ValueError` (the loader never passes one).
  1. **Candidates** = the visible rows of the key: own filings of that period (`source = 'own_filing'`) **and** comparative rows of later filings (`source = 'comparative'`).
  2. **No candidate** ⇒ `Unresolved(NOT_VISIBLE_CAPTURED)` iff a visible **`committed`** `cvm_capture_log` row exists with `source = 'dfp'` and `year = year(dt_refer of the period's own filing)` (for a DFP, `dt_refer` = `period_end`), its `known_at` stored in `determined_by_known_at`; otherwise `Unresolved(NOT_VISIBLE_PRE_CAPTURE)`. A `failed` capture-log row never makes an archive captured (SPEC-0029 §4.3.3: coverage uses committed rows only; G-PIT store H, failed first capture). Neither label claims that a filing did or did not exist.
  3. **`LATEST_KNOWN`** picks the first candidate under the frozen total order `known_at DESC`, `SRC ASC` (own filing 0, comparative 1), `version DESC`, `ingested_at DESC`, `row_sha256 ASC`. **`FIRST_REPORTED`** picks the own filing with the minimum `known_at`, ties broken by the same order; **if only comparative rows are visible, it falls back to the `LATEST_KNOWN` choice.**
  4. A version that was never captured is never reconstructed and a later version is never substituted for it; no flag reveals a version that is not visible at `as_of` (there is no `version_gap` flag).
  
  Parity is asserted on the reader outcomes of SPEC-0029's E2 vectors (stores A–H), copied in §4.8 G-PIT, including pruning invariance.
- **SEC:** candidates are facts with `known_at <= as_of` for the key `(issuer, tag, unit, period_start, period_end)`. `LatestKnown` = max by `(known_at, accn)`; `FirstReported` = min by `(known_at, accn)`. A later 10-K's comparative column restating the period is a candidate like any other. No candidate ⇒ `NOT_VISIBLE`.
- **Default mode `LATEST_KNOWN`** (what an investor sees in the latest filing at `as_of`); `FIRST_REPORTED` exists for research on original reports.

#### 4.3.5 Fiscal-year pairing (`periods.py`)

- An **annual period** is a flow fact with `period_start` and `period_end` whose length, counted as the inclusive day count `period_end − period_start + 1`, lies in `[350, 380]` (52/53-week years give 364 or 371). Stock inputs are read at an annual period's `period_end` exactly (instants with another date do not match).
- **Year *t*** for `score_at`: the latest annual period whose `total_assets` instant at `period_end` resolves at `as_of`; or the period ending exactly on `fiscal_period_end` when given. When `fiscal_period_end` is given and that period's `total_assets` does not resolve at `as_of`, the row has state `not_visible` (score null, `missing = ["total_assets"]`, `known_at = evaluated_as_of`, `vintage_id` of an empty `inputs` list). `not_visible` and `dataset_unavailable` are the only states whose `known_at` is `evaluated_as_of`; they state what is absent at `as_of` and never appear in `score_vintages`.
- **Year *t−1*** of a period ending `E` is the annual period whose end lies in `[E − 378 days, E − 350 days]`; with several candidates, the one closest to `E − 365 days`, then the later one. *t−2* is *t−1* of *t−1*. No candidate ⇒ every input of that year is `Unresolved(PERIOD_UNMATCHED)`. Pairing is by dates, never by list position.
- CVM DFP periods come from `period_start`/`period_end` of DRE rows (fiscal years that start in another month work unchanged).

#### 4.3.6 Applicability

| Model | `not_applicable` when |
|---|---|
| Piotroski | never (the paper excludes no industry); BM screen is a template concern (§4.5) |
| Altman (all variants) | CVM: the plan test below finds a mismatch (`plan_mismatch`, e.g. bank/insurer plans); SEC: `profile.sic` in 6000–6799 |
| Beneish | same rule as Altman (BLN 2013: financial firms are outside the model) |
| Greenblatt EY, Greenblatt ROC | same rule as Altman (AAII excludes financials; this is how CVM financial plans and SEC financials leave the `greenblatt_ey_roc` universe) |
| Book-to-market | never (Piotroski sorts every firm by BM) |

`not_applicable` is a state, not a zero. **CVM plan test (Altman, Beneish, Greenblatt EY, Greenblatt ROC).** The test checks the union of two code sets: the fixed **plan-sentinel codes** `1.01` (`ativo circulante`) and `3.05` (`resultado antes do resultado financeiro e dos tributos`), the same literals as §4.3.2, and the codes the model itself needs (its "required codes", §4.3.2). It reads the year-*t* rows under the §4.3.2 consolidation choice. If any code of that union is present with a description that does not match its §4.3.2 literal, the model is `not_applicable` (`plan_mismatch`). The sentinel codes apply to all four models, even to a model that does not need them (Greenblatt EY needs neither `1.01` nor any other current-asset code), so one financial plan gives the same verdict for all four. The mismatching rows are determining rows (§4.2): they enter `provenance` with `unresolved_reason = plan_mismatch` and `input` = `plan:<code>` for a sentinel code that the model does not need. PF-35-2 confirms that the bank and insurer DFP plans each mismatch at least one plan-sentinel code; if one does not, the implementer stops and asks. Piotroski and book-to-market never run the plan test; a mismatching code that they need makes only that input `Unresolved(PLAN_MISMATCH)`. Z (1968) on an issuer outside SIC 2000–3999 (or any CVM issuer) still computes when explicitly requested and sets `outside_estimation_sample`.

**SEC issuers without a SIC.** The SIC comes only from the caller-supplied `IssuerProfile` (it has no knowledge time; §4.2 `profile`). When `profiles` is `None`, has no entry for the issuer, or the entry has `sic = None`, the SIC tests above cannot run: Altman, Beneish and Greenblatt **compute** and set flag `sic_unknown`, and `z1968` sets `sic_unknown` instead of deciding `outside_estimation_sample`. A profile whose `issuer` differs from its mapping key raises `ValueError`. CVM issuers never read the profile for applicability (the plan rule decides); it still enters the vintage payload.

#### 4.3.7 Market value of equity (`mve.py`)

- **Bar:** the raw close (`raw_ohlcv.close`, never adjusted) of the class FIGI on the last session `D <= period end` among the bars visible at `as_of` (§4.2 bar bound, zone by issuer scheme). Shares and price are both at the period end, so no adjustment is needed. `loaders.load_close_on_or_before(figi, d, as_of, zone)` is the only price read in M1 (query **Q-MVE-BAR**: `SELECT figi, timestamp_ns, close FROM read_parquet(<root>/raw_ohlcv/**/*.parquet) WHERE figi = ? AND timestamp_ns <= ? AND timestamp_ns <= ? AND timestamp_ns % 86400000000000 = 0 ORDER BY timestamp_ns DESC LIMIT 1`, binding the period end at 00:00Z and the bar-visibility bound). A session more than 10 calendar days before the period end sets flag `mve_bar_stale` but is still used.
- **BR:** `MVE = Σ_class value_shares(kind = 'outstanding_ex_treasury', class, reference_date = period end) × close(FIGI of class)`, over classes `on` and `pn` with a non-zero count (PN shares are preferred stock, so Altman's "preferred and common" is covered at market). Fallback to `issued_paid_in` sets `treasury_not_deducted`. Share rows are selected as in §4.3.2 and recorded in `inputs` as `mve_shares_on`/`mve_shares_pn`. Class→FIGI follows §4.2 (`mve_figis`, else `br_listing_pit` Strict on the period end); `class_figi_unavailable`, `class_figi_ambiguous` or no visible bar ⇒ MVE `Unresolved` and `mve_unavailable` on the score.
- **US:** `MVE = shares (§4.3.3) × close(FIGI)` plus book `PreferredStockValue` when reported (`preferred_at_book`). The CIK→FIGI mapping comes only from `mve_figis` until a Strict US identity source exists (CS-35-2); otherwise `mve_unavailable`.
- **Knowledge:** the MVE bar's knowledge instant is `bar_known_at(D, zone)`; MVE contributes the share rows, the identity rows, the refusing events (US) and the bar to the score's determining rows (§4.2). There is no separate MVE `vintage_id`: the score's payload carries `mve_bar = [figi, session_date, close]` and the share and identity rows.

### 4.4 Score kernels (M1, pure functions; formulas from §4.0 sources)

All kernels are pure (`compute(...)`), take `ScoreInputs`, never substitute a missing value with 0 or 1, and never use a heuristic for an undefined ratio. A ratio is **undefined** when its input is `Unresolved` or any denominator in its formula is ≤ 0.

#### 4.4.1 Piotroski F-score (`piotroski.py`)

With IB = `income_before_extraordinary`, TA = `total_assets`:

| Signal | Value | Indicator = 1 when |
|---|---|---|
| `f_roa` | ROAₜ = IBₜ / TAₜ₋₁ | ROAₜ > 0 |
| `f_cfo` | CFOₜ / TAₜ₋₁ | > 0 |
| `f_droa` | ROAₜ − ROAₜ₋₁, ROAₜ₋₁ = IBₜ₋₁ / TAₜ₋₂ | > 0 |
| `f_accrual` | CFOₜ/TAₜ₋₁ vs ROAₜ | CFOₜ/TAₜ₋₁ > ROAₜ |
| `f_dlever` | LEVERₖ = LTD_TOTALₖ / ((TAₖ + TAₖ₋₁)/2) for k = t, t−1 | LEVERₜ < LEVERₜ₋₁, **or** LTD_TOTAL = 0 in both years (`lever_zero_both`) |
| `f_dliquid` | CAₖ / CLₖ | ratio rose |
| `f_eq_offer` | see below | no common equity issued in year t |
| `f_dmargin` | GPₖ / REVₖ | margin rose |
| `f_dturn` | `BEGINNING` (default, paper §2.3.3): REVₜ/TAₜ₋₁ − REVₜ₋₁/TAₜ₋₂; `AVERAGE` (Table 1 variant): REVₖ / ((TAₖ + TAₖ₋₁)/2) | > 0 |

- **EQ_OFFER.** Two parameters, because the units differ; both enter the `vintage_id`. SEC: 1 if `equity_issuance` (USD) ≤ `eq_offer_min_proceeds_usd` (default 0.0, an absolute amount in USD), 0 if above; unresolved ⇒ undefined. BR uses `eq_offer_min_increase` (default 0.0, a relative fraction of the share count). **BR class set:** both classes `on` and `pn` are looked up at the end of t and of t−1. A count that is unresolved at either end (including `not_visible`: no `share_counts_pit` row at all) makes `f_eq_offer` undefined; a missing class is never read as 0. A class whose resolved counts are 0 at both ends is skipped. Each remaining class `c` (a resolved non-zero count at the end of t or t−1) is tested: `factor_c` = product of `ratio_numerator/ratio_denominator` (new shares per old share, SPEC-0002 convention) over the `split`, `reverse_split` and `bonus` rows of `corporate_actions` for the class FIGI (§4.2, resolved on the end of t) with `ex_date ∈ (end t−1, end t]` and `known_at <= as_of` (query **Q-EVENTS**: `SELECT figi, kind, ex_date, known_at, ratio_numerator, ratio_denominator FROM read_parquet(<root>/corporate_actions/**/*.parquet) WHERE figi IN (?) AND kind IN ('split','reverse_split','bonus') AND ex_date > ? AND ex_date <= ? AND known_at <= ?`). A ratio that is non-positive or inconsistent with its kind (split/bonus > 1, reverse split < 1) ⇒ `invalid_corporate_action`. Class indicator = 1 if `shares_c,t ≤ shares_c,t−1 × factor_c × (1 + eq_offer_min_increase)`, else 0. `f_eq_offer` = 1 iff every such class indicator is 1; it is undefined if any class has an unresolved count, `class_figi_unavailable`/`class_figi_ambiguous`, or an invalid event. Every event row used enters the score's determining rows (§4.2), so a split learned after the filing produces a new vintage with a later `known_at` (G-PIO-SPLIT). The paper fixes no materiality, so both defaults are strict; a non-zero value is a user choice recorded in the `vintage_id`.
- **Composite:** `n_defined` = number of defined indicators; `f_score_partial` = their sum; `f_score` = the sum **only when `n_defined == 9`**, else null with state `partial` and `missing` listing the undefined signals. Groups (paper §3.3): `low` = 0–1, `high` = 8–9, else `mid` (only for complete scores).
- **Ties:** a ratio equal to the prior year's ratio yields 0 (the paper rewards improvement), except the `lever_zero_both` case, where no external debt was raised.

#### 4.4.2 Altman (`altman.py`)

X1 = (CA − CL)/TA; X2 = RE/TA; X3 = EBIT/TA; X4ᵐ = MVE/TL; X4ᵇ = BE/TL; X5 = REV/TA (all at year t).

| Variant | Formula | Zones emitted |
|---|---|---|
| `z1968` | 1.2X1 + 1.4X2 + 3.3X3 + 0.6X4ᵐ + 1.0X5 | `distress` Z < 1.81; `grey` 1.81 ≤ Z ≤ 2.99; `safe` Z > 2.99 |
| `zprime` | 0.717X1 + 0.847X2 + 3.107X3 + 0.420X4ᵇ + 0.998X5 | `distress` Z′ < 1.23; `grey` 1.23 ≤ Z′ ≤ 2.90; `safe` Z′ > 2.90 |
| `zdoubleprime` | 6.56X1 + 3.26X2 + 6.72X3 + 1.05X4ᵇ | `distress` Z″ < 1.10; `not_distress` otherwise (no upper zone: unconfirmed upper zones are not used) |
| `ems` | Z″ + 3.25 | none; `rating_equivalent` = the Table 7 rating with the largest average EM score ≤ EMS (floor, conservative); EMS < 0 ⇒ `D` |

- **Z′ 1.21 vs 1.23:** Table 6 prints "Z′ < 1.21 = Zone I" and "gray area = 1.23 to 2.90"; the text says "the lower boundary is now 1.23". Sentinel uses **1.23** (stated twice) and treats 1.21 as a misprint.
- **Table 7** (frozen): AAA 8.15, AA+ 7.60, AA 7.30, AA− 7.00, A+ 6.85, A 6.65, A− 6.40, BBB+ 6.25, BBB 5.85, BBB− 5.65, BB+ 5.25, BB 4.95, BB− 4.75, B+ 4.50, B 4.15, B− 3.75, CCC+ 3.20, CCC 2.50, CCC− 1.75, D 0.
- **No automatic variant.** `variant` is required. `recommend_altman_variant` returns `(z1968, reason)` for SEC SIC 2000–3999 with MVE available, `(ems, reason)` for CVM issuers, else `(zdoubleprime, reason)`, citing Altman (2000)/(2002); callers apply it explicitly and the result records the variant.
- All terms required; TA ≤ 0 or TL ≤ 0 ⇒ undefined. X4 < 0 (negative equity) is legitimate. Missing MVE makes only `z1968` undefined (`mve_unavailable`).

#### 4.4.3 Beneish M-score, 8 variables (`beneish.py`)

M = −4.84 + 0.920·DSRI + 0.528·GMI + 0.404·AQI + 0.892·SGI + 0.115·DEPI − 0.172·SGAI + 4.679·TATA − 0.327·LVGI

| Index | Definition (BLN 2013 Exhibit A1) |
|---|---|
| DSRI | (RECₜ/REVₜ) / (RECₜ₋₁/REVₜ₋₁) |
| GMI | GMₜ₋₁ / GMₜ, GM = GP/REV |
| AQI | [1 − (PPEₜ + CAₜ)/TAₜ] / [1 − (PPEₜ₋₁ + CAₜ₋₁)/TAₜ₋₁] |
| SGI | REVₜ / REVₜ₋₁ |
| DEPI | rₜ₋₁ / rₜ, r = DEP/(DEP + PPE) |
| SGAI | (SGAₜ/REVₜ) / (SGAₜ₋₁/REVₜ₋₁) |
| TATA | (IBₜ − CFOₜ) / TAₜ |
| LVGI | Levₜ / Levₜ₋₁, Lev = (CL + LTD_NONCURRENT)/TA |

- **Accruals denominator:** Exhibit A1 uses total assets *t*; the appendix prose says average total assets; Beneish (1999) used a balance-sheet accrual. Sentinel uses Exhibit A1 (`TAₜ`) and sets flag `tata_cash_flow_form`.
- Undefined index (unresolved input, any denominator ≤ 0) ⇒ M null, state `undefined`, `undefined_indices` listed. `flag_above_cutoff` = `M > −1.78` (strict). Results always carry the note "probabilistic screen, not evidence of manipulation" in schema metadata.
- CVM depreciation includes amortization (DVA 7.04.01): DEPI carries `dep_includes_amortization` (diverges from the paper's "depreciation"); the owner may prefer to omit Beneish for CVM (Q9).

#### 4.4.4 Engine (`engine.py`)

- `score_at`: for each issuer, load inputs (`loaders.py`), pick *t*, resolve *t*, *t−1*, *t−2* at `as_of`, run the kernel, emit one row per issuer (states `complete`, `partial`, `undefined`, `not_applicable`, `not_visible`, `dataset_unavailable`).
- `score_vintages(issuer, fiscal_period_end = F, as_of = X)`: breakpoints = the sorted distinct knowledge times `<= X` of every row loaded for that score (facts, committed capture rows, share counts, `br_listing_pit` identity PITs, corporate-action events, and `bar_known_at` of every candidate MVE bar), where the knowledge time of a fact, share-count or `br_listing_pit` row is its determining knowledge time `k(r)` (§4.2), so the commit instant of a §4.5.2 re-inference row is a breakpoint (G-FIGI (e)). Evaluate `score_at(issuer, fiscal_period_end = F, as_of = b)` at each breakpoint `b`. **Rows start at the first breakpoint at which F's `total_assets` resolves** (earlier breakpoints have state `not_visible` and emit nothing). After that, a row is emitted at `b` iff its `vintage_id` differs from the previous emitted row's; the row's `known_at` is its own (§4.2), which equals `b` by construction: an output can only change at `b` because a row with knowledge time `b` became visible, and §4.2 makes every row that can change an output (including the class-FIGI candidate rows behind `class_figi_unavailable`) a determining row. The implementation asserts `known_at == b` for every emitted row and raises `AssertionError` otherwise (a guard against a future reason that is wrongly treated as absence-only). Rows are sorted by `known_at`.
- **Bitemporal consistency (the exact comparison).** For every `x` with `x >= ` the first row's `known_at` and `x <= X`: `score_at(issuer, fiscal_period_end = F, as_of = x)` equals the last `score_vintages(issuer, fiscal_period_end = F, as_of = X)` row with `known_at <= x`, compared over **every column of `scores`, `components` and `provenance` except `evaluated_as_of`** (and the metadata key `squant.as_of`). For `x` earlier than the first row's `known_at`, `score_at(..., fiscal_period_end = F, as_of = x)` returns state `not_visible` and `score_vintages` has no row with `known_at <= x`. Without `fiscal_period_end`, `score_at` scores the latest visible year, which is not comparable with a single-period vintage list and is never compared.
- **Loaders** read the root from `os.environ.get("SENTINEL_PARQUET_ROOT")` (the SPEC-0009 allowlisted, read-only path; the only environment read in this Spec, and only in `loaders.py`) and scan `<root>/<dataset>/**/*.parquet` with `duckdb.connect(":memory:")` + `read_parquet(...)` and bound parameters (the same pattern as SPEC-0029 §4.9). **Unavailable dataset (SPEC-0029 §4.9 @ `f407a18`):** if `<root>/<dataset>/` is absent **or holds no file matching `**/*.parquet`** (only staging temp files, whose names never end in `.parquet`, or nothing), the loader raises `DatasetUnavailable(dataset)` **without opening DuckDB** (DuckDB raises on an empty glob, and an empty fabricated result is never returned). For the three capture-committed datasets the same check also applies to `<root>/cvm_capture_log/` (SPEC-0029: with no capture-log file, every read of a capture-committed dataset is empty): it raises `DatasetUnavailable("cvm_capture_log")` even when fact files exist. The check is a `pathlib` walk for one `*.parquet` file. No other DuckDB file is opened. Datasets read by M1, each with its SQL knowledge filter (`t` is the dataset's alias):

| Dataset | Owner | Filter in SQL | Selection in Python |
|---|---|---|---|
| `fundamentals_accounts_pit` | SPEC-0029 | `t.issuer_id IN (?) AND t.dataset = 'dfp' AND t.equity_column IS NULL AND t.known_at <= ? AND COMMIT(t)` | §4.3.4 (no latest-per-key in SQL) |
| `cvm_capture_log` | SPEC-0029 | `source = 'dfp' AND outcome = 'committed' AND known_at <= ?` (coverage) | §4.3.4 step 2 |
| `share_counts_pit` | SPEC-0029 | `t.issuer_id IN (?) AND t.known_at <= ? AND COMMIT(t)` | §4.3.2 share counts |
| `br_listing_pit` | SPEC-0029 | `t.issuer_id IN (?) AND t.level = 'security' AND t.known_at <= ? AND (t.identity_known_at IS NULL OR t.identity_known_at <= ?) AND COMMIT(t)` (nothing else; `issuers_of` drops the `t.issuer_id IN (?)` predicate and keeps `COMMIT(t)`) | §4.2 class → FIGI and FIGI → issuer: reduce per natural key under `known_at DESC, identity_known_at DESC NULLS LAST, ingested_at DESC, row_sha256 ASC`, then test |
| `corporate_actions` | SPEC-0003/0015 | Q-EVENTS (§4.4.1) | §4.4.1 EQ_OFFER, §4.3.3 MVE refusal |
| `raw_ohlcv` | SPEC-0003/0015 | Q-MVE-BAR (§4.3.7) | §4.3.7 |
| `sec_xbrl_facts_pit` (CS-35-1) | future SEC Spec | `issuer_id IN (?) AND known_at <= ?` | §4.3.4 SEC |

**`COMMIT(t)` (the SPEC-0029 §4.9 commit subquery @ `f407a18`, verbatim apart from placeholder style; it deliberately omits SPEC-0029's optional `[AND c.ingested_at <= $ingested_before]` line, as the GEN block does for its own case; the `?` is bound to `as_of`):**

```sql
EXISTS (SELECT 1 FROM read_parquet('<root>/cvm_capture_log/**/*.parquet') c
        WHERE c.known_at <= ? AND c.outcome = 'committed'
          AND c.source = t.capture_source AND c.year IS NOT DISTINCT FROM t.capture_year
          AND c.captured_at = t.captured_at AND c.ingested_at = t.ingested_at)
```

It matches all four capture-key columns and never filters `c.source` to `'dfp'`: the commit of a share-count re-inference or of a `br_listing_pit` row can belong to an `itr`, `fca` or `cad` capture. It is invariant under the deletion of rows known after `as_of`, because it filters `c.known_at <= ?` itself. The loader also selects each row's `captured_at` (a column of every capture-committed dataset) to compute `k(r)` (§4.2).

#### 4.4.5 Output schema (`schema.py`)

`ScoreResult = (scores: pa.Table, components: pa.Table, provenance: pa.Table)`.

| Table | Columns (`?` = nullable) |
|---|---|
| `scores` | `series_id`, `model_version`, `issuer_scheme`, `issuer_id`, `observation_date` (date32), `period_start?` (date32), `known_at` (timestamp[ns, UTC]), `vintage_id`, `evaluated_as_of` (timestamp[ns, UTC]), `mode`, `variant?`, `state`, `score?` (f64), `score_partial?` (f64), `n_defined` (u8), `n_required` (u8), `zone?`, `rating_equivalent?`, `flag_above_cutoff?` (bool), `missing` (list<utf8>), `flags` (list<utf8>) |
| `components` | `vintage_id`, `component` (e.g. `f_roa`, `x1`, `dsri`), `value?` (f64), `indicator?` (u8), `defined` (bool), `reason?` |
| `provenance` | `vintage_id`, `kind` (`input`\|`event`\|`identity`\|`bar`\|`capture`), `input`, `period_end?`, `value?`, `known_at?`, `source_vintage_id?`, `source_ref?`, `source_row_key?`, `source_provider`, `unresolved_reason?`, `flags` — one row per determining row of §4.2 and per unresolved input |

Schema metadata: `sentinel.export_class`, `sentinel.share_alike` (`"true"`\|`"false"`), `sentinel.source_providers`, `sentinel.attribution`, `squant.as_of`, `squant.job_ceiling`, `sentinel.spec = "SPEC-0035"`.

In `scores`, when year *t* was found (§4.3.5), `observation_date` is the end and `period_start` the start of its annual period; `period_start` is null only when no year *t* was found (states `not_visible`, `dataset_unavailable`). M3 derives prior year ends from these two columns only (§4.5.2 item 4).

In `provenance`, an identity row (`kind = identity`) has `input = "class_figi:<share_class>"`, `source_ref = "FIGI:<figi>"` (null when `figi` is null), `known_at` = its determining knowledge time `k(r) = max(PIT, captured_at)` (§4.2) and `source_row_key` = its `row_sha256`. A provenance row for a fact or share-count row likewise has `known_at` = its `k(r)`, never the stored `known_at` alone.

#### 4.4.6 Value ratios for the templates (`value.py`)

These three models exist so that M3 never needs raw inputs (§4.5.1 `LA-FILING`). They run through the same engine as every other model: same year selection (§4.3.5), PIT selection (§4.3.4), MVE (§4.3.7), applicability (§4.3.6), determining rows, `known_at`, `vintage_id`, `score_vintages`, output schema and licence rules. All terms are at year *t*; *t−1* and *t−2* are not loaded.

| Model (`series_id`) | Components (in order) | `score` | Notes |
|---|---|---|---|
| `greenblatt_ey` (`score:greenblatt:ey`) | `ev` = MVE + LTD_TOTAL − CASH; `ey` = EBIT / `ev` | `ey` | Sentinel approximation of the AAII EV (§4.0): all cash is deducted, preferred enters only through MVE. `ev` ≤ 0 ⇒ `ey` undefined. Needs MVE (`mve_unavailable` ⇒ undefined). CVM required codes: `3.05`, `2.01.04`, `2.02.01`, `1.01.01`; the §4.3.6 plan test also checks the plan-sentinel codes `1.01` and `3.05`, so a financial plan makes it `not_applicable`. |
| `greenblatt_roc` (`score:greenblatt:roc`) | `capital` = CA − CL + PPE_NET; `roc` = EBIT / `capital` | `roc` | `capital` ≤ 0 ⇒ `roc` undefined. No price is read, so the output is not `personal_use` unless another input is. |
| `book_to_market` (`score:value:bm`) | `bm` = BOOK_EQUITY / MVE | `bm` | MVE ≤ 0 or unavailable ⇒ undefined. A negative book equity gives a negative `bm`, which is legitimate. |

`n_required` = the number of components; state `complete` iff every component is defined, else `undefined` with `missing` listing the undefined components; `zone`, `rating_equivalent` and `flag_above_cutoff` are null. Only `variant = None` is accepted for these models (`ValueError` otherwise).

### 4.5 Strategy templates (M3, `strategies/**`)

#### 4.5.1 Look-ahead risk catalogue (`risks.py`, frozen ids)

| Id | Risk | Enforcement in templates |
|---|---|---|
| `LA-FILING` | using a fundamental before its filing became public | fundamentals only through `squant.scores.score_at` (models of §4.4 and §4.4.6) and FIGI → issuer only through `squant.scores.issuers_of`; prices and universes through `sq.query`/`sq.universe`; every call with `as_of = decision_ts` (D3). No template reads a raw fundamental input. |
| `LA-UNIVERSE` | survivorship: today's index applied to the past | universe = `members("IDX:…")` rolling PIT; static lists set badge `static_universe` |
| `LA-SAMEBAR` | trading at the price that produced the signal | every decision has `decision_ts = bar_known_at(d, zone)` and fills on the session `F(d)` defined below (SPEC-0017 "first bar with `timestamp > decision_ts`"); a paper that enters at the signal close states its lag in §4.5.2 |
| `LA-ADJUST` | back-adjusted prices built with future corporate actions | signals use `pit rolling` returns; execution uses raw prices (SPEC-0017) |
| `LA-RESTATE` | using restated history as if known then | `Mode.LATEST_KNOWN` at each decision date; `FIRST_REPORTED` sensitivity cell |
| `LA-WARMUP` | indicators read before their window is full | rows inside warmup are dropped, not padded |
| `LA-TZ` | session cut-offs in the wrong zone | a decision at bar *d* uses `decision_ts = as_of = bar_known_at(d, exchange zone)` (§4.2), never the stored `00:00Z` timestamp; month ends in the instrument's exchange zone |
| `LA-DELIST` | dropping delisted names | SPEC-0017 delisting policy; universes include removed members |
| `LA-SNOOP` | parameters tuned on the evaluation sample | paper parameters by default; a parameter sweep cell reports in-sample and hold-out separately |

**Decision time and fill session (binding for every template; `strategies/signals/_timing.py`, pure).**
- **Decision instant.** A decision "at date `d`" (a session, or any calendar date for calendar-driven templates) has `decision_ts(d) = bar_known_at(d, zone) = date_known_at(d, zone)` (§4.2; `America/Sao_Paulo` for B3, `America/New_York` for US instruments). Every data call of that decision uses `as_of = decision_ts(d)`. The `(decision_ts, figi, weight)` table passed to SPEC-0017 `backtest.run` carries exactly this `decision_ts` (timestamp[ns, UTC]) and no `squant.pit` metadata of its own.
- **Fill session under SPEC-0017 as written (origin/main §4.1).** SPEC-0017 fills a decision "only on the first bar with `timestamp > decision_ts`", and `raw_ohlcv` stores the bar of session `s` at `00:00Z` of `s` (the §4.2 storage convention, guaranteed by PF-35-6; a brapi-style bar at `13:00Z` of `d + 1` would be later than `decision_ts(d)` and break this derivation, which is why PF-35-6 is hard for M3 too). Both zones have negative UTC offsets at every date (UTC−2 to UTC−5, DST included), so `00:00Z(d+1) < decision_ts(d) < 00:00Z(d+2)`. Therefore `F(d)` = **the first session `s` of the calendar with `s >= d + 2 calendar days`**. When `d + 1` is a session (Monday to Thursday in a week without holidays), `F(d)` is the session **after** the next session; when `d + 1` is not a session (Friday, the eve of a holiday), `F(d)` is the next session. With `execution = "next_close"` the fill is the close of `F(d)`; with `"next_open"`, its open.
- **Collisions.** Two decisions can share one `F` (Thursday and Friday both map to Monday). SPEC-0017 does not define two decisions filling on one bar, so the template resolves it before calling `run`: for each `F` it keeps only the decision with the latest `decision_ts` and drops the others; the count is reported as `decisions_superseded` in the look-ahead checklist cell (7) and the backtest stub asserts that no two distinct `decision_ts` values of the table share an `F`.
- **Consequence, stated in every affected template and in its checklist cell.** The fill lags the paper's entry by one or two sessions, and a daily "hold one session" becomes a hold from `F(d)` to `F(d_next)`, one or two sessions. This is a deviation from the papers, not a replication. CS-35-11 asks SPEC-0017 to fill date-only daily bars by session date (`F(d)` = the next session); when it lands, an amendment of this Spec switches `_timing.fill_session` and the stated deviations, and the G-FILL "after CS-35-11" column becomes binding.
- **Calendar-driven decisions.** "Month end `m`" means `d` = the last calendar day of `m`, so `decision_ts` = the start of day 1 of `m + 1` in the zone and `F` = the first session dated on or after day 2 of `m + 1`. The same rule applies to Piotroski formation (`d` = the last calendar day of the 4th month after the fiscal year end).

#### 4.5.2 Templates (manifest ids; parameters from the cited source unless labelled "Sentinel default")

| Id | Source | Signal kernel (`signals/<id>.py`, pure) | Defaults | Risks |
|---|---|---|---|---|
| `piotroski_value` | Piotroski (2000) | top BM quintile using the **prior** fiscal year's BM distribution (data calls below); long F ∈ {8,9}, short F ∈ {0,1}; decision at `d` = the last calendar day of the 4th month after each firm's fiscal year end (data `as_of = decision_ts(d)`), fill at `F(d)` = the first session dated on or after day 2 of the 5th month (paper: returns from the beginning of the 5th month; lag stated); 12-month hold | complete F-scores only | FILING, UNIVERSE, RESTATE, DELIST, SAMEBAR |
| `greenblatt_ey_roc` | Greenblatt (2005); AAII | EY and ROC from the M1 models `greenblatt_ey` and `greenblatt_roc` (§4.4.6; Sentinel approximations of the AAII definitions, §4.0); rank each descending (1 = best), sum ranks, ties by better EY then FIGI | N = 20 (official "at least 20"), hold 12 months; no market-cap floor (Sentinel deviation from AAII's $50M); utilities cannot be excluded until a sector source exists (badge `sector_exclusion_unavailable`, CS-35-2); CVM financial plans and SEC SIC 6000–6799 drop out because both models return `not_applicable` (§4.3.6), counted as `excluded_not_applicable` in cell (7) | FILING, UNIVERSE, SNOOP |
| `ibs_reversal` | Pandey & Joshi (2023) | IBS = (C − L)/(H − L), H = L ⇒ null; long min-IBS, short max-IBS (min-max) or top/bottom-N | min-max; `execution = "next_close"`; **deviation (stated):** the paper enters at the close of the signal day `d` and exits at the next close; Sentinel enters at the close of `F(d)` (two sessions after `d` when `d + 1` is a session, else the next session) and holds until the fill of the next kept decision, `F(d_next)` (one or two sessions); superseded decisions are dropped (§4.5.1). Badge `paper_lag_cs_35_11` until CS-35-11 lands | SAMEBAR, UNIVERSE, TZ |
| `dual_thrust` | QuantConnect Strategy Library tutorial (Chalek; Wei 2012) | Range = max(HH − LC, HC − LL) over the prior N bars; upper = Open + K1·Range, lower = Open − K2·Range; daily-bar adaptation: breakout tested on the close of `d` (the tutorial trades intraday on the breakout), `execution = "next_open"`, fill at the open of `F(d)` (two sessions after `d` when `d + 1` is a session, else the next session; stated deviation, badge `paper_lag_cs_35_11`) | N = 4, K1 = K2 = 0.5 (tutorial) | SAMEBAR, SNOOP, WARMUP |
| `trend_rules` | Brock, Lakonishok & LeBaron (1992) VMA rules; Appel (2005) MACD | VMA(s, l, band): long when SMAₛ > SMAₗ·(1+band), short/flat when SMAₛ < SMAₗ·(1−band); MACD = EMA12 − EMA26, signal = EMA9 of MACD | BLL rule set (1,50), (1,150), (5,150), (1,200), (2,200) × band {0, 0.01} (PF-35-3); MACD (12, 26, 9) | SAMEBAR, WARMUP, SNOOP, ADJUST |
| `asset_class_rotation` | Faber (2010) relative strength; Faber (2007) 10-month SMA | monthly rank by trailing L-month total return; hold top N equal weight; optional per-asset filter: hold only if month-end close > 10-month SMA, else cash | Sentinel default L = 12 months, N = 3 (labelled; the paper reports a grid, PF-35-3) | ADJUST, WARMUP, SNOOP |
| `allocation_erc_minvar` | Maillard, Roncalli & Teïletche (2010); Markowitz (1952) | covariance on returns up to t−1 only; ERC and minimum variance through SPEC-0017 `squant.portfolio.optimize` | Sentinel default: 252-session window, monthly rebalance (labelled) | WARMUP, ADJUST |
| `olmar` | Li & Hoi (2012) | Algorithm 1–2: x̃ = MA(w)/p; λ = max{0, (ε − b·x̃)/‖x̃ − x̄1‖²} (λ = 0 when the norm is 0); b ← Π_Δ(b + λ(x̃ − x̄1)) with the Euclidean simplex projection of Duchi et al. (2008) | ε = 10, w = 5 (paper) | ADJUST, SAMEBAR (paper ignores costs; template applies SPEC-0017 costs) |
| `breadth_thrust_study` | Zweig (1986) via §4.0 sources | event study of forward index returns after each M2 `zweig_thrust` session | horizons 21, 63, 126, 252 sessions (Sentinel default) | WARMUP, UNIVERSE |

Timing for every row above follows §4.5.1: daily-signal templates (`ibs_reversal`, `dual_thrust`, `trend_rules`, `olmar`) decide at each session `d` and fill at `F(d)`; month-end templates (`asset_class_rotation`, `allocation_erc_minvar`, the monthly check of `greenblatt_ey_roc`) decide at the last calendar day of the month and fill at the first session dated on or after day 2 of the next month; `breadth_thrust_study` measures forward returns from the close of `F(t)` for a thrust on session `t` (a thrust row is known only at `bar_known_at(t)`). Every notebook states its lag in cell (7).

**Data calls of the two fundamental templates (exact; `X = decision_ts(d)` of §4.5.1).**
1. *Universe:* `U` = the member FIGIs at `d` of the SPEC-0015 universe `members("IDX:<index_id>")`, evaluated through `sq.query` with `as_of = X` (the `LA-UNIVERSE` rule; PIT rolling).
2. *Issuers:* `issuers_of(U, on = d, as_of = X)`. Rows with `state != "resolved"` are dropped and counted as `excluded_identity` in cell (7). `I` = the distinct resolved issuers, in ascending order of their literal. An issuer with several member FIGIs keeps one issuer-level score; its weight is split equally among its member FIGIs. The traded instrument is always the member FIGI.
3. *`greenblatt_ey_roc`:* `score_at(I, model = GREENBLATT_EY, as_of = X)` and `score_at(I, model = GREENBLATT_ROC, as_of = X)`. An issuer is ranked only when both rows have state `complete` and the same `observation_date`; `not_applicable` rows are counted as `excluded_not_applicable`, other states as `excluded_incomplete`.
4. *`piotroski_value`:* the calls are made in this order, and no other `score_at` call is made at `d`. A year end is never derived from `d` or guessed as a month end, so 52/53-week years work (G-PIOV).
   - (4a) *Discovery:* one call `score_at(I, model = BOOK_TO_MARKET, as_of = X)`, with no `fiscal_period_end`. For each returned row of issuer `j`, `E_j` = its `observation_date` (the latest year *t* visible at `X`, §4.3.5) and `P_j` = its `period_start` (the start of that annual period; §4.4.5 column). Rows with state `not_visible` or `dataset_unavailable` have no year and are skipped. The issuers **kept** at `d` are those whose formation date for `E_j` (§4.5.1: the last calendar day of the 4th month after `E_j`) is `d`. The (4a) row of a kept issuer is its own BM for `E_j`: it equals `score_at([j], model = BOOK_TO_MARKET, fiscal_period_end = E_j, as_of = X)` (same year, same `as_of`), so no second BM call is made for it. If no issuer is kept, (4b) and (4c) make no call.
   - All kept issuers share the calendar month and year of their `E_j`, because the formation date is fixed by that month. Let `R` = that year − 1.
   - (4b) *F-scores:* for each kept issuer `i`, in ascending literal order, one call `score_at([i], model = PIOTROSKI, fiscal_period_end = E_i, as_of = X)`.
   - (4c) *BM reference (prior fiscal year):* for each issuer `j` with a non-skipped (4a) row, in ascending literal order, the reference year end is chosen from data already returned: `E_j` when `year(E_j) = R` (the (4a) row is the reference score; no call); else `E_j′ = P_j − 1 day` when `P_j` is not null and `year(E_j′) = R`, with one call `score_at([j], model = BOOK_TO_MARKET, fiscal_period_end = E_j′, as_of = X)`; else `j` has no reference score and is counted as `bm_reference_unmatched` in cell (7). For contiguous fiscal years `P_j − 1 day` is the end of the year before `E_j`, also for 52/53-week years (G-SEC: `P` = 2023-10-01 ⇒ 2023-09-30). If no annual period ends on `E_j′` (for example after a change of fiscal year), the call returns state `not_visible` (§4.3.5) and `j` drops out of the reference.
   - *Selection:* the BM cut-off is the 80th percentile (`numpy.percentile`, `method = "linear"`) of the `complete` reference scores. Issuer `i` is in the high-BM group iff its (4a) row is `complete` and its `bm` ≥ the cut-off. Fewer than 5 complete reference scores ⇒ no position at `d` and flag `bm_reference_too_small`.

Both templates pass `mve_figis` only for `sec_cik` issuers (CS-35-2); BR class FIGIs come from `br_listing_pit` inside `score_at`.

#### 4.5.3 Manifest and notebooks

```toml
# strategies/manifest.toml
schema = "squant.strategies.v1"
[[template]]
id = "piotroski_value"
title = "Piotroski F-score within high book-to-market"
file = "notebooks/piotroski_value.py"
references = ["Piotroski, J. (2000). Value Investing: The Use of Historical Financial Statement Information to Separate Winners from Losers. JAR 38 Suppl.: 1-41. doi:10.2307/2672906"]
datasets = ["fundamentals_accounts_pit", "cvm_capture_log", "share_counts_pit", "br_listing_pit", "raw_ohlcv", "corporate_actions", "index_membership_pit", "index_snapshots", "index_snapshot_members"]
risks = ["LA-FILING", "LA-UNIVERSE", "LA-RESTATE", "LA-DELIST", "LA-SAMEBAR"]
layers = ["data", "analytics", "viz"]
```

- Each notebook is a Marimo app with these cells in order: (1) title and citation; (2) parameter form (defaults from §4.5.2, each with its source label); (3) an `as_of` input (required, no "now" default inside the cell; the project `as_of` of SPEC-0016 pre-fills it); (4) data via `squant.scores` (`score_at`, `issuers_of`), `squant.breadth` or `sq.query` with `as_of`; (5) the pure signal kernel; (6) SPEC-0017 `squant.backtest.run` in vectorized-weights mode with `execution` set as in §4.5.2, on a `(decision_ts, figi, weight)` table whose `decision_ts` values are `decision_ts(d)` of §4.5.1 after collision removal; (7) a look-ahead checklist cell rendering the template's `LA-*` items and their enforcement status, the fill lag of §4.5.1 and `decisions_superseded`; (8) licence and attribution cell (§4.6).
- `strategies/lint.py` (`python -m squant.strategies.lint <dir>`) checks with `ast` only (no execution): manifest ↔ file 1:1; every `sq.query`/`score_at`/`issuers_of`/`breadth` call passes `as_of`; no `duckdb.connect`, `os.environ`, `socket`, `subprocess`, `requests`, `urllib`; no `execution="same_bar"`-like literal; every `LA-*` id of the manifest appears in the checklist cell. Exit code 0/1 with `STRATEGY_LINT_OK <n>`.
- The templates are copied into a project by SPEC-0016 (`create_from_template`) once CS-35-4 lands; until then, `template_source(id)` returns the text.

### 4.6 Licences, redistribution class and attribution (Rule S6)

The authority is the SPEC-0028 §4.3 policy registry (`crates/sentinel-providers/src/policy/providers.toml`), keyed by provider id, with its closed vocabulary `export_class ∈ {allowed, attribution_required, personal_use, forbidden}` and a separate `share_alike` boolean. This Spec defines no class of its own. `licence.py` (one copy per package) holds a frozen mirror of the rows it needs, because workers cannot read crate sources at run time; the test G-LIC parses `providers.toml` from the repository with `tomllib` and asserts the mirror equals it field by field (the test fails, never skips, when the file is absent: SPEC-0028 M1 is a hard dependency).

| Input | Provider id (registry key) | `export_class` | `share_alike` | Notes |
|---|---|---|---|---|
| CVM DFP/ITR, capture log, share counts, listing (SPEC-0029) | `cvm_dados_abertos` | `attribution_required` | `true` | ODbL-1.0; attribution string from the registry row. A public derived database (e.g. a published score table) must be ODbL share-alike. |
| SEC EDGAR XBRL | `sec_edgar` | `allowed` | `false` | cite SEC EDGAR; no SEC seal or logo |
| Prices (`raw_ohlcv`) | none stored: `raw_ohlcv` has no `source_provider` column | `personal_use` | `false` | Every price provider that can write `raw_ohlcv` (`b3_cotahist`, `brapi`, `eodhd`, `tiingo`) is `personal_use` in the registry, so a price-derived output is `personal_use` whatever the source; `sentinel.source_providers` lists `raw_ohlcv:unattributed` |
| Corporate actions | the row's `source_provider` | from the registry row | from the row | an id absent from the mirror raises `UnknownProviderPolicy(id)` (never a default class) |
| Index membership (manual B3 import, SPEC-0029) | no registry row: user-local import, `redistributable = false` | `personal_use` | `false` | Sentinel decision: SPEC-0029 forbids redistribution of these rows |
| Papers, ChartSchool definitions | — | n/a | n/a | methods are cited facts; no paper or web text is reproduced in code or docs beyond formula notation |
| QuantConnect LEAN | — | n/a | n/a | Apache-2.0; no LEAN code used; docs consulted only |

- **Ordering (most restrictive wins):** `forbidden` > `personal_use` > `attribution_required` > `allowed`. `share_alike` of an output = logical OR over its inputs. Each output table carries `sentinel.export_class`, `sentinel.share_alike`, the provider ids in `sentinel.source_providers`, and the concatenated registry `attribution` strings in `sentinel.attribution`. An input whose class is `forbidden` makes the call raise `ExportForbidden(id)`; none of this Spec's inputs is `forbidden` today.
- **Future open-source release (nonprofit):** code here is Sentinel-original. Any output that touches prices, COTAHIST included, or membership stays `personal_use`. CVM-only outputs that read no price (Piotroski, Z′, Z″, EMS, Beneish, Greenblatt ROC) are `attribution_required` with `share_alike = true`: if ever published, they must be released under ODbL. SEC-only outputs without MVE are `allowed`. Flagged as Q6/CS-35-8.
- **Names:** "McClellan Oscillator", "Arms Index/TRIN" and "Magic Formula" are third-party names. UI and manifest titles use neutral descriptive titles (`greenblatt_ey_roc`, "ratio-adjusted breadth oscillator (McClellan method)") and credit the originators in citations (Q5). No Bloomberg branding anywhere.

### 4.7 B3 breadth (M2, `breadth/**`)

#### 4.7.1 Loader: how the panel and `input_known_at` are produced (`loaders.py`, `membership.py`)

M2 does **not** use `sq.query`: SPEC-0015 §4.8 returns values with table-level metadata only (no per-value knowledge time, no `is_member`, one `adjust` mode per query). `breadth/loaders.py` reads four SPEC-0015/SPEC-0029 datasets directly, with the same `SENTINEL_PARQUET_ROOT` + `duckdb.connect(":memory:")` + bound-parameter pattern as §4.4.4, and builds everything else in Python. Let `zone = America/Sao_Paulo`, `W = max(39, max(pct_above_sma), new_high_low_sessions, zweig_ema) + 1` warmup sessions, and `bound = 00:00Z of local_date(as_of, zone) − 1 day` (§4.2).

| Query | SQL (every value bound) | Produces |
|---|---|---|
| **Q-MEMBERSHIP** (`IDX:` universes) | `GEN` + `SELECT t.* FROM read_parquet(<root>/index_membership_pit/**/*.parquet) t JOIN gen ON t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at WHERE t.known_at <= ? AND (t.identity_known_at IS NULL OR t.identity_known_at <= ?) AND t.index_id = ?` | interval rows of the latest published generation only; Python keeps, per `(index_id, figi, valid_from)`, the first row under SPEC-0029's frozen order for this dataset, `PIT DESC, ingested_at DESC, row_sha256 ASC` (`PIT = greatest(known_at, coalesce(identity_known_at, known_at))`), and then drops it if `retracted` |
| **Q-SNAPSHOTS** (`IDX:` universes) | `GEN` + `SELECT t.* FROM read_parquet(<root>/index_snapshots/**/*.parquet) t JOIN gen ON t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at WHERE t.known_at <= ? AND t.index_id = ?`; and `GEN` + the same statement over `index_snapshot_members` with `AND (t.identity_known_at IS NULL OR t.identity_known_at <= ?)` added | the governing snapshot and its completeness per session (§4.7.3) |
| **Q-BARS** | `SELECT figi, timestamp_ns, close, volume FROM read_parquet(<root>/raw_ohlcv/**/*.parquet) WHERE figi IN (?) AND timestamp_ns >= ? AND timestamp_ns <= ? AND timestamp_ns <= ? AND timestamp_ns % 86400000000000 = 0` (`00:00Z` of `L`, `00:00Z` of `end`, `bound`) | **raw closes and raw volume** (`close_raw`, `volume`) per (session, figi) |
| **Q-EVENTS** | `SELECT figi, kind, ex_date, known_at, ratio_numerator, ratio_denominator FROM read_parquet(<root>/corporate_actions/**/*.parquet) WHERE figi IN (?) AND kind IN ('split','reverse_split','bonus') AND ex_date >= ? AND ex_date <= ? AND known_at <= ?` | the share-ratio events behind the **split-adjusted returns** |

**Warmup start (fixed over-approximation, then trim).** The loader sets `L = start − (2·W + 30)` calendar days (2·W + 30 calendar days hold about 1.4·W weekdays, well above W sessions in any normal B3 year; a shortfall is flagged below). Q-BARS and Q-EVENTS use `L` as their lower bound (`ex_date >= L` for events). After the session list is built (§4.7.2), the sessions before `start` are trimmed to the **last W**; earlier sessions are discarded before any state is computed. If fewer than W sessions exist before `start`, all of them are kept and every output row gets flag `warmup_short`. The first kept session is the "first warmup session" of `genesis`, of the AD line and of the summation index.

`figi IN (?)` is the union of every FIGI in a visible interval overlapping `[L, end]` (plus `session_reference`), or the static FIGI list.

**`GEN` (the SPEC-0029 §4.9 published-generation CTE @ `f407a18`, verbatim apart from placeholder style and without the optional `ingested_before` line; every value bound):**

```sql
WITH gen AS (
  SELECT s.ingest_generation AS g, s.ingested_at AS g_ingested_at
  FROM read_parquet('<root>/index_snapshots/**/*.parquet') s
  WHERE s.known_at <= ? AND s.index_id = ?
  ORDER BY s.ingest_generation DESC, s.ingested_at DESC
  LIMIT 1
)
```

- **Published generations only.** A generation is published when its single `index_snapshots` file is renamed into place (SPEC-0029 §4.7.3). All three `index_*` reads join on the **pair** `(ingest_generation, ingested_at)` of that file, so member and interval rows written before the commit, and orphan rows of a failed attempt (same generation number, other `ingested_at`), are never returned. Filtering on `ingest_generation` alone (`= max(...)`) is forbidden. The same CTE, with its own `known_at <= ?`, prefixes each of the three statements; no `ingested_before` cutoff exists in this Spec.
- **Empty CTE.** If no snapshot row of the index is visible at `as_of`, the three reads return zero rows; the universe has no member at `as_of`, and every output session that exists (from `session_reference`) is incomplete with `no_governing_snapshot` (§4.7.3); without `session_reference` there is no session and the result is an empty table with the §4.7.2 schema.
- **Unavailable datasets.** Before any query, the loader applies §4.4.4's rule (directory absent **or no `*.parquet` file**, checked without DuckDB) to `index_snapshots`, `index_snapshot_members`, `index_membership_pit`, `raw_ohlcv` and `corporate_actions`. For the three `index_*` datasets the check on `<root>/index_snapshots/` governs all three, as in SPEC-0029: with no published snapshot file, `breadth("IDX:…")` raises `DatasetUnavailable("index_snapshots")` even when member or interval files exist. `corporate_actions` unavailable raises too (no silent unadjusted returns).
- **Reductions.** `index_membership_pit`: `PIT DESC, ingested_at DESC, row_sha256 ASC` (PIT leads only here). `index_snapshots`: per `(index_id, snapshot_id)`, `known_at DESC, ingested_at DESC, row_sha256 ASC`. `index_snapshot_members`: per `(index_id, snapshot_id, member_ordinal)`, `known_at DESC, identity_known_at DESC NULLS LAST, ingested_at DESC, row_sha256 ASC` (several member rows of one key can share a `PIT`). Each order is SPEC-0029 §4.8's frozen `order_by` @ `f407a18` (PF-35-5).

**Split-adjusted return (`ret`).** For member `m` and session `d` with previous session `p` in the session list: `ret = close_raw(m, d) × Π_e (ratio_numerator_e / ratio_denominator_e) / close_raw(m, p) − 1` over the Q-EVENTS rows of `m` with `ex_date ∈ (p, d]`. This equals SPEC-0015 `split_adjusted` (SPEC-0002 convention: new shares per old share; dividends are not adjusted, Q7). `ret` is null when `m` has no bar at `d` or at `p`; an invalid ratio makes `ret` null with flag `invalid_corporate_action`.

**Membership at `d`.** `is_member(m, d)` = a kept interval of `m` has `valid_from <= d < coalesce(valid_to, +∞)`. The membership knowledge of `(m, d)` = max PIT over every kept interval row of `m` with `valid_from <= d`, **including rows dropped as retracted** (a retraction or a close decides membership as much as an open).

**Panel (pure kernel input):**

| Column | Type | Meaning |
|---|---|---|
| `session_date` | date32 | session (§4.7.2) |
| `figi` | utf8 | canonical instrument |
| `is_member` | bool | as above (static universes: always true, flag `static_universe`) |
| `ret` | f64? | split-adjusted return as above |
| `close_raw` | f64? | raw close (value volume only) |
| `volume` | f64? | raw traded quantity |
| `input_known_at` | timestamp[ns, UTC] | max of `bar_known_at(d)` (when a bar exists at `d`), `bar_known_at(p)` (when used), the `known_at` of every Q-EVENTS row applied, and the membership knowledge of `(m, d)` |

The `sessions` table passed to `compute` holds, per session, `session_known_at` and `session_flags` (completeness reasons, §4.7.3). `session_known_at` = max of `bar_known_at(d)` and `MembersAt.knowledge` (§4.7.3), which covers the snapshot rows the completeness verdict depends on: the governing snapshot, the PIT of its member rows, **and, for each satisfied checked rebalance month, the earliest `known_at` among its non-preview snapshot rows, even when their `effective_date > d`** (such a row does not govern `d`, but its presence is what removes `missing_expected_rebalance`; the earliest one is the instant the flag cleared). Without it, a row could lose that flag and change its `vintage_id` while keeping a `known_at` earlier than the snapshot that changed it (D3; G-MEM-REB). A later snapshot of an already satisfied month changes nothing. `session_known_at` is also hashed into the chained `vintage_id` (§4.7.2), so a session's knowledge never changes without its `vintage_id`.

`genesis = SHA-256(canonical JSON {"spec": "SPEC-0035", "params": BreadthParams, "universe": literal, "first_session": first warmup session})`.

#### 4.7.2 Definitions and Sentinel decisions

```python
@dataclass(frozen=True)
class BreadthParams:
    unchanged_rel_tol: float = 1e-9          # float-equality guard only: |ret| <= tol ⇒ unchanged
    oscillator: Literal["ratio_adjusted", "classic"] = "ratio_adjusted"
    volume_measure: Literal["shares", "value"] = "shares"   # value = close_raw × volume (approx)
    trin_sma: int = 10
    pct_above_sma: tuple[int, ...] = (50, 200)
    new_high_low_sessions: int = 252          # 52 weeks of B3 sessions
    zweig_ema: int = 10
    min_coverage: float = 0.90                # flag threshold only, never drops a session
```

- **Sessions:** the bar dates of `session_reference` (e.g. the index's own FIGI) when given; else the union of member bar dates, with flag `sessions_from_members` (CS-35-5 asks for SPEC-0028 `B3Sessions` in SQuant). Only sessions whose bars are visible at `as_of` exist (§4.2), so no row is emitted for a session at an `as_of` inside it or before the start of its next São Paulo day.
- **Eligible** member at session *d*: `is_member` and `ret` non-null. A = `ret > tol`, D = `ret < −tol`, U = the rest of eligible. `coverage = eligible / members`; `low_coverage` when `< min_coverage`. Eligible = 0 ⇒ `no_data`: counts null, EMAs and running sums carry unchanged (null if never set), row emitted.
- **Net advances** = A − D; **AD line** = running sum that starts empty at the first computed session (the first warmup session); its first non-null value = net advances of the first session with data (StockCharts).
- **Oscillator input:** ratio-adjusted RANA = 1000·(A − D)/(A + D); classic = A − D. A + D = 0 with eligible > 0 ⇒ RANA = 0 (`all_unchanged`).
- **EMAs:** EMA19 with multiplier 0.10, EMA39 with 0.05; each seeded with the simple average of its first 19 (39) inputs, so EMA19 starts at the 19th session with data and EMA39 at the 39th. **Oscillator** = EMA19 − EMA39 from the 39th session. **Summation index:** first value = first oscillator value; then SI = SI₋₁ + Osc. Metadata records `seed_session` because the level depends on it.
- **TRIN** = (A/D)/(UV/DV) with UV/DV the summed volumes of advancers/decliners (`volume_measure`). D = 0, UV = 0 or DV = 0 ⇒ null (`trin_undefined`). `trin_sma` = SMA over the last `trin_sma` sessions, null unless all are defined.
- **Level chain.** Per member, `level` = 1 at its first bar in the panel, then `level_d = level_p × (1 + ret_d)` whenever `ret_d` is non-null. A bar at `d` whose `ret_d` is null (gap or invalid event) **restarts** the chain at 1 and discards earlier levels. Levels exist only at sessions with a bar.
- **% above SMA n.** Member `m` is **qualified** at `d` iff `is_member(m, d)`, `m` has a level at `d`, and its current chain holds ≥ n levels at sessions ≤ `d` (the window = its last n levels, ending at `d`). Above when `level_d > SMAₙ·(1 + 1e-12)`, SMAₙ = mean of the window. Value = 100·above/qualified. Qualified = 0 ⇒ value null and flag `pct_above_sma_<n>_no_qualified`. **Deliberate deviation:** ChartSchool divides by the total number of index members; Sentinel divides by qualified members, so a member without a full window neither counts as above nor dilutes the ratio (Appendix A).
- **New highs/lows (close-based; ChartSchool does not fix intraday vs close).** Member `m` is qualified at `d` iff it qualifies for `% above SMA` with `n = new_high_low_sessions` (a full window). NH when `level_d` is the maximum of the window and strictly greater than every other level in it; NL symmetric. `net_new_highs = NH − NL`. Qualified = 0 ⇒ `new_highs`, `new_lows`, `net_new_highs` null and flag `nhnl_no_qualified`.
- **Zweig thrust:** ratio = A/(A + D); EMA with multiplier 2/(zweig_ema + 1), SMA seed; `zweig_thrust = true` on session t when EMAₜ > 0.615 and some EMAₛ < 0.40 for s ∈ {t−10, …, t−1}; after firing, it re-arms only when EMA falls below 0.40 again.
- **Row `known_at` (running max).** Every indicator at `d` depends on every earlier computed session (AD line, EMAs, oscillator, summation index, TRIN SMA, level chains, NH/NL windows, Zweig EMA). Therefore `known_at_d = max(known_at_{d−1}, session_known_at_d, max over session d of input_known_at)`, starting from the first warmup session. It is never earlier than any input that fed the row, directly or through state.
- **`vintage_id` (chained).** `vintage_id_d = "sha256:" + hex(SHA-256(prev ‖ payload_d))`, where `prev` is `vintage_id_{d−1}` (for the first warmup session, `genesis`) and `payload_d` = canonical JSON of `{"session": d, "session_flags": sorted, "session_known_at_ns": session_known_at_d as epoch ns, "rows": sorted [figi, is_member, ret, close_raw, volume, input_known_at_ns]}` (floats as `float.hex()`, null as `null`). A revision of any earlier session therefore changes the `vintage_id` of every later row, and the running max gives every later row a `known_at` at least as late as the revision. Because `known_at_d` is a function of `known_at_{d−1}` (behind `prev`), `session_known_at_d` and the `input_known_at` values (all in the payload), two rows with the same `vintage_id` always have the same `known_at` (D3: one `vintage_id` is one publication). This also covers a new identity version of a governing member that stays verified with the same FIGI: it raises the member PIT and, through `session_known_at`, the `vintage_id`.
- **Output rows** are emitted for sessions in `[start, end]` only; warmup sessions feed state, `known_at` and the chain but are not emitted.

Output columns: `session_date`, `known_at`, `vintage_id`, `members`, `eligible`, `advances`, `declines`, `unchanged`, `coverage`, `net_advances`, `ad_line`, `osc_input`, `ema19`, `ema39`, `oscillator`, `summation_index`, `up_volume`, `down_volume`, `trin`, `trin_sma`, `pct_above_sma_<n>` (one per n), `new_highs`, `new_lows`, `net_new_highs`, `zweig_ema`, `zweig_thrust`, `flags` (list<utf8>). Metadata as in §4.4.5 plus `sentinel.breadth_params` and `sentinel.series_prefix = "breadth:<index_id>"`; there is no `sentinel.non_daily_rows_ignored` key (§4.2).

#### 4.7.3 Universe completeness without SPEC-0015 CS-4 (`membership.py`)

```python
@dataclass(frozen=True)
class MembersAt:
    members: frozenset[str]            # resolved FIGIs of the governing snapshot (SPEC-0029 members_at semantics)
    governing_snapshot_id: str | None  # hex
    complete: bool; flags: tuple[str, ...]; knowledge: datetime | None  # knowledge time of the verdict (rule below)
def members_at(snapshots: pa.Table, snapshot_members: pa.Table, index_id: str, d: date, as_of: datetime) -> MembersAt: ...  # pure
```

M2 does not wait for the unmerged SPEC-0015 amendment (SPEC-0029 CS-4). `members_at` mirrors SPEC-0029 §4.7.1/§4.7.4 on the Q-SNAPSHOTS rows, per session `d`:
- the **governing snapshot** is the latest non-`preview` snapshot with `effective_date <= d` (all rows already satisfy `known_at <= as_of` and belong to the published generation of `GEN`, §4.7.1);
- its verdict is `Complete` iff `structurally_truncated = false`, `weight_sum_bp ∈ [9_950, 10_050]`, every member resolves under its latest identity state visible at `as_of` (member rows first reduced per `(index_id, snapshot_id, member_ordinal)` under `known_at DESC, identity_known_at DESC NULLS LAST, ingested_at DESC, row_sha256 ASC`, **then** tested: `resolution_state != 'verified'` or `figi` null ⇒ unresolved; never filtered on `verified` before the reduction), and `kind != 'preview'`;
- for each month M ∈ {January, May, September} whose day 1 lies in `(governing.effective_date, d]` (a "checked month"), a missing non-preview snapshot with `effective_date` in M adds `missing_expected_rebalance:<YYYY-MM>`. A snapshot that satisfies M can have `effective_date > d` (SPEC-0029 §4.7.4: the rule "may flag a rebalance on the days of M before its first Monday"), so it is consulted although it does not govern `d`;
- **`knowledge`** = the max of: the governing snapshot row's `known_at`; the `PIT` of every reduced member row of the governing snapshot; and, for each checked month M that is satisfied, the **minimum** `known_at` among the reduced non-preview snapshot rows with `effective_date` in M, whatever their `effective_date` relative to `d` (each satisfied month counts once, at the instant its `missing_expected_rebalance` flag cleared; a later snapshot of M does not move it). A flag caused by absence (a missing rebalance, no governing snapshot) contributes nothing. `knowledge` is null only when no row was consulted;
- reasons, in SPEC-0029 declaration order, become flags `universe_incomplete`, `structurally_truncated`, `weight_sum_out_of_tolerance:<bp>`, `unresolved_members:<count>:<bp>`, `missing_expected_rebalance:<YYYY-MM>`; no governing snapshot ⇒ `no_governing_snapshot`.

`allow_incomplete = False` (default) raises `BreadthUniverseIncomplete(session_date, reasons)` on the first incomplete output session (a type of this Spec; when SPEC-0015 ships `UniverseIncomplete`, an amendment may alias it). With `True`, incomplete sessions are computed and carry the flags. Static universes skip completeness and carry `static_universe`. Parity with SPEC-0029's `members_at` is asserted on its E6 vectors (§4.8 G-MEM). Membership itself (`is_member`) comes from the intervals, as SPEC-0015 `members()` does; completeness comes from the governing snapshot, as SPEC-0029 `members_at` does.

### 4.8 Golden vectors (hand-computed; exact fractions shown; tests compare float64 within 1e-12 absolute)

Fixtures are synthetic, reuse SPEC-0029 §4.11 identities (`SINTETICA ALFA S.A.`, `CNPJ:90000000000184`, CVM `99901`, `BBGSYNTH0B16`, …) and a US issuer `SYNTHETIC US CORP` (`CIK:0009999901`, FIGI `BBGSYNTH0K89`, check digit valid under the FIGI modified-Luhn rule and passed through `mve_figis`). Money and share counts in millions. CVM knowledge times follow SPEC-0029 E1/E2 and its §4.11 capture convention (each archive captured and committed at its connector instant minus 2 hours, so `known_at` = the connector instant): DFP 2023 v1 of every issuer `known_at 2024-03-29T03:00:00Z` (captured `2024-03-29T01:00:00Z`), DFP 2024 v1 `2025-03-28T03:00:00Z` (captured `2025-03-28T01:00:00Z`). `br_listing_pit` security rows: ALFA `on` → `B16` and GAMA `on` → `F44`, each `known_at 2023-06-01T03:00:00Z` (FCA 2023 captured `2023-06-01T01:00:00Z`), `identity_known_at 2022-01-03T12:00:00Z`, `valid_from 2010-07-01`, open. **Fixture capture keys:** every `fundamentals_accounts_pit`, `share_counts_pit` and `br_listing_pit` row of a fixture carries a capture key whose `committed` `cvm_capture_log` row (`known_at = captured_at <= ` the row's `known_at`) is in the store; the fixture builder writes one committed row per distinct key. Only G-PIT store H (and its failed-capture variant) and G-FIGI (e) state otherwise.

**G-TIME (`_time.date_known_at`, both packages).** `(2024-09-27, America/New_York)` → `2024-09-28T04:00:00Z`; `(2024-11-02, America/New_York)` → `2024-11-03T04:00:00Z`; `(2024-03-09, America/New_York)` → `2024-03-10T05:00:00Z`; `(2025-01-07, America/Sao_Paulo)` → `2025-01-08T03:00:00Z`; `(2024-12-30, America/Sao_Paulo)` → `2024-12-31T03:00:00Z`; `(2024-03-28, America/Sao_Paulo)` → `2024-03-29T03:00:00Z` and `(2018-02-10, America/Sao_Paulo)` → `2018-02-11T02:00:00Z` (BRST) (both are SPEC-0028 §4.4.7 vectors, so the Python helper and the Rust helper agree); `(2018-11-03, America/Sao_Paulo)` → `2018-11-04T03:00:00Z` (00:00 does not exist; the day starts at 01:00 BRST). Bar bound: `as_of 2025-01-08T22:00:00Z` (19:00 BRT, after the close) → last visible B3 session date `2025-01-07`; `as_of 2025-01-09T03:00:00Z` → `2025-01-08`. Unknown zone data ⇒ `TimezoneDataUnavailable`.

**G-BAR (bar invisible inside its own session; non-daily rows never read).** `raw_ohlcv` rows for `K89`: `2024-09-26T00:00:00Z` (close 8.80), `2024-09-27T00:00:00Z` (close 9.00) and `2024-09-27T14:30:00Z` (close 9.20, not a daily bar).
- (a) `load_close_on_or_before(K89, 2024-09-28, as_of, America/New_York)`: `as_of 2024-09-27T19:00:00Z` (inside the session; bar bound `2024-09-26T00:00:00Z`) → session 2024-09-26, 8.80; `2024-09-28T03:59:59Z` (bound `2024-09-26T00:00:00Z`) → 2024-09-26, 8.80; `2024-09-28T04:00:00Z` (bound `2024-09-27T00:00:00Z`) → 2024-09-27, 9.00. The 14:30Z row lies above the bound in all three cases.
- (b) The daily filter is observable: add `2024-06-27T00:00:00Z` (close 7.00) and `2024-06-28T14:30:00Z` (close 7.50), with **no** daily bar dated 2024-06-28. `load_close_on_or_before(K89, 2024-06-30, as_of 2024-07-02T04:00:00Z, America/New_York)`: bar bound `2024-07-01T00:00:00Z`, period-end bind `2024-06-30T00:00:00Z`; the 14:30Z row is under both, and the result is **session 2024-06-27, close 7.00** (a query without `timestamp_ns % 86400000000000 = 0` would return 7.50). No flag `mve_bar_stale` (3 days).
- (c) *Unnormalized brapi-style daily row (what PF-35-6 keeps out of the store).* Replace the 2024-09-27 rows with one row at `2024-09-27T13:00:00Z` (close 9.10, a vendor-epoch daily bar). `load_close_on_or_before(K89, 2024-09-28, as_of 2024-09-30T04:00:00Z, America/New_York)` (bar bound `2024-09-29T00:00:00Z`) → **session 2024-09-26, close 8.80**: the 13:00Z row is never read as a daily bar and never shifts a session. In M2, a static universe `["FIGI:BBGSYNTH0B16"]` whose only rows are at `03:00:00Z` (brapi-docs style) on 2025-01-06..2025-01-08 gives an **empty** table with the §4.7.2 schema at `as_of 2025-01-09T03:00:00Z`, never a row dated from a non-midnight timestamp.
- No metadata key counts excluded rows (§4.2).

**G-PIO (ALFA FY2024, CVM, `LATEST_KNOWN`).** TA 2022/2023/2024 = 900/1000/1100; CA 2023/2024 = 400/460; CL 250/260; IB 2023/2024 = 50/77; CFO 60/99; LTD_TOTAL 2023 = 50 + 250, 2024 = 60 + 230; REV 800/990; GP 240/316.8; SHARES_ISSUED_ON 100/100, PN 0/0, ON FIGI `B16`, no event.
ROAₜ = 77/1000 = 0.077 → 1; CFO/TA = 0.099 → 1; ROAₜ₋₁ = 50/900 = 1/18; ΔROA = 0.021444… → 1; accrual 0.099 > 0.077 → 1; LEVERₜ = 290/1050 = 0.276190…, LEVERₜ₋₁ = 300/950 = 0.315789… → 1; CR 460/260 = 1.769231 > 1.6 → 1; EQ_OFFER → 1; GM 0.32 > 0.30 → 1; ΔTURN (beginning) 0.99 − 0.888889 = 0.101111 → 1 (average variant: 0.942857 − 0.842105 = 0.100752 → 1). **F = 9, state `complete`, group `high`.**

**G-PIO-PARTIAL (GAMA FY2024; no FY2022 period: the DFP 2023 fixture carries no comparative rows).** TA 2023/2024 = 500/520; IB −10; CFO 5; CA 200/180; CL 150/160; REV 600/570; GP 150/136.8; SHARES_ISSUED_ON 50/55, PN 0/0 (both rows present with `value_shares = 0`), ON FIGI `F44`, no event. f_roa 0 (−0.02), f_cfo 1 (0.01), f_accrual 1, f_dliquid 0 (1.125 < 1.3333), f_eq_offer 0, f_dmargin 0 (0.24 < 0.25); f_droa, f_dlever, f_dturn undefined (every FY2022 input `period_unmatched`). **`f_score` null, `f_score_partial` = 2, `n_defined` = 6, `missing` = [f_droa, f_dlever, f_dturn], state `partial`, `known_at` = `2025-03-28T03:00:00Z`.**
*G-PIO-SPLIT* (same GAMA fixture, SHARES_ISSUED_ON 2023 = 50, 2024 = 100, PN 0/0; one `split` on `F44`, `ex_date 2024-06-03`, ratio 2/1):
- (a) split `known_at 2024-05-20T22:00:00Z`, `score_at(as_of 2025-04-01T21:00:00Z)`: 100 ≤ 50 × 2 ⇒ **f_eq_offer = 1, `f_score_partial` = 3, `known_at 2025-03-28T03:00:00Z`**, the event in `provenance` (`kind = event`).
- (b) split `known_at 2025-06-01T12:00:00Z`: `score_at(as_of 2025-04-01T21:00:00Z)` ⇒ f_eq_offer = 0, `f_score_partial` = 2 (the event is not visible). `score_vintages(GAMA, piotroski, fiscal_period_end 2024-12-31, as_of 2025-07-01T00:00:00Z)` ⇒ **exactly two rows**: (`known_at 2025-03-28T03:00:00Z`, f_eq_offer 0, partial 2) and (`known_at 2025-06-01T12:00:00Z`, f_eq_offer 1, partial 3), with different `vintage_id`s. The second row's `vintage_id` equals (a)'s only if every determining row is equal, which it is not (event `known_at` differs).
- (c) a second `split` row on `F44` with ratio 1/2 (kind-inconsistent) ⇒ `invalid_corporate_action`, f_eq_offer undefined.

**G-ALT (ALFA FY2024).** RE = 150 + 0; EBIT 120; TL = 260 + 440 = 700; BE 400; MVE = 100 (ON `outstanding_ex_treasury` at 2024-12-31) × 9.00 (raw close of `B16` on session 2024-12-30, the last B3 session ≤ 2024-12-31; `bar_known_at 2024-12-31T03:00:00Z`) = 900. X1 = 2/11, X2 = 3/22, X3 = 6/55, X4ᵐ = 9/7, X4ᵇ = 4/7, X5 = 0.9.
**Z = 4698/1925 = 2.440519… (`grey`); Z′ = 1.723009… (`grey`); Z″ = 2.970364… (`not_distress`); EMS = 6.220364…, `rating_equivalent` = `BBB`** (5.85 ≤ 6.22 < 6.25). Without a price: Z null (`mve_unavailable`), Z′/Z″/EMS unchanged.

**G-FIGI (class → FIGI: latest row first, then the test; visible causes of `class_figi_unavailable`).** Base: the G-ALT fixture, `z1968`, every ALFA share-count row at 2024-12-31 with `known_at 2025-03-28T03:00:00Z`. R1 = the ALFA `on` security row of the fixture header (ticker `ZZAA3`, `valid_from 2010-07-01`, open, `verified`, `B16`, `known_at 2023-06-01T03:00:00Z`, `identity_known_at 2022-01-03T12:00:00Z`, PIT `2023-06-01T03:00:00Z`). Without additions, `score_at(ALFA, z1968, fiscal_period_end 2024-12-31, as_of 2025-04-01T21:00:00Z)` gives Z = 2.440519…, `known_at 2025-03-28T03:00:00Z`, `identities` = [R1].
- (a) *Transition to unresolved (SPEC-0029 head test).* Add R2 under R1's natural key: same `known_at` and `valid_from`, `resolution_state = 'unresolved'`, `unresolved_reason = 'ambiguous'`, `figi` null, `identity_known_at` **t2 = `2025-05-10T12:00:00Z`**. `score_vintages(ALFA, z1968, fiscal_period_end 2024-12-31, as_of 2025-06-01T00:00:00Z)` ⇒ **exactly two rows**: (`known_at 2025-03-28T03:00:00Z`, Z = 2.440519…, `identities` [R1]) and (**`known_at 2025-05-10T12:00:00Z`**, Z null, state `undefined`, `mve_unavailable`, MVE `Unresolved(class_figi_unavailable, detail identity_unresolved, determined_by_known_at 2025-05-10T12:00:00Z)`, `identities` [R2], a `provenance` row `kind = identity` for R2). `score_at(…, as_of = x)` equals the first row for every `x ∈ [2025-03-28T03:00:00Z, 2025-05-10T12:00:00Z)` and the second row for every `x ∈ [2025-05-10T12:00:00Z, 2025-06-01T00:00:00Z]` (§4.4.4 comparison). Filtering on `verified` before the reduction would return `B16` after t2; the test asserts it does not.
- (b) *`valid_to` closure.* Instead of R2, add R3 under R1's natural key: a newer fact version, `known_at 2025-05-12T03:00:00Z`, `identity_known_at 2022-01-03T12:00:00Z`, `verified`, `B16`, **`valid_to 2024-12-15`**. ⇒ exactly two rows: (`2025-03-28T03:00:00Z`, Z = 2.440519…) and (**`2025-05-12T03:00:00Z`**, Z null, `class_figi_unavailable` detail `no_listing_on_date`, `determined_by_known_at 2025-05-12T03:00:00Z`, `identities` [R3]). Testing `valid_*` before the reduction would keep R1 and resolve `B16`; the test asserts it does not.
- (c) *Equal-PIT tie.* Instead of R2/R3, add R4 under R1's natural key: an older fact version, `known_at 2023-01-10T03:00:00Z`, `identity_known_at 2023-06-01T03:00:00Z` (PIT `2023-06-01T03:00:00Z`, equal to R1's), `unresolved`, `figi` null, `ingested_at` later than R1's. Under the frozen order (`known_at DESC` first) R1 wins: `score_at(…, as_of 2025-04-01T21:00:00Z)` resolves `B16`, Z = 2.440519…, `identities` = [R1], on 100 shuffled row and file orders. (A `PIT DESC, ingested_at DESC` order would pick R4 and return Z null.)
- (d) *No candidate.* With every `br_listing_pit` row of ALFA removed (and no `mve_figis`): Z null, `class_figi_unavailable` detail `no_candidate`, `determined_by_known_at` null, `identities` = [], `known_at 2025-03-28T03:00:00Z`.
- (e) *Share-count re-inference and the capture commit (SPEC-0029 §4.5.2, §4.8 capture-key invariant exception).* Instead of R2/R3/R4, add a later capture: an ITR 2025 capture (`capture_source 'itr'`, `capture_year 2025`) at **`2025-09-01T12:00:00Z`**, with a later `ingested_at`, that re-infers ALFA's DFP 2024 scale and writes, under the keys of the base rows, a new `issued_paid_in` and a new `outstanding_ex_treasury` ON row at `2024-12-31`, each with the **same** `known_at 2025-03-28T03:00:00Z`, version, `vintage_id` and basis as the base rows, `value_shares` **100,000** instead of 100, and the ITR capture's key; the capture's `committed` `cvm_capture_log` row has `source 'itr'`, `known_at 2025-09-01T12:00:00Z`. These rows are written directly as Parquet rows by the fixture builder, not produced through the SPEC-0029 writer. Their `k(r)` is `2025-09-01T12:00:00Z` (§4.2).
  - `score_at(ALFA, z1968, fiscal_period_end 2024-12-31, as_of 2025-04-01T21:00:00Z)` gives Z = 2.440519… (MVE 900), `known_at 2025-03-28T03:00:00Z`, and is **byte-identical** (`vintage_id` included) on a store with and without the re-inference rows, i.e. on any run before or after 2025-09-01. A reader without `COMMIT(t)` would pick the 100,000 row (same `known_at`, later `ingested_at`) and return Z = 773.09…; the test runs that query as a counter-example and asserts the difference.
  - `score_vintages(ALFA, z1968, fiscal_period_end 2024-12-31, as_of 2025-10-01T00:00:00Z)` ⇒ **exactly two rows**: (`known_at 2025-03-28T03:00:00Z`, Z = 2.440519…) and (**`known_at 2025-09-01T12:00:00Z`**, MVE = 100,000 × 9.00 = 900,000, X4ᵐ = 9000/7, **Z = 1488213/1925 = 773.097662…**, zone `safe`, the `mve_shares_on` provenance row with `known_at 2025-09-01T12:00:00Z`), with different `vintage_id`s. `2025-09-01T12:00:00Z` is a breakpoint, and `score_at(…, as_of = x)` equals the first row for every `x ∈ [2025-03-28T03:00:00Z, 2025-09-01T12:00:00Z)` and the second row for every `x ∈ [2025-09-01T12:00:00Z, 2025-10-01T00:00:00Z]`. No score row uses the 100,000 rows with `known_at 2025-03-28T03:00:00Z`, and no `vintage_id` carries two `known_at` values.
  - *Uncommitted variant.* The ITR capture writes the two rows and fails before its commit (only a `failed` capture-log row): at every `as_of`, including `2025-10-01T00:00:00Z`, the output equals the base fixture's (Z = 2.440519…, one `score_vintages` row).

**G-BEN (ALFA FY2024).** REC 100/140; PPE 350/380; DEP 35/40; SGA 120/138.6; LTD_NONCURRENT 250/230.
DSRI = 112/99, GMI = 15/16, AQI = 52/55, SGI = 99/80, DEPI = 21/22, SGAI = 14/15, TATA = −1/50, LVGI = 49/55.
**M = −22315057/9900000 = −2.254046… , `flag_above_cutoff` = false.** Variant: REC 2023 = 0 ⇒ DSRI undefined ⇒ M null, `undefined_indices` = [DSRI].

**G-VAL (§4.4.6; ALFA FY2024, the G-ALT fixture plus CASH 2024 = 50).** `ev` = 900 + 290 − 50 = 1140, **`ey` = 120/1140 = 2/19 = 0.105263…**; `capital` = 460 − 260 + 380 = 580, **`roc` = 120/580 = 6/29 = 0.206896…**; **`bm` = 400/900 = 4/9 = 0.444…**. All three: state `complete`, `known_at 2025-03-28T03:00:00Z`. Without a price: `greenblatt_ey` and `book_to_market` undefined (`mve_unavailable`), `greenblatt_roc` unchanged. Licence: `greenblatt_ey` and `book_to_market` → `personal_use`, `share_alike = "true"`; `greenblatt_roc` → `attribution_required`, `"true"`. On the financial-plan fixture of §7 (code `1.01` described `caixa e equivalentes de caixa`: a mismatch of the plan-sentinel code `1.01`, §4.3.6), both Greenblatt models are `not_applicable` (`plan_mismatch`), including `greenblatt_ey` even when its own required codes all match, and `book_to_market` computes.

**G-ISS (`issuers_of`; the G-FIGI fixture).** `issuers_of(["FIGI:BBGSYNTH0B16", "FIGI:BBGSYNTH0F44", "FIGI:BBGSYNTH0K89"], on 2024-12-31, as_of 2025-04-01T21:00:00Z)` → B16: `resolved`, `CNPJ:90000000000184`, `on`, `known_at 2023-06-01T03:00:00Z`; F44: `resolved`, GAMA's `CNPJ:` literal, `on`, `known_at 2023-06-01T03:00:00Z`; K89: `unresolved`, issuer null, `known_at` null. With R2 of G-FIGI (a), at `as_of 2025-06-01T00:00:00Z`: B16 `unresolved`, **`known_at 2025-05-10T12:00:00Z`** (R2 has `figi` null but shares R1's key). With R3 of G-FIGI (b) instead: B16 `unresolved`, **`known_at 2025-05-12T03:00:00Z`**. Filtering `figi = ?` or `verified` in SQL would keep R1 and return `resolved`; the test asserts it does not.

**G-PROFILE (caller-supplied SIC; the G-SEC fixture, FY2024 10-K only, `as_of 2024-12-31T00:00:00Z`, `z1968`).** `profiles = {"CIK:0009999901": IssuerProfile("CIK:0009999901", 3571, "unknown")}` → Z = 2.440519…, state `complete`, flag `profile_caller_supplied`; SIC 6020 → state `not_applicable`, flag `profile_caller_supplied`; `profiles = None` → Z = 2.440519…, flag `sic_unknown`; SIC 5411 → Z = 2.440519…, flags `profile_caller_supplied`, `outside_estimation_sample`. All four rows have `known_at 2024-11-02T04:00:00Z` and four **different** `vintage_id`s.

**G-PIT (copy of the reader outcomes of SPEC-0029 §4.11 E2 as merged on `main` @ `f407a18`, stores A–H; ALFA, `revenue`, FY2023, consolidated, BRL million, unless a store says otherwise).** `select_cvm` receives what the M1 loader returns for each store (§4.4.4): the `fundamentals_accounts_pit` rows with `known_at <= as_of` and `COMMIT(t)`, and the `cvm_capture_log` rows with `source = 'dfp'`, `outcome = 'committed'` and `known_at <= as_of`. Mapping: `NotVisible { Captured }` → `not_visible_captured`; `NotVisible { PreCapture }` → `not_visible_pre_capture`. SPEC-0029's capture convention applies: unless a capture is listed, each filing's archive is captured and committed at its connector instant minus 2 hours, so its `known_at` is the connector instant. The writer-only parts of E2 (classification statistics, derived rows, the retry checks and store I's interleaving guard) are not mirrored. `<h1>`, `<h2>`, `<hb>` are any distinct 12-hex strings (`select_cvm` never computes a hash).
- Filings: v1 `DT_RECEB 2024-03-28` → `known_at 2024-03-29T03:00:00Z`, value **1,000**; v2 `DT_RECEB 2024-08-15` → `2024-08-16T03:00:00Z`, value **950**; the FY2024 DFP v1 (`DT_RECEB 2025-03-27` → `2025-03-28T03:00:00Z`) carries a `PENÚLTIMO` (comparative) FY2023 row of **940**.
- **Store A.** DFP 2023 archive captured at `2024-03-25T12:00:00Z` (no ALFA filing yet), `2024-03-29T01:00:00Z` (v1) and `2024-08-16T01:00:00Z` (v2), each on the evening of its `DT_RECEB` day; DFP 2024 archive captured at `2025-03-28T01:00:00Z`. Every `known_at` is the connector instant.

  | `as_of` | `LATEST_KNOWN` | `FIRST_REPORTED` |
  |---|---|---|
  | `2024-03-29T02:59:59Z` | `not_visible_captured` | `not_visible_captured` |
  | `2024-06-28T21:00:00Z` | 1,000 | 1,000 |
  | `2024-09-02T21:00:00Z` | 950 | 1,000 |
  | `2025-04-01T21:00:00Z` | 940 (`source = comparative`) | 1,000 |

- **Store B — late first capture (rule (a)).** The first capture of the DFP 2023 archive is at `2024-10-07T12:00:00Z`, and that archive holds only v2 (950): `vintage_id 2023-12-31.v2`, `known_at 2024-10-07T12:00:00Z`, basis `capture_time`, `source_known_at 2024-08-16T03:00:00Z`.

  | `as_of` | Both modes |
  |---|---|
  | `2024-06-28T21:00:00Z` | `not_visible_pre_capture`, value null, **never 950** |
  | `2024-09-02T21:00:00Z` | `not_visible_pre_capture`, value null, **never 950** (the connector instant is not a cutoff) |
  | `2024-10-07T12:00:00Z` | 950 |

- **Store C.** v1 (captured `2024-03-29T01:00:00Z`) and v3 (`DT_RECEB 2024-11-20` → `2024-11-21T03:00:00Z`, value 960, captured `2024-11-21T01:00:00Z`) are stored; v2 was never captured.

  | `as_of` | `LATEST_KNOWN` | `FIRST_REPORTED` |
  |---|---|---|
  | `2024-09-02T21:00:00Z` | 1,000 (no flag of any kind) | 1,000 |
  | `2024-11-22T21:00:00Z` | 960 | 1,000 |

- **Store D — silent revisions.** Store A plus captures of the DFP 2023 archive in which ALFA's FY2023 `VERSAO` stays `2`; each new row has `known_at = captured_at`, basis `capture_time`, `silent_revision = true`, `source_vintage_id 2023-12-31.v2`: `2024-10-07T12:00:00Z` 955 (`2023-12-31.v2+<h2>`); `2024-10-14T12:00:00Z` unchanged archive (only its committed capture-log row); `2024-11-04T12:00:00Z` 950 (`2023-12-31.v2+<h1>`); `2024-12-02T12:00:00Z` 955 (`2023-12-31.v2+<h2>.r2`); `2025-01-06T12:00:00Z` 950 (`2023-12-31.v2+<h1>.r2`). `FIRST_REPORTED` is 1,000 at every `as_of` below.

  | `as_of` | `LATEST_KNOWN` | `vintage_id` |
  |---|---|---|
  | `2024-10-07T11:59:59Z` | 950 | `2023-12-31.v2` |
  | `2024-10-07T12:00:00Z` | 955 | `2023-12-31.v2+<h2>` |
  | `2024-11-05T21:00:00Z` | 950 | `2023-12-31.v2+<h1>` |
  | `2024-12-02T21:00:00Z` | 955 | `2023-12-31.v2+<h2>.r2` |
  | `2025-01-06T21:00:00Z` | 950 | `2023-12-31.v2+<h1>.r2` |

- **Store E — revision captured before the rule-derived `known_at`** (BETA, `revenue`, FY2024). BETA DFP 2024 v1 (`known_at 2025-03-28T03:00:00Z`) is first captured at `2025-03-27T20:00:00Z` (`2024-12-31.v1`); a capture at `2025-03-27T23:00:00Z` shows changed content: `2024-12-31.v1+<hb>`, `known_at 2025-03-28T03:00:00.000000001Z`, basis `capture_floor`. At `as_of 2025-03-28T03:00:00Z` `LATEST_KNOWN` returns the first content; from `2025-03-28T03:00:00.000000001Z` on, the revision.
- **Store F — silent revision before the first capture (rule (a)).** v2 (`source_known_at 2024-08-16T03:00:00Z`) changed by CVM to 955 on 2024-09-20 without a new `VERSAO`; the first DFP 2023 capture, at `2024-10-07T12:00:00Z`, shows 955 and holds no v1: `2023-12-31.v2`, 955, `known_at 2024-10-07T12:00:00Z`, `capture_time`. Both modes: `2024-09-02T21:00:00Z` → `not_visible_pre_capture` (**never 955 and never 950**); `2024-09-25T21:00:00Z` → `not_visible_pre_capture`; `2024-10-07T12:00:00Z` → 955.
- **Store G — superseded version (case 4).** Store A up to v1. A capture at `2024-08-19T12:00:00Z` holds v1 silently changed to 1,005 (only a `cvm_filing_index_pit` row, which this Spec never reads; no fact row) and v2 (950, `known_at 2024-08-19T12:00:00Z`, `capture_time`). `LATEST_KNOWN` returns 950 (`2023-12-31.v2`) at every `as_of >= 2024-08-19T12:00:00Z` and 1,000 before it; 1,005 is never returned. `FIRST_REPORTED` returns 1,000.
- **Store H — crash before the commit, then a later capture or a retry.** Store A up to its v2 capture (`2024-08-16T01:00:00Z`, committed). Capture C2 at `2024-10-07T12:00:00Z` (955) runs with `ingested_at I1`, writes its `fundamentals_accounts_pit` rows (`2023-12-31.v2+<h2>`, `known_at 2024-10-07T12:00:00Z`, capture key C2/`I1`) and fails before its committed capture-log row; only a `failed` capture-log row (`known_at 2024-10-07T12:00:00Z`) is written.
  - *Later capture.* C2 is abandoned; capture C3 at `2024-10-14T12:00:00Z` shows 955 and commits `2023-12-31.v2+<h2>` with `known_at 2024-10-14T12:00:00Z`. `LATEST_KNOWN` returns **950** (`2023-12-31.v2`) at `2024-10-10T21:00:00Z` and **955** from `2024-10-14T12:00:00Z`; `FIRST_REPORTED` returns 1,000 at both. No row with `ingested_at I1` is ever returned or used. A loader without `COMMIT(t)` returns 955 at `2024-10-10T21:00:00Z`; the test runs that query as a counter-example and asserts the difference.
  - *Retry.* Instead, C2 is retried immediately (same bytes and `captured_at`, `ingested_at I2`) and commits: `LATEST_KNOWN` returns 950 at `2024-10-07T11:59:59Z` and 955 (`2023-12-31.v2+<h2>`, `known_at 2024-10-07T12:00:00Z`, `ingested_at I2`) from `2024-10-07T12:00:00Z`; no returned row has `ingested_at I1`.
  - *Failed first capture (SPEC-0035 coverage addition).* A store B variant whose only DFP 2023 capture, at `2024-10-07T12:00:00Z`, fails before its commit (a `failed` capture-log row, with or without its orphan fact rows). This variant store holds no DFP 2024 archive: only the failed DFP 2023 capture is in it, so the FY2024 DFP v1 filing and its FY2023 comparative (940) are not visible. Both modes return `not_visible_pre_capture` at `2024-10-10T21:00:00Z` and at `2025-04-01T21:00:00Z`, never `not_visible_captured` and never 950 (reading the capture log without `outcome = 'committed'` would return `not_visible_captured`).
- **Pruning invariance.** Every result above is identical after deleting every row with `known_at > as_of` from every dataset (`cvm_capture_log` included).
- **SPEC-0035 additions.** *Comparative-only fallback:* a store holding only the FY2024 DFP v1 (its comparative FY2023 row 940) gives, at `2025-04-01T21:00:00Z`, 940 in **both** modes. *Tie order:* two own rows of v1 with equal `known_at` and `ingested_at` return the one with the smaller `row_sha256` on 100 shuffled input orders. *Future row:* passing a row with `known_at > as_of` raises `FutureRowInInput`.

**G-SEC (SYNTHETIC US CORP; 52/53-week years; restatement).** Same figures as ALFA in USD. FY2024 = 2023-10-01..2024-09-28 (364 days), FY2023 = 2022-09-25..2023-09-30 (371 days), FY2022 ends 2022-09-24; the FY2023 10-K (`known_at 2023-11-03T04:00:00Z`) holds the FY2023 and FY2022 facts. The FY2024 10-K filed 2024-11-01 ⇒ fixture `known_at` **2024-11-02T04:00:00Z** (SPEC-0010 A1 next-day branch, EDT) holds every FY2024 fact and the FY2023 comparatives (same values), `CommonStockSharesOutstanding` 100 at 2024-09-28, and `ProceedsFromIssuanceOfCommonStock` FY2024 = 0 (so EQ_OFFER resolves to 1). The MVE bar is session **2024-09-27** (`raw_ohlcv` row at `2024-09-27T00:00:00Z`, close 9.00), `bar_known_at` **2024-09-28T04:00:00Z** (G-BAR); `mve_figis = {"CIK:0009999901": {"common": "BBGSYNTH0K89"}}`. A 10-K/A filed 2025-01-15 (`known_at` 2025-01-16T05:00:00Z, EST) holds **only** `Revenues` FY2024 = 968.
`score_vintages(issuer, z1968, fiscal_period_end 2024-09-28, as_of 2025-02-01T00:00:00Z)` → **exactly two rows**: (`known_at` 2024-11-02T04:00:00Z, Z = 2.440519…) and (`known_at` 2025-01-16T05:00:00Z, Z = 2.420519… = previous − 0.02). The earlier breakpoints (FY2023 10-K, the 2024-09-27 bar) emit nothing because FY2024 `total_assets` does not resolve before 2024-11-02T04:00:00Z. `score_at(fiscal_period_end 2024-09-28, as_of 2024-12-31T00:00:00Z)` equals the first row on every column except `evaluated_as_of`; `score_at(fiscal_period_end 2024-09-28, as_of 2024-11-02T03:59:59Z)` has state `not_visible`. The Piotroski F-score stays 9 in both vintages (ΔTURN 0.968 − 0.888… > 0; GM 316.8/968 = 0.327… > 0.30) with different `vintage_id`s. Pairing: FY2023 end 2023-09-30 ∈ [2023-09-16, 2023-10-14].

**G-LIC (licence propagation; mirror parity).** The `licence.py` mirror equals `providers.toml` for `cvm_dados_abertos` (`attribution_required`, `share_alike = true`), `sec_edgar` (`allowed`, `false`), `b3_cotahist`, `brapi`, `eodhd`, `tiingo` (`personal_use`, `false`). Outputs: G-PIO and the Z′/Z″/EMS/Beneish rows of ALFA → `attribution_required`, `share_alike = "true"`; G-ALT `z1968` (uses a price) → `personal_use`, `"true"`; G-SEC Z′ without MVE → `allowed`, `"false"`; G-SEC `z1968` → `personal_use`, `"false"`; every breadth table → `personal_use`. A corporate-action row with `source_provider = 'unknown_x'` raises `UnknownProviderPolicy`.

**G-AD (universe `IDX:IBOV` over the SPEC-0029 E6 store as merged on `main` @ `f407a18`, generation 1; members at these dates = E6 rows 1–4: `B16`, `D30`, `F44`, `G51`, PIT `2025-01-07T03:00:00Z` (S1 effective 2025-01-06, no declared publication, `effective_date_next_day`); governing snapshot S1, `Complete`).** `start 2025-01-07`, `end 2025-01-08`; sessions from members: 2025-01-06 (warmup), 2025-01-07 S1, 2025-01-08 S2. Raw closes 2025-01-06: B16 10, G51 20, D30 30, F44 40. S1: 10.5 / 19 / 31 / 39. S2: B16 10.5, G51 19.5, D30 15.60, F44 no bar. One `split` on `D30`, ratio 2/1, `ex_date 2025-01-08`, `known_at 2025-01-06T22:00:00Z`. Returns: B16 S1 +0.05, S2 0; G51 S1 −0.05, S2 +1/38; D30 S1 +1/30, S2 15.60 × 2 / 31 − 1 = +1/155; F44 S1 −0.025, S2 null. Volumes S1 (B16/G51/D30/F44): 1000/2000/500/1000; S2: 800/1500/1200/—.
S1: A = 2, D = 2, U = 0, net 0, AD line 0, RANA 0, UV 1500, DV 3000, **TRIN = 2.0**; value measure: UV = 26,000, DV = 77,000, **TRIN = 77/26 = 2.961538…**.
S2: A = 2, D = 0, U = 1, eligible 3/4, coverage 0.75 (`low_coverage`), net 2, AD line 2, RANA 1000, **TRIN null (`trin_undefined`)**.
Knowledge: at `as_of 2025-01-09T03:00:00Z` both rows exist, **S1 `known_at 2025-01-08T03:00:00Z`, S2 `known_at 2025-01-09T03:00:00Z`**. At `as_of 2025-01-08T22:00:00Z` (19:00 BRT, after the S2 close at 18:00 BRT in January, before the next São Paulo day) and at `2025-01-09T02:59:59Z`, only the S1 row exists, with the same `known_at` and `vintage_id` as in the later run.
*G-AD-REV (revision of a prior session).* Add a `bonus` on `G51`, ratio 11/10, `ex_date 2025-01-07`, `known_at 2025-01-20T15:00:00Z`. At `as_of 2025-01-19T00:00:00Z` the output equals G-AD. At `as_of 2025-01-21T00:00:00Z`: G51 S1 return = 19 × 1.1 / 20 − 1 = 9/200 ⇒ **S1 A = 3, D = 1, net 2, AD line 2, RANA 500, TRIN = 3/(3500/1000) = 6/7**; S2 counts unchanged but **AD line 4**; **both rows have `known_at 2025-01-20T15:00:00Z`** and both `vintage_id`s differ from the 2025-01-19 run.

**G-MEM (parity with SPEC-0029 §4.11 E6 `members_at` as merged on `main` @ `f407a18`, same store: S1 `known_at 2025-01-07T03:00:00Z`, S2 declared publication 2025-05-02 → `known_at 2025-05-03T03:00:00Z`, S3 `2025-09-02T03:00:00Z`).** `membership.members_at` over the E6 Parquet rows: (2025-03-10, `as_of 2025-03-10T21:00:00Z`) → {B16, D30, F44, G51}, complete; (2025-05-04, `2025-05-04T15:00:00Z`) → governed by S1, complete; (2025-06-10, `2025-06-10T21:00:00Z`) → `BreadthUniverseIncomplete` with `unresolved_members:1:1000` when `allow_incomplete = False`, members {B16, D30, F44} when `True`; (2025-09-02, `2025-08-31T21:00:00Z`, allow) → governed by S2, flags `unresolved_members:1:1000`, `missing_expected_rebalance:2025-09`; generation 2 at `as_of 2025-10-02T21:00:00Z`, date 2025-06-10 → {B16, D30, F44, H68}, complete; with S2 deleted, (2025-06-10, `2025-06-10T21:00:00Z`, allow) → governed by S1, `missing_expected_rebalance:2025-05`. A `Preview` never governs or satisfies a rebalance month. Interval reads match E6 "Reads at three instants" (`G51` still open at `2025-05-02T15:00:00Z`; exactly one `H68` interval `[2025-05-05, open)` at `2025-10-02T21:00:00Z` in generation 2).

*G-MEM-TIE (member reduction, equal PIT).* In a copy of the E6 store, generation 1, the S1 member row of ordinal 4 (`ZZDD3`, 1,000 bp) is replaced by two rows under the same key, both `known_at 2025-01-07T03:00:00Z` (S1's): `verified`, `figi = BBGSYNTH0G51`, `identity_known_at 2025-01-02T12:00:00Z`; and `unresolved` (`ambiguous`), `figi` null, `identity_known_at 2025-01-03T12:00:00Z`. Both have PIT `2025-01-07T03:00:00Z`; the fixture builder asserts that the `verified` row has the smaller `row_sha256` (so a `PIT DESC, ingested_at DESC, row_sha256 ASC` order would pick it). Under the frozen order (`identity_known_at DESC NULLS LAST` second) the unresolved row wins: `members_at(IBOV, 2025-03-10, as_of 2025-03-10T21:00:00Z)` ⇒ `BreadthUniverseIncomplete` with `unresolved_members:1:1000` (`allow_incomplete = False`), members {B16, D30, F44} with `True`; identical on 100 shuffled row and file orders.
*G-MEM-GEN (generation atomicity, mirroring SPEC-0029's generation-atomicity fixture).* Start from the generation-1-only E6 store of G-MEM (merged `main` @ `f407a18`; no value below depends on S1's or S2's `known_at`).
- (i) *Failed attempt.* Write generation 2's member and interval files with `ingested_at 2025-10-01T13:00:00Z`, plus one extra interval row in that attempt, `J73 [2025-03-03, open)`, `known_at 2025-10-01T12:00:00Z`, and leave a staging temp file (name not ending in `.parquet`) in `index_snapshots/year=0/`; no generation-2 snapshot file is published. Every G-MEM `members_at` result and every Q-MEMBERSHIP/Q-SNAPSHOTS row set over the G-MEM `(d, as_of)` grid, plus `as_of 2025-10-02T21:00:00Z`, is byte-identical to the generation-1-only store.
- (ii) *Retry.* Publish generation 2 (the E6 generation-2 rows, without the extra row) with `ingested_at 2025-10-01T14:00:00Z`, including its single snapshot file. At `as_of 2025-10-02T21:00:00Z`: no returned row has `ingested_at 2025-10-01T13:00:00Z`; `breadth("IDX:IBOV", start = end = 2025-03-10, allow_incomplete = True)` has `members = 4` and no panel row with `figi = BBGSYNTH0J73` and `is_member = true` (a `max(ingest_generation)` filter would return the orphan `J73` row and give `members = 5`); the G-MEM generation-2 results hold.
- (iii) *No published snapshot.* With member and interval files but no `*.parquet` under `index_snapshots/` (only the staging file, or no directory), `breadth("IDX:IBOV", …)` raises `DatasetUnavailable("index_snapshots")` and DuckDB is never opened (asserted by a spy on `duckdb.connect`).

*G-MEM-REB (a rebalance snapshot that does not govern still sets `known_at`).* Build the E6 generation-1 store of G-MEM with S2 imported **without** its declared publication, so S2 and its member rows get `known_at 2025-05-06T03:00:00Z` (basis `effective_date_next_day`: the start of 2025-05-06 in São Paulo; SPEC-0029 @ `f407a18` has no effective-date floor), and interval row 5 (`G51` closed at S2) moves to `known_at 2025-05-06T03:00:00Z`. (With E6's declared 2025-05-02, S2 would be known from `2025-05-03T03:00:00Z`, equal to the session's own `bar_known_at`, and the vector would not discriminate.) S1 and its member rows keep `known_at 2025-01-07T03:00:00Z` (member PIT `2025-01-07T03:00:00Z`). Add daily bars for the four S1 members on 2025-04-30 and 2025-05-02 (2025-05-01 is a B3 holiday) and pass `session_reference` = B16. Session `d = 2025-05-02`; S2 (effective 2025-05-05) does not govern it.
- `members_at(IBOV, 2025-05-02, as_of)` for `as_of` = `2025-05-04T15:00:00Z` and `2025-05-05T15:00:00Z` (S2 not yet visible at either) → governed by S1, not complete, flags [`missing_expected_rebalance:2025-05`], **`knowledge 2025-01-07T03:00:00Z`**. `breadth("IDX:IBOV", start = end = 2025-05-02)` raises `BreadthUniverseIncomplete`; with `allow_incomplete = True` the row carries the flag.
- `members_at(IBOV, 2025-05-02, as_of 2025-05-06T15:00:00Z)` → governed by S1, complete, no flag, **`knowledge 2025-05-06T03:00:00Z`** (S2's `known_at`). The `sessions` row for 2025-05-02 has **`session_known_at 2025-05-06T03:00:00Z`** (not `bar_known_at` = `2025-05-03T03:00:00Z`). The breadth row loses `missing_expected_rebalance:2025-05` (it keeps `warmup_short`, since only one session precedes it), has a new `vintage_id` and `known_at 2025-05-06T03:00:00Z`.
- *S3 variant (a later snapshot of a satisfied month; called S2b here because E6 already has an S3).* Add S2b to the same published generation: non-preview, `effective_date 2025-05-19`, declared publication 2025-05-15 → `known_at 2025-05-16T03:00:00Z` (`user_declared_publication`); its members are S2's plus `BBGSYNTH0J73`, whose only interval row is `[2025-05-19, open)` with the same `known_at`. These rows are written directly as Parquet rows by the fixture builder, not produced through the SPEC-0029 writer. No interval with `valid_from <= 2025-05-02` changes. At `as_of 2025-05-17T15:00:00Z`, `members_at(IBOV, 2025-05-02)` is governed by S1, complete, **`knowledge 2025-05-06T03:00:00Z`** (the earliest May snapshot is still S2); the breadth row of 2025-05-02 has the **same `vintage_id` and the same `known_at 2025-05-06T03:00:00Z`** as the `as_of 2025-05-06T15:00:00Z` run.
- *Knowledge-only variant (the payload hashes `session_known_at`).* In a second copy, change only the S2 snapshot row's `known_at` to `2025-05-06T09:00:00Z` (S2's member rows and every interval row unchanged). At `as_of 2025-05-06T15:00:00Z` the row of 2025-05-02 has the same `session_flags` and panel rows as in the base store, `session_known_at` and `known_at 2025-05-06T09:00:00Z`, and a **different `vintage_id`**.

**G-MCC.** (a) Linear ramp RANAᵢ = 10·i, i = 1..41: EMA19 at session 19 = 100, at 20 = 110; EMA39 seed at 39 = 200; EMA19 at 39 = 300; **Osc₃₉ = Osc₄₀ = Osc₄₁ = 100; SI₃₉/₄₀/₄₁ = 100/200/300.** (b) Step: RANA 0 for 39 sessions then 1000, 1000: **(EMA19, EMA39, Osc, SI) = (0, 0, 0, 0) at 39; (100, 50, 50, 50) at 40; (190, 97.5, 92.5, 142.5) at 41.** (c) Constant RANA ⇒ Osc = 0, SI = 0.

**G-ZBT.** Ratio 0.3 for 10 sessions then 1.0: EMA₁₀ = 0.3, EMA₁₁ = 0.427273, EMA₁₂ = 0.531405, **EMA₁₃ = 0.616604 > 0.615 ⇒ `zweig_thrust` at session 13 only** (EMA₁₄ = 0.686312, no second fire).

**G-PCT (static universe X, Y; no events; `pct_above_sma = (3,)`, `new_high_low_sessions = 3`).** Raw closes X: 100, 102, 101, 105, 103; Y: 100, 99, 98, 97, 98 (sessions 1–5); levels are proportional to closes. % above SMA3: **s1 null, s2 null** (flag `pct_above_sma_3_no_qualified`), **s3 0** (X 101 vs SMA 101, not strictly above; Y 98 < 99), **s4 50** (X 105 > 102.67), **s5 50** (Y 98 > 97.67; X 103 = SMA 103, not above). NH/NL: **s1, s2 null** (`nhnl_no_qualified`); s3 NH 0, NL 1 (Y); s4 NH 1 (X), NL 1 (Y); s5 NH 0, NL 0. **net_new_highs s3 = −1, s4 = 0, s5 = 0.**
*Gap variant:* Y has no bar at s4. Y's chain restarts at s5 (level 1, one level), so Y is not qualified at s4 or s5: % above SMA3 **s4 = 100** (X only), **s5 = 0** (X only); NH s4 = 1, NL s4 = 0 ⇒ **net_new_highs s4 = 1**; s5 net 0.

**G-OLMAR (m = 2, w = 3, b = (0.5, 0.5); prices X: 1, 1, 1; Y: 1, 1, 0.7).** x̃ = (1, 9/7), x̄ = 8/7, ‖x̃ − x̄1‖² = 2/49. ε = 10: λ = 217 ⇒ projection **(0, 1)**. ε = 1.2: λ = 1.4 ⇒ **(0.3, 0.7)**. ε = 1.1: λ = 0 ⇒ **(0.5, 0.5)**.

**G-SIG.** IBS(C 10.5, H 11, L 10) = 0.5; H = L ⇒ null. Dual thrust (H 11, 12, 11.5, 12.5; L 10, 10.5, 10.6, 11.2; C 10.8, 11.6, 11.0, 12.0; open 12.1; N 4, K 0.5): Range = max(1.7, 2.0) = 2.0, **upper 13.1, lower 11.1**. Greenblatt: EY (A .10, B .08, C .12, D .05), ROC (A .30, B .50, C .20, D .40) ⇒ rank sums A 5, B 4, C 5, D 6 ⇒ **order B, C, A, D**.

**G-FILL (decision instant and fill session, §4.5.1; synthetic calendars, bars at `00:00Z`).** B3 calendar: sessions 2025-01-06 (Mon) to 2025-01-10 (Fri), 2025-01-13, 2025-01-14, 2025-01-15. NY calendar: 2024-09-26 (Thu), 2024-09-27, 2024-09-30.

| Zone | `d` | `decision_ts(d)` | First bar with `timestamp > decision_ts` ⇒ `F(d)` (binding now) | After CS-35-11 (not binding) |
|---|---|---|---|---|
| São Paulo | 2025-01-07 (Tue) | `2025-01-08T03:00:00Z` | 2025-01-08 bar `00:00Z` is earlier ⇒ **2025-01-09** | 2025-01-08 |
| São Paulo | 2025-01-09 (Thu) | `2025-01-10T03:00:00Z` | **2025-01-13**; superseded by the 2025-01-10 decision (`decisions_superseded = 1`) | 2025-01-10 |
| São Paulo | 2025-01-10 (Fri) | `2025-01-11T03:00:00Z` | **2025-01-13** | 2025-01-13 |
| São Paulo | 2025-01-31 (month end of January; this row's calendar adds 2025-01-31 and 2025-02-03) | `2025-02-01T03:00:00Z` | first session dated on or after 2025-02-02 ⇒ **2025-02-03** | 2025-02-03 |
| New York | 2024-09-26 (Thu) | `2024-09-27T04:00:00Z` | **2024-09-30** | 2024-09-27 |

IBS over the B3 calendar with one decision per session 2025-01-06…2025-01-13 (`next_close`): kept decisions 01-06, 01-07, 01-08, 01-10, 01-13 fill at the closes of 01-08, 01-09, 01-10, 01-13, 01-15; the 01-09 decision is dropped; holds are 1, 1, 1 (01-10 → 01-13) and 2 (01-13 → 01-15) sessions.

**G-PIOV (`piotroski_value` data calls, §4.5.2 item 4; stubbed `sq.query`, `issuers_of` and `score_at` that record every call in order).** Decision `d = 2025-01-31`, zone `America/Sao_Paulo`, `X = decision_ts(d) = 2025-02-01T03:00:00Z`. The universe stub returns the member FIGIs `BBGSYNTH0B16` and `BBGSYNTH0D30`; the `issuers_of` stub resolves `B16` to ALFA (`CNPJ:90000000000184`) and `D30` to a synthetic issuer `S` (a `CNPJ:` literal of the SPEC-0029 synthetic range) with **52/53-week years** as in G-SEC: FY2024 = 2023-10-01..2024-09-28, FY2023 ends 2023-09-30. The `score_at` stub returns: for (4a), ALFA `complete`, `bm` 0.5, `observation_date 2023-12-31`, `period_start 2023-01-01` (its FY2024 DFP, `known_at 2025-03-28T03:00:00Z`, is not visible at `X`), and `S` `complete`, `bm` 0.6, `observation_date 2024-09-28`, `period_start 2023-10-01`; for any other call, a `complete` row (F = 9 for Piotroski, `bm` 0.4 for BM).
- `S` is kept (September 2024 + 4 months ⇒ formation date 2025-01-31 = `d`); ALFA is not (formation date 2024-04-30). `R` = 2023.
- The `score_at` spy receives **exactly three calls, in this order**: (1) `score_at(I, model = BOOK_TO_MARKET, as_of = X)` with `I` = [ALFA, `S`] in ascending literal order and no `fiscal_period_end`; (2) `score_at([S], model = PIOTROSKI, fiscal_period_end = 2024-09-28, as_of = X)`; (3) `score_at([S], model = BOOK_TO_MARKET, fiscal_period_end = 2023-09-30, as_of = X)`. ALFA's reference is its (4a) row (`year(2023-12-31) = R`), so no call is made for it. No call carries `fiscal_period_end` 2024-09-30, 2024-12-31 or 2023-12-31 for `S`, or any date derived from `d`.
- Outcome: 2 complete reference scores (< 5) ⇒ no position at `d`, flag `bm_reference_too_small`, `bm_reference_unmatched = 0`.

---

## 5. Performance & RAM Budget

Fixture: deterministic synthetic store (seed `20261207`) generated in the test session: 500 CVM issuers × 15 DFP years × ~60 account rows × up to 3 versions (≈ 1.35 M rows); 300 SEC issuers × 15 years × 25 tags (≈ 110 k facts); 400 index members × 5,000 sessions (2 M panel rows). Warm worker, `numpy`/`pyarrow` only; medians of 5 runs; `pytest -m perf`.

**Peak RSS method (absolute, not a delta).** The fixture is first written to a temporary Parquet root. Each RSS measurement then runs in a fresh child Python process started by the test (`subprocess` is allowed in tests only; the §6 hygiene check covers `src/` only). The child imports the package, runs the measured call once and reports its own peak resident set: `resource.getrusage(resource.RUSAGE_SELF).ru_maxrss` on Linux and macOS (KiB on Linux, bytes on macOS, normalized to MB), and `PeakWorkingSetSize` from `GetProcessMemoryInfo` via `ctypes` on Windows (tests only). The budget is the child's absolute peak, interpreter and imports included. No new dependency is used (`psutil` is not allowed).

| Measure | Budget |
|---|---|
| M1: `score_at` 500 CVM issuers × 3 models (load + PIT + identity + events + bars + kernels + vintage hashing) | median **< 3.0 s**; peak RSS **< 350 MB** |
| M1: `score_vintages` one issuer, 15 years of versions (one evaluation per breakpoint) | median **< 250 ms** |
| M1: kernel only (`compute`), 10,000 `ScoreInputs` | **< 400 ms** |
| M2: `breadth.compute` 2 M panel rows, all indicators, chained `vintage_id` | median **< 2.0 s**; peak RSS **< 400 MB** (inside SPEC-0009's 512 MB worker default) |
| M2: `breadth(...)` end to end (four queries + membership + completeness + compute), 400 members × 5,000 sessions | median **< 5.0 s**; peak RSS **< 480 MB** |
| M2: `breadth.compute` 100 members × 5,000 sessions | **< 300 ms** |
| M3: each template smoke run on synthetic fixtures (backtest stubbed, §6) | **< 20 s** |
| M1/M2: import time of `squant.scores` / `squant.breadth` | **< 150 ms** each |

Anti-regression gate: no metric may regress by more than **+10%** against the recorded baseline in the handoff.

---

## 6. Deterministic Verification Commands

All commands run offline from the worktree root. `conftest.py` of each test package installs an autouse fixture that makes `socket.socket.connect`, `socket.create_connection` and `socket.getaddrinfo` raise, so any network attempt fails the suite. Template smoke tests monkeypatch `squant.backtest.run` with a validating stub and feed synthetic Arrow tables and a synthetic session calendar to the data cells. The stub checks the `(decision_ts, figi, weight)` schema; that every `decision_ts` equals `bar_known_at(d, zone)` of a date `d` (§4.5.1); that the `execution` argument is one of SPEC-0017's `next_*` values; it computes each decision's fill session with SPEC-0017's rule (first bar with `timestamp > decision_ts`, bars at `00:00Z`) and asserts it equals `_timing.fill_session` and, for the G-FILL decisions, the G-FILL session exactly; and it asserts that no two distinct `decision_ts` values share a fill session.

Each milestone PR runs **only its own block** plus the shared block. No command of one milestone references a path that another milestone creates, so every command exits `0` on its own branch. `SPEC0035_M` is the milestone being merged (`M1`, `M2` or `M3`).

**M1 — scores**
```bash
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/scores -q
uv run --project python/squant --frozen python -m pytest python/squant/tests/scores -q -m perf
```

**M2 — breadth**
```bash
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/breadth -q
uv run --project python/squant --frozen python -m pytest python/squant/tests/breadth -q -m perf
```

**M3 — templates**
```bash
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests/strategies -q
uv run --project python/squant --frozen python -m pytest python/squant/tests/strategies -q -m perf
uv run --project python/squant --frozen python -m squant.strategies.lint python/squant/src/squant/strategies/notebooks
```

**Shared (every milestone; set `SPEC0035_M` first, e.g. `export SPEC0035_M=M1`)**
```bash
uv run --project python/squant --frozen python -c "import zoneinfo; [zoneinfo.ZoneInfo(z) for z in ('America/Sao_Paulo','America/New_York')]; print('SPEC0035_TZDATA_OK')"
uv run --project python/squant --frozen python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml
python3 -c "import os,pathlib,re; m=os.environ['SPEC0035_M']; d={'M1':'scores','M2':'breadth','M3':'strategies'}[m]; root=pathlib.Path('python/squant/src/squant/'+d); assert root.is_dir(), 'SPEC0035_HYGIENE:missing '+d; pat=re.compile(r'\bprint\(|^\s*(import|from)\s+(socket|subprocess|ctypes|multiprocessing|requests|urllib|http\.client|pandas)\b|duckdb\.connect\((?!\s*\":memory:\")', re.M); env=re.compile(r'os\.environ(?!\.get\(\s*\"SENTINEL_PARQUET_ROOT\"\s*\))|os\.getenv'); sq=re.compile(r'squant\.(query|universe|backtest|portfolio)\b|\bsq\.query\('); bad=[str(p) for p in root.rglob('*.py') if pat.search(t:=p.read_text(encoding='utf-8')) or env.search(t) or ('os.environ' in t and p.name!='loaders.py') or (m!='M3' and sq.search(t))]; assert not bad, f'SPEC0035_HYGIENE:{bad}'; print('SPEC0035_HYGIENE_OK', m)"
python3 -c "import os,subprocess; m=os.environ['SPEC0035_M']; d={'M1':'scores','M2':'breadth','M3':'strategies'}[m]; ok=('python/squant/src/squant/'+d+'/','python/squant/tests/'+d+'/'); out=subprocess.run(['git','diff','--name-only','origin/main...HEAD'],capture_output=True,text=True,check=True).stdout.split(); bad=[p for p in out if not p.startswith(ok)]; assert not bad, f'SPEC0035_BOUNDARY:{bad}'; print('SPEC0035_BOUNDARY_OK', m, len(out))"
git diff --exit-code origin/main...HEAD -- python/squant/pyproject.toml python/squant/uv.lock Cargo.toml Cargo.lock apps/desktop/package.json && echo SPEC0035_NO_DEPS_OK
cargo check --workspace --all-targets
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock python/squant/uv.lock 2>/dev/null || true
```

The `pandas` ban covers everything under `src/`, M3 notebooks included: templates use Arrow tables and `numpy` only. `cargo check` and `check_deps.py` are regression guards only: this Spec changes no Rust file.

---

## 7. Binary Acceptance Criteria

**M1 — scores**
- [ ] G-PIO, G-PIO-PARTIAL, G-PIO-SPLIT (a, b, c), G-ALT (incl. `mve_unavailable`), G-BEN (incl. the undefined variant), G-SEC, G-VAL (incl. the no-price and financial-plan cases), G-ISS and G-PROFILE reproduce every value of §4.8 within `1e-12` absolute, every state, zone, `rating_equivalent`, `missing` list, flag, `known_at` and row count (G-PIO-SPLIT (b) and G-SEC: exactly two `score_vintages` rows). A GAMA variant with no PN `share_counts_pit` row at all gives `f_eq_offer` undefined (`not_visible`), never 1.
- [ ] G-PIT: every reader outcome of SPEC-0029 E2 stores A–H as merged on `main` @ `f407a18`, copied in §4.8, is reproduced through the M1 loader and `select_cvm` in both modes, mapped to `not_visible_captured`/`not_visible_pre_capture`; store B returns `not_visible_pre_capture` (never 950) at `2024-06-28T21:00:00Z` and at `2024-09-02T21:00:00Z`, and 950 from `2024-10-07T12:00:00Z`; store C at `2024-09-02T21:00:00Z` returns 1,000 with an empty `flags` set; store H returns 950 at `2024-10-10T21:00:00Z` and 955 from `2024-10-14T12:00:00Z` (later capture), 955 from `2024-10-07T12:00:00Z` (retry), never a row with `ingested_at I1`, and its failed-first-capture variant (no DFP 2024 archive in that store, so the FY2024 filing and its FY2023 comparative 940 are not visible) returns `not_visible_pre_capture`, never `not_visible_captured`; the no-`COMMIT` counter-example differs; pruning invariance holds; the comparative-only fallback, the tie order and `FutureRowInInput` additions hold. On the SQL text: every `fundamentals_accounts_pit`, `share_counts_pit` and `br_listing_pit` statement (in `score_at`/`score_vintages` and in `issuers_of`) contains `COMMIT(t)` with `c.known_at <= ?`, `c.outcome = 'committed'` and the four key matches `c.source = t.capture_source`, `c.year IS NOT DISTINCT FROM t.capture_year`, `c.captured_at = t.captured_at`, `c.ingested_at = t.ingested_at`, and no `c.source = 'dfp'`; the `cvm_capture_log` coverage statement contains `outcome = 'committed'`; with `cvm_capture_log/` holding no `*.parquet` file, `score_at` raises `DatasetUnavailable("cvm_capture_log")` without opening DuckDB. No output column, flag or reason named `version_gap`, `not_yet_filed` or `gap_prior_version` exists (grep of `src/squant/scores` returns nothing).
- [ ] G-TIME and G-BAR (a), (b) and (c) hold exactly; `bar_known_at` is never `00:00Z` of the session date; Q-MVE-BAR SQL text contains the bar bound `timestamp_ns <= ?` and the daily filter `timestamp_ns % 86400000000000 = 0`; no output metadata key contains `non_daily` (grep of `src/squant/scores` and `src/squant/breadth` returns nothing).
- [ ] Look-ahead and bitemporal consistency: with `random.Random(20261207)`, draw 200 instants `x` uniformly (ns resolution) in `[first row known_at, X]` for each of G-PIO-SPLIT (b), G-SEC, G-FIGI (a), G-FIGI (b) and G-FIGI (e), and add every breakpoint `b` and `b − 1 ns`. For each `x`: no row of `scores` or `provenance` has a knowledge time later than `x`; every score row's `known_at` ≥ every `known_at` in its provenance rows; and `score_at(issuer, fiscal_period_end = F, as_of = x)` equals the last `score_vintages(issuer, fiscal_period_end = F, as_of = X)` row with `known_at <= x` on every column of `scores`, `components` and `provenance` except `evaluated_as_of` (§4.4.4). For `x` before the first row, `score_at` returns state `not_visible` and no vintage row has `known_at <= x`.
- [ ] Pruning invariance: for every G-* fixture and every `x` above, deleting from the store every row with knowledge time `> x` (facts and share counts by stored `known_at`, capture rows, `br_listing_pit` rows by PIT, events, and bars with `bar_known_at > x`) leaves `score_at(..., as_of = x)` byte-identical.
- [ ] `vintage_id` is identical across two runs and changes when any determining row (§4.2: input row, capture row behind a reason, share count, identity row, corporate-action event, MVE bar or close), mode, variant, `turnover_base`, `eq_offer_min_increase`, `eq_offer_min_proceeds_usd` or the caller-supplied profile (`sic` or `source_plan`, including profile vs. no profile) changes; a CVM silent revision (same version, new `row_sha256`) changes it. G-PROFILE: the same rows with SIC 3571, SIC 6020, SIC 5411 and no profile give four different `vintage_id`s.
- [ ] `score_vintages` asserts `known_at == b` for every emitted row (§4.4.4), and the assertion never fires on any G-* fixture.
- [ ] A call without `as_of` raises `TypeError` (Python's missing keyword-only argument; no sentinel default exists); a naive `as_of` raises `ValueError("as_of must be timezone-aware")`; with `squant._runtime.job.context` monkeypatched to a context whose ceiling is earlier than `as_of`, `ValueError("as_of beyond job ceiling")` is raised; with it returning `None` there is no ceiling and metadata `squant.job_ceiling = "none"`. Bare tickers and unpadded CIKs raise `NonCanonicalIdentifier`; a missing dataset directory **and** a directory holding only a staging temp file (no `*.parquet`) each raise `DatasetUnavailable` without opening DuckDB (spy on `duckdb.connect`; no empty result).
- [ ] Class → FIGI: G-FIGI (a)–(e) hold exactly, including both `score_vintages` rows of (a) and (b) with `known_at` `2025-05-10T12:00:00Z` and `2025-05-12T03:00:00Z`, their `determined_by_known_at`, `identities` and `class_figi_unavailable` details, and (c) on 100 shuffled orders; in (e) (share-count re-inference), `score_at(as_of 2025-04-01T21:00:00Z)` is byte-identical with and without the re-inference rows (Z = 2.440519…), `score_vintages(…, as_of 2025-10-01T00:00:00Z)` has exactly two rows, the second with `known_at 2025-09-01T12:00:00Z` (the re-inference capture's commit, not the stored `known_at 2025-03-28T03:00:00Z`) and Z = 1488213/1925, the uncommitted variant equals the base fixture at every `as_of`, and no `vintage_id` has two `known_at` values; a `br_listing_pit` row whose `identity_known_at` is after `as_of` is not used; two verified FIGIs for one class yield `class_figi_ambiguous`; the `br_listing_pit` SQL text has no `resolution_state`, `figi`, `valid_from` or `valid_to` predicate; `entity_map` is never opened by M1 (asserted on the list of scanned paths).
- [ ] No kernel substitutes 0 or 1 for an unresolved input: a property test over 5,000 random `ScoreInputs` with random unresolved inputs shows every dependent component `defined = false` and every composite null unless all its terms are defined.
- [ ] CVM plan rule (§4.3.6): a fixture whose only mismatched code is the plan-sentinel code `1.01`, described `caixa e equivalentes de caixa` (financial plan), with every other code of §4.3.2 matching, yields Altman, Beneish, Greenblatt EY and Greenblatt ROC `not_applicable` (`plan_mismatch`; for Greenblatt EY through the sentinel code alone, since `1.01` is not one of its required codes), and Piotroski and book-to-market computed on the inputs that match. A second fixture whose only mismatched code is the plan-sentinel code `3.05` gives the same four `not_applicable` states. The mismatching row appears in `provenance` with `unresolved_reason = plan_mismatch` and its `known_at` is ≤ the row's `known_at`. SEC SIC 6020 yields Altman, Beneish and both Greenblatt models `not_applicable`; a SEC issuer with no profile computes them with flag `sic_unknown`.
- [ ] Sign rule: a CVM `3.04.01` value > 0 yields `sign_anomaly` and SGAI undefined, and so does a `3.04.02` value > 0; the CVM `depreciation` input always carries `dep_includes_amortization`.
- [ ] `issuers_of`: G-ISS holds; its `br_listing_pit` SQL text has no `issuer_id`, `figi`, `resolution_state`, `valid_from` or `valid_to` predicate.
- [ ] Tag consistency: when FY2023 has only `SalesRevenueNet` and FY2024 only `Revenues`, no ratio mixes them: the first tag present in both years is used, or the ratio is undefined.
- [ ] G-LIC holds for M1: the `scores/licence.py` mirror equals `providers.toml` field by field; outputs carry `sentinel.export_class`/`sentinel.share_alike` exactly as listed; no metadata key `sentinel.licence_class` exists.
- [ ] Output tables match the §4.4.5 schemas exactly (names, types, nullability).

**M2 — breadth**
- [ ] G-AD (both `as_of` runs), G-AD-REV, G-MCC (a, b, c), G-ZBT, G-PCT (incl. the gap variant), G-MEM, G-MEM-TIE (100 shuffled orders), G-MEM-GEN (i)–(iii), G-MEM-REB and the M2 part of G-BAR (c) reproduce every value of §4.8 within `1e-12` absolute, including nulls and the flags `warmup_short`, `low_coverage`, `trin_undefined`, `all_unchanged`, `no_data`, `pct_above_sma_3_no_qualified`, `nhnl_no_qualified`, `unresolved_members:1:1000`, `missing_expected_rebalance:<YYYY-MM>`.
- [ ] A session's row does not exist at any `as_of` before `bar_known_at` of that session (G-AD at `2025-01-08T22:00:00Z` and `2025-01-09T02:59:59Z`); G-TIME holds for `breadth/_time.py`.
- [ ] Revision: in G-AD-REV every row at or after the revised session has a new `vintage_id` and `known_at >= 2025-01-20T15:00:00Z`; rows before it (none in this fixture; a 3-session variant with the bonus on S2 checks S1) keep their `vintage_id` and `known_at`.
- [ ] Every row's `known_at` ≥ its own `input_known_at` values and ≥ the previous row's `known_at`; no row has `known_at > as_of`; two runs give identical `vintage_id`s; pruning invariance (delete every row with knowledge time `> as_of`, bars by `bar_known_at`, membership by PIT) leaves the output byte-identical.
- [ ] Classic and ratio-adjusted oscillators differ only in their input; `seed_session` is recorded in metadata; the summation index's first value equals the first oscillator value.
- [ ] Corporate actions: a split on session *d* with `known_at` before `as_of` produces no spurious decline (G-AD `D30`); the same split with `known_at` after `as_of` is not applied and `D30` counts as a decline.
- [ ] Membership: an interval row whose `identity_known_at` is after `as_of` is not used; a member added with PIT after `as_of` is not counted; a member removed later is counted before its removal (E6 `G51` at `2025-05-02T15:00:00Z`); a rows-of-an-older-generation fixture is ignored; a `FIGI:` list universe sets `static_universe` on every row. On the SQL text of all three `index_*` statements (Q-MEMBERSHIP, both Q-SNAPSHOTS statements): each contains the `GEN` CTE with its own `s.known_at <= ?` and `ORDER BY s.ingest_generation DESC, s.ingested_at DESC` `LIMIT 1`, the join `t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at`, and `t.known_at <= ?`; the member and interval statements also contain `t.identity_known_at IS NULL OR t.identity_known_at <= ?`; no statement contains `max(` applied to `ingest_generation`.
- [ ] `allow_incomplete = False` raises `BreadthUniverseIncomplete` on the first incomplete output session; `True` computes it with the flags.
- [ ] Rebalance knowledge (G-MEM-REB): at `as_of 2025-05-04T15:00:00Z` and `2025-05-05T15:00:00Z` S2 is not visible, the verdict for 2025-05-02 is not complete with `missing_expected_rebalance:2025-05` and `MembersAt.knowledge 2025-01-07T03:00:00Z` (S1's `known_at`); at `as_of 2025-05-06T15:00:00Z`, `MembersAt.knowledge` and `session_known_at` of 2025-05-02 equal `2025-05-06T03:00:00Z`, the `known_at` of S2 imported without a declared publication (`effective_date_next_day`), although S2 does not govern 2025-05-02; a grep of `src/squant/breadth` and `tests/breadth` for `effective_date_floor` returns nothing; for every `as_of` in the G-MEM-REB grid, `session_known_at` ≥ the earliest `known_at` among the satisfying non-preview snapshot rows of each satisfied checked month; in the S3 variant (snapshot S2b) at `as_of 2025-05-17T15:00:00Z`, `knowledge`, `session_known_at`, `known_at` and `vintage_id` of 2025-05-02 equal those of the `2025-05-06T15:00:00Z` run; in the knowledge-only variant the `vintage_id` differs while `session_flags` and panel rows are equal; `payload_d` contains the key `session_known_at_ns`. Over every M2 fixture and `as_of` of §4.8, no two output rows share a `vintage_id` with different `known_at` values.
- [ ] G-LIC holds for M2: the `breadth/licence.py` mirror equals `providers.toml`; every breadth table carries `sentinel.export_class = "personal_use"`.

**M3 — templates**
- [ ] `manifest.toml` lists exactly the nine ids of §4.5.2; each has a notebook file, at least one reference, the datasets and `LA-*` ids; `squant.strategies.lint` prints `STRATEGY_LINT_OK 9`.
- [ ] G-OLMAR, G-SIG and per-template kernel tests pass within `1e-12`; the OLMAR projection returns non-negative weights summing to 1 within `1e-12` on 1,000 random inputs (seed `20261207`).
- [ ] G-FILL holds exactly in `_timing` unit tests (every row's `decision_ts` and binding `F(d)`, `decisions_superseded = 1`, and the IBS fill and hold sequence). Each notebook runs end-to-end under the stubbed backtest on synthetic data and a synthetic calendar; the stub (§6) asserts, for every decision, `decision_ts = bar_known_at(d, zone)` and the exact fill session `F(d)` (for the G-FILL decisions, the G-FILL value), no shared fill session, no same-session fill, and that every data call received `as_of = decision_ts`. Cell (7) of `ibs_reversal` and `dual_thrust` renders the lag text of §4.5.2 and the badge `paper_lag_cs_35_11`.
- [ ] `piotroski_value` decides at the start of day 1 of the 5th month after each firm's fiscal year end (`decision_ts`, as in §4.5.1) and fills at the first session dated on or after day 2 of that month, and only from complete F-scores; `piotroski_value` and `greenblatt_ey_roc` make exactly the data calls of §4.5.2 "Data calls", including the `piotroski_value` discovery call (4a) without `fiscal_period_end` and the (4b)/(4c) calls whose `fiscal_period_end` comes only from the (4a) `observation_date` and `period_start` (asserted by spies on `score_at`, `issuers_of` and `sq.query`, each receiving `as_of = decision_ts`); G-PIOV holds exactly (the three `score_at` calls, their arguments and their order, for the 52/53-week issuer `S`); both templates read no raw fundamental input and report their §4.5.2 counts (`excluded_identity`; for `greenblatt_ey_roc` also `excluded_not_applicable` and `excluded_incomplete`; for `piotroski_value` also `bm_reference_unmatched` and the flag `bm_reference_too_small`) in cell (7); `allocation_erc_minvar` estimates covariance on returns strictly before the decision date (assertion on the window's last date).

**All milestones (for the milestone being merged)**
- [ ] Every command of §6 for that milestone (its own block and the shared block, with `SPEC0035_M` set to it) exits with code `0`, and the literal outputs, including `SPEC0035_TZDATA_OK`, `SPEC0035_HYGIENE_OK <M>`, `SPEC0035_BOUNDARY_OK <M> <n>` and `SPEC0035_NO_DEPS_OK`, are recorded in `.sentinel/handoff.json`.
- [ ] PF-35-6 is recorded as "meets" for every `raw_ohlcv` writer in the milestone PR description.
- [ ] The network-denial fixture is active in the milestone's test package and no test was skipped for network reasons; G-LIC does not skip when `providers.toml` is absent (it fails).
- [ ] Fixtures are synthetic only (issuer names contain `SINTETICA` or `SYNTHETIC`; FIGIs `BBGSYNTH…` with valid check digits; CNPJs in the SPEC-0029 synthetic range; CIK `0009999901`). A test walks `python/squant/tests/<package>/**` and fails on any `FIGI:`/`BBG…` literal not starting with `BBGSYNTH`, any `CNPJ:` outside the SPEC-0029 synthetic range and any `CIK:` other than `0009999901`. "No real vendor payload, real filing figure or paper text" is a reviewer checklist item, not a binary criterion.
- [ ] §5 budgets of the milestone met; benchmark output recorded in the handoff.
- [ ] `git diff --name-only` contains zero files outside the milestone's path set of §2.1.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Cross-Spec Needs

| ID | Owner | Need | Until it lands |
|---|---|---|---|
| **CS-35-1** | Future SEC EDGAR fundamentals Spec (SPEC-0029 FP-4; SPEC-0029 §3 keeps SEC fundamentals out of its scope) | An XBRL facts dataset with the §4.3.3 columns, `issuer_scheme = 'sec_cik'`, and `known_at` per SPEC-0010 A1: the acceptance instant when the accession appears in Submissions, otherwise the start of `filed + 1 day` in `America/New_York`; confirm the dataset name (`sec_xbrl_facts_pit` placeholder). | US scores run on fixtures; live calls → `DatasetUnavailable`. |
| **CS-35-2** | SPEC-0025 / future SEC Spec | A Strict (identity-knowledge-stamped) CIK/class → FIGI source for US issuers; `entity_map.sector` for sector exclusions. | `mve_figis` must be passed for US MVE; Greenblatt template shows `sector_exclusion_unavailable`. |
| **CS-35-3** | SPEC-0015 amendment (optional) | Per-value `_known_at` columns (bars by the D3 date rule, events, membership PIT), `is_member`, and multi-adjustment queries, so `squant.scores`/`squant.breadth` loaders could move onto `sq.query`. SPEC-0029 CS-4 (issuer literals, `UniverseIncomplete`) is **not** required by this Spec. | Direct bound-parameter reads (§4.4.4, §4.7.1), which are the design of this Spec, not a fallback. |
| **CS-35-4** | SPEC-0016 amendment | `studio.notebook.create_from_template` also lists `squant/strategies/manifest.toml` templates. | `template_source(id)`. |
| **CS-35-5** | SPEC-0028 M2 / SPEC-0015 | Expose `sentinel_core::calendar::B3Sessions` to SQuant (a `calendar` host service or a dataset). | Session reference instrument or member union (`sessions_from_members`). |
| **CS-35-6** | SPEC-0021 / future UI Spec | `mkt.breadth` can be served from `squant.breadth` output; a scores panel can read `ScoreResult`. | No UI. |
| **CS-35-7** | future storage Spec | Persist `scores`/breadth as bitemporal datasets using this Spec's `known_at`/`vintage_id`. | On-demand only. |
| **CS-35-8** | Human owner | ODbL share-alike (`cvm_dados_abertos`) and `personal_use` posture for any future public release (Q6). | Private, non-commercial use only. |
| **CS-35-9** | SPEC-0009 amendment | Document `squant._runtime.job.context()` outside a job: return `None` (preferred) or raise `LookupError`. | `_guard.job_ceiling` accepts both signals; any other exception propagates. |
| **CS-35-10** | SPEC-0015 amendment | Align the `raw_ohlcv` PIT column of §4.3 ("bar close (market event)") with D3: a daily bar stored at `00:00Z` of its trade date is knowable from the start of the next day in the exchange zone, so `pit rolling` never reads a bar inside its own session. | M1/M2 apply the rule themselves (§4.2). M3 sets `decision_ts = bar_known_at(d)` and fills at `F(d)` under SPEC-0017's current rule (§4.5.1), which never uses a bar in its own session but lags by one or two sessions (CS-35-11). |
| **CS-35-11** | SPEC-0017 amendment | Fill date-only daily bars by session date: a decision with `decision_ts = t` is eligible on the daily bar of session `s` iff the start of civil day `s` in the instrument's exchange zone is `>= t` (so a decision at `bar_known_at(d)` fills on the next session after `d`), instead of comparing `t` with the `00:00Z` storage timestamp. Also define the result when two decisions would fill on the same bar. | Templates fill at `F(d)` = the first session dated at least two calendar days after `d`, drop superseded decisions, state the lag and show badge `paper_lag_cs_35_11` (§4.5.1, §4.5.2, G-FILL). |
| **CS-35-12** | SPEC-0015 amendment | Own the issuer literal `CIK:<10 digits>` (scheme `sec_cik`, zero-padded) in §4.4 next to `FIGI:`, `LEI:`, `ODI:`, `IDX:` and SPEC-0029 CS-4's `CNPJ:`, so a single Spec defines every SQuant entity literal. | `squant.scores` parses `CIK:` locally with the same zero-padding rule and raises `NonCanonicalIdentifier` otherwise. |
| **CS-35-13** | Owner of `crates/sentinel-providers/src/brapi/**` (the SPEC-0004 line: the P-01 fix branch, PR #8, and its follow-ups, per SPEC-0028 §2), every other `raw_ohlcv` writer that fails PF-35-6, and a SPEC-0015 amendment of the §4.3 `raw_ohlcv` row (with CS-35-10) | **Hard.** Store every daily bar in `raw_ohlcv` with `timestamp_ns` = `00:00:00Z` of its exchange trade date (for brapi: `00:00:00Z` of the `America/Sao_Paulo` civil date of the vendor epoch), and never store a non-daily bar in `raw_ohlcv` at a whole-UTC-day instant (or keep intraday bars out of `raw_ohlcv`). SPEC-0015 states this convention in its `raw_ohlcv` contract. An added interval column is welcome but does not replace the `00:00:00Z` rule. | Every milestone stops at PF-35-6 with `BLOCKED: pre-flight`. |

---

## 9. Owner Questions (with recommendations)

1. **Q1 — TRIN volume measure.** Arms (1967) uses share volume; on B3, share counts are not comparable across issuers. *Recommendation:* keep `shares` as the default (a Sentinel default: ChartSchool does not state the volume unit) and offer `value` (close × quantity, flagged `approx`). `trin_sma = 10` is likewise a Sentinel default (ChartSchool shows it only as an example).
2. **Q2 — Earnings perimeter for Piotroski/Beneish.** Consolidated continuing-operations income including NCI (consistent with consolidated assets and CFO) vs. income attributable to the parent. *Recommendation:* consolidated incl. NCI, as specified.
3. **Q3 — EQ_OFFER materiality.** The paper says "did not issue common equity" and fixes no tolerance. *Recommendation:* strict defaults `0.0` for both parameters (`eq_offer_min_increase`, a relative share-count fraction for BR; `eq_offer_min_proceeds_usd`, an absolute USD amount for SEC); users may set a tolerance, which enters the `vintage_id`.
4. **Q4 — Altman variant choice.** *Recommendation:* always explicit; `recommend_altman_variant` only suggests (EMS for CVM issuers, Z for US manufacturers with MVE, Z″ otherwise).
5. **Q5 — Third-party names.** "Magic Formula", "McClellan Oscillator", "Arms Index". *Recommendation:* neutral titles in UI and manifest, originators credited in citations; confirm whether the owner wants a trademark check before any public release.
6. **Q6 — Licence posture for outputs.** Under the SPEC-0028 registry, every price provider (COTAHIST included) is `personal_use`, CVM is `attribution_required` with `share_alike = true` (ODbL), SEC is `allowed`. *Recommendation:* keep every output private now; before the nonprofit open-source release, publish code only; never publish score or breadth tables that touch prices or B3 membership (`personal_use`); CVM-only tables, if ever published, go out under ODbL with the CVM attribution.
7. **Q7 — Breadth price adjustment.** *Recommendation:* `split_adjusted` (cash dividends count as price changes, as in exchange net-change statistics); `total_return` as an option later.
8. **Q8 — Default vintage mode.** *Recommendation:* `LATEST_KNOWN`; `FIRST_REPORTED` for original-report research.
9. **Q9 — Beneish DEPI on CVM data.** CVM only offers depreciation with amortization (DVA 7.04.01). *Recommendation:* compute with flag `dep_includes_amortization`; alternatively omit Beneish for CVM issuers if the owner prefers strict fidelity.
10. **Q10 — Faber defaults.** *Recommendation:* L = 12 months, N = 3 labelled "Sentinel default" until PF-35-3 records the tested grid; switch defaults if the paper names a preferred setting.
11. **Q11 — Knowledge instant of a daily bar.** Under the §4.2 storage convention (PF-35-6, CS-35-13), `raw_ohlcv` stores a daily bar at `00:00Z` of its trade date with no close instant. *Recommendation:* treat it as a date-only field (start of the next day in the exchange zone, §4.2). It is 6–7 hours more conservative than the B3 close (17:00 or 18:00 BRT) and 8 hours more conservative than the NYSE close (16:00 ET), so a score or breadth row appears the next morning rather than the same evening; adopting an official close instant would need a source that publishes one and an amendment (CS-35-10).
12. **Q12 — Ceiling outside a job.** *Recommendation:* no ceiling outside a SPEC-0009 job (tests, standalone notebooks), recorded as `squant.job_ceiling = "none"`; `as_of` stays mandatory. Alternative: refuse to run outside a job, which would block unit tests and offline notebooks.
13. **Q13 — Template execution lag until CS-35-11.** Under SPEC-0017's current fill rule, a daily decision at `bar_known_at(d)` fills two sessions after `d` on most days (§4.5.1), so `ibs_reversal` and `dual_thrust` are not replications of their sources. *Recommendation:* ship M3 with the lag stated and badged, raise CS-35-11 with SPEC-0017, and switch `_timing.fill_session` by amendment when it lands. Alternative: hold back the two daily-reversal templates until CS-35-11 lands (M3 would ship seven).
14. **Q14 — Daily-bar storage convention (PF-35-6, CS-35-13).** brapi, the automatic B3 price source, stores daily bars at the vendor epoch (`13:00Z`/`03:00Z`), so on a default install every brapi daily bar would be dropped (MVE `mve_unavailable`, breadth empty) and the §4.5.1 fill derivation would not hold. *Recommendation (chosen):* make the `00:00Z` convention a hard pre-flight and ask the brapi owner to normalize daily bars (CS-35-13) before any milestone branches. Alternative: an explicit interval column in `raw_ohlcv` (a SPEC-0003/0015 schema change), which is larger and still needs the `00:00Z` rule for §4.5.1.

---

## Appendix A — Inventory `[obs]` items: confirmation or Sentinel decision

| Inventory item | Resolution |
|---|---|
| §15 net income definition (legacy used parent continuing ops) | Paper: "net income before extraordinary items". Decision: continuing ops incl. NCI (§4.3.2/§4.3.3, Q2). |
| §15 ΔTURN inconsistency | Confirmed in the paper (§2.3.3 beginning assets vs Table 1 average). Default beginning; `AVERAGE` variant. |
| §15 ΔLEVER definition | Confirmed: LTD incl. current portion / average total assets. BR proxy flagged. |
| §15 missing values (legacy k/n) | Decision: `f_score` only when 9/9; `f_score_partial` and `missing` otherwise. |
| §15 `TA_{t−1} ≤ 0` (legacy used sign of numerator) | Not ported: undefined. |
| §15 zero debt both years | Decision: indicator 1 with flag `lever_zero_both` (§4.4.1). |
| §15 financials ("not applicable" in legacy) | Paper excludes none: Piotroski always computed. |
| §16 automatic variant choice | Not ported: explicit variant, advisory helper (Q4). |
| §16 1.21 vs 1.23 | Decision: 1.23 (§4.4.2). |
| §16 Z″ and EMS upper zones | Unconfirmed upper zones are not used; Z″ distress < 1.10 only; EMS rating equivalent from Table 7. |
| §16 2.99 upper bound | Confirmed in later author material (storyblok, abi.org); original 1968 page: **Architect verifies (PF-35-3)**. |
| §16 preferred stock in MVE | BR: PN at market; US: book `PreferredStockValue` flagged. |
| §17 TATA form | Exhibit A1 cash-flow form scaled by TAₜ; prose inconsistency noted. |
| §17 D with amortization (CVM) | Kept with flag (Q9). |
| §17 AQI excludes securities? | Exhibit A1 formula used verbatim (PPE + CA only). |
| §14 account codes, banks/insurers | Code + description match; a mismatch of a required code or of a plan-sentinel code (`1.01`, `3.05`) ⇒ `not_applicable` for Altman, Beneish and both Greenblatt models (§4.3.6; PF-35-2 verifies literals and the financial-plan labels). |
| §14 fiscal-year pairing | §4.3.5 date-window rule. |
| §12 tolerance for unchanged | 1e-9 relative float guard (not an economic threshold). |
| §12 eligibility | eligible = member with a valid return; coverage flag only. `min_coverage = 0.90` (Sentinel default): a flag threshold that marks a session where more than one member in ten has no valid return; it never drops a session, so its exact value changes no indicator. |
| §12 % above MA denominator | Deliberate deviation from ChartSchool (total members): Sentinel divides by qualified members (§4.7.2). |
| `mve_bar_stale` at 10 calendar days | Sentinel default: longer than any B3 or NYSE holiday cluster (at most 4–5 calendar days without a session), so it fires only on a genuine price gap; it is a flag, never a refusal. |
| `breadth_thrust_study` horizons 21/63/126/252 | Sentinel default: about 1, 3, 6 and 12 months of sessions, the usual event-study horizons; no value is inherited from the legacy terminal. |
| §12 % above MA / new highs-lows warmup | Sentinel decision (§4.7.2): qualified = member with a full window of levels in an unbroken chain; no qualified member ⇒ null plus flag. |
| §12 bar timing / D-1 conventions | Sentinel decision (§4.2): a daily bar is a date-only field, knowable from the start of the next São Paulo (or New York) day. |
| §12 EMA seeding | SMA seed (StockCharts "first EMA calculation is a simple average"). |
| §12 TRIN volume (legacy used BRL value) | Default shares, a Sentinel default (Q1); `trin_sma = 10` is a Sentinel default too. |
| §12 session calendar | reference instrument or member union (CS-35-5). |
| §12 % positive 1M/3M, equal-weight index | Not included (no classic citation). |
| §12 Zweig smoothing | EMA per StockCharts/Arthur Hill citation; original Zweig (1986): **Architect verifies (PF-35-3)**. |
| §13 legacy own strategies and parameters (T1 variant, T2, T13) | Not ported. |
| §13 LEAN defaults (OLMAR ε = 1, w = 20; ERC 252; MV 63/2%) | Not used as paper parameters; OLMAR uses the paper's ε = 10, w = 5; ERC/min-var windows are labelled Sentinel defaults. |
| §13 T7/T8/T9 notebook vs library | Notebooks here; optimization delegated to SPEC-0017's library. |
| §13 BLL rule list, Faber grid | **Architect verifies (PF-35-3)**. |
| §13 Greenblatt EV and capital | Sentinel approximations of the AAII definitions (§4.0, §4.4.6): EV = MVE + LTD_TOTAL − CASH (all cash, not excess cash), capital = CA − CL + PPE_NET, no $50M market-cap floor, utilities not excluded until a sector source exists (CS-35-2). |
| Primary sources still unverified: Faber (2010), Zweig (1986), Altman (1968) 2.99 bound | Facts so far from secondary pages (SSRN returned 403); **Architect verifies (PF-35-3)** and records the primary page numbers before the milestone that uses them. |

## Appendix B — Inventory templates not taken, and why

| Inventory id | Reason |
|---|---|
| T2 value on Ibovespa | legacy terminal's own strategy with `[obs]` parameters; the B/M idea is covered by `piotroski_value` (paper sort) |
| T4 intraday FX reversal, T6 triangular arbitrage, T12 leveraged-ETF rebalancing | need licensed intraday bid/ask or minute bars; revisit when a BYOK intraday Spec exists |
| T11 penny-stock shorting | no peer-reviewed source; borrow availability and cost data absent |
| T13 B3 covered call | legacy own strategy with `[obs]` parameters; needs option chains (options Spec) |
| T14/T15 | merged into `trend_rules` |
| Lunchtime reversal | student thesis; intraday |

---

## Review log

| Round | Date | Verdict | Changes |
|---|---|---|---|
| 1–2 | 2026-12-07 | REQUEST_CHANGES | Independent reviewers and the cross-spec critic (`score:`/`breadth:` outside the SPEC-0033 grammar, `CIK:` handed to SPEC-0015 as CS-35-12, G-TIME pinned to both SPEC-0028 vectors). |
| final round | 2026-12-07 | Residual blocking findings fixed | (1) `session_known_at` and `MembersAt.knowledge` include every non-preview snapshot row of a checked rebalance month, even with `effective_date > d`; new vector G-MEM-REB and an M2 criterion. (2) The caller-supplied profile enters the score `vintage_id` (`profile` key), flag `profile_caller_supplied`; SEC without a SIC computes with `sic_unknown`; new vector G-PROFILE; the M1 `vintage_id` criterion covers profile changes. (3) A missing `as_of` raises `TypeError`, a naive one `ValueError`; no sentinel default. (4) Option (a) chosen: the `00:00Z` daily-bar storage convention is a hard pre-flight (PF-35-6) and a cross-spec need on the brapi owner and SPEC-0015 (CS-35-13); the "brapi likewise" claim is removed; G-BAR (c) covers a brapi-style `13:00Z`/`03:00Z` row; the bar bound, Q-MVE-BAR, Q-BARS, `F(d)` and G-FILL are unchanged because they assume the convention. (5) Option "add models" chosen: M1 adds `greenblatt_ey`, `greenblatt_roc` and `book_to_market` (§4.4.6, G-VAL) and `issuers_of` (FIGI → issuer, Strict, G-ISS); §4.5.2 states the exact data calls of `piotroski_value` and `greenblatt_ey_roc`, and financial plans leave Greenblatt through `not_applicable`. Cheap non-blocking notes applied: G-AD after-close instant, Q11 NYSE hours, PF-35-2 literal list, single `identities` tuple, `dei` exception, warmup algorithm, RSS method, consolidation determining row, BR EQ_OFFER class set and GAMA PN 0/0, FP-8 reassignment in PF-35-4, inclusive day count, per-addend sign check, split EQ_OFFER parameters, IB fallback flags, Sentinel-default labels (TRIN, Greenblatt, % above SMA, coverage, staleness, horizons), legacy thresholds removed, manifest datasets, fixture criterion made checkable, G-SEC equity issuance fact. SPEC-0028: this Spec requests no amendment, so the joint Amendment A4 (SPEC-0033 PF-3, SPEC-0034 P5, SPEC-0036 P7; A3 is taken by the SPEC-0029/0030/0031 carve-outs) does not concern it; it adds no provider path, so the `macro_intl`, `macro_us` and `prediction` carve-outs of A4 do not touch it either. Skeptic-confirmed fixes: (6) `piotroski_value` data path: the discovery call (4a) `score_at(I, BOOK_TO_MARKET, as_of = X)` without `fiscal_period_end` gives each issuer's year end `E_j` (`observation_date`) and `period_start`; (4b) Piotroski calls use `E_i`; (4c) the prior-year BM reference uses `E_j` or `period_start − 1 day`, never a date derived from `d`; new counter `bm_reference_unmatched`; §4.4.5 states what `observation_date` and `period_start` hold; new vector G-PIOV with a 52/53-week issuer (exact `score_at` arguments and order); the M3 criterion includes it. (7) Breadth D3 uniqueness: `payload_d` hashes `session_known_at_ns`, so knowledge never changes without the `vintage_id`; each satisfied checked rebalance month counts once, at the minimum `known_at` of its non-preview snapshot rows, so later snapshots of that month do not move `known_at`; G-MEM-REB gains an S3 variant (unchanged `vintage_id` and `known_at`) and a knowledge-only variant (new `vintage_id`); the M2 criterion is updated and asserts that no `vintage_id` carries two `known_at` values. (8) CVM plan test: the plan-sentinel codes `1.01` and `3.05` are checked for Altman, Beneish, Greenblatt EY and Greenblatt ROC, besides each model's required codes, so Greenblatt EY is `not_applicable` on the financial-plan fixture; PF-35-2 confirms the bank and insurer labels; G-VAL, §4.4.6, Appendix A and the M1 criterion (a second fixture mismatching `3.05`) match. |
| approval | 2026-12-07 | Approved | Approval pass (2026-12-07): 3 skeptic-confirmed finding(s) fixed; status Approved by the Tech Lead. |
| approval follow-up | 2026-12-08 | Approved | Approval follow-up (2026-12-08): G-PIT store H failed-first-capture variant now states no DFP 2024 archive (skeptic-confirmed); wording fixes in G-MEM-REB, Depends On, COMMIT(t), G-FIGI (e). |
