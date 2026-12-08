# SPEC-0035: Point-in-Time Fundamental Scores (Piotroski, Altman, Beneish), B3 Market Breadth and Paper-Sourced SQuant Strategy Templates

- **Spec ID:** `SPEC-0035`
- **Status:** `Draft`
- **Execution Wave:** `Wave 7 proposal. Three milestones, each a separate PR: M1 (scores) ∥ M2 (breadth) once SPEC-0009, SPEC-0015, SPEC-0028 M1 and SPEC-0029 are merged; M3 (templates) after SPEC-0017, M1 and M2 are merged.`
- **Model Routing:** `Implementer: Claude Opus 5.5 (high) or Antigravity Gemini 4 Neon; Reviewer: Claude Opus 5.5 (high)` *(the reviewer is always a clean context, never the implementing session; Codex is not used)*
- **Depends On (hard):** `SPEC-0009` *(worker pool, read-only data paths, `squant._runtime.job.context().as_of_ceiling`, §4.6)*, `SPEC-0015` *(`python/squant` package and its frozen `uv.lock`, the `raw_ohlcv`/`corporate_actions` read contract §4.3, canonical literals §4.4; M3 also uses `sq.query`)*, `SPEC-0028` M1 *(provider policy registry `crates/sentinel-providers/src/policy/providers.toml`, §4.3: `export_class`, `share_alike`, `attribution`)*, `SPEC-0029` *(read-only datasets `fundamentals_accounts_pit`, `cvm_capture_log`, `share_counts_pit`, `br_listing_pit`, `index_snapshots`, `index_snapshot_members`, `index_membership_pit`; PIT selection rule §4.3.3, Strict identity rule §4.1/§4.6.2, membership reader §4.7, published-generation CTE §4.9, frozen `order_by` §4.8; baseline: branch `docs/spec-0029-fundamentals-pit` @ `37a855b`, which supersedes `c333f38` on three mirrored contracts: the generation CTE with the `(ingest_generation, ingested_at)` pair join, the `order_by` of `br_listing_pit` and `index_snapshot_members`, and the "absent or no `*.parquet`" rule. Every rule this Spec mirrors is re-checked against the text that actually merges by PF-35-5; a difference stops the milestone with `BLOCKED: pre-flight` and is fixed by amending this Spec, never by the implementer)*. M3 also needs `SPEC-0017` *(`squant.backtest.run`, `squant.portfolio.optimize`; fill rule "first bar with `timestamp > decision_ts`", §4.1, applied as stated in §4.5.1)*. No milestone depends on the unmerged SPEC-0015 amendment CS-4 of SPEC-0029.
- **Consumers (soft):** `SPEC-0016` *(template discovery, CS-35-4)*, `SPEC-0021` *(`mkt.breadth` request, CS-35-6)*, `SPEC-0022`, `SPEC-0024`.
- **Target Subsystem(s):** `python/squant` only (new subpackages `squant.scores`, `squant.breadth`, `squant.strategies`). **No Rust, no TypeScript, no provider module, no storage writer.**
- **Branch / Worktree Convention:** `feat/spec-0035-m1-fundamental-scores`, `feat/spec-0035-m2-b3-breadth`, `feat/spec-0035-m3-strategy-templates`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-squant/AGENTS.md`, `specs/SPEC-0015-squant-sdk-and-query.md` §4.3–§4.8, `specs/SPEC-0017-squant-analytics-libraries.md` §4.2–§4.4, `specs/SPEC-0028-providers-hardening.md` §4.3 and §4.4.7, `specs/SPEC-0029-fundamentals-pit.md` §4.1–§4.11, `specs/SPEC-0010-global-providers-eodhd-filings.md` Amendment A1, `docs/research/2026-12-07-fincept-functional-inventory.md` §12–§17.

> **Clean-room provenance (binding).** The author of this Spec never opened FinceptTerminal source, any fork of it, or any PersonalBB path the inventory lists as Fincept-derived. The only inputs were the facts-only inventory, the official documentation and terms of each source, the original papers and public methodologies (§4.0), and this repository's own files. Every `[obs]` item of the inventory was either confirmed against an official source or replaced by an explicit Sentinel decision (Appendix A). No constant, threshold, identifier or schema that the inventory says was omitted on purpose appears here. The legacy terminal's own strategies (value-on-Ibovespa, covered call, the US100 Magic Formula variant) and all their parameters are **not** ported.
>
> **Implementer clean-room rule.** The implementer is bound by the same rule. Never open FinceptTerminal, its forks, or the Fincept-derived PersonalBB paths, not even to "check a detail". QuantConnect LEAN may be read only in its official repository and only as documentation; no LEAN code is copied (its Apache-2.0 notice obligations would then apply).

---

## 1. Goal

Sentinel has point-in-time fundamentals and prices (SPEC-0029, SPEC-0015) but no analytics that turn them into the classic public-methodology signals researchers expect. This Spec delivers three pure-Python SQuant libraries that run inside SPEC-0009 workers and never write production data: (M1) **fundamental scores** computed from the original papers (Piotroski F-score 2000; Altman Z 1968, Z′, Z″ and EM-score; Beneish M-score with 8 variables, 1999) from CVM DFP and SEC XBRL inputs, point-in-time with `known_at` ≥ every input's publication instant, explicit partial and undefined states and per-input provenance; (M2) **B3 market breadth** (advance/decline counts and line, McClellan oscillator and summation index, Arms/TRIN, % above moving average, net new highs, Zweig breadth thrust) over a point-in-time index membership; and (M3) **nine Marimo strategy templates**, each built from a public paper or book, with its look-ahead risks enforced in code. When complete, every formula has hand-computed golden vectors that pass offline, and every output table carries `known_at`, `vintage_id`, provenance, D5 flags and the SPEC-0028 `export_class`/`share_alike` of its inputs.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths of the milestone it executes, inside an isolated Git Worktree. The three milestone path sets are disjoint from each other and from every other Spec.

### 2.1 Authorized Paths (Closed List)

**M1 — Fundamental scores**
- `python/squant/src/squant/scores/**` *(new subpackage: `__init__.py`, `_model.py`, `_guard.py`, `_time.py`, `inputs.py`, `pit.py`, `periods.py`, `piotroski.py`, `altman.py`, `beneish.py`, `mve.py`, `engine.py`, `loaders.py`, `schema.py`, `licence.py`)*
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
| **PF-35-2** | M1 | this Spec, §4.3.2 and §4.3.7 | Verify every CVM account literal and sign convention marked *(PF-35-2)* against the official DFP dictionary (`https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/META/`) and one inspection of a public DFP ZIP (no figure is copied). Literals that SPEC-0029 §4.3.2 already freezes must be byte-identical there and here. Also confirm, against the merged SPEC-0029 schema constants, the column literals this Spec reads: `share_counts_pit.kind` (`issued_paid_in`, `outstanding_ex_treasury`), `share_class` (`on`, `pn`), `br_listing_pit.level` (`security`), `resolution_state` (`verified`), `cvm_capture_log.source` (`dfp`). A mismatch makes the implementer stop and ask; it never edits the table to fit. |
| **PF-35-3** | M1, M2, M3 | this Spec, Appendix A | Confirm the four items still marked "Architect verifies": the Altman (1968) original text for the 2.99 upper bound; Zweig (1986) original thrust definition (EMA vs SMA smoothing); Brock, Lakonishok & LeBaron (1992) Table II rule list; the lookback grid tested in Faber (2010). Record the page numbers in Appendix A. |
| **PF-35-4** | all | `docs/ledger.json` | Add SPEC-0035 (status `drafting`), its three milestones and CS-35-1..CS-35-12. |
| **PF-35-5** | M1, M2 | this Spec, §4.2, §4.3.2, §4.3.4, §4.4.4, §4.7.1, §4.7.3, §4.8 G-PIT/G-MEM | Diff the mirrored SPEC-0029 rules against the SPEC-0029 text that is merged on `main` (not the branch): (1) the §4.9 generation CTE (`ORDER BY s.ingest_generation DESC, s.ingested_at DESC LIMIT 1`, `known_at <= ?` inside it) and the join on both `ingest_generation` and `ingested_at`; (2) the §4.8 frozen `order_by` and natural key of `fundamentals_accounts_pit`, `share_counts_pit`, `br_listing_pit`, `index_snapshots`, `index_snapshot_members`, `index_membership_pit`; (3) the §4.9 "absent or holds no `*.parquet` file" rule, including the `index_snapshots/` check for the three `index_*` datasets; (4) §4.6.2 Strict (latest identity state first, then the test); (5) §4.11 E2 and E6 fixtures and the generation-atomicity fixture. Record "identical" or the exact differing line for each in the PR description of the milestone. Any difference ⇒ the milestone stops with `BLOCKED: pre-flight` until this Spec is amended. |

If a hard pre-flight item (PF-35-2 for M1, PF-35-5 for M1 and M2, PF-35-3 for the item a milestone uses) is missing, the implementer stops with `BLOCKED: pre-flight`. There is no implementer fallback hunk. No pre-flight item adds logic: the job ceiling is read from the existing SPEC-0009 surface (§4.1), never from a new `_runtime` helper.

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
- **Re-implementing SPEC-0029's Rust core in production paths beyond what §4.3.4 and §4.7.3 state.** This Spec mirrors only the PIT selection rule, the Strict identity rule (latest row first, then the test), the published-generation CTE with its pair join, the frozen orders it reduces with, and the membership completeness verdict, each pinned to SPEC-0029 @ `37a855b` worked examples (G-PIT, G-MEM, G-MEM-GEN) and re-checked by PF-35-5.
- **Desktop widgets, IPC commands, DataHub topics, MCP tools** for scores or breadth (a later UI Spec; CS-35-6 lists the requests).
- **Beneish 5-variable model** (no primary source; excluded by the inventory). **Altman zones that the papers do not state** (the Z″ 2.60 upper bound and the EMS 4.35/5.85 zones are `[obs]`; Sentinel reports only documented boundaries and the Table 7 rating equivalent).
- **IFRS (`ifrs-full`) XBRL** for 20-F filers and non-USD units. Only `us-gaap` facts in `USD` (and `shares`) are scored.
- **Bank and insurer statement plans** (CVM) and SIC 6000–6799 issuers for Altman and Beneish: reported as `not_applicable` (§4.3.6).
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
| Breadth | StockCharts ChartSchool pages: advance-decline-line, mcclellan-oscillator, mcclellan-summation-index, arms-index-trin, percent-above-moving-average, net-new-52-week-highs; Zweig thrust via the inventory's [doc] citations (StockCharts/Arthur Hill; McClellan Financial) | RANA = (A−D)/(A+D) ×1000; EMA multipliers .10 and .05; "The first EMA calculation is a simple average"; SI = previous SI + oscillator, "The very first Summation Index is simply the value of the McClellan Oscillator"; AD line first value = net advances of the first period; TRIN = (A/D)/(UV/DV), Richard W. Arms, 1967, 10-day SMA smoothing; % above SMA uses simple averages (50/150/200); new highs/lows over 52 weeks, close-vs-intraday not specified. |
| OLMAR | Li & Hoi (2012), ICML, arXiv:1206.4626 | x̃ₜ₊₁ = MAₜ(w)/pₜ; λ = max{0, (ε − bₜ·x̃)/‖x̃ − x̄1‖²}; projection onto the simplex; "we empirically set the parameters, that is, ϵ = 10 and w = 5". |
| IBS | Pandey & Joshi (2023), arXiv:2306.12434 (HTML v1) | IBS = (C − L)/(H − L); min-max strategy (long the min-IBS ETF, short the max-IBS ETF); "We enter at close of the current day and exit at the close of the next day"; 15 country ETFs, 2009–2019. |
| Greenblatt EY + ROC | magicformulainvesting.com "How it works"; AAII article (inventory [doc]); Greenblatt (2005) | keep at least 20 stocks; hold about one year; EY = EBIT/EV, ROC = EBIT/(net working capital + net fixed assets) per AAII. The official page states neither a market-cap floor nor sector exclusions. |
| Faber rotation | Faber (2010), SSRN 1585517 (abstract via secondary pages; SSRN returned 403); Faber (2007), SSRN 962461 | monthly ranking on trailing total return, top 1–3 equal weight, trend filter on a 10-month SMA. Lookback grid: Architect verifies (PF-35-3). |
| Licences | SPEC-0028 §4.3.3 policy registry (the authority); CVM dataset pages (ODbL); `https://opendatacommons.org/licenses/odbl/summary/`; `https://www.sec.gov/privacy`; SPEC-0029 `redistributable = false` for B3 portfolio imports | §4.6. |
| Knowledge time of a daily bar | `/AGENTS.md` D3 (date-only field → start of the next day in the source zone); `crates/sentinel-providers/src/official/b3_cotahist/parser.rs` ("Trade date at midnight UTC"); `brapi/mod.rs` (EOD bar knowable only after its day ends); SPEC-0028 §4.4.7 vectors | §4.2. |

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
             turnover_base: TurnoverBase = TurnoverBase.BEGINNING, eq_offer_min_increase: float = 0.0,
             mve_figis: Mapping[str, Mapping[str, str]] | None = None,
             profiles: Mapping[str, IssuerProfile] | None = None) -> ScoreResult: ...
def score_vintages(issuer: str, *, model: Model, fiscal_period_end: date, as_of: datetime, **same_kwargs) -> ScoreResult: ...
def recommend_altman_variant(profile: IssuerProfile) -> tuple[AltmanVariant, str]: ...   # never applied implicitly
def compute(model: Model, inputs: ScoreInputs, **kernel_kwargs) -> ScoreResult: ...       # pure, no I/O (tests, notebooks)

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

`as_of` is mandatory everywhere (keyword-only, no default). A naive `datetime` raises `ValueError("as_of must be timezone-aware")`.

**Job ceiling (`_guard.py`, one copy per package).** `job_ceiling() -> datetime | None` reads `squant._runtime.job.context()` (SPEC-0009 §4.6) and returns its `as_of_ceiling`. An `as_of` later than the ceiling raises `ValueError("as_of beyond job ceiling")`. **Outside a job** (unit tests, a notebook opened outside a SPEC-0009 job) there is no ceiling, by explicit decision: the ceiling is a job-level guard, and `as_of` stays mandatory regardless. "Outside a job" means `context()` returns `None` or raises `LookupError`; any other exception propagates. The output metadata then records `squant.job_ceiling = "none"`, otherwise the ceiling's RFC 3339 UTC string. SPEC-0009 does not yet document `context()` outside a job; CS-35-9 asks it to fix that behaviour to one of these two signals. No new `_runtime` function is added.

### 4.2 Knowledge time, vintages and identity (Rules D1, D3)

- **Inputs keep their source `known_at`.** CVM rows carry the `known_at` written by SPEC-0029 (the SPEC-0010 A1 connector instant; e.g. `DT_RECEB 2024-03-28` → `2024-03-29T03:00:00Z`). SEC rows carry the `known_at` of the future SEC EDGAR fundamentals dataset (CS-35-1), which must follow SPEC-0010 A1: the filing's acceptance instant when the accession appears in Submissions, otherwise the start of `filed + 1 day` in `America/New_York`. Corporate actions carry their stored `known_at` (Int64 ns). Membership rows use SPEC-0029's `PIT = greatest(known_at, coalesce(identity_known_at, known_at))`, never `known_at` alone. This Spec never reads a period end as a knowledge time.
- **Knowledge instant of a daily bar (Sentinel decision, D3).** `raw_ohlcv` has no publication column (SPEC-0015 §4.3) and stores a daily bar at `00:00:00Z` of its trade date (`b3_cotahist/parser.rs`: "Trade date at midnight UTC"; brapi day bars likewise). That timestamp is a date, not a close instant, so the bar is a **date-only field**: `session_date = UTC civil date of timestamp_ns`, and `bar_known_at(session_date, zone) = the first instant of civil day session_date + 1 in zone` (`_time.date_known_at`, DST-aware, the same rule and vectors as SPEC-0028 §4.4.7). Zones: `America/Sao_Paulo` for B3 instruments (every breadth input; MVE of `cnpj` issuers) and `America/New_York` for MVE of `sec_cik` issuers. Rows whose `timestamp_ns` is not exactly `00:00:00Z` are not daily bars; every bar query excludes them in SQL (`timestamp_ns % 86400000000000 = 0`). No count of excluded rows is kept or reported: counting them would read rows beyond the visibility bound and break pruning invariance. No source in v1 supplies a close instant for `raw_ohlcv`; using one needs an amendment. `zoneinfo` failing to load a zone raises `TimezoneDataUnavailable(zone)`; there is never a UTC fallback.
- **Bar visibility in SQL.** `bar_known_at(D, zone) <= as_of` ⇔ `D <= local_date(as_of, zone) − 1 day`. Loaders therefore bind `timestamp_ns <= ?` with the epoch-ns of `00:00:00Z` on `local_date(as_of, zone) − 1 day`. A bar is invisible at every `as_of` inside its own session and evening (G-TIME, G-BAR).
- **Every load filters knowledge in SQL** with bound parameters (no string interpolation): `known_at <= ?` for every dataset that has it, the identity predicate `(identity_known_at IS NULL OR identity_known_at <= ?)` for `br_listing_pit`, `index_snapshot_members` and `index_membership_pit`, the SPEC-0029 §4.9 published-generation CTE and its `(ingest_generation, ingested_at)` pair join for the three `index_*` datasets (§4.7.1), and the bar bound above for `raw_ohlcv`. Selection rules (§4.3.4, §4.7.1) run in Python on the returned rows. Every pure function that takes `as_of` raises `FutureRowInInput` when given a row known after `as_of` (SPEC-0029 PIT invariant).
- **Determining rows.** For a score row, the determining rows are: every chosen input fact; every `cvm_capture_log` row that made an input `not_visible_captured`; the share-count rows used (EQ_OFFER, MVE); the **class-FIGI candidate set** of every class looked up (below), whatever its outcome (resolved, `class_figi_unavailable` or `class_figi_ambiguous`); every corporate-action event that entered a split factor or caused the US MVE refusal; the MVE bar (its knowledge instant is `bar_known_at`); and, for every `Unresolved` caused by visible rows (`not_visible_captured`, `ambiguous`, `not_reported`, `unit_unsupported`, `class_figi_unavailable` with a non-empty candidate set, `class_figi_ambiguous`, `invalid_corporate_action`, `sign_anomaly`, `plan_mismatch`), the max knowledge time of those rows, carried in `Unresolved.determined_by_known_at`. Only these reasons are absence-only and contribute nothing: `not_visible_pre_capture`, `not_visible`, `period_unmatched`, and `class_figi_unavailable` with an **empty** candidate set (no visible `br_listing_pit` row of that `(issuer, share_class)` at all). The reason is that a visible row can *cause* `class_figi_unavailable` (a newer version that sets `valid_to` before the date, or an identity transition to an unresolved state, SPEC-0029 "Transition to unresolved"); if such a row contributed nothing, the output would get a `known_at` earlier than the information that produced it (D3).
- **Score row `known_at`** = the max knowledge time over its determining rows (for `br_listing_pit` rows, their PIT). Because the stores are append-only, this is the first instant at which that exact output became visible. It is never earlier than any determining row's publication.
- **Score `vintage_id`** = `"sha256:" + hex(SHA-256(canonical JSON))` of `{"series_id", "model_version", "issuer_scheme", "issuer_id", "observation_date", "mode", "variant", "turnover_base", "eq_offer_min_increase", "inputs", "unresolved", "events", "identities", "mve_bar"}` (keys sorted, no whitespace, UTF-8, floats as `float.hex()`):
  - `inputs`: sorted `[input_name, period_end, source_provider, source_vintage_id, source_row_key, value]`; `source_row_key` is the CVM `row_sha256` hex (so a CVM silent revision with an unchanged version gets a new id) or the SEC `accn|tag|unit`;
  - `unresolved`: sorted `[input_name, period_end, reason]`;
  - `events`: sorted `[figi, kind, ex_date, known_at_ns, ratio_numerator, ratio_denominator]` of every event used for the split factor or the MVE refusal;
  - `identities`: sorted `[issuer_id, share_class, ticker, valid_from, valid_to, resolution_state, figi, pit_ns, row_sha256]` of every row of every class-FIGI candidate set looked up (§4.2 Class → FIGI), whatever the outcome; a caller-supplied FIGI is `[issuer_id, share_class, null, null, null, "caller_supplied", figi, null, null]`;
  - `mve_bar`: `[figi, session_date, close]` or null.
  
  Two outputs that differ in any determining row never share a `vintage_id`; recomputing the same rows reproduces it.
- **Series ids (D1, neutral naming):** `score:piotroski:f9`, `score:altman:z1968`, `score:altman:zprime`, `score:altman:zdoubleprime`, `score:altman:ems`, `score:beneish:m8`; breadth `breadth:<index_id>:<indicator>` (e.g. `breadth:IBOV:mcclellan_ra`). These are SQuant output ids, not series addresses: they are outside the SPEC-0033 §4.2.1 `PREFIX:CODE` grammar, are never on its reserved list, and no `PrefixHandler` may claim them.
- **Model versions (frozen constants in `_model.py`):** `piotroski2000.v1`, `altman1968.v1`, `altman2000.zprime.v1`, `altman2002.zdoubleprime.v1`, `altman2002.ems.v1`, `beneish1999.table3.v1`. A coefficient change needs a new constant and a Spec amendment.
- **Issuer literals:** `CNPJ:<14 chars>` (scheme `cnpj`, as in SPEC-0029 §4.1 and its CS-4) and `CIK:<10 digits>` (scheme `sec_cik`; the literal is new and SPEC-0015 is asked to own it next to `CNPJ:`, CS-35-12). Bare tickers, names or unpadded CIKs raise `NonCanonicalIdentifier`.
- **`observation_date`** of a score = the fiscal period end of year *t*. Breadth `observation_date` = the B3 session date (`session_date` above).
- **Class → FIGI (Strict, SPEC-0029 §4.5.3/§4.6.2 @ `37a855b`).** Share counts are issuer-level facts with no FIGI (SPEC-0029 §4.5.1). The FIGI of class `c` of issuer `i` on date `d` at `as_of` is taken, in this order: (1) `mve_figis[i][c]` when the caller passes it (recorded with `pit_ns = null` in `identities` and flag `figi_caller_supplied`); (2) otherwise, in exactly these three steps:
  1. **Load:** the `br_listing_pit` rows with `level = 'security'` and `issuer_id = i`, filtered in SQL by `known_at <= as_of` and `(identity_known_at IS NULL OR identity_known_at <= as_of)` (§4.4.4). No other predicate is applied before step 2; in particular `resolution_state`, `figi`, `valid_from` and `valid_to` are **not** filtered in SQL.
  2. **Reduce:** keep, per SPEC-0029 natural key `(issuer, level, share_class, ticker, valid_from)`, the first row under SPEC-0029's frozen order for `br_listing_pit`: `known_at DESC`, `identity_known_at DESC NULLS LAST`, `ingested_at DESC`, `row_sha256 ASC`. (`PIT DESC` leads only in `index_membership_pit`; here several rows of one key can share a `PIT`.) The **candidate set** of `(i, c)` = the reduced rows with `share_class = c`.
  3. **Test:** a candidate qualifies iff `resolution_state = 'verified'`, `figi` is not null and `valid_from <= d < coalesce(valid_to, +∞)`. Exactly one distinct qualifying FIGI ⇒ resolved. Two or more ⇒ `class_figi_ambiguous`. Zero ⇒ `class_figi_unavailable`, with detail `no_candidate` (empty candidate set; absence-only), `identity_unresolved` (some candidate has `valid_from <= d < coalesce(valid_to, +∞)` but none is verified with a FIGI) or `no_listing_on_date` (otherwise).
  
  Filtering on `verified` before step 2 is forbidden: it would pick a stale verified identity after a transition to unresolved, against SPEC-0029 Strict. Every row of the candidate set, whatever the outcome, enters `identities` (`[issuer_id, share_class, figi, pit_ns]`, `figi` null allowed) and `provenance` (`kind = identity`), and its `PIT = greatest(known_at, coalesce(identity_known_at, known_at))` is a determining knowledge time; for a non-resolved outcome with a non-empty candidate set, `determined_by_known_at` = the max `PIT` of the candidate set. `entity_map` is never used for this, and no ticker is ever matched. US issuers have no `br_listing_pit` rows, so their FIGI comes only from `mve_figis` (CS-35-2). `mve_figis` keys: issuer literal → `{"on": "BBG…", "pn": "BBG…"}` for `cnpj` issuers, `{"common": "BBG…"}` for `sec_cik` issuers; any other key raises `ValueError`.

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

- **Sign rule.** Rows marked `−v` are expense or retention lines that CVM reports as negatives. A strictly positive source value there yields `Unresolved(SIGN_ANOMALY)`; zero is accepted. No other input is sign-transformed.
- **Consolidation.** If any DFP row of the issuer for period *t* visible at `as_of` is consolidated (`con`), every input of every period of that score uses `con`; otherwise every input uses `ind` (flag `individual_statements`). Never mixed.
- **Sum inputs** require every addend from the same filing (`dt_refer`, `version`); otherwise `Unresolved(AMBIGUOUS)`. An addend that is not visible makes the sum carry that addend's reason.
- **Share counts** (`share_counts_pit`, issuer-level, no FIGI): candidates are the rows with `known_at <= as_of` for `(issuer, share_class, kind, reference_date)`; the chosen row is the first under SPEC-0029's frozen order (`known_at DESC`, `version DESC`, `ingested_at DESC`, `row_sha256 ASC`). No row ⇒ `not_visible`. A chosen row with `value_shares` null (SPEC-0029 `ScaleUnresolved`) ⇒ `unit_unsupported` with detail `scale_unresolved`; the raw value is never used.

#### 4.3.3 SEC XBRL input map (`us-gaap`, unit `USD`; `shares` for share counts)

Input table contract (the dataset of the future SEC EDGAR fundamentals Spec, CS-35-1; until it exists, fixtures only, read from `<root>/sec_xbrl_facts_pit/**/*.parquet`): `issuer_id` (CIK, 10 digits), `taxonomy`, `tag`, `unit`, `period_start?` (date), `period_end` (date), `value` (f64), `accn`, `form`, `fy?`, `fp?`, `known_at` (timestamp ns UTC, SPEC-0010 A1), `vintage_id` (= `accn`, SPEC-0010 §4.3), `source_provider` (`sec_edgar`). The dataset name is a placeholder that CS-35-1 confirms; a rename is a one-line amendment. Accepted forms: `10-K`, `10-K/A`, `20-F`, `20-F/A`, `40-F`, `40-F/A` (only `us-gaap` facts are read). The first tag in each list that resolves for **every period the kernel needs** is used for all of them (so ratios never mix tags); a lower-ranked tag sets `tag_fallback:<tag>`.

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
| `income_before_extraordinary` | `IncomeLossFromContinuingOperationsIncludingPortionAttributableToNoncontrollingInterest`, `IncomeLossFromContinuingOperations`, `ProfitLoss`, `NetIncomeLoss` | `IncomeLossFromContinuingOperationsAttributableToParent` does not exist (inventory: 404) and is never queried |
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

- **CVM: the SPEC-0029 §4.3.3 rule, restated (baseline `37a855b`; §4.3.3, the `fundamentals_accounts_pit` order and E2 are unchanged since `c333f38`).** The key mirrors SPEC-0029's natural key with `equity_column` null (no DMPL line is a score input, so the loader adds `equity_column IS NULL` to its SQL). `facts` are `fundamentals_accounts_pit` rows and `captures` are `cvm_capture_log` rows, both already filtered `known_at <= as_of` in SQL with no latest-per-key reduction (SPEC-0029 §4.9 requires `latest_per_key = false` for `FirstReported` and coverage). Any row with `known_at > as_of` raises `FutureRowInInput`.
  1. **Candidates** = the visible rows of the key: own filings of that period (`source = 'own_filing'`) **and** comparative rows of later filings (`source = 'comparative'`).
  2. **No candidate** ⇒ `Unresolved(NOT_VISIBLE_CAPTURED)` iff a visible `cvm_capture_log` row exists with `source = 'dfp'` and `year = year(dt_refer of the period's own filing)` (for a DFP, `dt_refer` = `period_end`), its `known_at` stored in `determined_by_known_at`; otherwise `Unresolved(NOT_VISIBLE_PRE_CAPTURE)`. Neither label claims that a filing did or did not exist.
  3. **`LATEST_KNOWN`** picks the first candidate under the frozen total order `known_at DESC`, `SRC ASC` (own filing 0, comparative 1), `version DESC`, `ingested_at DESC`, `row_sha256 ASC`. **`FIRST_REPORTED`** picks the own filing with the minimum `known_at`, ties broken by the same order; **if only comparative rows are visible, it falls back to the `LATEST_KNOWN` choice.**
  4. A version that was never captured is never reconstructed and a later version is never substituted for it; no flag reveals a version that is not visible at `as_of` (there is no `version_gap` flag).
  
  Parity is asserted on SPEC-0029's E2 vectors, copied verbatim in §4.8 G-PIT, including pruning invariance.
- **SEC:** candidates are facts with `known_at <= as_of` for the key `(issuer, tag, unit, period_start, period_end)`. `LatestKnown` = max by `(known_at, accn)`; `FirstReported` = min by `(known_at, accn)`. A later 10-K's comparative column restating the period is a candidate like any other. No candidate ⇒ `NOT_VISIBLE`.
- **Default mode `LATEST_KNOWN`** (what an investor sees in the latest filing at `as_of`); `FIRST_REPORTED` exists for research on original reports.

#### 4.3.5 Fiscal-year pairing (`periods.py`)

- An **annual period** is a flow fact with `period_start` and `period_end` whose length is 350–380 days inclusive (52/53-week years are 364 or 371 days). Stock inputs are read at an annual period's `period_end` exactly (instants with another date do not match).
- **Year *t*** for `score_at`: the latest annual period whose `total_assets` instant at `period_end` resolves at `as_of`; or the period ending exactly on `fiscal_period_end` when given. When `fiscal_period_end` is given and that period's `total_assets` does not resolve at `as_of`, the row has state `not_visible` (score null, `missing = ["total_assets"]`, `known_at = evaluated_as_of`, `vintage_id` of an empty `inputs` list). `not_visible` and `dataset_unavailable` are the only states whose `known_at` is `evaluated_as_of`; they state what is absent at `as_of` and never appear in `score_vintages`.
- **Year *t−1*** of a period ending `E` is the annual period whose end lies in `[E − 378 days, E − 350 days]`; with several candidates, the one closest to `E − 365 days`, then the later one. *t−2* is *t−1* of *t−1*. No candidate ⇒ every input of that year is `Unresolved(PERIOD_UNMATCHED)`. Pairing is by dates, never by list position.
- CVM DFP periods come from `period_start`/`period_end` of DRE rows (fiscal years that start in another month work unchanged).

#### 4.3.6 Applicability

| Model | `not_applicable` when |
|---|---|
| Piotroski | never (the paper excludes no industry); BM screen is a template concern (§4.5) |
| Altman (all variants) | CVM: any required code is present with a non-matching description (`plan_mismatch`, e.g. bank/insurer plans); SEC: `profile.sic` in 6000–6799 |
| Beneish | same rule as Altman (BLN 2013: financial firms are outside the model) |

`not_applicable` is a state, not a zero. Z (1968) on an issuer outside SIC 2000–3999 (or any CVM issuer) still computes when explicitly requested and sets `outside_estimation_sample`.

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

- **EQ_OFFER.** SEC: 1 if `equity_issuance` ≤ `eq_offer_min_increase` (default 0.0), 0 if above; unresolved ⇒ undefined. BR, per class `c ∈ {on, pn}` with a non-zero issued count at the end of t or t−1: `factor_c` = product of `ratio_numerator/ratio_denominator` (new shares per old share, SPEC-0002 convention) over the `split`, `reverse_split` and `bonus` rows of `corporate_actions` for the class FIGI (§4.2, resolved on the end of t) with `ex_date ∈ (end t−1, end t]` and `known_at <= as_of` (query **Q-EVENTS**: `SELECT figi, kind, ex_date, known_at, ratio_numerator, ratio_denominator FROM read_parquet(<root>/corporate_actions/**/*.parquet) WHERE figi IN (?) AND kind IN ('split','reverse_split','bonus') AND ex_date > ? AND ex_date <= ? AND known_at <= ?`). A ratio that is non-positive or inconsistent with its kind (split/bonus > 1, reverse split < 1) ⇒ `invalid_corporate_action`. Class indicator = 1 if `shares_c,t ≤ shares_c,t−1 × factor_c × (1 + eq_offer_min_increase)`, else 0. `f_eq_offer` = 1 iff every such class indicator is 1; it is undefined if any class has an unresolved count, `class_figi_unavailable`/`class_figi_ambiguous`, or an invalid event. Every event row used enters the score's determining rows (§4.2), so a split learned after the filing produces a new vintage with a later `known_at` (G-PIO-SPLIT). The paper fixes no materiality, so the default is strict; a non-zero value is a user choice recorded in the `vintage_id`.
- **Composite:** `n_defined` = number of defined indicators; `f_score_partial` = their sum; `f_score` = the sum **only when `n_defined == 9`**, else null with state `partial` and `missing` listing the undefined signals. Groups (paper §3.3): `low` = 0–1, `high` = 8–9, else `mid` (only for complete scores).
- **Ties:** a ratio equal to the prior year's ratio yields 0 (the paper rewards improvement), except the `lever_zero_both` case, where no external debt was raised.

#### 4.4.2 Altman (`altman.py`)

X1 = (CA − CL)/TA; X2 = RE/TA; X3 = EBIT/TA; X4ᵐ = MVE/TL; X4ᵇ = BE/TL; X5 = REV/TA (all at year t).

| Variant | Formula | Zones emitted |
|---|---|---|
| `z1968` | 1.2X1 + 1.4X2 + 3.3X3 + 0.6X4ᵐ + 1.0X5 | `distress` Z < 1.81; `grey` 1.81 ≤ Z ≤ 2.99; `safe` Z > 2.99 |
| `zprime` | 0.717X1 + 0.847X2 + 3.107X3 + 0.420X4ᵇ + 0.998X5 | `distress` Z′ < 1.23; `grey` 1.23 ≤ Z′ ≤ 2.90; `safe` Z′ > 2.90 |
| `zdoubleprime` | 6.56X1 + 3.26X2 + 6.72X3 + 1.05X4ᵇ | `distress` Z″ < 1.10; `not_distress` otherwise (no upper zone: 2.60 is unconfirmed) |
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
- `score_vintages(issuer, fiscal_period_end = F, as_of = X)`: breakpoints = the sorted distinct knowledge times `<= X` of every row loaded for that score (facts, capture rows, share counts, `br_listing_pit` identity PITs, corporate-action events, and `bar_known_at` of every candidate MVE bar). Evaluate `score_at(issuer, fiscal_period_end = F, as_of = b)` at each breakpoint `b`. **Rows start at the first breakpoint at which F's `total_assets` resolves** (earlier breakpoints have state `not_visible` and emit nothing). After that, a row is emitted at `b` iff its `vintage_id` differs from the previous emitted row's; the row's `known_at` is its own (§4.2), which equals `b` by construction: an output can only change at `b` because a row with knowledge time `b` became visible, and §4.2 makes every row that can change an output (including the class-FIGI candidate rows behind `class_figi_unavailable`) a determining row. The implementation asserts `known_at == b` for every emitted row and raises `AssertionError` otherwise (a guard against a future reason that is wrongly treated as absence-only). Rows are sorted by `known_at`.
- **Bitemporal consistency (the exact comparison).** For every `x` with `x >= ` the first row's `known_at` and `x <= X`: `score_at(issuer, fiscal_period_end = F, as_of = x)` equals the last `score_vintages(issuer, fiscal_period_end = F, as_of = X)` row with `known_at <= x`, compared over **every column of `scores`, `components` and `provenance` except `evaluated_as_of`** (and the metadata key `squant.as_of`). For `x` earlier than the first row's `known_at`, `score_at(..., fiscal_period_end = F, as_of = x)` returns state `not_visible` and `score_vintages` has no row with `known_at <= x`. Without `fiscal_period_end`, `score_at` scores the latest visible year, which is not comparable with a single-period vintage list and is never compared.
- **Loaders** read the root from `os.environ.get("SENTINEL_PARQUET_ROOT")` (the SPEC-0009 allowlisted, read-only path; the only environment read in this Spec, and only in `loaders.py`) and scan `<root>/<dataset>/**/*.parquet` with `duckdb.connect(":memory:")` + `read_parquet(...)` and bound parameters (the same pattern as SPEC-0029 §4.9). **Unavailable dataset (SPEC-0029 §4.9 @ `37a855b`):** if `<root>/<dataset>/` is absent **or holds no file matching `**/*.parquet`** (only staging temp files, whose names never end in `.parquet`, or nothing), the loader raises `DatasetUnavailable(dataset)` **without opening DuckDB** (DuckDB raises on an empty glob, and an empty fabricated result is never returned). The check is a `pathlib` walk for one `*.parquet` file. No other DuckDB file is opened. Datasets read by M1, each with its SQL knowledge filter:

| Dataset | Owner | Filter in SQL | Selection in Python |
|---|---|---|---|
| `fundamentals_accounts_pit` | SPEC-0029 | `issuer_id IN (?) AND dataset = 'dfp' AND equity_column IS NULL AND known_at <= ?` | §4.3.4 (no latest-per-key in SQL) |
| `cvm_capture_log` | SPEC-0029 | `source = 'dfp' AND known_at <= ?` | §4.3.4 step 2 |
| `share_counts_pit` | SPEC-0029 | `issuer_id IN (?) AND known_at <= ?` | §4.3.2 share counts |
| `br_listing_pit` | SPEC-0029 | `issuer_id IN (?) AND level = 'security' AND known_at <= ? AND (identity_known_at IS NULL OR identity_known_at <= ?)` (nothing else) | §4.2 class → FIGI: reduce per natural key under `known_at DESC, identity_known_at DESC NULLS LAST, ingested_at DESC, row_sha256 ASC`, then test |
| `corporate_actions` | SPEC-0003/0015 | Q-EVENTS (§4.4.1) | §4.4.1 EQ_OFFER, §4.3.3 MVE refusal |
| `raw_ohlcv` | SPEC-0003/0015 | Q-MVE-BAR (§4.3.7) | §4.3.7 |
| `sec_xbrl_facts_pit` (CS-35-1) | future SEC Spec | `issuer_id IN (?) AND known_at <= ?` | §4.3.4 SEC |

#### 4.4.5 Output schema (`schema.py`)

`ScoreResult = (scores: pa.Table, components: pa.Table, provenance: pa.Table)`.

| Table | Columns (`?` = nullable) |
|---|---|
| `scores` | `series_id`, `model_version`, `issuer_scheme`, `issuer_id`, `observation_date` (date32), `period_start?` (date32), `known_at` (timestamp[ns, UTC]), `vintage_id`, `evaluated_as_of` (timestamp[ns, UTC]), `mode`, `variant?`, `state`, `score?` (f64), `score_partial?` (f64), `n_defined` (u8), `n_required` (u8), `zone?`, `rating_equivalent?`, `flag_above_cutoff?` (bool), `missing` (list<utf8>), `flags` (list<utf8>) |
| `components` | `vintage_id`, `component` (e.g. `f_roa`, `x1`, `dsri`), `value?` (f64), `indicator?` (u8), `defined` (bool), `reason?` |
| `provenance` | `vintage_id`, `kind` (`input`\|`event`\|`identity`\|`bar`\|`capture`), `input`, `period_end?`, `value?`, `known_at?`, `source_vintage_id?`, `source_ref?`, `source_row_key?`, `source_provider`, `unresolved_reason?`, `flags` — one row per determining row of §4.2 and per unresolved input |

Schema metadata: `sentinel.export_class`, `sentinel.share_alike` (`"true"`\|`"false"`), `sentinel.source_providers`, `sentinel.attribution`, `squant.as_of`, `squant.job_ceiling`, `sentinel.spec = "SPEC-0035"`.

### 4.5 Strategy templates (M3, `strategies/**`)

#### 4.5.1 Look-ahead risk catalogue (`risks.py`, frozen ids)

| Id | Risk | Enforcement in templates |
|---|---|---|
| `LA-FILING` | using a fundamental before its filing became public | inputs only through `squant.scores` / `sq.query` with `as_of = decision_ts` (D3) |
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
- **Fill session under SPEC-0017 as written (origin/main §4.1).** SPEC-0017 fills a decision "only on the first bar with `timestamp > decision_ts`", and `raw_ohlcv` stores the bar of session `s` at `00:00Z` of `s`. Both zones have negative UTC offsets at every date (UTC−2 to UTC−5, DST included), so `00:00Z(d+1) < decision_ts(d) < 00:00Z(d+2)`. Therefore `F(d)` = **the first session `s` of the calendar with `s >= d + 2 calendar days`**. When `d + 1` is a session (Monday to Thursday in a week without holidays), `F(d)` is the session **after** the next session; when `d + 1` is not a session (Friday, the eve of a holiday), `F(d)` is the next session. With `execution = "next_close"` the fill is the close of `F(d)`; with `"next_open"`, its open.
- **Collisions.** Two decisions can share one `F` (Thursday and Friday both map to Monday). SPEC-0017 does not define two decisions filling on one bar, so the template resolves it before calling `run`: for each `F` it keeps only the decision with the latest `decision_ts` and drops the others; the count is reported as `decisions_superseded` in the look-ahead checklist cell (7) and the backtest stub asserts that no two distinct `decision_ts` values of the table share an `F`.
- **Consequence, stated in every affected template and in its checklist cell.** The fill lags the paper's entry by one or two sessions, and a daily "hold one session" becomes a hold from `F(d)` to `F(d_next)`, one or two sessions. This is a deviation from the papers, not a replication. CS-35-11 asks SPEC-0017 to fill date-only daily bars by session date (`F(d)` = the next session); when it lands, an amendment of this Spec switches `_timing.fill_session` and the stated deviations, and the G-FILL "after CS-35-11" column becomes binding.
- **Calendar-driven decisions.** "Month end `m`" means `d` = the last calendar day of `m`, so `decision_ts` = the start of day 1 of `m + 1` in the zone and `F` = the first session dated on or after day 2 of `m + 1`. The same rule applies to Piotroski formation (`d` = the last calendar day of the 4th month after the fiscal year end).

#### 4.5.2 Templates (manifest ids; parameters from the cited source unless labelled "Sentinel default")

| Id | Source | Signal kernel (`signals/<id>.py`, pure) | Defaults | Risks |
|---|---|---|---|---|
| `piotroski_value` | Piotroski (2000) | top BM quintile using the **prior** fiscal year's BM distribution; long F ∈ {8,9}, short F ∈ {0,1}; decision at `d` = the last calendar day of the 4th month after each firm's fiscal year end (data `as_of = decision_ts(d)`), fill at `F(d)` = the first session dated on or after day 2 of the 5th month (paper: returns from the beginning of the 5th month; lag stated); 12-month hold | complete F-scores only | FILING, UNIVERSE, RESTATE, DELIST, SAMEBAR |
| `greenblatt_ey_roc` | Greenblatt (2005); AAII | EY = EBIT/EV, EV = MVE + LTD_TOTAL − CASH; ROC = EBIT/(CA − CL + PPE_NET); rank each descending (1 = best), sum ranks, ties by better EY then FIGI | N = 20 (official "at least 20"), hold 12 months; utilities cannot be excluded until `entity_map.sector` exists (badge `sector_exclusion_unavailable`); CVM financial plans drop out via `plan_mismatch` | FILING, UNIVERSE, SNOOP |
| `ibs_reversal` | Pandey & Joshi (2023) | IBS = (C − L)/(H − L), H = L ⇒ null; long min-IBS, short max-IBS (min-max) or top/bottom-N | min-max; `execution = "next_close"`; **deviation (stated):** the paper enters at the close of the signal day `d` and exits at the next close; Sentinel enters at the close of `F(d)` (two sessions after `d` when `d + 1` is a session, else the next session) and holds until the fill of the next kept decision, `F(d_next)` (one or two sessions); superseded decisions are dropped (§4.5.1). Badge `paper_lag_cs_35_11` until CS-35-11 lands | SAMEBAR, UNIVERSE, TZ |
| `dual_thrust` | QuantConnect Strategy Library tutorial (Chalek; Wei 2012) | Range = max(HH − LC, HC − LL) over the prior N bars; upper = Open + K1·Range, lower = Open − K2·Range; daily-bar adaptation: breakout tested on the close of `d` (the tutorial trades intraday on the breakout), `execution = "next_open"`, fill at the open of `F(d)` (two sessions after `d` when `d + 1` is a session, else the next session; stated deviation, badge `paper_lag_cs_35_11`) | N = 4, K1 = K2 = 0.5 (tutorial) | SAMEBAR, SNOOP, WARMUP |
| `trend_rules` | Brock, Lakonishok & LeBaron (1992) VMA rules; Appel (2005) MACD | VMA(s, l, band): long when SMAₛ > SMAₗ·(1+band), short/flat when SMAₛ < SMAₗ·(1−band); MACD = EMA12 − EMA26, signal = EMA9 of MACD | BLL rule set (1,50), (1,150), (5,150), (1,200), (2,200) × band {0, 0.01} (PF-35-3); MACD (12, 26, 9) | SAMEBAR, WARMUP, SNOOP, ADJUST |
| `asset_class_rotation` | Faber (2010) relative strength; Faber (2007) 10-month SMA | monthly rank by trailing L-month total return; hold top N equal weight; optional per-asset filter: hold only if month-end close > 10-month SMA, else cash | Sentinel default L = 12 months, N = 3 (labelled; the paper reports a grid, PF-35-3) | ADJUST, WARMUP, SNOOP |
| `allocation_erc_minvar` | Maillard, Roncalli & Teïletche (2010); Markowitz (1952) | covariance on returns up to t−1 only; ERC and minimum variance through SPEC-0017 `squant.portfolio.optimize` | Sentinel default: 252-session window, monthly rebalance (labelled) | WARMUP, ADJUST |
| `olmar` | Li & Hoi (2012) | Algorithm 1–2: x̃ = MA(w)/p; λ = max{0, (ε − b·x̃)/‖x̃ − x̄1‖²} (λ = 0 when the norm is 0); b ← Π_Δ(b + λ(x̃ − x̄1)) with the Euclidean simplex projection of Duchi et al. (2008) | ε = 10, w = 5 (paper) | ADJUST, SAMEBAR (paper ignores costs; template applies SPEC-0017 costs) |
| `breadth_thrust_study` | Zweig (1986) via §4.0 sources | event study of forward index returns after each M2 `zweig_thrust` session | horizons 21, 63, 126, 252 sessions (Sentinel default) | WARMUP, UNIVERSE |

Timing for every row above follows §4.5.1: daily-signal templates (`ibs_reversal`, `dual_thrust`, `trend_rules`, `olmar`) decide at each session `d` and fill at `F(d)`; month-end templates (`asset_class_rotation`, `allocation_erc_minvar`, the monthly check of `greenblatt_ey_roc`) decide at the last calendar day of the month and fill at the first session dated on or after day 2 of the next month; `breadth_thrust_study` measures forward returns from the close of `F(t)` for a thrust on session `t` (a thrust row is known only at `bar_known_at(t)`). Every notebook states its lag in cell (7).

#### 4.5.3 Manifest and notebooks

```toml
# strategies/manifest.toml
schema = "squant.strategies.v1"
[[template]]
id = "piotroski_value"
title = "Piotroski F-score within high book-to-market"
file = "notebooks/piotroski_value.py"
references = ["Piotroski, J. (2000). Value Investing: The Use of Historical Financial Statement Information to Separate Winners from Losers. JAR 38 Suppl.: 1-41. doi:10.2307/2672906"]
datasets = ["fundamentals_accounts_pit", "cvm_capture_log", "share_counts_pit", "br_listing_pit", "raw_ohlcv", "corporate_actions", "index_membership_pit", "index_snapshots"]
risks = ["LA-FILING", "LA-UNIVERSE", "LA-RESTATE", "LA-DELIST", "LA-SAMEBAR"]
layers = ["data", "analytics", "viz"]
```

- Each notebook is a Marimo app with these cells in order: (1) title and citation; (2) parameter form (defaults from §4.5.2, each with its source label); (3) an `as_of` input (required, no "now" default inside the cell; the project `as_of` of SPEC-0016 pre-fills it); (4) data via `squant.scores`, `squant.breadth` or `sq.query` with `as_of`; (5) the pure signal kernel; (6) SPEC-0017 `squant.backtest.run` in vectorized-weights mode with `execution` set as in §4.5.2, on a `(decision_ts, figi, weight)` table whose `decision_ts` values are `decision_ts(d)` of §4.5.1 after collision removal; (7) a look-ahead checklist cell rendering the template's `LA-*` items and their enforcement status, the fill lag of §4.5.1 and `decisions_superseded`; (8) licence and attribution cell (§4.6).
- `strategies/lint.py` (`python -m squant.strategies.lint <dir>`) checks with `ast` only (no execution): manifest ↔ file 1:1; every `sq.query`/`score_at`/`breadth` call passes `as_of`; no `duckdb.connect`, `os.environ`, `socket`, `subprocess`, `requests`, `urllib`; no `execution="same_bar"`-like literal; every `LA-*` id of the manifest appears in the checklist cell. Exit code 0/1 with `STRATEGY_LINT_OK <n>`.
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
- **Future open-source release (nonprofit):** code here is Sentinel-original. Any output that touches prices, COTAHIST included, or membership stays `personal_use`. CVM-only outputs (Piotroski, Z′, Z″, EMS, Beneish without MVE) are `attribution_required` with `share_alike = true`: if ever published, they must be released under ODbL. SEC-only outputs without MVE are `allowed`. Flagged as Q6/CS-35-8.
- **Names:** "McClellan Oscillator", "Arms Index/TRIN" and "Magic Formula" are third-party names. UI and manifest titles use neutral descriptive titles (`greenblatt_ey_roc`, "ratio-adjusted breadth oscillator (McClellan method)") and credit the originators in citations (Q5). No Bloomberg branding anywhere.

### 4.7 B3 breadth (M2, `breadth/**`)

#### 4.7.1 Loader: how the panel and `input_known_at` are produced (`loaders.py`, `membership.py`)

M2 does **not** use `sq.query`: SPEC-0015 §4.8 returns values with table-level metadata only (no per-value knowledge time, no `is_member`, one `adjust` mode per query). `breadth/loaders.py` reads four SPEC-0015/SPEC-0029 datasets directly, with the same `SENTINEL_PARQUET_ROOT` + `duckdb.connect(":memory:")` + bound-parameter pattern as §4.4.4, and builds everything else in Python. Let `zone = America/Sao_Paulo`, `W = max(39, max(pct_above_sma), new_high_low_sessions, zweig_ema) + 1` warmup sessions, and `bound = 00:00Z of local_date(as_of, zone) − 1 day` (§4.2).

| Query | SQL (every value bound) | Produces |
|---|---|---|
| **Q-MEMBERSHIP** (`IDX:` universes) | `GEN` + `SELECT t.* FROM read_parquet(<root>/index_membership_pit/**/*.parquet) t JOIN gen ON t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at WHERE t.known_at <= ? AND (t.identity_known_at IS NULL OR t.identity_known_at <= ?) AND t.index_id = ?` | interval rows of the latest published generation only; Python keeps, per `(index_id, figi, valid_from)`, the first row under SPEC-0029's frozen order for this dataset, `PIT DESC, ingested_at DESC, row_sha256 ASC` (`PIT = greatest(known_at, coalesce(identity_known_at, known_at))`), and then drops it if `retracted` |
| **Q-SNAPSHOTS** (`IDX:` universes) | `GEN` + `SELECT t.* FROM read_parquet(<root>/index_snapshots/**/*.parquet) t JOIN gen ON t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at WHERE t.known_at <= ? AND t.index_id = ?`; and `GEN` + the same statement over `index_snapshot_members` with `AND (t.identity_known_at IS NULL OR t.identity_known_at <= ?)` added | the governing snapshot and its completeness per session (§4.7.3) |
| **Q-BARS** | `SELECT figi, timestamp_ns, close, volume FROM read_parquet(<root>/raw_ohlcv/**/*.parquet) WHERE figi IN (?) AND timestamp_ns >= ? AND timestamp_ns <= ? AND timestamp_ns <= ? AND timestamp_ns % 86400000000000 = 0` (warmup start, `end`, `bound`) | **raw closes and raw volume** (`close_raw`, `volume`) per (session, figi) |
| **Q-EVENTS** | `SELECT figi, kind, ex_date, known_at, ratio_numerator, ratio_denominator FROM read_parquet(<root>/corporate_actions/**/*.parquet) WHERE figi IN (?) AND kind IN ('split','reverse_split','bonus') AND ex_date >= ? AND ex_date <= ? AND known_at <= ?` | the share-ratio events behind the **split-adjusted returns** |

`figi IN (?)` is the union of every FIGI in a visible interval overlapping `[warmup start, end]` (plus `session_reference`), or the static FIGI list.

**`GEN` (the SPEC-0029 §4.9 published-generation CTE @ `37a855b`, verbatim apart from placeholder style; every value bound):**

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
- **Reductions.** `index_membership_pit`: `PIT DESC, ingested_at DESC, row_sha256 ASC` (PIT leads only here). `index_snapshots`: per `(index_id, snapshot_id)`, `known_at DESC, ingested_at DESC, row_sha256 ASC`. `index_snapshot_members`: per `(index_id, snapshot_id, member_ordinal)`, `known_at DESC, identity_known_at DESC NULLS LAST, ingested_at DESC, row_sha256 ASC` (several member rows of one key can share a `PIT`). Each order is SPEC-0029 §4.8's frozen `order_by` @ `37a855b` (PF-35-5).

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

The `sessions` table passed to `compute` holds, per session, `session_known_at` = max(`bar_known_at(d)`, the governing snapshot's `known_at` and the PIT of its member rows used for completeness) and `session_flags` (completeness reasons, §4.7.3).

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
- **% above SMA n.** Member `m` is **qualified** at `d` iff `is_member(m, d)`, `m` has a level at `d`, and its current chain holds ≥ n levels at sessions ≤ `d` (the window = its last n levels, ending at `d`). Above when `level_d > SMAₙ·(1 + 1e-12)`, SMAₙ = mean of the window. Value = 100·above/qualified. Qualified = 0 ⇒ value null and flag `pct_above_sma_<n>_no_qualified`.
- **New highs/lows (close-based; ChartSchool does not fix intraday vs close).** Member `m` is qualified at `d` iff it qualifies for `% above SMA` with `n = new_high_low_sessions` (a full window). NH when `level_d` is the maximum of the window and strictly greater than every other level in it; NL symmetric. `net_new_highs = NH − NL`. Qualified = 0 ⇒ `new_highs`, `new_lows`, `net_new_highs` null and flag `nhnl_no_qualified`.
- **Zweig thrust:** ratio = A/(A + D); EMA with multiplier 2/(zweig_ema + 1), SMA seed; `zweig_thrust = true` on session t when EMAₜ > 0.615 and some EMAₛ < 0.40 for s ∈ {t−10, …, t−1}; after firing, it re-arms only when EMA falls below 0.40 again.
- **Row `known_at` (running max).** Every indicator at `d` depends on every earlier computed session (AD line, EMAs, oscillator, summation index, TRIN SMA, level chains, NH/NL windows, Zweig EMA). Therefore `known_at_d = max(known_at_{d−1}, session_known_at_d, max over session d of input_known_at)`, starting from the first warmup session. It is never earlier than any input that fed the row, directly or through state.
- **`vintage_id` (chained).** `vintage_id_d = "sha256:" + hex(SHA-256(prev ‖ payload_d))`, where `prev` is `vintage_id_{d−1}` (for the first warmup session, `genesis`) and `payload_d` = canonical JSON of `{"session": d, "session_flags": sorted, "rows": sorted [figi, is_member, ret, close_raw, volume, input_known_at_ns]}` (floats as `float.hex()`, null as `null`). A revision of any earlier session therefore changes the `vintage_id` of every later row, and the running max gives every later row a `known_at` at least as late as the revision.
- **Output rows** are emitted for sessions in `[start, end]` only; warmup sessions feed state, `known_at` and the chain but are not emitted.

Output columns: `session_date`, `known_at`, `vintage_id`, `members`, `eligible`, `advances`, `declines`, `unchanged`, `coverage`, `net_advances`, `ad_line`, `osc_input`, `ema19`, `ema39`, `oscillator`, `summation_index`, `up_volume`, `down_volume`, `trin`, `trin_sma`, `pct_above_sma_<n>` (one per n), `new_highs`, `new_lows`, `net_new_highs`, `zweig_ema`, `zweig_thrust`, `flags` (list<utf8>). Metadata as in §4.4.5 plus `sentinel.breadth_params` and `sentinel.series_prefix = "breadth:<index_id>"`; there is no `sentinel.non_daily_rows_ignored` key (§4.2).

#### 4.7.3 Universe completeness without SPEC-0015 CS-4 (`membership.py`)

```python
@dataclass(frozen=True)
class MembersAt:
    members: frozenset[str]            # resolved FIGIs of the governing snapshot (SPEC-0029 members_at semantics)
    governing_snapshot_id: str | None  # hex
    complete: bool; flags: tuple[str, ...]; knowledge: datetime | None  # max known_at / PIT of the rows used
def members_at(snapshots: pa.Table, snapshot_members: pa.Table, index_id: str, d: date, as_of: datetime) -> MembersAt: ...  # pure
```

M2 does not wait for the unmerged SPEC-0015 amendment (SPEC-0029 CS-4). `members_at` mirrors SPEC-0029 §4.7.1/§4.7.4 on the Q-SNAPSHOTS rows, per session `d`:
- the **governing snapshot** is the latest non-`preview` snapshot with `effective_date <= d` (all rows already satisfy `known_at <= as_of` and belong to the published generation of `GEN`, §4.7.1);
- its verdict is `Complete` iff `structurally_truncated = false`, `weight_sum_bp ∈ [9_950, 10_050]`, every member resolves under its latest identity state visible at `as_of` (member rows first reduced per `(index_id, snapshot_id, member_ordinal)` under `known_at DESC, identity_known_at DESC NULLS LAST, ingested_at DESC, row_sha256 ASC`, **then** tested: `resolution_state != 'verified'` or `figi` null ⇒ unresolved; never filtered on `verified` before the reduction), and `kind != 'preview'`;
- for each month M ∈ {January, May, September} whose day 1 lies in `(governing.effective_date, d]`, a missing non-preview snapshot with `effective_date` in M adds `missing_expected_rebalance:<YYYY-MM>`;
- reasons, in SPEC-0029 declaration order, become flags `universe_incomplete`, `structurally_truncated`, `weight_sum_out_of_tolerance:<bp>`, `unresolved_members:<count>:<bp>`, `missing_expected_rebalance:<YYYY-MM>`; no governing snapshot ⇒ `no_governing_snapshot`.

`allow_incomplete = False` (default) raises `BreadthUniverseIncomplete(session_date, reasons)` on the first incomplete output session (a type of this Spec; when SPEC-0015 ships `UniverseIncomplete`, an amendment may alias it). With `True`, incomplete sessions are computed and carry the flags. Static universes skip completeness and carry `static_universe`. Parity with SPEC-0029's `members_at` is asserted on its E6 vectors (§4.8 G-MEM). Membership itself (`is_member`) comes from the intervals, as SPEC-0015 `members()` does; completeness comes from the governing snapshot, as SPEC-0029 `members_at` does.

### 4.8 Golden vectors (hand-computed; exact fractions shown; tests compare float64 within 1e-12 absolute)

Fixtures are synthetic, reuse SPEC-0029 §4.11 identities (`SINTETICA ALFA S.A.`, `CNPJ:90000000000184`, CVM `99901`, `BBGSYNTH0B16`, …) and a US issuer `SYNTHETIC US CORP` (`CIK:0009999901`, FIGI `BBGSYNTH0K89`, check digit valid under the FIGI modified-Luhn rule and passed through `mve_figis`). Money and share counts in millions. CVM knowledge times follow SPEC-0029 E1/E2: DFP 2023 v1 of every issuer `known_at 2024-03-29T03:00:00Z`, DFP 2024 v1 `2025-03-28T03:00:00Z`. `br_listing_pit` security rows: ALFA `on` → `B16` and GAMA `on` → `F44`, each `known_at 2023-06-01T03:00:00Z`, `identity_known_at 2022-01-03T12:00:00Z`, `valid_from 2010-07-01`, open.

**G-TIME (`_time.date_known_at`, both packages).** `(2024-09-27, America/New_York)` → `2024-09-28T04:00:00Z`; `(2024-11-02, America/New_York)` → `2024-11-03T04:00:00Z`; `(2024-03-09, America/New_York)` → `2024-03-10T05:00:00Z`; `(2025-01-07, America/Sao_Paulo)` → `2025-01-08T03:00:00Z`; `(2024-12-30, America/Sao_Paulo)` → `2024-12-31T03:00:00Z`; `(2024-03-28, America/Sao_Paulo)` → `2024-03-29T03:00:00Z` and `(2018-02-10, America/Sao_Paulo)` → `2018-02-11T02:00:00Z` (BRST) (both are SPEC-0028 §4.4.7 vectors, so the Python helper and the Rust helper agree); `(2018-11-03, America/Sao_Paulo)` → `2018-11-04T03:00:00Z` (00:00 does not exist; the day starts at 01:00 BRST). Bar bound: `as_of 2025-01-08T20:00:00Z` (17:00 BRT) → last visible B3 session date `2025-01-07`; `as_of 2025-01-09T03:00:00Z` → `2025-01-08`. Unknown zone data ⇒ `TimezoneDataUnavailable`.

**G-BAR (bar invisible inside its own session; non-daily rows never read).** `raw_ohlcv` rows for `K89`: `2024-09-26T00:00:00Z` (close 8.80), `2024-09-27T00:00:00Z` (close 9.00) and `2024-09-27T14:30:00Z` (close 9.20, not a daily bar).
- (a) `load_close_on_or_before(K89, 2024-09-28, as_of, America/New_York)`: `as_of 2024-09-27T19:00:00Z` (inside the session; bar bound `2024-09-26T00:00:00Z`) → session 2024-09-26, 8.80; `2024-09-28T03:59:59Z` (bound `2024-09-26T00:00:00Z`) → 2024-09-26, 8.80; `2024-09-28T04:00:00Z` (bound `2024-09-27T00:00:00Z`) → 2024-09-27, 9.00. The 14:30Z row lies above the bound in all three cases.
- (b) The daily filter is observable: add `2024-06-27T00:00:00Z` (close 7.00) and `2024-06-28T14:30:00Z` (close 7.50), with **no** daily bar dated 2024-06-28. `load_close_on_or_before(K89, 2024-06-30, as_of 2024-07-02T04:00:00Z, America/New_York)`: bar bound `2024-07-01T00:00:00Z`, period-end bind `2024-06-30T00:00:00Z`; the 14:30Z row is under both, and the result is **session 2024-06-27, close 7.00** (a query without `timestamp_ns % 86400000000000 = 0` would return 7.50). No flag `mve_bar_stale` (3 days).
- No metadata key counts excluded rows (§4.2).

**G-PIO (ALFA FY2024, CVM, `LATEST_KNOWN`).** TA 2022/2023/2024 = 900/1000/1100; CA 2023/2024 = 400/460; CL 250/260; IB 2023/2024 = 50/77; CFO 60/99; LTD_TOTAL 2023 = 50 + 250, 2024 = 60 + 230; REV 800/990; GP 240/316.8; SHARES_ISSUED_ON 100/100, PN 0/0, ON FIGI `B16`, no event.
ROAₜ = 77/1000 = 0.077 → 1; CFO/TA = 0.099 → 1; ROAₜ₋₁ = 50/900 = 1/18; ΔROA = 0.021444… → 1; accrual 0.099 > 0.077 → 1; LEVERₜ = 290/1050 = 0.276190…, LEVERₜ₋₁ = 300/950 = 0.315789… → 1; CR 460/260 = 1.769231 > 1.6 → 1; EQ_OFFER → 1; GM 0.32 > 0.30 → 1; ΔTURN (beginning) 0.99 − 0.888889 = 0.101111 → 1 (average variant: 0.942857 − 0.842105 = 0.100752 → 1). **F = 9, state `complete`, group `high`.**

**G-PIO-PARTIAL (GAMA FY2024; no FY2022 period: the DFP 2023 fixture carries no comparative rows).** TA 2023/2024 = 500/520; IB −10; CFO 5; CA 200/180; CL 150/160; REV 600/570; GP 150/136.8; SHARES_ISSUED_ON 50/55, ON FIGI `F44`, no event. f_roa 0 (−0.02), f_cfo 1 (0.01), f_accrual 1, f_dliquid 0 (1.125 < 1.3333), f_eq_offer 0, f_dmargin 0 (0.24 < 0.25); f_droa, f_dlever, f_dturn undefined (every FY2022 input `period_unmatched`). **`f_score` null, `f_score_partial` = 2, `n_defined` = 6, `missing` = [f_droa, f_dlever, f_dturn], state `partial`, `known_at` = `2025-03-28T03:00:00Z`.**
*G-PIO-SPLIT* (same GAMA fixture, SHARES_ISSUED_ON 2023 = 50, 2024 = 100; one `split` on `F44`, `ex_date 2024-06-03`, ratio 2/1):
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

**G-BEN (ALFA FY2024).** REC 100/140; PPE 350/380; DEP 35/40; SGA 120/138.6; LTD_NONCURRENT 250/230.
DSRI = 112/99, GMI = 15/16, AQI = 52/55, SGI = 99/80, DEPI = 21/22, SGAI = 14/15, TATA = −1/50, LVGI = 49/55.
**M = −22315057/9900000 = −2.254046… , `flag_above_cutoff` = false.** Variant: REC 2023 = 0 ⇒ DSRI undefined ⇒ M null, `undefined_indices` = [DSRI].

**G-PIT (verbatim copy of SPEC-0029 §4.11 E2 @ `37a855b`, unchanged since `c333f38`; ALFA, `revenue`, FY2023, consolidated, BRL million).** `select_cvm` receives the `fundamentals_accounts_pit` and `cvm_capture_log` rows of each store, filtered `known_at <= as_of`. Mapping: `NotVisible { Captured }` → `not_visible_captured`; `NotVisible { PreCapture }` → `not_visible_pre_capture`.
- Filings: v1 `DT_RECEB 2024-03-28` → `known_at 2024-03-29T03:00:00Z`, value **1,000**; v2 `DT_RECEB 2024-08-15` → `2024-08-16T03:00:00Z`, value **950**; the FY2024 DFP v1 (`DT_RECEB 2025-03-27` → `2025-03-28T03:00:00Z`) carries a `PENÚLTIMO` (comparative) FY2023 row of **940**.
- **Store A.** DFP 2023 archive captured at `2024-03-25T12:00:00Z` (no ALFA filing yet), `2024-04-01` (v1) and `2024-08-19` (v2); DFP 2024 archive captured at `2025-03-31`.

  | `as_of` | `LATEST_KNOWN` | `FIRST_REPORTED` |
  |---|---|---|
  | `2024-03-29T02:59:59Z` | `not_visible_captured` | `not_visible_captured` |
  | `2024-06-28T21:00:00Z` | 1,000 | 1,000 |
  | `2024-09-02T21:00:00Z` | 950 | 1,000 |
  | `2025-04-01T21:00:00Z` | 940 (`source = comparative`) | 1,000 |

- **Store B.** The first capture of the DFP 2023 archive is on 2024-10-07, and that archive holds only v2.

  | `as_of` | Both modes |
  |---|---|
  | `2024-06-28T21:00:00Z` | `not_visible_pre_capture`, value null, **never 950** |
  | `2024-09-02T21:00:00Z` | 950 |

- **Store C.** v1 (captured 2024-04-01) and v3 (`DT_RECEB 2024-11-20` → `2024-11-21T03:00:00Z`, value 960, captured 2024-11-25) are stored; v2 was never captured.

  | `as_of` | `LATEST_KNOWN` | `FIRST_REPORTED` |
  |---|---|---|
  | `2024-09-02T21:00:00Z` | 1,000 (no flag of any kind) | 1,000 |
  | `2024-11-22T21:00:00Z` | 960 | 1,000 |

- **Pruning invariance.** Every result above is identical after deleting every row with `known_at > as_of` from every dataset (`cvm_capture_log` included).
- **SPEC-0035 additions.** *Comparative-only fallback:* a store holding only the FY2024 DFP v1 (its comparative FY2023 row 940) gives, at `2025-04-01T21:00:00Z`, 940 in **both** modes. *Tie order:* two own rows of v1 with equal `known_at` and `ingested_at` return the one with the smaller `row_sha256` on 100 shuffled input orders. *Future row:* passing a row with `known_at > as_of` raises `FutureRowInInput`.

**G-SEC (SYNTHETIC US CORP; 52/53-week years; restatement).** Same figures as ALFA in USD. FY2024 = 2023-10-01..2024-09-28 (364 days), FY2023 = 2022-09-25..2023-09-30 (371 days), FY2022 ends 2022-09-24; the FY2023 10-K (`known_at 2023-11-03T04:00:00Z`) holds the FY2023 and FY2022 facts. The FY2024 10-K filed 2024-11-01 ⇒ fixture `known_at` **2024-11-02T04:00:00Z** (SPEC-0010 A1 next-day branch, EDT) holds every FY2024 fact and the FY2023 comparatives (same values), `CommonStockSharesOutstanding` 100 at 2024-09-28. The MVE bar is session **2024-09-27** (`raw_ohlcv` row at `2024-09-27T00:00:00Z`, close 9.00), `bar_known_at` **2024-09-28T04:00:00Z** (G-BAR); `mve_figis = {"CIK:0009999901": {"common": "BBGSYNTH0K89"}}`. A 10-K/A filed 2025-01-15 (`known_at` 2025-01-16T05:00:00Z, EST) holds **only** `Revenues` FY2024 = 968.
`score_vintages(issuer, z1968, fiscal_period_end 2024-09-28, as_of 2025-02-01T00:00:00Z)` → **exactly two rows**: (`known_at` 2024-11-02T04:00:00Z, Z = 2.440519…) and (`known_at` 2025-01-16T05:00:00Z, Z = 2.420519… = previous − 0.02). The earlier breakpoints (FY2023 10-K, the 2024-09-27 bar) emit nothing because FY2024 `total_assets` does not resolve before 2024-11-02T04:00:00Z. `score_at(fiscal_period_end 2024-09-28, as_of 2024-12-31T00:00:00Z)` equals the first row on every column except `evaluated_as_of`; `score_at(fiscal_period_end 2024-09-28, as_of 2024-11-02T03:59:59Z)` has state `not_visible`. The Piotroski F-score stays 9 in both vintages (ΔTURN 0.968 − 0.888… > 0; GM 316.8/968 = 0.327… > 0.30) with different `vintage_id`s. Pairing: FY2023 end 2023-09-30 ∈ [2023-09-16, 2023-10-14].

**G-LIC (licence propagation; mirror parity).** The `licence.py` mirror equals `providers.toml` for `cvm_dados_abertos` (`attribution_required`, `share_alike = true`), `sec_edgar` (`allowed`, `false`), `b3_cotahist`, `brapi`, `eodhd`, `tiingo` (`personal_use`, `false`). Outputs: G-PIO and the Z′/Z″/EMS/Beneish rows of ALFA → `attribution_required`, `share_alike = "true"`; G-ALT `z1968` (uses a price) → `personal_use`, `"true"`; G-SEC Z′ without MVE → `allowed`, `"false"`; G-SEC `z1968` → `personal_use`, `"false"`; every breadth table → `personal_use`. A corporate-action row with `source_provider = 'unknown_x'` raises `UnknownProviderPolicy`.

**G-AD (universe `IDX:IBOV` over the SPEC-0029 E6 store, generation 1; members at these dates = E6 rows 1–4: `B16`, `D30`, `F44`, `G51`, PIT `2025-01-06T03:00:00Z`; governing snapshot S1, `Complete`).** `start 2025-01-07`, `end 2025-01-08`; sessions from members: 2025-01-06 (warmup), 2025-01-07 S1, 2025-01-08 S2. Raw closes 2025-01-06: B16 10, G51 20, D30 30, F44 40. S1: 10.5 / 19 / 31 / 39. S2: B16 10.5, G51 19.5, D30 15.60, F44 no bar. One `split` on `D30`, ratio 2/1, `ex_date 2025-01-08`, `known_at 2025-01-06T22:00:00Z`. Returns: B16 S1 +0.05, S2 0; G51 S1 −0.05, S2 +1/38; D30 S1 +1/30, S2 15.60 × 2 / 31 − 1 = +1/155; F44 S1 −0.025, S2 null. Volumes S1 (B16/G51/D30/F44): 1000/2000/500/1000; S2: 800/1500/1200/—.
S1: A = 2, D = 2, U = 0, net 0, AD line 0, RANA 0, UV 1500, DV 3000, **TRIN = 2.0**; value measure: UV = 26,000, DV = 77,000, **TRIN = 77/26 = 2.961538…**.
S2: A = 2, D = 0, U = 1, eligible 3/4, coverage 0.75 (`low_coverage`), net 2, AD line 2, RANA 1000, **TRIN null (`trin_undefined`)**.
Knowledge: at `as_of 2025-01-09T03:00:00Z` both rows exist, **S1 `known_at 2025-01-08T03:00:00Z`, S2 `known_at 2025-01-09T03:00:00Z`**. At `as_of 2025-01-08T20:00:00Z` (after the S2 close, before the next São Paulo day) and at `2025-01-09T02:59:59Z`, only the S1 row exists, with the same `known_at` and `vintage_id` as in the later run.
*G-AD-REV (revision of a prior session).* Add a `bonus` on `G51`, ratio 11/10, `ex_date 2025-01-07`, `known_at 2025-01-20T15:00:00Z`. At `as_of 2025-01-19T00:00:00Z` the output equals G-AD. At `as_of 2025-01-21T00:00:00Z`: G51 S1 return = 19 × 1.1 / 20 − 1 = 9/200 ⇒ **S1 A = 3, D = 1, net 2, AD line 2, RANA 500, TRIN = 3/(3500/1000) = 6/7**; S2 counts unchanged but **AD line 4**; **both rows have `known_at 2025-01-20T15:00:00Z`** and both `vintage_id`s differ from the 2025-01-19 run.

**G-MEM (parity with SPEC-0029 §4.11 E6 `members_at`, same store).** `membership.members_at` over the E6 Parquet rows: (2025-03-10, `as_of 2025-03-10T21:00:00Z`) → {B16, D30, F44, G51}, complete; (2025-05-04, `2025-05-04T15:00:00Z`) → governed by S1, complete; (2025-06-10, `2025-06-10T21:00:00Z`) → `BreadthUniverseIncomplete` with `unresolved_members:1:1000` when `allow_incomplete = False`, members {B16, D30, F44} when `True`; (2025-09-02, `2025-08-31T21:00:00Z`, allow) → governed by S2, flags `unresolved_members:1:1000`, `missing_expected_rebalance:2025-09`; generation 2 at `as_of 2025-10-02T21:00:00Z`, date 2025-06-10 → {B16, D30, F44, H68}, complete; with S2 deleted, (2025-06-10, `2025-06-10T21:00:00Z`, allow) → governed by S1, `missing_expected_rebalance:2025-05`. A `Preview` never governs or satisfies a rebalance month. Interval reads match E6 "Reads at three instants" (`G51` still open at `2025-05-02T15:00:00Z`; exactly one `H68` interval `[2025-05-05, open)` at `2025-10-02T21:00:00Z` in generation 2).

*G-MEM-TIE (member reduction, equal PIT).* In a copy of the E6 store, generation 1, the S1 member row of ordinal 4 (`ZZDD3`, 1,000 bp) is replaced by two rows under the same key, both `known_at 2025-01-06T03:00:00Z`: `verified`, `figi = BBGSYNTH0G51`, `identity_known_at 2025-01-02T12:00:00Z`; and `unresolved` (`ambiguous`), `figi` null, `identity_known_at 2025-01-03T12:00:00Z`. Both have PIT `2025-01-06T03:00:00Z`; the fixture builder asserts that the `verified` row has the smaller `row_sha256` (so a `PIT DESC, ingested_at DESC, row_sha256 ASC` order would pick it). Under the frozen order (`identity_known_at DESC NULLS LAST` second) the unresolved row wins: `members_at(IBOV, 2025-03-10, as_of 2025-03-10T21:00:00Z)` ⇒ `BreadthUniverseIncomplete` with `unresolved_members:1:1000` (`allow_incomplete = False`), members {B16, D30, F44} with `True`; identical on 100 shuffled row and file orders.
*G-MEM-GEN (generation atomicity, mirroring SPEC-0029's generation-atomicity fixture).* Start from the generation-1-only E6 store.
- (i) *Failed attempt.* Write generation 2's member and interval files with `ingested_at 2025-10-01T13:00:00Z`, plus one extra interval row in that attempt, `J73 [2025-03-03, open)`, `known_at 2025-10-01T12:00:00Z`, and leave a staging temp file (name not ending in `.parquet`) in `index_snapshots/year=0/`; no generation-2 snapshot file is published. Every G-MEM `members_at` result and every Q-MEMBERSHIP/Q-SNAPSHOTS row set over the G-MEM `(d, as_of)` grid, plus `as_of 2025-10-02T21:00:00Z`, is byte-identical to the generation-1-only store.
- (ii) *Retry.* Publish generation 2 (the E6 generation-2 rows, without the extra row) with `ingested_at 2025-10-01T14:00:00Z`, including its single snapshot file. At `as_of 2025-10-02T21:00:00Z`: no returned row has `ingested_at 2025-10-01T13:00:00Z`; `breadth("IDX:IBOV", start = end = 2025-03-10, allow_incomplete = True)` has `members = 4` and no panel row with `figi = BBGSYNTH0J73` and `is_member = true` (a `max(ingest_generation)` filter would return the orphan `J73` row and give `members = 5`); the G-MEM generation-2 results hold.
- (iii) *No published snapshot.* With member and interval files but no `*.parquet` under `index_snapshots/` (only the staging file, or no directory), `breadth("IDX:IBOV", …)` raises `DatasetUnavailable("index_snapshots")` and DuckDB is never opened (asserted by a spy on `duckdb.connect`).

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

---

## 5. Performance & RAM Budget

Fixture: deterministic synthetic store (seed `20261207`) generated in the test session: 500 CVM issuers × 15 DFP years × ~60 account rows × up to 3 versions (≈ 1.35 M rows); 300 SEC issuers × 15 years × 25 tags (≈ 110 k facts); 400 index members × 5,000 sessions (2 M panel rows). Warm worker, `numpy`/`pyarrow` only; medians of 5 runs; `pytest -m perf`.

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
- [ ] G-PIO, G-PIO-PARTIAL, G-PIO-SPLIT (a, b, c), G-ALT (incl. `mve_unavailable`), G-BEN (incl. the undefined variant) and G-SEC reproduce every value of §4.8 within `1e-12` absolute, every state, zone, `rating_equivalent`, `missing` list, flag, `known_at` and row count (G-PIO-SPLIT (b) and G-SEC: exactly two `score_vintages` rows).
- [ ] G-PIT: every outcome of SPEC-0029 E2 stores A, B and C, copied in §4.8, is reproduced by `select_cvm` in both modes, mapped to `not_visible_captured`/`not_visible_pre_capture`; store B at `2024-06-28T21:00:00Z` never returns 950 and returns 950 at `2024-09-02T21:00:00Z`; store C at `2024-09-02T21:00:00Z` returns 1,000 with an empty `flags` set; pruning invariance holds; the comparative-only fallback, the tie order and `FutureRowInInput` additions hold. No output column, flag or reason named `version_gap`, `not_yet_filed` or `gap_prior_version` exists (grep of `src/squant/scores` returns nothing).
- [ ] G-TIME and G-BAR (a) and (b) hold exactly; `bar_known_at` is never `00:00Z` of the session date; Q-MVE-BAR SQL text contains the bar bound `timestamp_ns <= ?` and the daily filter `timestamp_ns % 86400000000000 = 0`; no output metadata key contains `non_daily` (grep of `src/squant/scores` and `src/squant/breadth` returns nothing).
- [ ] Look-ahead and bitemporal consistency: with `random.Random(20261207)`, draw 200 instants `x` uniformly (ns resolution) in `[first row known_at, X]` for each of G-PIO-SPLIT (b), G-SEC, G-FIGI (a) and G-FIGI (b), and add every breakpoint `b` and `b − 1 ns`. For each `x`: no row of `scores` or `provenance` has a knowledge time later than `x`; every score row's `known_at` ≥ every `known_at` in its provenance rows; and `score_at(issuer, fiscal_period_end = F, as_of = x)` equals the last `score_vintages(issuer, fiscal_period_end = F, as_of = X)` row with `known_at <= x` on every column of `scores`, `components` and `provenance` except `evaluated_as_of` (§4.4.4). For `x` before the first row, `score_at` returns state `not_visible` and no vintage row has `known_at <= x`.
- [ ] Pruning invariance: for every G-* fixture and every `x` above, deleting from the store every row with knowledge time `> x` (facts, capture rows, share counts, `br_listing_pit` rows by PIT, events, and bars with `bar_known_at > x`) leaves `score_at(..., as_of = x)` byte-identical.
- [ ] `vintage_id` is identical across two runs and changes when any determining row (§4.2: input row, capture row behind a reason, share count, identity row, corporate-action event, MVE bar or close), mode, variant, `turnover_base` or `eq_offer_min_increase` changes; a CVM silent revision (same version, new `row_sha256`) changes it.
- [ ] `score_vintages` asserts `known_at == b` for every emitted row (§4.4.4), and the assertion never fires on any G-* fixture.
- [ ] A naive `as_of` or a missing `as_of` raises `ValueError`; with `squant._runtime.job.context` monkeypatched to a context whose ceiling is earlier than `as_of`, `ValueError("as_of beyond job ceiling")` is raised; with it returning `None` there is no ceiling and metadata `squant.job_ceiling = "none"`. Bare tickers and unpadded CIKs raise `NonCanonicalIdentifier`; a missing dataset directory **and** a directory holding only a staging temp file (no `*.parquet`) each raise `DatasetUnavailable` without opening DuckDB (spy on `duckdb.connect`; no empty result).
- [ ] Class → FIGI: G-FIGI (a)–(d) hold exactly, including both `score_vintages` rows of (a) and (b) with `known_at` `2025-05-10T12:00:00Z` and `2025-05-12T03:00:00Z`, their `determined_by_known_at`, `identities` and `class_figi_unavailable` details, and (c) on 100 shuffled orders; a `br_listing_pit` row whose `identity_known_at` is after `as_of` is not used; two verified FIGIs for one class yield `class_figi_ambiguous`; the `br_listing_pit` SQL text has no `resolution_state`, `figi`, `valid_from` or `valid_to` predicate; `entity_map` is never opened by M1 (asserted on the list of scanned paths).
- [ ] No kernel substitutes 0 or 1 for an unresolved input: a property test over 5,000 random `ScoreInputs` with random unresolved inputs shows every dependent component `defined = false` and every composite null unless all its terms are defined.
- [ ] CVM plan rule: a fixture with code `1.01` described `caixa e equivalentes de caixa` (financial plan) yields Altman and Beneish `not_applicable` (`plan_mismatch`) and Piotroski computed on the inputs that match. SEC SIC 6020 yields Altman/Beneish `not_applicable`.
- [ ] Sign rule: a CVM `3.04.01` value > 0 yields `sign_anomaly` and SGAI undefined; the CVM `depreciation` input always carries `dep_includes_amortization`.
- [ ] Tag consistency: when FY2023 has only `SalesRevenueNet` and FY2024 only `Revenues`, no ratio mixes them: the first tag present in both years is used, or the ratio is undefined.
- [ ] G-LIC holds for M1: the `scores/licence.py` mirror equals `providers.toml` field by field; outputs carry `sentinel.export_class`/`sentinel.share_alike` exactly as listed; no metadata key `sentinel.licence_class` exists.
- [ ] Output tables match the §4.4.5 schemas exactly (names, types, nullability).

**M2 — breadth**
- [ ] G-AD (both `as_of` runs), G-AD-REV, G-MCC (a, b, c), G-ZBT, G-PCT (incl. the gap variant), G-MEM, G-MEM-TIE (100 shuffled orders) and G-MEM-GEN (i)–(iii) reproduce every value of §4.8 within `1e-12` absolute, including nulls and the flags `low_coverage`, `trin_undefined`, `all_unchanged`, `no_data`, `pct_above_sma_3_no_qualified`, `nhnl_no_qualified`, `unresolved_members:1:1000`, `missing_expected_rebalance:<YYYY-MM>`.
- [ ] A session's row does not exist at any `as_of` before `bar_known_at` of that session (G-AD at `2025-01-08T20:00:00Z` and `2025-01-09T02:59:59Z`); G-TIME holds for `breadth/_time.py`.
- [ ] Revision: in G-AD-REV every row at or after the revised session has a new `vintage_id` and `known_at >= 2025-01-20T15:00:00Z`; rows before it (none in this fixture; a 3-session variant with the bonus on S2 checks S1) keep their `vintage_id` and `known_at`.
- [ ] Every row's `known_at` ≥ its own `input_known_at` values and ≥ the previous row's `known_at`; no row has `known_at > as_of`; two runs give identical `vintage_id`s; pruning invariance (delete every row with knowledge time `> as_of`, bars by `bar_known_at`, membership by PIT) leaves the output byte-identical.
- [ ] Classic and ratio-adjusted oscillators differ only in their input; `seed_session` is recorded in metadata; the summation index's first value equals the first oscillator value.
- [ ] Corporate actions: a split on session *d* with `known_at` before `as_of` produces no spurious decline (G-AD `D30`); the same split with `known_at` after `as_of` is not applied and `D30` counts as a decline.
- [ ] Membership: an interval row whose `identity_known_at` is after `as_of` is not used; a member added with PIT after `as_of` is not counted; a member removed later is counted before its removal (E6 `G51` at `2025-05-02T15:00:00Z`); a rows-of-an-older-generation fixture is ignored; a `FIGI:` list universe sets `static_universe` on every row. On the SQL text of all three `index_*` statements (Q-MEMBERSHIP, both Q-SNAPSHOTS statements): each contains the `GEN` CTE with its own `s.known_at <= ?` and `ORDER BY s.ingest_generation DESC, s.ingested_at DESC` `LIMIT 1`, the join `t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at`, and `t.known_at <= ?`; the member and interval statements also contain `t.identity_known_at IS NULL OR t.identity_known_at <= ?`; no statement contains `max(` applied to `ingest_generation`.
- [ ] `allow_incomplete = False` raises `BreadthUniverseIncomplete` on the first incomplete output session; `True` computes it with the flags.
- [ ] G-LIC holds for M2: the `breadth/licence.py` mirror equals `providers.toml`; every breadth table carries `sentinel.export_class = "personal_use"`.

**M3 — templates**
- [ ] `manifest.toml` lists exactly the nine ids of §4.5.2; each has a notebook file, at least one reference, the datasets and `LA-*` ids; `squant.strategies.lint` prints `STRATEGY_LINT_OK 9`.
- [ ] G-OLMAR, G-SIG and per-template kernel tests pass within `1e-12`; the OLMAR projection returns non-negative weights summing to 1 within `1e-12` on 1,000 random inputs (seed `20261207`).
- [ ] G-FILL holds exactly in `_timing` unit tests (every row's `decision_ts` and binding `F(d)`, `decisions_superseded = 1`, and the IBS fill and hold sequence). Each notebook runs end-to-end under the stubbed backtest on synthetic data and a synthetic calendar; the stub (§6) asserts, for every decision, `decision_ts = bar_known_at(d, zone)` and the exact fill session `F(d)` (for the G-FILL decisions, the G-FILL value), no shared fill session, no same-session fill, and that every data call received `as_of = decision_ts`. Cell (7) of `ibs_reversal` and `dual_thrust` renders the lag text of §4.5.2 and the badge `paper_lag_cs_35_11`.
- [ ] `piotroski_value` decides at the start of day 1 of the 5th month after each firm's fiscal year end (`decision_ts`, as in §4.5.1) and fills at the first session dated on or after day 2 of that month, and only from complete F-scores; `allocation_erc_minvar` estimates covariance on returns strictly before the decision date (assertion on the window's last date).

**All milestones (for the milestone being merged)**
- [ ] Every command of §6 for that milestone (its own block and the shared block, with `SPEC0035_M` set to it) exits with code `0`, and the literal outputs, including `SPEC0035_TZDATA_OK`, `SPEC0035_HYGIENE_OK <M>`, `SPEC0035_BOUNDARY_OK <M> <n>` and `SPEC0035_NO_DEPS_OK`, are recorded in `.sentinel/handoff.json`.
- [ ] The network-denial fixture is active in the milestone's test package and no test was skipped for network reasons; G-LIC does not skip when `providers.toml` is absent (it fails).
- [ ] Fixtures are synthetic only (issuer names contain `SINTETICA` or `SYNTHETIC`; FIGIs `BBGSYNTH…` with valid check digits; CNPJs in the SPEC-0029 synthetic range; CIK `0009999901`); no real vendor payload, real filing figure or paper text is committed.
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

---

## 9. Owner Questions (with recommendations)

1. **Q1 — TRIN volume measure.** Arms (1967) uses share volume; on B3, share counts are not comparable across issuers. *Recommendation:* keep `shares` as default (published definition) and offer `value` (close × quantity, flagged `approx`).
2. **Q2 — Earnings perimeter for Piotroski/Beneish.** Consolidated continuing-operations income including NCI (consistent with consolidated assets and CFO) vs. income attributable to the parent. *Recommendation:* consolidated incl. NCI, as specified.
3. **Q3 — EQ_OFFER materiality.** The paper says "did not issue common equity" and fixes no tolerance. *Recommendation:* strict default `0.0`; users may set a tolerance, which enters the `vintage_id`.
4. **Q4 — Altman variant choice.** *Recommendation:* always explicit; `recommend_altman_variant` only suggests (EMS for CVM issuers, Z for US manufacturers with MVE, Z″ otherwise).
5. **Q5 — Third-party names.** "Magic Formula", "McClellan Oscillator", "Arms Index". *Recommendation:* neutral titles in UI and manifest, originators credited in citations; confirm whether the owner wants a trademark check before any public release.
6. **Q6 — Licence posture for outputs.** Under the SPEC-0028 registry, every price provider (COTAHIST included) is `personal_use`, CVM is `attribution_required` with `share_alike = true` (ODbL), SEC is `allowed`. *Recommendation:* keep every output private now; before the nonprofit open-source release, publish code only; never publish score or breadth tables that touch prices or B3 membership (`personal_use`); CVM-only tables, if ever published, go out under ODbL with the CVM attribution.
7. **Q7 — Breadth price adjustment.** *Recommendation:* `split_adjusted` (cash dividends count as price changes, as in exchange net-change statistics); `total_return` as an option later.
8. **Q8 — Default vintage mode.** *Recommendation:* `LATEST_KNOWN`; `FIRST_REPORTED` for original-report research.
9. **Q9 — Beneish DEPI on CVM data.** CVM only offers depreciation with amortization (DVA 7.04.01). *Recommendation:* compute with flag `dep_includes_amortization`; alternatively omit Beneish for CVM issuers if the owner prefers strict fidelity.
10. **Q10 — Faber defaults.** *Recommendation:* L = 12 months, N = 3 labelled "Sentinel default" until PF-35-3 records the tested grid; switch defaults if the paper names a preferred setting.
11. **Q11 — Knowledge instant of a daily bar.** `raw_ohlcv` stores a daily bar at `00:00Z` of its trade date with no close instant. *Recommendation:* treat it as a date-only field (start of the next day in the exchange zone, §4.2). It is about 6–7 hours more conservative than the B3/NYSE close, so a score or breadth row appears the next morning rather than the same evening; adopting an official close instant would need a source that publishes one and an amendment (CS-35-10).
12. **Q12 — Ceiling outside a job.** *Recommendation:* no ceiling outside a SPEC-0009 job (tests, standalone notebooks), recorded as `squant.job_ceiling = "none"`; `as_of` stays mandatory. Alternative: refuse to run outside a job, which would block unit tests and offline notebooks.
13. **Q13 — Template execution lag until CS-35-11.** Under SPEC-0017's current fill rule, a daily decision at `bar_known_at(d)` fills two sessions after `d` on most days (§4.5.1), so `ibs_reversal` and `dual_thrust` are not replications of their sources. *Recommendation:* ship M3 with the lag stated and badged, raise CS-35-11 with SPEC-0017, and switch `_timing.fill_session` by amendment when it lands. Alternative: hold back the two daily-reversal templates until CS-35-11 lands (M3 would ship seven).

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
| §16 Z″ 2.60, EMS zones 4.35/5.85 | Not used (unconfirmed); Z″ distress < 1.10 only; EMS rating equivalent from Table 7. |
| §16 2.99 upper bound | Confirmed in later author material (storyblok, abi.org); original 1968 page: **Architect verifies (PF-35-3)**. |
| §16 preferred stock in MVE | BR: PN at market; US: book `PreferredStockValue` flagged. |
| §17 TATA form | Exhibit A1 cash-flow form scaled by TAₜ; prose inconsistency noted. |
| §17 D with amortization (CVM) | Kept with flag (Q9). |
| §17 AQI excludes securities? | Exhibit A1 formula used verbatim (PPE + CA only). |
| §14 account codes, banks/insurers | Code + description match; mismatch ⇒ `not_applicable` (PF-35-2 verifies literals). |
| §14 fiscal-year pairing | §4.3.5 date-window rule. |
| §12 tolerance for unchanged | 1e-9 relative float guard (not an economic threshold). |
| §12 eligibility | eligible = member with a valid return; coverage flag only. |
| §12 % above MA / new highs-lows warmup | Sentinel decision (§4.7.2): qualified = member with a full window of levels in an unbroken chain; no qualified member ⇒ null plus flag. |
| §12 bar timing / D-1 conventions | Sentinel decision (§4.2): a daily bar is a date-only field, knowable from the start of the next São Paulo (or New York) day. |
| §12 EMA seeding | SMA seed (StockCharts "first EMA calculation is a simple average"). |
| §12 TRIN volume (legacy used BRL value) | Default shares (Q1). |
| §12 session calendar | reference instrument or member union (CS-35-5). |
| §12 % positive 1M/3M, equal-weight index | Not included (no classic citation). |
| §12 Zweig smoothing | EMA per StockCharts/Arthur Hill citation; original Zweig (1986): **Architect verifies (PF-35-3)**. |
| §13 legacy own strategies and parameters (T1 variant, T2, T13) | Not ported. |
| §13 LEAN defaults (OLMAR ε = 1, w = 20; ERC 252; MV 63/2%) | Not used as paper parameters; OLMAR uses the paper's ε = 10, w = 5; ERC/min-var windows are labelled Sentinel defaults. |
| §13 T7/T8/T9 notebook vs library | Notebooks here; optimization delegated to SPEC-0017's library. |
| §13 BLL rule list, Faber grid | **Architect verifies (PF-35-3)**. |

## Appendix B — Inventory templates not taken, and why

| Inventory id | Reason |
|---|---|
| T2 value on Ibovespa | legacy terminal's own strategy with `[obs]` parameters; the B/M idea is covered by `piotroski_value` (paper sort) |
| T4 intraday FX reversal, T6 triangular arbitrage, T12 leveraged-ETF rebalancing | need licensed intraday bid/ask or minute bars; revisit when a BYOK intraday Spec exists |
| T11 penny-stock shorting | no peer-reviewed source; borrow availability and cost data absent |
| T13 B3 covered call | legacy own strategy with `[obs]` parameters; needs option chains (options Spec) |
| T14/T15 | merged into `trend_rules` |
| Lunchtime reversal | student thesis; intraday |
