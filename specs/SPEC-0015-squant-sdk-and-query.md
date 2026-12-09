# SPEC-0015: SQuant SDK & SQQ (SQuant Query) — Point-in-Time Universes, Field Catalog, Screening, Time Series & Host Wiring

- **Spec ID:** `SPEC-0015`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (Parallel — 3 Agents: SPEC-0012 ∥ SPEC-0014 ∥ SPEC-0015)` *(A1: delivered as milestones M1–M3, §8; M1 may start before SPEC-0009 merges)*
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Claude Opus 5.5 (clean context)`
- **Depends On:** `SPEC-0002`, `SPEC-0003`, `SPEC-0005`, `SPEC-0006`, `SPEC-0009`, `SPEC-0011` *(A1: M1 depends only on `SPEC-0002`/`SPEC-0003`/`SPEC-0006` contracts already on `main`; see §8)*
- **Target Subsystem(s):** `crates/sentinel-squant` (query compiler, field catalog, function registry, control plane, Wave 6 wiring), `python/squant` (SDK), `apps/desktop/src-tauri/src/squant` (host composition), `apps/desktop/src/ipc/squant` (typed client) *(A1 path)*
- **Branch / Worktree Convention:** `feat/spec-0015-squant-sdk-and-query` *(A1: one branch per milestone — `feat/spec-0015-m1-query-compiler`, `feat/spec-0015-m2-sdk-execution`, `feat/spec-0015-m3-host-wiring`)*
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md` §7, `crates/sentinel-squant/AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/research/2026-12-08-bquant-feature-inventory.md` §6.2, §7 *(A1 input: parity gap analysis)*

> **Amendment A1 (2026-12-08, Architect — human-owner decisions: SQQ name, query-language parity, zero look-ahead; Tech Lead governance fixes; milestone slicing):**
> - **Name (binding, human owner):** the language is **SQQ** (SQuant Query). The owner first asked for "SSQL", then rejected it because it reads as SQL, and approved **SQQ**. The file extension stays `.sqq`, the entrypoint stays `sq.query(...)`, the Rust module stays `sentinel_squant::query` (§4.1). No Bloomberg product or query-language names are used for our features, functions, stages or docs; the parity work below uses our own vocabulary.
> - **Parity additions (binding, human owner: "Create those"):** closes the gaps of the research inventory §7 with precise grammar, typing, PIT rules, error codes and criteria: (a) explicit reduction axis `ts.*` / `xs.*` plus generic `rolling(...)` (§4.6.4); (b) per-field parameters, `as_of`-anchored relative dates, magnitude suffixes, `in`/`between`, string/date/math functions, metadata accessors (§4.6.2, §4.6.5); (c) `group by` stage with one row per group and `let` bindings usable inside `screen(...)` (§4.6.3, §4.6.6); (d) absolute fiscal references, period ranges, calendarisation, blended/forward periods and the `est.*` namespace over the optional `estimates_pit` dataset (§4.6.7); (e) universes `holdings`, `portfolio`, `peers`, `all`, `listing`, `primary` (§4.6.8); (f) pair statistics and the `of(...)` benchmark lookup (§4.6.4, §4.6.9); plus an `options` output stage (§4.6.10) and the machine-readable function registry `squant.functions.v1` served by the new control op `catalog.functions` (§4.5.2, §4.9).
> - **Zero look-ahead (binding, human owner, non-negotiable):** every A1 construct states its `pit rolling` and `pit fixed` semantics (§4.7.1); relative dates resolve against `as_of`, never the wall clock (`today`/`now` are a typed error); estimates, holdings, peers and portfolios filter by `known_at`. New look-ahead tests (f)–(j) cover estimate revisions, holdings changes and the deletion-invariance property (§7).
> - **`Cargo.lock` (Tech Lead):** the lockfile change IS committed in the same PR as the dependency change, limited to the packages that dependency change introduces, and the PR body shows the lock diff. `Cargo.lock` leaves the "do not commit" hygiene note and the Protected paths of this Spec. This is the only existing acceptance line that changes meaning (§7).
> - **Desktop paths (Tech Lead):** the planned `apps/desktop/src/squant/ipc/**` would trip `apps/desktop/src/__tests__/static-invariants.test.ts` (only `src/ipc/` and `src/widgets/` are exempt) and would not be found by `apps/desktop/src/registry/bootstrap.ts` (it discovers only `../ipc/index.ts`, `../widgets/index.ts` and `../widgets/*/index.ts`). Resolved here without loosening the invariant test: the typed client moves to `apps/desktop/src/ipc/squant/**`, SQuant widgets live under the `apps/desktop/src/widgets/squant/**` pack (found by the existing `../widgets/*/index.ts` glob, so no glob is added), and the only remaining `bootstrap.ts` change is the `.*` dot-command fallback (§2, §4.2, §4.10).
> - **Downstream path map (for the separate SPEC-0016/0017/0018 amendments; this Spec edits none of them):**
>
>   | Old path (pre-A1) | New path (A1) | Owner |
>   |---|---|---|
>   | `apps/desktop/src/squant/ipc/**` | `apps/desktop/src/ipc/squant/**` | SPEC-0015 |
>   | `apps/desktop/src/squant/index.ts` | `apps/desktop/src/widgets/squant/index.ts` | SPEC-0016 |
>   | `apps/desktop/src/squant/studio/**` | `apps/desktop/src/widgets/squant/studio/**` | SPEC-0016 |
>   | `apps/desktop/src/squant/apps/**` (incl. `contracts.ts`, `workers/`) | `apps/desktop/src/widgets/squant/apps/**` | SPEC-0016 |
>   | `apps/desktop/src/squant/shared/**` | `apps/desktop/src/widgets/squant/shared/**` | SPEC-0016 |
>   | `apps/desktop/src/squant/analytics/**` (incl. `renderers.ts`, `registration.ts`) | `apps/desktop/src/widgets/squant/analytics/**` | SPEC-0017 |
>   | `apps/desktop/src/squant/assistant/**` | `apps/desktop/src/widgets/squant/assistant/**` | SPEC-0018 |
>
>   The relative layout under the pack root is unchanged, so SPEC-0016's `./*/registration.ts` and `../analytics/renderers.ts` globs keep working verbatim. Imports of the client become `../../ipc/squant` (from `widgets/squant/*`). Files under `src/widgets/**` are excluded from `static-invariants.test.ts` and are "policed by their own specs", so SPEC-0016/0017/0018 must carry their own token/no-`<table>`/no-`console.log` checks for the pack.
> - **Notebook engine:** Marimo is being replaced by embedded Jupyter through a separate SPEC-0009/0016 amendment. Here only the Marimo mentions change: the CSP note now says "loopback notebook views" (the loopback `frame-src` itself is kept, §4.9), *(A1-r1, I8: was "the host constructs the SPEC-0009 notebook manager")* the host constructs **no** notebook manager — SPEC-0016's `studio::register` is its only constructor (§4.9), and the `marimo` rows of §4.12 are marked superseded. The Jupyter licence audit is NOT written here.
> - **Cross-spec request absorbed:** X-06-A3-3 (SPEC-0006 A3) — the §4.3 PIT column of `raw_ohlcv` is `known_at_ns` (Int64 ns) instead of "bar close (market event)".
> - **Milestones:** §8 splits this Spec into M1 (pure-Rust compiler, catalog, function registry — no runtime coupling, may start before SPEC-0009 merges), M2 (Python SDK + worker execution, needs SPEC-0009) and M3 (desktop host + typed client). Every §7 criterion is tagged with its milestone.
> - Changed lines and sections are marked *(A1)*. No existing acceptance criterion is relaxed except the `Cargo.lock` hygiene line; the §7 licence-audit line follows the §4.12 supersession (owner notebook decision).
> - **Fix round 1 (2026-12-09, Architect — PR #66 review; changed passages marked *(A1-r1)*).** Applies the ADR-0002 §7 SPEC-0015 follow-ups in this PR: **I8** the desktop host constructs only `WorkerPool` and the router (§4.9); **I9** `ui` joins the lazy subpackage list (§4.2); **I10** `bqplot`, `bqscales`, `ipydatagrid` (+ `py2vega`, `gast`, `traittypes`) join the `viz` layer with licence rows (§4.12); the `nbformat` row is superseded by SPEC-0009's `core` layer; the stale `marimo.rs` name is replaced. **I14 / PR #64** the Studio iframe's CSP change is written as an exact, PROPOSED delta on top of SPEC-0020 A4 (§4.9). Nits: shared `uv.lock` ownership with SPEC-0009 and its serialization rule; the instant mapping of `sq.query(as_of=…)` (SPEC-0009 §4.3); the `est.eps` id clash with SPEC-0011 C1. **No M1 contract changes** (compiler, catalog, registry are untouched).
>
> **Parallel Worktree Hygiene:** Do NOT commit `docs/progress.*` inside this branch. *(A1)* `Cargo.lock` IS committed in the same PR as the `Cargo.toml` change that causes it, limited to the newly introduced packages (no version change of any pre-existing package), and the PR body pastes `git diff main -- Cargo.lock`. If `SPEC-0012`/`SPEC-0014` merge first, rebase and regenerate the lock delta so it again contains only this PR's packages. *(A1-r1)* `python/squant/pyproject.toml`, `uv.lock` and `license-allowlist.toml` are **shared with SPEC-0009** (which creates them in its M1 and adds the `jupyter` layer in its M2; this Spec adds the Wave 5–6 layers in M2). Serialization rule (same as SPEC-0009 §2): the files are never edited by two open branches at once; the second branch to merge rebases and regenerates `uv.lock`, and each PR's lock diff contains only its own packages.

---

## 1. Goal

Give Sentinel SQuant a complete, point-in-time-correct programmatic data layer over Sentinel's own normalized local datasets: a named query language — **SQQ** (SQuant Query) *(A1)* — with a Python entrypoint `sq.query(...)`, a fluent Python builder, a typed **field catalog** and a machine-readable **function registry** *(A1)*, **universes** (explicit IDs, point-in-time index membership, screens, watchlists, saved universes, holdings, portfolios, peers, screenable reference universes, set algebra) *(A1)*, explicit-axis **time-series** (`ts.*`) and **cross-sectional** (`xs.*`) functions *(A1)*, grouped output *(A1)*, fundamentals and consensus estimates with fiscal-period parameters *(A1)*, and mandatory `as_of` / adjustment semantics (Rule **D3**) compiled by a pure Rust compiler into parameterized, partition-pruned DuckDB SQL executed read-only inside SPEC-0009 workers with Arrow end-to-end (Rules **S3/D4**). This Spec also composes the SQuant runtime into the desktop host (lazy `WorkerPool`, host services, two typed Tauri commands plus an event channel) and pre-wires every Rust, Python and TypeScript extension point so Wave 6 (`SPEC-0016`, `SPEC-0017`, `SPEC-0018`) never edits `Cargo.toml`, `lib.rs`, `pyproject.toml`, `uv.lock`, `src-tauri/**` or `registry/**`.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0012` (`crates/sentinel-llm/**`) and `SPEC-0014` (`crates/sentinel-mcp/**`); the three boundaries are disjoint. *(A1)* Each milestone PR touches only its own subset of this list (§8).

### Authorized Paths (Closed List)
- `crates/sentinel-squant/Cargo.toml` *(new dependencies of §4.2 + `[[bench]]` entries)*
- `Cargo.lock` *(A1 — narrow: only entries for packages newly introduced by this Spec's `Cargo.toml` changes, committed in the same PR; no version change of any pre-existing package)*
- `crates/sentinel-squant/build.rs` *(new — Wave 6 conditional-module cfgs, §4.2)*
- `crates/sentinel-squant/src/lib.rs` *(ONLY `pub mod query; pub mod catalog; pub mod control;` and the cfg-gated Wave 6 module declarations of §4.2)*
- `crates/sentinel-squant/src/query/**`
- `crates/sentinel-squant/src/catalog/**` *(including embedded `fields.toml` and, A1, the function registry `functions.rs`)*
- `crates/sentinel-squant/src/control/**`
- `crates/sentinel-squant/tests/query_*.rs`, `crates/sentinel-squant/tests/catalog_*.rs`, `crates/sentinel-squant/tests/control_*.rs`, `crates/sentinel-squant/tests/fixtures/query/**`
- `crates/sentinel-squant/benches/query_bench.rs`
- `crates/sentinel-squant/benches/studio_bench.rs`, `crates/sentinel-squant/benches/backtest_bench.rs` *(compiling placeholder stubs ONLY — ownership passes to `SPEC-0016` / `SPEC-0017`)*
- `python/squant/pyproject.toml`, `python/squant/uv.lock`, `python/squant/license-allowlist.toml`
- `python/squant/src/squant/__init__.py`
- `python/squant/src/squant/query/**`, `python/squant/src/squant/universe/**`, `python/squant/src/squant/fields/**`, `python/squant/src/squant/entities/**`
- `python/squant/tests/query/**`
- `apps/desktop/src-tauri/src/squant/**` *(new — host composition root for SQuant)*
- `apps/desktop/src-tauri/src/lib.rs` *(narrow: `mod squant;`, the setup hook and registration of the commands of §4.9)*
- `apps/desktop/src-tauri/Cargo.toml` *(narrow: ONLY the `sentinel-squant` dependency entry, if a feature flag is needed)*
- `apps/desktop/src-tauri/src/ipc_error.rs` *(the single `src-tauri` module that defines `IpcError`; narrow: at most one new variant `Squant { code: String, message: String }`)*
- `apps/desktop/src-tauri/tauri.conf.json` *(narrow: CSP `frame-src http://127.0.0.1:*` for loopback notebook views; nothing else)* *(A1 wording; A1-r1: only the exact delta of §4.9, and only after it is signed off)*
- `apps/desktop/src-tauri/tests/squant_*.rs`
- `apps/desktop/src/ipc/bindings.ts` *(regenerated by `tauri-specta` only — no hand edits)*
- `apps/desktop/src/ipc/squant/**` *(A1 — new typed `SquantClient`; replaces the pre-A1 `apps/desktop/src/squant/ipc/**`)*
- `apps/desktop/src/registry/bootstrap.ts` *(A1 — narrow: ONLY the `.*` dot-command fallback in `findWidget`, §4.10; the existing `import.meta.glob` lines stay byte-identical)*
- `apps/desktop/src/__tests__/squant-bootstrap.test.ts` *(new)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY — Wave 6) *(A1 paths)*
- `crates/sentinel-squant/src/studio/**`, `python/squant/src/squant/{studio,apps,ui}/**` *(A1-r1: `ui`)*, `apps/desktop/src/widgets/squant/index.ts`, `apps/desktop/src/widgets/squant/{studio,apps,shared}/**` — `SPEC-0016`
- `crates/sentinel-squant/src/analytics/**`, `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**`, `apps/desktop/src/widgets/squant/analytics/**` — `SPEC-0017`
- `crates/sentinel-squant/src/assistant/**`, `python/squant/src/squant/ai/**`, `apps/desktop/src/widgets/squant/assistant/**` — `SPEC-0018`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `deny.toml`, `rust-toolchain.toml` *(A1: `Cargo.lock` moved to Authorized, narrow)*
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `crates/sentinel-extract/**`
- SPEC-0009 files of `crates/sentinel-squant/src/**` (`pool.rs`, `uv_env.rs`, `jobs.rs`, `host_services.rs`, `egress.rs`, `shm_bridge.rs`, `src/jupyter/**` *(A1-r1; was `marimo.rs`)*, `dot_widgets.rs`, `scratch.rs`) and `python/squant/src/squant/_runtime/**` — consumed, never edited
- `apps/desktop/src/{shell,command-bar,styles,telemetry,widgets}/**`, `apps/desktop/src/main.*`, `apps/desktop/package.json`, `apps/desktop/tsconfig.json`
- *(A1)* `apps/desktop/src/ipc/**` other than `ipc/bindings.ts` (regenerated) and `ipc/squant/**` — in particular `ipc/index.ts` (SPEC-0006) does NOT re-export the SQuant client; `apps/desktop/src/__tests__/static-invariants.test.ts` is unchanged
- `tools/**`, `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Writing production datasets. This Spec only READS the datasets of §4.3; the writers of the optional datasets (`fundamentals_pit`, `entity_map`, `index_membership_pit`, and *(A1)* `estimates_pit`, `holdings_pit`, `peers`) are owned by storage/ingestion Specs (SPEC-0029 drafts the first three; the A1 three have no writer Spec yet). Missing optional datasets yield `DatasetUnavailable`, never fabricated data.
- Projects, notebooks UI, app publishing, scheduling (`SPEC-0016`); backtesting, portfolio/risk/optimization, visualization, portfolio file formats (`SPEC-0017`, `SPEC-0024`); AI assistant (`SPEC-0018`).
- Any network access from the query layer; vendor fetches stay in `sentinel-providers` (Rule **S1**).
- Executing SQQ in the Tauri/host process. Execution happens only inside SPEC-0009 workers (single execution path); the host compiles.
- Intraday/tick queries over QuestDB, options analytics (`OMON`/`OVD`), real-time DataHub subscriptions inside queries.
- Trading calendars per exchange (weekday calendar only; see §4.6 and gaps).
- *(A1)* Broker-level estimates, estimate ratings, segment data, issuer-debt/option/futures chain and curve universes, country universes, technical-indicator (`ta.*`) fields, user-defined fields (`user.*`), saved queries as functions, regular expressions, and a `having` stage. Their namespaces (`ta`, `user`, `seg`, `own`, `esg`, `rating`) are reserved in the catalog and fail `UnknownFunction`/`DatasetUnavailable` until a later amendment.

---

## 4. Contracts & Types

`sentinel-squant` keeps its S1 position (depends ONLY on `sentinel-core`; zero `sentinel-storage`, `sentinel-providers`, `tauri`, HTTP clients, DB drivers). The query compiler is pure: no I/O, no DuckDB crate, no clock access *(A1)*, deterministic output for identical input. Rules **S2** (no `.unwrap()`/`.expect()`/`println!`/`dbg!`, no lock across `.await`), **S3/D4**, **S5**, **D1**, **D3**, **D5** apply.

### 4.1 Naming: "SQQ" *(A1)*

- The language is named **SQQ** (short for *SQuant Query*); saved query files use the extension **`.sqq`**; the Python entrypoint is **`sq.query(...)`**; the Rust module is `sentinel_squant::query`. "SQQ" is the short name everywhere (docs, errors, `explain` headers, function registry, UI panels such as the SQQ Builder and SQQ Reference of SPEC-0016).
- Justification: (1) it binds the language to our product name (SQuant), so users and agents recognise it as SQuant's, and it matches the `.sqq` extension; (2) it avoids "SQL" — "SSQL" was rejected by the owner because it reads as SQL, which would be actively confusing since SQQ compiles *to* SQL and `sq.explain()` prints both; (3) it uses no Bloomberg product or query-language name and a different, pipeline-shaped syntax (§4.6); (4) `sq.query` mirrors the `sq.macro`/`sq.prices` accessor family of SPEC-0009.

### 4.2 Zero-Conflict Wiring for Wave 6

1. **`build.rs`** (writes with `std::io::Write`, never `println!`): emits `cargo::rustc-check-cfg=cfg(squant_has_studio)`, `cfg(squant_has_analytics)`, `cfg(squant_has_assistant)`; `cargo::rerun-if-changed=src/{studio,analytics,assistant}/mod.rs`; and `cargo::rustc-cfg=squant_has_<x>` iff `src/<x>/mod.rs` exists.
2. **`src/lib.rs`:** `#[cfg(squant_has_studio)] pub mod studio;` (same for `analytics`, `assistant`).
3. **Frozen Wave 6 registration signature:** each Wave 6 module exposes
   ```rust
   pub fn register(router: &mut crate::control::ControlRouter, pool: &crate::WorkerPool, cfg: &crate::control::SquantHostConfig) -> Result<(), crate::SQuantError>;
   ```
   and `control::build_router(...)` calls it under the matching `cfg`. Wave 6 adds ops, host services and event topics only through this function.
4. **`Cargo.toml` pre-declared dependencies** (each MUST pass the unchanged `deny.toml`; if one cannot, omit it and record it in handoff `open_risks`): `serde`, `serde_json`, `toml` (MIT/Apache-2.0), `sha2` (MIT/Apache-2.0), `hex` (MIT/Apache-2.0), `jiff` 1.x, `arrow-array`/`arrow-schema`/`arrow-ipc` 60, `tokio`, `tracing`, `thiserror`; for `SPEC-0016`: `croner` (MIT, cron parsing), `zip` (MIT, bundles — `deflate` only, no `aes-crypto`/`bzip2`/`zstd` features), `ed25519-dalek` (BSD-3-Clause, bundle signatures), `rand` (MIT/Apache-2.0), `gix` (MIT OR Apache-2.0, `default-features = false`, local object/ref/index/commit/status features only, **no** network transport features). Dev: `criterion` (MIT/Apache-2.0), `tempfile` (MIT/Apache-2.0). *(A1)* M1 adds only `serde`, `serde_json`, `toml`, `sha2`, `hex`, `jiff`, `arrow-schema`, `thiserror` and the dev deps; M2 adds the rest (§8). Each PR commits its own `Cargo.lock` delta.
5. **Bench targets:** `[[bench]]` `query_bench`, `studio_bench`, `backtest_bench` (all `harness = false`); the latter two are compiling Criterion no-op stubs handed to `SPEC-0016`/`SPEC-0017`.
6. **Python:** `python/squant/pyproject.toml` declares every pre-installed layer for Waves 5–6 as optional-dependency groups (§4.12) so Wave 6 never edits `pyproject.toml`/`uv.lock`. `squant/__init__.py` resolves `studio`, `apps`, `ui` *(A1-r1, SPEC-0016 M3)*, `backtest`, `portfolio`, `risk`, `factors`, `viz`, `ai` lazily via module `__getattr__` (`importlib.import_module`); an absent subpackage raises `AttributeError("squant.<name> is not available in this build")`.
7. *(A1)* **Desktop:** Wave 6 widgets register through the `apps/desktop/src/widgets/squant/index.ts` pack (SPEC-0016), discovered by the existing `import.meta.glob("../widgets/*/index.ts", { eager: true })`; this Spec adds no glob and creates nothing under `src/widgets/**`. The typed client lives at `apps/desktop/src/ipc/squant/index.ts` and is imported directly by the pack.

### 4.3 Dataset Read Contract (`src/catalog/datasets.rs`)

Workers read the production store exclusively through SPEC-0009's read-only handles (`SENTINEL_PARQUET_ROOT`, `SENTINEL_READONLY_DUCKDB`). Hive layout from `sentinel_core::parquet_partition_path` (`asset_class=<AC>/region=<R>/year=<Y>`):

| Dataset | Path under `<parquet_root>` | Key columns (as written by `sentinel-storage`) | PIT column | Status |
|---|---|---|---|---|
| `raw_ohlcv` | `raw_ohlcv/**/*.parquet` | `figi`, `timestamp_ns`, `open`,`high`,`low`,`close`,`volume` | `known_at_ns` (Int64 ns, `sentinel_core::bar_known_at_ns`; SPEC-0006 A3) *(A1, X-06-A3-3)* | exists (SPEC-0003) |
| `corporate_actions` | `corporate_actions/**/*.parquet` | `figi`,`kind`,`ex_date`,`record_date`,`pay_date`,`ratio_numerator`,`ratio_denominator`,`cash_amount`,`currency`,`source_provider` | `known_at` (Int64 ns) | exists |
| `macro_pit_vintages` | `macro_pit_vintages/**/*.parquet` | core `macro_pit_arrow_schema()` | `known_at`, `realtime_end` | exists |
| `extracted_kpis` | `extracted_kpis/**/*.parquet` | `entity`,`metric`,`value`,`unit`,`source_file_hash`,`literal_quote`,`page_number`,`document_uri`,`review_status` | **none yet** | exists, not PIT-safe |
| `fundamentals_pit` | `fundamentals_pit/**/*.parquet` | `open_data_id`,`metric`,`period_end` (Date32),`fiscal_period` (`FY`/`Q1`..`Q4`),`fiscal_year`,`value`,`unit`,`currency`,`vintage_id`,`source_provider` | `known_at` | **optional — no writer yet** |
| `entity_map` | `entity_map/**/*.parquet` | `figi`,`open_data_id`,`lei`,`isin`,`mic`,`asset_class`,`country`,`currency`,`sector`,`name`,`valid_from`,`valid_to` | `known_at` | **optional — no writer yet** |
| `index_membership_pit` | `index_membership_pit/**/*.parquet` | `index_id`,`figi`,`valid_from`,`valid_to` | `known_at` | **optional — no writer yet** |
| `estimates_pit` *(A1)* | `estimates_pit/**/*.parquet` | `open_data_id` (nullable), `figi` (nullable; at least one non-null), `metric`, `fiscal_year` (Int32), `fiscal_period` (`FY`/`Q1`..`Q4`/`NONE` for horizon metrics), `period_end` (Date32, nullable for `NONE`), `source` (`consensus`/`guidance`), `mean`, `median`, `high`, `low` (F64, nullable), `count` (Int64), `std` (F64, nullable), `unit`, `currency` (nullable), `vintage_id`, `source_provider` | `known_at` (Int64 ns; one row = one consensus snapshot) | **optional — no writer yet** |
| `holdings_pit` *(A1)* | `holdings_pit/**/*.parquet` | `holder_id` (OpenDataId of the fund/entity), `figi`, `report_date` (Date32 — the date the positions refer to), `quantity`, `weight`, `market_value` (F64, nullable), `currency` (nullable), `vintage_id`, `source_provider` | `known_at` (Int64 ns; disclosure publication time per Rule D3) | **optional — no writer yet** |
| `peers` *(A1)* | `peers/**/*.parquet` | `figi`, `peer_figi`, `scheme` (Utf8, provider-curated scheme id), `rank` (Int32, nullable), `valid_from`, `valid_to` (nullable), `source_provider` | `known_at` | **optional — no writer yet** |
| `portfolios` *(A1)* | *(not Parquet)* — materialised in the worker by `squant.portfolio` (SPEC-0017) / SPEC-0024 readers from the active project's `portfolios/**` files, as an Arrow input table | `portfolio`, `figi`, `quantity` (nullable), `weight` (nullable), `effective_date` (Date32: ledger `trade_date` or snapshot date) | `known_at` := `eval_ts(effective_date)` (§4.7); the files carry no revision history → every row has `_quality = 'unversioned_user_data'` | **optional — gated on `squant.portfolio` being importable (Wave 6)** |

- *(A1-r1, PR #64 note)* SPEC-0011 §4.8.4 (C1) defines UI **dataset ids** `est.eps` and `est.ratings` (Arrow responses served to `DES`, producer: a SPEC-0010 BYOK amendment). They are a different namespace from SQQ **field ids** `est.*` above, which read only the `estimates_pit` Parquet dataset. No Spec yet makes that SPEC-0010 producer also write `estimates_pit`; until one does, `est.*` stays `DatasetUnavailable` on a real store. The writer Spec that adds it MUST keep `known_at` = consensus publication time (Rule D3).
- `DatasetRegistry::probe(parquet_root)` (Python side) detects which datasets exist and their schema fingerprints; the compiler receives the probe result and fails fields/universes whose dataset is absent with `QueryError::DatasetUnavailable { dataset }`. *(A1)* The probe reports `portfolios` present iff `importlib.util.find_spec("squant.portfolio")` succeeds; this Spec never parses portfolio files itself.
- *(A1)* Readers accept a column **superset** of the key columns above (SPEC-0029 writes supersets of `fundamentals_pit`, `entity_map`, `index_membership_pit`). An entity-keyed dataset row with null `open_data_id` joins through its `figi` when present, else it is not visible (SPEC-0029 C6 keeps `open_data_id` null live).
- `kpi(...)` fields compile only when `extracted_kpis` carries a `known_at` column (feature-detected); otherwise `QueryError::FieldNotPointInTimeSafe { field }`. Default review filter is `human_verified` (Rule **D5**); `review="any"` must be explicit.

### 4.4 Canonical Identity (Rule D1, `src/catalog/entities.rs`, `python/squant/src/squant/entities/`)

- Instrument key is **FIGI**; entity key is **OpenDataId**; **LEI** is an entity attribute. Query literals are prefixed: `"FIGI:BBG000B9XRY4"`, `"LEI:529900T8BM49AURSDO55"`, `"ODI:<id>"`, `"IDX:<index_id>"`, and *(A1)* `"PORT:<portfolio name>"` (holdings/portfolio universes only). Literal bodies are validated with `sentinel_core::{Figi, Lei, OpenDataId}::parse` at compile time. Bare tickers are rejected with `QueryError::NonCanonicalIdentifier` (no silent ticker resolution inside queries).
- `sq.entities.resolve(text: str, *, as_of) -> pa.Table` maps tickers/ISINs/CNPJ/CIK to candidates from `entity_map` (`resolution_state` column: `verified` | `pending`); only `verified` rows may be used as literals by helper constructors. LEI/ODI literals expand to that entity's instruments valid at each evaluation date.
- *(A1)* MIC and currency literals in `listing(..., mic=)`, `all(mic=/currency=)` and per-field `currency=` are validated with `sentinel_core::{ExchangeMic, CurrencyCode}::parse`.

### 4.5 Field Catalog & Function Registry (`src/catalog/fields.toml` embedded via `include_str!`, `src/catalog/{fields,functions}.rs`)

#### 4.5.1 Fields

```rust
pub struct FieldDef {
    pub id: &'static str,              // e.g. "px.close", namespaced `^[a-z]+(\.[a-z0-9_]+)+$`
    pub dataset: DatasetId,
    pub value_type: ValueType,         // F64 | I64 | Bool | Utf8 | Date
    pub unit: &'static str,            // "price", "shares", "currency", "currency_per_share", "ratio", "pct", ...
    pub pit: PitSemantics,             // MarketEvent | Bitemporal | Reference | Derived
    pub adjustment_sensitive: bool,    // requires an explicit adjustment mode
    pub params: &'static [ParamDef],   // field-specific params, e.g. period, offset, fiscal, year_end, review, stat, source
    pub meta: &'static [MetaKind],     // (A1) legal metadata accessors: Date | KnownAt | PeriodEnd | VintageId | Currency
    pub period_model: PeriodModel,     // (A1) None | Actual | Estimate
    pub derivation: Option<&'static str>, // SQQ expression for derived fields
    pub doc: &'static str,
}
pub const CATALOG_VERSION: &str = "squant.fields.v1";
```

Initial catalog (all must have docs and fixture tests): `px.open|high|low|close|volume|turnover|return` · `ca.dividend_cash|split_ratio` · `macro(series_id, include_preliminary=false)` · `fa.revenue|ebit|ebitda|net_income|eps_diluted|total_assets|total_equity|total_debt|operating_cash_flow|capex|shares_outstanding` with params `period = FY|FQ|LTM` (default `LTM`), `offset = 0..-20`, `calendarize = false` *(A1: plus `fiscal`, `year_end` and offset ranges, §4.6.7)* · derived `mkt.market_cap`, `val.pe`, `val.pb`, `val.ev_ebitda`, `qual.roe`, `qual.net_debt_ebitda` · `ref.name|asset_class|country|mic|sector|currency|lei|open_data_id` · `fx.close(pair)` (CUR instruments resolved through `entity_map`; backs the `currency` stage, else `CurrencyConversionUnavailable`) · `kpi(metric, review="human_verified")`. `sq.fields.search(text)` and `sq.fields.describe(id)` expose the catalog.

*(A1)* Additions:
- `est.eps|revenue|ebitda|ebit|net_income|dps` (`period_model = Estimate`, dataset `estimates_pit`, params of §4.6.7) and `est.target_price` (horizon metric: `fiscal_period = 'NONE'`; params `stat`, `source = consensus` only; `period`/`offset`/`fiscal` → `E222`).
- `member.weight` (F64, `ratio`), `member.quantity` (F64, `shares`), `member.market_value` (F64, `currency`) — universe-carried attributes of `holdings`/`portfolio`; `member.rank` (I64) — of `peers(..., scheme = "curated:<id>")`. Legal only under §4.6.8 rules, else `E232`.
- **Common per-field parameters** accepted by every field in addition to its own `params`: `dates`, `freq`, `fill`, `currency` (only for `unit ∈ {currency, currency_per_share, price}`, else `E243`), `scale` (only for `unit ∈ {currency, shares}`, else `E237`). Semantics in §4.6.5.
- Catalog invariant (test): no field id ends in a segment equal to a `META` name (`date`, `known_at`, `period_end`, `vintage_id`, `currency`) except where the field id itself is complete without it (`ref.currency` is a field; `ref.currency.known_at` is field + accessor); field namespaces and function namespaces (`ts`, `xs`) are disjoint; reserved namespaces `ta`, `user`, `seg`, `own`, `esg`, `rating` contain no entries.

#### 4.5.2 Function Registry *(A1)* (`src/catalog/functions.rs`)

```rust
pub enum Axis { Time, CrossSection, Scalar, Lookup, Universe, Stage, OutputOption, Meta }
pub struct FnParamDef { pub name: &'static str, pub ty: ParamType, pub required: bool, pub default: Option<&'static str>, pub doc: &'static str }
pub struct FnExample { pub sqq: &'static str, pub doc: &'static str }
pub struct FunctionDef {
    pub name: &'static str,            // "ts.avg", "xs.zscore", "rolling", "of", "holdings", "group by", "options.nulls", ".known_at", "abs"
    pub namespace: &'static str,       // "ts" | "xs" | "scalar" | "string" | "date" | "lookup" | "universe" | "stage" | "option" | "meta"
    pub axis: Axis,
    pub params: &'static [FnParamDef],
    pub returns: ReturnType,           // F64 | I64 | Bool | Utf8 | Date | Timestamp | SameAsArg(usize) | Universe | Stage
    pub alias_of: Option<&'static str>,// e.g. "zscore" -> Some("xs.zscore")
    pub datasets: &'static [DatasetId],// datasets that gate it (empty = none)
    pub pit: &'static str,             // one-line PIT statement copied from §4.7.1
    pub doc: &'static str,
    pub examples: &'static [FnExample],
}
pub const FUNCTIONS_VERSION: &str = "squant.functions.v1";
pub fn functions() -> &'static [FunctionDef];
pub fn functions_registry_json() -> &'static str; // built once (OnceLock), deterministic
```

- **Single source of truth:** the type checker resolves every function, universe constructor, stage keyword, `options` key and metadata accessor *only* through `functions()`; the registry and the language cannot drift (bidirectional set-equality test).
- **JSON export `squant.functions.v1`** (serde, sorted by `name`, stable key order, UTF-8, ≤ 256 KiB):
  ```json
  { "version": "squant.functions.v1", "catalog_version": "squant.fields.v1",
    "entries": [ { "name": "ts.avg", "namespace": "ts", "axis": "time",
                   "params": [ {"name": "x", "type": "num", "required": true, "default": null, "doc": "…"},
                               {"name": "w", "type": "window", "required": true, "default": null, "doc": "…"},
                               {"name": "min_obs", "type": "int", "required": false, "default": "1", "doc": "…"} ],
                   "returns": "f64", "alias_of": null, "aliases": ["rolling_mean"], "datasets": [],
                   "pit": "…", "doc": "…", "examples": [ {"sqq": "ts.avg(px.close, 20B)", "doc": "…"} ] } ] }
  ```
  `aliases` is the inverse of `alias_of`, computed. Every example is a complete SQQ expression or query that compiles against the all-datasets-present probe fixture (test).
- **Consumers:** control op `catalog.functions` (§4.9) returns it verbatim; `sq.fn.registry()` returns it as a `dict`; SPEC-0016 SQQ Builder/Reference panels and SPEC-0018 assistant consume it through `squant_control("catalog.functions", {})` and MUST NOT hard-code function lists.
- `query_hash = SHA-256(canonical AST JSON ‖ CATALOG_VERSION ‖ FUNCTIONS_VERSION)` *(A1: registry version added)*.

### 4.6 SQQ Language (`src/query/{lexer,parser,ast,typeck}.rs`)

#### 4.6.1 Grammar *(A1: complete EBNF; replaces the pre-A1 summary)*

UTF-8, ≤ 16 KiB, case-sensitive keywords; whitespace (space, tab, CR, LF) separates tokens (`#` below marks EBNF annotations, not SQQ syntax).

```
query      := stage ("|" stage)*
stage      := "universe" uexpr
            | "let" IDENT "=" expr
            | "where" expr
            | "select" item ("," item)*
            | "group" "by" gkey ("," gkey)*                                        (A1)
            | "dates" drange ["freq" FREQ] ["fill" fill]
            | "as_of" TIMESTAMP ["pit" ("rolling" | "fixed")] ["adjust" ADJ] ["currency" STRING]
            | "order" expr ["asc" | "desc"]
            | "limit" INT
            | "shape" ("long" | "wide")
            | "options" opt ("," opt)*                                              (A1)

uexpr      := uterm (("+" | "&" | "-") uterm)*          # union | intersection | difference, left-assoc
uterm      := "ids" "(" STRING ("," STRING)* ")"
            | "members" "(" STRING ")"
            | "watchlist" "(" STRING ")"
            | "saved" "(" STRING ")"
            | "screen" "(" uexpr "," expr ")"
            | "holdings" "(" STRING ["," "at" "=" dbound] ")"                       (A1)
            | "portfolio" "(" STRING ")"                                            (A1)
            | "peers" "(" STRING ["," "scheme" "=" STRING] ")"                      (A1)
            | "all" "(" ukwarg ("," ukwarg)* ")"                                    (A1)
            | "listing" "(" uexpr "," "mic" "=" STRING ")"                          (A1)
            | "primary" "(" uexpr ")"                                               (A1)
            | "(" uexpr ")"
ukwarg     := ("asset_class" | "country" | "mic" | "currency" | "sector") "=" strset
strset     := STRING | "(" STRING ("," STRING)* ")"

item       := [IDENT "="] expr
gkey       := [IDENT "="] expr
opt        := "nulls" "=" ("keep" | "drop_empty_rows" | "drop_any")
            | "sort" "=" ("date_id" | "id_date")
            | "date_format" "=" ("date" | "timestamp")
            | "scale" "=" ("none" | "k" | "m" | "bn" | "tn")
            | "addcols" "=" ("none" | "meta")

expr       := orexpr
orexpr     := andexpr ("or" andexpr)*
andexpr    := notexpr ("and" notexpr)*
notexpr    := "not" notexpr | cmpexpr
cmpexpr    := addexpr [ cmpop addexpr
                      | ["not"] "in" "(" literal ("," literal)* ")"
                      | ["not"] "between" addexpr "and" addexpr ]                   (A1)
cmpop      := "==" | "!=" | "<" | "<=" | ">" | ">="
addexpr    := mulexpr (("+" | "-") mulexpr)*
mulexpr    := powexpr (("*" | "/") powexpr)*
powexpr    := unary ["^" powexpr]                                                   (A1, right-assoc)
unary      := "-" unary | postfix
postfix    := primary ["." META]                                                    (A1)
primary    := literal
            | qualname ["(" [arg ("," arg)*] ")"]      # field ref, field call, function call, let name or select alias
            | ENUM                                     # typed by its parameter position (FQ, LTM, BF1, M, ...)
            | "all"                                    # (A1) expanding window marker; only where a window is expected
            | "(" expr ")"
qualname   := IDENT ("." IDENT)*
arg        := expr
            | IDENT "=" pvalue
pvalue     := drange | dbound | fill | expr            # parser tries drange, dbound, fill, then expr
META       := "date" | "known_at" | "period_end" | "vintage_id" | "currency"         (A1)

literal    := NUMBER | STRING | "true" | "false" | "null"
            | DATE | TIMESTAMP | FISCAL | DURATION                                   (A1: null, FISCAL, DURATION)
drange     := dbound ".." dbound
            | FISCAL ".." FISCAL                                                     (A1)
            | SINT ".." SINT                                                         (A1, offset ranges)
dbound     := DATE | TIMESTAMP | ["+" | "-"] DURATION                               (A1, relative bound)
fill       := "none" | "prev" ["(" INT ")"]                                          (A1: bare prev)

NUMBER     := DIGITS ["." DIGITS] [("e" | "E") ["+" | "-"] DIGITS] [MAG]            (A1: MAG)
MAG        := "k" | "m" | "bn" | "tn"                  # ×1e3, ×1e6, ×1e9, ×1e12; no whitespace before MAG
DURATION   := DIGITS DUNIT                                                           (A1)
DUNIT      := "B" | "D" | "W" | "M" | "Q" | "Y"       # weekdays, calendar days, weeks, months, quarters, years
FISCAL     := YEAR "Q" ("1" | "2" | "3" | "4") | "FY" YEAR                           (A1)
YEAR       := DIGIT DIGIT DIGIT DIGIT
DATE       := YEAR "-" DIGIT DIGIT "-" DIGIT DIGIT
TIMESTAMP  := RFC 3339 date-time with "Z" or a numeric offset
INT        := DIGITS                      SINT := ["-" | "+"] DIGITS
STRING     := '"' (any char except '"' and '\', or '\"', '\\') * '"'
IDENT      := [a-z_][a-z0-9_]*  that is not a keyword
ENUM       := [A-Z][A-Z0-9_]*   that is not a DURATION or FISCAL      (A1)
FREQ       := "D" | "W" | "M" | "Q" | "Y"
ADJ        := "raw" | "split_adjusted" | "total_return"
```

- **Lexing rules (A1):** longest match; `\d{4}Q[1-4]` and `FY\d{4}` lex as `FISCAL`; `\d+[BDWMQY]` not followed by an identifier character lexes as `DURATION`; `\d+(\.\d+)?(e[+-]?\d+)?(k|m|bn|tn)` lexes as `NUMBER` with magnitude. Durations are **upper-case**, magnitudes **lower-case**: `5m` = 5,000,000 and `5M` = five months. Any other letter suffix on a number is `E122`. `today`, `now` and `nan` are reserved words: `today`/`now` fail `E321`, `nan` fails `E122` (use `null`).
- **Keywords (A1 complete list):** `universe let where select group by dates freq fill as_of pit rolling fixed adjust currency order asc desc limit shape long wide options and or not in between true false null none prev at scheme mic ids members watchlist saved screen holdings portfolio peers all listing primary` plus the `opt` and `ukwarg` names. In `qualname` position a keyword followed by `.` or `(` is read as a name segment (e.g. `ref.currency`, `xs.count`).
- **Contexts (A1):** the `dates` stage accepts only `DATE`/`TIMESTAMP`/relative bounds (`E124` for fiscal or integer ranges); `FISCAL` ranges are legal only in `fiscal =`, integer ranges only in `offset =`. Lower-case enum values (`median`, `consensus`, `std` as a `rolling` reducer, option values) are `IDENT`s resolved against the parameter's enum; an `ENUM` or a parameter-enum word outside a parameter position fails `E223`.
- **Name resolution (A1):** a bare `IDENT` is a `let` binding, or — in `order` only — a `select`/`group by` alias (a name that is both fails `E125`); a `qualname` resolves first to the longest matching catalog field id, then to a registry function; a trailing segment equal to a `META` name after a complete field id is a metadata accessor (`px.close.known_at`). Unknown names fail `E221` with up to three nearest registry/catalog names in the hint.

Example: `universe screen(members("IDX:IBOV"), mkt.market_cap > 1bn) | select close = px.close, roe_z = xs.zscore(qual.roe, by = ref.sector) | dates 2020-01-01..2024-12-31 freq M | as_of 2024-12-31T21:00:00Z adjust total_return` *(A1: `1bn` and `xs.` spelling; the pre-A1 spelling `1e9`/`zscore` remains valid)*.

- One canonical AST (`QueryAst`, serde JSON `"squant.query.ast.v1"`, stable key order) is produced by both the text parser and the Python builder. *(A1)* No `v1` AST predates A1, so A1 constructs are part of `v1`. Canonicalisation: alias names are replaced by their `alias_of` target; `rolling(x, w, R)` becomes the same node as `ts.R(x, w)`; `portfolio("n")` becomes `holdings("PORT:n")`; `NTM` becomes `BF1`; `calendarize = true` becomes `year_end = "12-31"`; magnitudes are folded to plain F64; relative dates are kept **unresolved** in the AST (resolved values go to `CompiledQuery.params`), so the hash depends on the `as_of` stage, not on a resolved calendar.

#### 4.6.2 Literals, Relative Dates & Date Arithmetic *(A1)*

- **Relative bounds** resolve **once, at compile time, against the UTC calendar date of `as_of`** (`A = date(as_of)`), never against the wall clock: `-nD` = `A − n days`; `-nW` = `A − 7n days`; `-nM` = `A − n months`, `-nQ` = `A − 3n months`, `-nY` = `A − 12n months` (each clamped to the last day of the target month: 2024-03-31 `-1M` = 2024-02-29); `-nB` = the n-th weekday strictly before `A` (`0B` = `A` if a weekday, else the previous weekday); `0D` = `A`. A resolved bound after `A` (any `+` bound other than `+0`) fails `E320`. Resolved dates are shown by `explain`.
- **Per-date knowledge cut-off is unchanged:** a range ending at `A` still contributes to evaluation date `d` only values known at `eval_ts(d)` (rolling) or `as_of` (fixed) (§4.7), so a range that extends past `d` never leaks.
- **Absolute dates** in per-field `dates=` and `holdings(at=)` after `A` fail `E323` (the stage-level `dates` keeps the pre-A1 clamp `eval_ts(d) = min(as_of, …)`).
- **Date arithmetic:** `Date ± DURATION` (calendar rules above; `B` steps weekdays) → `Date`; `Date − Date` is not an operator (use `days_between`).
- **Comparison:** `x in (a, b, …)` / `x not in (…)` — all literals must share `x`'s type (`E236`); null `x` → null. `x between lo and hi` ≡ `x >= lo and x <= hi` (inclusive); inside `between` the first `and` binds to `between`.
- `null` is a typed-on-use literal; `if_else(c, a, null)` is the masking idiom.

#### 4.6.3 Stage Semantics & Evaluation Order *(A1)*

- `universe`, `dates`, `as_of`, `group by`, `order`, `limit`, `shape`, `options` appear at most once (`E120`); `let`, `where` (AND-combined) and `select` (concatenated) may repeat. Textual order is free; evaluation order is fixed: `as_of` → `dates` → `let` → `universe` (including `screen` predicates) → `where` → `group by` → `select` → `order` → `limit` → `shape` → `options`.
- **`let` (macro semantics):** a binding is an inlined expression, not a materialised value. It may be used in `screen(...)` predicates, `where`, `select`, `group by`, `order`, and other `let`s. Inside `screen(base, pred)`, every `xs.*` in `pred` (inlined bindings included) ranges over `base`'s members at that date; in `where`/`select` it ranges over the final universe. Cycles fail `E233`. `explain` prints the expanded form.
- **`order` / `limit`** apply **per evaluation date** (clarified by A1; true for grouped and ungrouped queries).
- **Output rows** (long shape): key columns `date` then `figi` (ungrouped) or the group keys (grouped, §4.6.6), then items in `select` order, then `_quality`. Items evaluated on different calendars (per-field `dates`/`freq`, §4.6.5) produce rows on the union of their dates; an item is null on dates outside its own calendar (no implicit fill).

#### 4.6.4 Functions & Reduction Axis *(A1: replaces the pre-A1 function list)*

Every function below is listed in the registry with the axis shown. `num` = F64 or I64 (I64 promoted to F64 where noted); `w` = window = `DURATION` or `all` (expanding from the earliest scanned date); `n` = positive `INT` (steps of the item's evaluation calendar).

**Time axis (`ts.*`, per instrument along time).** Window reducers evaluate their argument on the **base weekday calendar** over the trailing window `(d − w, d]` (or the last `n` weekdays for `nB`), skip nulls, and produce one value per (instrument, evaluation date `d`). Default `min_obs`: 2 for `std`, `var`, `corr`, `cov`, `beta`, `alpha`, `rsq`; 3 for `skew`; 4 for `kurt`; 1 otherwise; fewer non-null observations → null.

| Function | Signature → returns | Definition |
|---|---|---|
| `ts.avg`, `ts.sum`, `ts.min`, `ts.max`, `ts.median` | `(x: num, w [, min_obs: int])` → F64 | mean, sum, min, max, median (midpoint of two middles) |
| `ts.std`, `ts.var` | `(x: num, w [, min_obs])` → F64 | sample (ddof = 1) |
| `ts.skew`, `ts.kurt` | `(x: num, w [, min_obs])` → F64 | adjusted Fisher–Pearson skewness; excess kurtosis (pandas `skew`/`kurt` definitions) |
| `ts.quantile` | `(x: num, q: f64 ∈ [0,1], w [, min_obs])` → F64 | linear interpolation (pandas/NumPy default) |
| `ts.first`, `ts.last` | `(x: any, w)` → same as `x` | first / last non-null observation in window |
| `ts.count` | `(x: any, w)` → I64 | non-null count |
| `ts.product` | `(x: num, w [, min_obs])` → F64 | product |
| `ts.cagr` | `(x: num, w [, min_obs])` → F64 | `(last/first)^(365.25/days) − 1`, `days` = days between the first and last non-null observation dates; null if `first ≤ 0` or `days = 0` |
| `ts.cumsum`, `ts.cumprod`, `ts.cummax`, `ts.cummin` | `(x: num)` → F64 | expanding from the item's first evaluation date |
| `ts.lag` | `(x: any, n)` → same | value `n` evaluation steps earlier |
| `ts.diff`, `ts.pct_change` | `(x: num [, n = 1])` → F64 | `x − lag(x, n)`; `x / lag(x, n) − 1` |
| `ts.ret` | `(n [, x = px.close])` → F64 | price return over `n` steps under the query adjustment (adjustment-sensitive) |
| `ts.cumret` | `([x = px.return])` → F64 | `Π(1 + x) − 1` expanding from the first evaluation date |
| `ts.ewm` | `(x: num, halflife: int)` → F64 | exponentially weighted mean over evaluation steps, `adjust = true` (pandas) |
| `ts.corr`, `ts.cov` | `(x: num, y: num, w [, min_obs])` → F64 | Pearson correlation; sample covariance; pairwise-complete observations |
| `ts.beta`, `ts.alpha`, `ts.rsq` | `(y: num, x: num, w [, min_obs])` → F64 | OLS of `y = α + β·x` on pairwise-complete observations: slope, intercept (per observation period, not annualised), R² |
| `rolling` | `(x: num, w, R [, min_obs])` → F64 | generic spelling; `R ∈ {avg, sum, min, max, median, std, var, skew, kurt, first, last, count, product, cagr}`; canonicalised to `ts.R(x, w)` |

**Cross-section axis (`xs.*`, per evaluation date across the current universe, optional `by = key` or `by = (key, …)`).**

| Function | Signature → returns | Kind / definition |
|---|---|---|
| `xs.rank` | `(x: num [, by])` → F64 | transform; ascending, ties = average, 1-based (pandas `rank(method="average")`) |
| `xs.pct_rank` | `(x: num [, by])` → F64 | transform; pandas `rank(pct=True)` |
| `xs.zscore`, `xs.demean` | `(x: num [, by])` → F64 | transform; `(x − mean)/std` (ddof = 1); `x − mean` |
| `xs.winsorize` | `(x: num, p: f64 ∈ (0, 0.5) [, by])` → F64 | transform; clip at the `p` and `1 − p` quantiles (linear) |
| `xs.bucket` | `(x: num, n: int ≥ 2 [, by])` → I64 | transform; equal-count buckets `1..n` (pandas `qcut` codes + 1) |
| `xs.neutralize` | `(x: num, by)` → F64 | transform; residual of `x` on group dummies (`by` required) |
| `xs.top`, `xs.bottom` | `(x: num, n: int [, by])` → Bool | transform; true for the `n` largest / smallest (ties broken by FIGI ascending) |
| `xs.avg`, `xs.sum`, `xs.median`, `xs.min`, `xs.max`, `xs.std`, `xs.var`, `xs.skew`, `xs.kurt` | `(x: num [, by])` → F64 | aggregate (same estimators as `ts.*`) |
| `xs.count` | `(x: any [, by])` → I64 | aggregate; non-null count |
| `xs.quantile` | `(x: num, q: f64 ∈ [0,1] [, by])` → F64 | aggregate |
| `xs.wavg` | `(x: num, w: num [, by])` → F64 | aggregate; `Σwx / Σw` over rows where both non-null |
| `xs.corr`, `xs.cov` | `(x: num, y: num [, by])` → F64 | aggregate; across instruments at the date |

Aggregates **broadcast** (each row receives its group's value) in ungrouped queries and **collapse** to one row per group under `group by` (§4.6.6). Nesting across axes is legal and evaluated inside-out (`ts.avg(xs.zscore(x), 20B)`: daily z-score, then time mean; `xs.zscore(ts.last(x, 5B))`).

**Lookup axis:** `of(id: STRING, x)` — §4.6.9.

**Scalar (element-wise).** Math: `abs`, `sign`, `sqrt`, `exp`, `log` (natural), `log10`, `ceil`, `floor`, `round(x [, digits = 0])` (half away from zero), `mod(a, b)` (sign of dividend), `pow(a, b)` (≡ `^`), `clip(x, lo, hi)`, `least(a, b, …)`, `greatest(a, b, …)`. Null handling: `coalesce(a, b, …)`, `if_else(cond, a, b)` (`a`/`b` may be `null`), `is_null(x)`. String (no regex): `lower(s)`, `upper(s)`, `len(s)` → I64, `contains(s, sub)`, `starts_with(s, p)`, `ends_with(s, p)` → Bool, `concat(a, b, …)` → Utf8. Date: `year(d)`, `quarter(d)`, `month(d)`, `day(d)`, `weekday(d)` (1 = Monday … 7 = Sunday) → I64, `days_between(a, b)` → I64 (`b − a`), `eval_date()` → Date (the evaluation date `d`).

**Un-namespaced names — final decision (A1):** the pre-A1 names are **kept permanently as aliases (not deprecated) only where they denote exactly one axis**, and are canonicalised to the namespaced form in the AST (identical `query_hash`):
`lag→ts.lag`, `diff→ts.diff`, `pct_change→ts.pct_change`, `ret→ts.ret`, `cumret→ts.cumret`, `ewm→ts.ewm`, `rolling_mean(x, n)→ts.avg(x, nB)`, `rolling_std→ts.std`, `rolling_sum→ts.sum`, `rolling_min→ts.min`, `rolling_max→ts.max` (all with `nB`), `rank→xs.rank`, `pct_rank→xs.pct_rank`, `zscore→xs.zscore`, `demean→xs.demean`, `winsorize→xs.winsorize`, `bucket→xs.bucket`, `neutralize→xs.neutralize`.
The pre-A1 bare aggregates **`avg`, `sum`, `median`, `count`, `min`, `max`, `wavg` are axis-ambiguous and are rejected** with `E220 AmbiguousReductionAxis`, whose hint names both spellings (e.g. `ts.avg(x, <window>)` or `xs.avg(x)`). Rule: a bare name is accepted iff the registry gives it exactly one `alias_of`. *(This replaces the pre-A1 bare aggregate form; it is a grammar change, not a relaxed criterion.)*

#### 4.6.5 Per-Field Parameters & Metadata Accessors *(A1)*

- **Override rule:** a field call `f(p = v, …)` overrides the query-level `dates`/`freq`/`fill` stage and the `as_of … currency` option **for that item only**; field-specific params (`period`, `offset`, `fiscal`, `year_end`, `review`, `stat`, `source`) are as in §4.5/§4.6.7. Unknown params `E222`, wrong value types `E223`, repeated params `E125`.
- `dates = drange | dbound` — the item's own evaluation dates (a single bound = one date); `freq = FREQ` — samples the item on its own calendar inside its dates; `fill = none | prev | prev(n)` — carry the last non-null value forward up to `n` evaluation steps (bare `prev` ≡ `prev(260)`), rows filled are flagged in `_quality` (`filled`); `currency = "ISO"` — converts with `fx.close` at the value's observation date as known by the same cut-off (else `CurrencyConversionUnavailable`); `scale = k|m|bn|tn` — divides by 1e3/1e6/1e9/1e12 and records `squant.scale` in that column's Arrow field metadata (presentation only).
- **Inside a `ts.*` reducer**, an argument's own `dates` bounds the observations available to the window; its `freq` is ignored (reducers always use the base weekday calendar; `explain` notes it).
- **Metadata accessors** `x.META` apply only to a field reference (with or without params), never to an arbitrary expression (`E231`), and only if the field lists that `MetaKind` (`E231`): `.date` (Date — observation date of the supplying row), `.known_at` (Timestamp ns UTC — `known_at`/`known_at_ns` of the supplying row), `.period_end` (Date — `Actual`/`Estimate` fields), `.vintage_id` (Utf8 — bitemporal datasets), `.currency` (Utf8 — fields with a currency). The accessor returns the metadata of **the same row that supplied the value at `d`** (after `fill`), so `.known_at ≤ eval_ts(d)` (rolling) / `≤ as_of` (fixed) by construction.

#### 4.6.6 Grouped Output (`group by`) *(A1)*

- `group by k1 [, k2 …]` collapses each evaluation date's universe (after `where`) to **one row per distinct key tuple per date**. Keys must be `Utf8`, `I64`, `Bool` or `Date` (`E225`; bucket F64 values with `xs.bucket` or `round`). A null key forms its own group. ≤ 8 keys.
- Every `select` item of a grouped query must be an `xs.*` aggregate (possibly of transforms, `xs.avg(xs.zscore(x))`), a constant, or a key alias (`E224`); aggregates inside a grouped query take no `by=` (`E241`). `order` may reference keys and items. `shape wide` with `group by` fails `E226`.
- Output columns: `date`, then key columns (alias, else the canonical expression text), then items, then `_quality`. No `figi` column.

#### 4.6.7 Fiscal Periods, Calendarisation & Estimates *(A1)*

- **Actuals (`fa.*`):** `period = FY | FQ | LTM` (default `LTM`); exactly one of `offset = SINT | SINT..SINT` (`0` = latest period known at `d`, negative = earlier; range ≤ 40 periods; `offset > 0` → `E322`) or `fiscal = FISCAL | FISCAL..FISCAL` (absolute issuer-labelled period; `2023Q3` requires `period = FQ`, `FY2022` requires `period = FY`, else `E223`; both given → `E230`). `period = NTM|BF1|BF2` on `fa.*` → `E229`.
- **Multi-period output:** an `offset`/`fiscal` range returns **one row per period** with extra key columns `fiscal_year` (I64), `fiscal_period` (Utf8) and `period_end` (Date) after `figi`. Requires `shape long` (`E227`). All multi-period items of one query must have the same period spec (`E228`); a multi-period item inside a `ts.*`/`xs.*` argument fails `E244`. Periods not yet reported at `d` appear with a null value and `_quality = 'not_yet_reported'` (never fabricated).
- **Calendarisation:** `year_end = "fiscal" | "MM-DD"` (default `"fiscal"`; pre-A1 `calendarize = true` ≡ `"12-31"`). A calendarised year `Y` ending `MM-DD` = sum of the four fiscal quarters whose `period_end` falls in `(Y−1-MM-DD, Y-MM-DD]` for flow metrics, the last quarter with `period_end ≤ Y-MM-DD` for stock metrics; fewer quarters → null with `_quality = 'calendarize_insufficient'`. Labels become `FY<Y>` on the calendar basis.
- **Estimates (`est.*`, dataset `estimates_pit`, optional):** params `stat = mean | median | high | low | count | std` (default `mean`), `source = consensus | guidance` (default `consensus`), `period = FY | FQ | NTM | BF1 | BF2` (default `FY`; `NTM` ≡ `BF1`), exactly one of `offset = INT | INT..INT` (forward index, `1..5` for `FY`, `1..8` for `FQ`; `≤ 0` → `E223`) or `fiscal = FISCAL | range`, plus the common params.
  - **FY1/FQ1 at `d`:** the earliest period of the requested kind that has an `estimates_pit` row known by the cut-off and **no** `fundamentals_pit` actual known by the cut-off; if `fundamentals_pit` is absent, the earliest with `period_end ≥ d`, flagged `_quality = 'fy1_period_end_rule'`. `offset = k` = the k-th such period.
  - **Blended `BFn`:** `w = clamp(days(period_end(FYn) − d) / 365, 0, 1)`; `BFn = w·FYn + (1 − w)·FY(n+1)`. Only `stat ∈ {mean, median}` (`E242`); a missing component → null, `_quality = 'blend_incomplete'`.
  - Value = the chosen `stat` column of the **latest snapshot** per (entity, metric, fiscal_year, fiscal_period, source) known by the cut-off. Revision series are ordinary `ts.*` over the field (`ts.pct_change(est.eps(offset = 1), 3)`).
  - No row is ever synthesised; `stat = count` of an absent snapshot is null, not 0.

#### 4.6.8 Universes *(A1 additions)*

Membership is evaluated per evaluation date (pre-A1 rule); every new universe is dataset-gated (`DatasetUnavailable { dataset }` when absent) and limited to 20,000 members per date at run time (`E420 UniverseTooLarge`, hint: add `screen(...)` or narrow `all(...)` kwargs).

| Constructor | Dataset | Members at `d` | Carried attributes |
|---|---|---|---|
| `holdings("ODI:<holder>" [, at = dbound])` | `holdings_pit` | positions of the disclosure with the greatest `report_date ≤ (at ?? d)` among rows visible at the cut-off (latest `vintage_id` per `report_date`) | `member.weight` (given `weight`, else `market_value / Σ market_value` of that disclosure, else null with `_quality = 'weight_unavailable'`), `member.quantity`, `member.market_value` |
| `holdings("PORT:<name>" [, at = dbound])` ≡ `portfolio("<name>")` (no `at`) | `portfolios` | positions in force at `(at ?? d)`: ledger cumulative quantity ≠ 0 (or model snapshot rows) with `effective_date ≤` that date | `member.weight` (snapshot weight, else `quantity·px.close(raw)` share of the total), `member.quantity`; rows carry `_quality = 'unversioned_user_data'` |
| `peers("FIGI:<anchor>" [, scheme = "sector"])` | `entity_map` | instruments with the anchor's `sector` and `asset_class` as known at the cut-off, anchor excluded; null anchor sector → empty | — |
| `peers("FIGI:<anchor>", scheme = "curated:<id>")` | `peers` | `peer_figi` rows for the anchor and scheme `<id>` valid at `d` | `member.rank` |
| `all(asset_class = …, country = …, mic = …, currency = …, sector = …)` (≥ 1 kwarg) | `entity_map` | instruments valid at `d` whose attributes match every kwarg (value or set) | — |
| `listing(u, mic = "<MIC>")` | `entity_map` | for each member of `u`: instruments sharing its non-null `open_data_id`, valid at `d`, listed on `mic`; a member with null `open_data_id` is kept iff its own `mic` matches | — |
| `primary(u)` | `entity_map`, `raw_ohlcv` | per `open_data_id`, the instrument with the highest median `px.turnover` over the 63 weekdays ending `d` (ties: FIGI ascending); members with null `open_data_id` map to themselves | — |

- A holder literal other than `ODI:`/`PORT:` fails `E240`; `at` after `as_of` fails `E320`/`E323`.
- `member.*` is legal only when the query's top-level `uexpr` is a single `holdings`/`portfolio`/`peers` term, optionally wrapped in `screen(...)` (`E232` otherwise, including after set operations); the output of such a query always includes `weight` (holdings/portfolio) after `figi`.
- `listing`/`primary` currently act as identity mappings in production because SPEC-0029 C6 keeps `open_data_id` null until SPEC-0025 CS-10; `explain` reports the number of unmapped members.

#### 4.6.9 Benchmark Lookup *(A1)*

- `of(id, x)` evaluates `x` for the single instrument `id` (a `"FIGI:…"` literal; anything else `E235`) at each evaluation date and broadcasts the value to every row of that date. `x` may contain `ts.*` and scalar functions but no `xs.*` (`E238`) and no `member.*` (`E232`). The looked-up instrument need not be in the universe. ≤ 16 distinct `of` instruments per query.
- The name `of` is used instead of `ref(...)` because `ref.*` is already the reference-data field namespace.
- Typical: `ts.beta(px.return, of("FIGI:<BENCH>", px.return), 252B)`.

#### 4.6.10 Output Options (`options` stage) *(A1)*

Presentation only — no effect on values, PIT or `data_fingerprint`; part of the AST and `query_hash`.

- `nulls = keep` (default) | `drop_empty_rows` (drop rows where every item is null) | `drop_any`.
- `sort = date_id` (default: date, then FIGI or group keys, ascending) | `id_date`. With an `order` stage, rows are date-major and ordered by `order` within each date; `sort = id_date` together with `order` fails `E239`.
- `date_format = date` (default, `date` column Date32) | `timestamp` (`date` column = `eval_ts(d)` as Timestamp ns UTC).
- `scale = none` (default) | `k | m | bn | tn` — applied to every item that is a bare field reference with `unit ∈ {currency, shares}` and no per-field `scale`; other items untouched.
- `addcols = none` (default) | `meta` — for each bare field item `name`, adds every legal metadata accessor as `name__date`, `name__known_at`, `name__period_end`, `name__vintage_id`, `name__currency` (Rule **D5** provenance).

#### 4.6.11 Reference Queries *(A1: 12 parity queries added to the 12 pre-A1 reference queries)*

`<A>`, `<BENCH>` and `<FUND>` are bound to synthetic identifiers in `tests/fixtures/query/ids.toml`; `T` = `2026-12-04T21:00:00Z`.

- **Q13** `universe screen(members("IDX:IBOV"), z > 2) | let z = xs.zscore(ts.last(px.close, 5B), by = ref.sector) | select z, pe = val.pe | as_of T adjust split_adjusted`
- **Q14** `universe members("IDX:IBOV") | select eps = fa.eps_diluted(period = FQ, offset = -8..0) | as_of T | shape long`
- **Q15** `universe ids("FIGI:<A>") | select rev = fa.revenue(period = FY, fiscal = FY2019..FY2023, year_end = "12-31"), filed = fa.revenue(period = FY, fiscal = FY2019..FY2023, year_end = "12-31").known_at | as_of T`
- **Q16** `universe members("IDX:IBOV") | select eps_ntm = est.eps(period = NTM, stat = median), rev3 = ts.pct_change(est.eps(period = FY, offset = 1), 3) | dates -12M..0D freq M | as_of T`
- **Q17** `universe holdings("ODI:<FUND>") | group by ref.sector | select w = xs.sum(member.weight), n = xs.count(member.weight) | dates -1Y..0D freq Q | as_of T`
- **Q18** `universe portfolio("core_br") | select q = member.quantity, close_usd = px.close(currency = "USD", fill = prev) | as_of T adjust raw`
- **Q19** `universe peers("FIGI:<A>", scheme = "sector") & all(country = "BR", asset_class = "equity") | select mcap = mkt.market_cap(currency = "USD", scale = bn) | order mcap desc | limit 10 | as_of T adjust raw`
- **Q20** `universe primary(members("IDX:IBOV")) | select b = ts.beta(px.return, of("FIGI:<BENCH>", px.return), 252B), r2 = ts.rsq(px.return, of("FIGI:<BENCH>", px.return), 252B) | dates -3Y..0D freq M | as_of T adjust total_return`
- **Q21** `universe members("IDX:IBOV") | select vol = rolling(px.return, 63B, std), c = ts.corr(px.return, of("FIGI:<BENCH>", px.return), 126B), sk = ts.skew(px.return, 1Y), q05 = ts.quantile(px.return, 0.05, 1Y) | dates -2Y..0D freq M | as_of T adjust total_return`
- **Q22** `universe screen(all(asset_class = "equity", country = ("BR", "US")), mkt.market_cap(currency = "USD") between 2bn and 10bn and ref.currency in ("BRL", "USD") and contains(lower(ref.name), "energia")) | select name = ref.name, cap = mkt.market_cap(currency = "USD") | options nulls = drop_any, scale = m | as_of T adjust raw`
- **Q23** `universe members("IDX:IBOV") | group by s = ref.sector, b = xs.bucket(mkt.market_cap, 5) | select pe_med = xs.median(val.pe), pe_q90 = xs.quantile(val.pe, 0.9), n = xs.count(val.pe) | dates -1Y..0D freq Q | as_of T adjust raw`
- **Q24** `universe members("IDX:IBOV") | select c = px.close(dates = -1M..0D, fill = prev), c_known = px.close.known_at, eps_v = fa.eps_diluted(period = FY).vintage_id, y = year(eval_date()), up = ts.last(px.close, 5B) / ts.first(px.close, 5B) - 1 | options addcols = meta, date_format = timestamp | as_of T adjust split_adjusted`

#### 4.6.12 Limits & Error Codes

- Limits (compile-time `QueryError::QueryTooLarge`): ≤ 64 select items, ≤ 32 `let` bindings, ≤ 20,000 universe instruments, estimated output ≤ 50,000,000 cells. *(A1)* Also: ≤ 8 group keys; ≤ 16 arguments per call; ≤ 12 named params per field call; ≤ 1,000 literals per `in` list; string literals ≤ 256 bytes; windows ≤ `30Y` / `7830B`; period ranges ≤ 40 periods; ≤ 16 distinct `of` instruments; `let`-expanded AST ≤ 20,000 nodes and depth ≤ 64. Multi-period items multiply the row estimate by the period count. `QueryTooLarge` and `E420` carry a rewrite hint (add `group by`, `limit`, a narrower `screen`, or a shorter `dates`).
- Errors carry byte span + stable code (`E1xx` syntax, `E2xx` type, `E3xx` PIT, `E4xx` dataset/resource) for UI and AI-assistant consumption, and *(A1)* an optional `hint: String` (≤ 512 bytes, no literal values — Rule S5). *(A1)* Code allocation: pre-A1 variants use `E100–E119`, `E200–E219`, `E300–E319` (`E301`–`E303` fixed in §4.7), `E400–E419`; A1 variants use `E120–E139`, `E220–E259`, `E320–E339`, `E420–E439`. Codes are never reused or renumbered.

| Code | Variant *(A1)* | Trigger |
|---|---|---|
| `E120` | `DuplicateStage` | a single-occurrence stage repeated |
| `E121` | `InvalidDuration` | zero/oversized duration, `B` where calendar units required, or vice versa |
| `E122` | `InvalidNumericLiteral` | unknown magnitude suffix, `nan` |
| `E123` | `InvalidFiscalLiteral` | `2023Q5`, `FY99` |
| `E124` | `InvalidRange` | mixed bound kinds, `lo > hi` |
| `E125` | `DuplicateParameter` | same param/option twice |
| `E126` | `InvalidOption` | unknown `options` key or value |
| `E220` | `AmbiguousReductionAxis` | bare `avg`/`sum`/`median`/`count`/`min`/`max`/`wavg` |
| `E221` | `UnknownFunction` | name absent from catalog/registry (hint: nearest names) |
| `E222` | `UnknownParameter` | param not declared for the field/function |
| `E223` | `ParameterTypeMismatch` | wrong value kind (e.g. `fiscal = 2023Q3` with `period = FY`, `offset = 0` on `est.*`) |
| `E224` | `NonAggregateInGroup` | non-aggregate item under `group by` |
| `E225` | `InvalidGroupKey` | F64 or Timestamp key |
| `E226` | `GroupShapeUnsupported` | `group by` with `shape wide` |
| `E227` | `MultiPeriodRequiresLong` | period range with `shape wide` |
| `E228` | `IncompatiblePeriodSets` | two multi-period items with different specs |
| `E229` | `PeriodRequiresEstimates` | `NTM`/`BF1`/`BF2` on an `Actual` field |
| `E230` | `ConflictingPeriodParams` | `offset` and `fiscal` together |
| `E231` | `MetaNotApplicable` | accessor on an expression or a field lacking that `MetaKind` |
| `E232` | `MemberAttributeUnavailable` | `member.*` without a single carrying universe, or inside `of` |
| `E233` | `LetCycle` | cyclic `let` bindings |
| `E234` | `InvalidWindow` | window on a cumulative/series transform, or `all` where not allowed |
| `E235` | `LookupRequiresInstrument` | `of` id not a `FIGI:` literal |
| `E236` | `InListTypeMismatch` | mixed or mismatched `in` literal types |
| `E237` | `ScaleNotApplicable` | `scale` on a unit other than currency/shares |
| `E238` | `CrossSectionInsideLookup` | `xs.*` inside `of` |
| `E239` | `SortConflictsWithOrder` | `sort = id_date` with `order` |
| `E240` | `InvalidHolderId` | `holdings` literal not `ODI:`/`PORT:` |
| `E241` | `ByInsideGroup` | `by=` on an aggregate under `group by` |
| `E242` | `BlendedStatUnsupported` | blended period with `stat ∉ {mean, median}` |
| `E243` | `CurrencyNotApplicable` | per-field `currency` on a non-monetary field |
| `E244` | `MultiPeriodNotAllowedHere` | period range inside a function argument |
| `E320` | `RelativeDateAfterAsOf` | a relative bound resolves after `date(as_of)` |
| `E321` | `WallClockForbidden` | `today`, `now` |
| `E322` | `ForwardOffsetOnActuals` | `offset > 0` on `fa.*` |
| `E323` | `DateAfterAsOf` | absolute per-field `dates` bound or `holdings(at=)` after `date(as_of)` |
| `E420` | `UniverseTooLarge` | > 20,000 members at an evaluation date (run time) |

### 4.7 Point-in-Time Semantics (Rule D3, `src/query/pit.rs`)

- **`as_of` is mandatory.** Text without an `as_of` stage and without the `as_of=` kwarg fails `E301`; if both are given they must be equal (`E302`). `as_of` must not exceed the running job's `as_of_ceiling` (SPEC-0009 §4.6).
- **Adjustment is mandatory** whenever any `adjustment_sensitive` field is used (`E303`), mirroring `sq.prices`.
- **Evaluation calendar:** weekday calendar from `dates`/`freq` (`M` = last weekday of month, etc.); `eval_ts(d) = min(as_of, d + 1 day 00:00:00Z − 1 ns)`. The planner materialises the calendar as an Arrow input table (`date`, `eval_ts_ns`).
- **`pit rolling` (default):** every value at date `d` uses only rows with `known_at <= eval_ts(d)` (fundamentals: latest `vintage` per period filed by then; macro: SPEC-0003 PIT predicate; corporate actions: announced and gone ex by then; membership/entity: valid at `d` and known by then; *(A1)* OHLCV: `known_at_ns <= eval_ts(d)`). Price **levels** at `d` are therefore as-traded at `d`; return-type fields (`px.return`, `ts.ret`, `ts.cumret`) apply the requested adjustment mode event-by-event.
- **`pit fixed`:** all rows filtered by `known_at <= as_of`; adjustment-sensitive series are back-adjusted relative to `as_of` (chart view). `fixed` can never return rows known after `as_of`.
- **Adjustment parity:** SQL factor schedules MUST reproduce `sentinel_core::build_adjustment_schedule` / `compute_adjusted_ohlcv` (visibility, ex-date UTC convention, split vs total-return factors) — verified by a parity test.
- Fundamentals `LTM` = sum of last four fiscal quarters known by `eval_ts(d)`, falling back to the latest `FY` only when quarters are unavailable (flagged in a `_quality` column).
- *(A1)* **No clock:** `src/query/**` and `src/catalog/**` never read the system clock; the only time anchors are `as_of` and the evaluation calendar.

#### 4.7.1 PIT Semantics of A1 Constructs *(A1)*

"Cut-off" = `eval_ts(d)` under `pit rolling`, `as_of` under `pit fixed`. **Invariant for every row:** no value, membership, weight, metadata or `_quality` flag at `d` depends on a row with `known_at` (or `known_at_ns`) greater than the cut-off.

| Construct | `pit rolling` | `pit fixed` | Gate |
|---|---|---|---|
| Relative dates (`-1Y`, `0D`, `-20B`) | resolved against `date(as_of)` at compile time; per-date cut-off still applies | same | — |
| `ts.*` window reducers, `rolling`, pair stats | each observation `t ∈ (d − w, d]` takes its value **as known at `eval_ts(d)`**; adjustment-sensitive levels in the window are back-adjusted relative to `d` with events known by `eval_ts(d)` under the query `adjust` (`raw` = none) | each observation as known at `as_of`; levels back-adjusted relative to `as_of` | — |
| `ts.lag/diff/pct_change/ret/cumret/ewm/cum*` | pre-A1 rule (values as known at each step's own `eval_ts`; returns event-by-event) | as known at `as_of` | — |
| `xs.*`, `group by` | membership and inputs at `d` with the rolling cut-off | same with `as_of` | — |
| Per-field `dates`/`freq`/`fill` | each item date `t` uses `eval_ts(t)`; `fill` carries only values already visible at `eval_ts(t)` | cut-off `as_of` | — |
| Per-field `currency` | `fx.close` at the value's date, visible at the same cut-off | same | `entity_map` + FX bars |
| Metadata accessors | metadata of the supplying row (`.known_at ≤ eval_ts(d)`) | `.known_at ≤ as_of` | — |
| `fa.*` `fiscal`/`offset` ranges, `year_end` | latest vintage per period with `known_at ≤ eval_ts(d)`; unfiled periods null + `not_yet_reported` | latest vintage `≤ as_of` | `fundamentals_pit` |
| `est.*` (incl. FY1 choice and `BFn`) | latest consensus snapshot `≤ eval_ts(d)`; FY1 uses actuals known `≤ eval_ts(d)` | latest snapshot `≤ as_of` (a revision series is then flat by construction) | `estimates_pit` |
| `holdings("ODI:…")` | disclosure with max `report_date ≤ (at ?? d)` among rows `≤ eval_ts(d)` | rows `≤ as_of`, `report_date ≤ (at ?? d)` | `holdings_pit` |
| `holdings("PORT:…")` / `portfolio` | rows with `effective_date ≤ (at ?? d)` (`known_at := eval_ts(effective_date)`); unversioned → `_quality` flag | also `effective_date ≤ date(as_of)` | `portfolios` |
| `peers` (`sector` / `curated`) | anchor attributes and candidate rows valid at `d`, known `≤ eval_ts(d)` | known `≤ as_of` | `entity_map` / `peers` |
| `all(...)`, `listing`, `primary` | `entity_map` valid at `d`, known `≤ eval_ts(d)`; `primary` turnover from bars `known_at_ns ≤ eval_ts(d)` | cut-off `as_of` | `entity_map` (+ `raw_ohlcv`) |
| `of(id, x)` | `x`'s own rule for `id` at `d` | same | `x`'s datasets |
| `eval_date()` | `d` | `d` | — |
| `options` | no PIT effect | no PIT effect | — |

### 4.8 Compilation & Execution (`src/query/{planner,sqlgen,explain}.rs`, `python/squant/src/squant/query/`)

```rust
pub struct CompileInput<'a> { pub ast: &'a QueryAst, pub datasets: &'a DatasetProbe, pub parquet_root: &'a std::path::Path }
pub struct CompiledQuery {
    pub sql: String,                       // DuckDB dialect, deterministic text
    pub params: Vec<SqlParam>,             // every user value is a bound parameter (A1: incl. resolved relative dates)
    pub inputs: Vec<InputTable>,           // e.g. evaluation calendar, explicit id list, (A1) portfolio rows (Arrow)
    pub output_schema: arrow_schema::Schema,
    pub query_hash: [u8; 32],
    pub datasets: Vec<DatasetId>,
}
pub fn compile(input: CompileInput<'_>) -> Result<CompiledQuery, QueryError>;
pub fn explain(compiled: &CompiledQuery) -> String; // SQL + PIT predicates + datasets + cutoffs (Rule D5 provenance); (A1) + resolved relative dates, let expansion, alias canonicalisation
```

- **Pushdown:** projection (only referenced columns), `figi IN (…)` and `year` partition predicates are emitted so DuckDB prunes Parquet files; *(A1)* `ts.*` windows extend the scanned `year` range backwards by the largest window only; host-provided canonical paths are single-quoted literals with `'` doubled; identifiers come only from the catalog (no user string ever reaches SQL text).
- **Execution:** the Python SDK sends the AST to host service `query.compile` (SPEC-0009 §4.7), runs the returned SQL on the worker's read-only DuckDB connection, and returns a `pyarrow.Table` whose schema metadata carries `squant.query_hash`, `squant.as_of`, `squant.pit`, `squant.adjustment`, `squant.catalog_version` and `squant.data_fingerprint` (SHA-256 of sorted scanned file paths + sizes). Results > 1,000 rows leave the worker only as Arrow (Rules **S3/D4**). *(A1)* For `portfolios`, the SDK materialises the input table through `squant.portfolio` before execution and includes those files' paths + sizes in `data_fingerprint`.
- **Python surface (`squant.query`, re-exported at top level):**
  ```python
  def query(q: str | Q, *, as_of: datetime | date | str | None = None,
            adjustment: Literal["raw", "split_adjusted", "total_return"] | None = None,
            pit: Literal["rolling", "fixed"] = "rolling", shape: Literal["long", "wide"] = "long") -> pa.Table: ...
  def explain(q: str | Q, **same_kwargs) -> str: ...
  class Q:  # fluent builder producing the same AST
      def __init__(self, universe: U): ...
      def where(self, e: Expr) -> "Q": ...
      def select(self, *items: Expr, **named: Expr) -> "Q": ...
      def let(self, **bindings: Expr) -> "Q": ...
      def dates(self, start, end=None, *, freq="D", fill="none") -> "Q": ...
      def order(self, e: Expr, desc: bool = False) -> "Q": ...
      def limit(self, n: int) -> "Q": ...
      def group_by(self, *keys: Expr, **named: Expr) -> "Q": ...           # (A1)
      def options(self, **opts: str) -> "Q": ...                           # (A1) nulls, sort, date_format, scale, addcols
  # sq.f.<namespace>.<field>, sq.fn.<function>, sq.U.ids/members/watchlist/saved/screen, sq.screen(...), sq.timeseries(...)
  # (A1) sq.fn.ts.<reducer>, sq.fn.xs.<function>, sq.fn.rolling, sq.fn.of; field calls sq.f.px.close(dates=("-1M", "0D"), fill="prev", currency="USD");
  #      metadata Expr.known_at / .period_end / .vintage_id / .currency / .date; Expr.isin_(...), Expr.between(lo, hi);
  #      sq.U.holdings / portfolio / peers / all / listing / primary; sq.lit.dur("3M"), sq.lit.fiscal("FY2022"), sq.lit.rel("-1Y");
  #      sq.fn.registry() -> dict ("squant.functions.v1")
  ```
  *(A1-r1, D3)* The `as_of` kwarg is converted to one UTC instant by SPEC-0009 §4.3's rule (aware `datetime` → itself; `date` `d` → `d` 23:59:59.999999999Z; naive `datetime` → `TypeError`; `str` parsed as RFC 3339 with offset, or as a date) before the AST is built; the compiler (M1) is unchanged.
  `sq.screen(universe, where, *, as_of, select=..., order=..., limit=...)` and `sq.timeseries(ids, fields, start, end, *, as_of, adjustment, freq)` are thin wrappers over `Q`. `sq.universe.save(name, U)` writes `universes/<name>.sqq` inside the active project (`saved(...)`).

### 4.9 Host Composition & Control Plane (`src/control/**`, `apps/desktop/src-tauri/src/squant/**`)

```rust
pub struct SquantHostConfig {
    pub squant_home: std::path::PathBuf,
    pub projects_root: std::path::PathBuf,
    pub data: ReadOnlyDataPaths,                 // filled by the host from sentinel-storage `read_only_descriptors()`
    pub llm_gateway_endpoint: Option<String>,    // reserved for SPEC-0018 (local IPC endpoint name)
}
pub struct ReadOnlyDataPaths { pub duckdb_path: std::path::PathBuf, pub parquet_root: std::path::PathBuf }

pub type ControlFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, SQuantError>> + Send>>;
pub type ArrowFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, SQuantError>> + Send>>;
pub trait ControlHandler: Send + Sync + 'static {
    fn handle(&self, op: &str, payload_json: String) -> ControlFuture;          // payload <= 256 KiB
    fn handle_arrow(&self, op: &str, payload_json: String) -> ArrowFuture;      // Arrow IPC stream bytes
}
pub struct ControlRouter { /* prefix -> handler */ }
impl ControlRouter {
    pub fn register(&mut self, prefix: &'static str, handler: std::sync::Arc<dyn ControlHandler>) -> Result<(), SQuantError>; // `^[a-z]+\.$`, unique
}
pub trait WatchlistSource: Send + Sync + 'static { fn members(&self, name: &str) -> Result<Vec<String /* FIGI */>, SQuantError>; }
pub fn build_router(pool: &WorkerPool, cfg: &SquantHostConfig, watchlists: std::sync::Arc<dyn WatchlistSource>) -> Result<ControlRouter, SQuantError>;
```

- Ops registered here: `query.compile`, `query.explain`, `query.run` (Arrow), `catalog.fields`, `catalog.datasets`, `catalog.watchlist`, and *(A1)* `catalog.functions` (payload `{}`; response = the `squant.functions.v1` JSON of §4.5.2, served from the `OnceLock` cache without touching the pool). Host services registered on the pool: `query` and `catalog`. *(A1)* `QueryError` → `SQuantError` conversion lives in `src/control/**` (M2), so M1's `query`/`catalog` modules do not reference SPEC-0009 types.
- **Desktop (`src-tauri/src/squant/`):** constructs `WorkerPool` and the router **lazily on the first SQuant command** *(A1-r1, I8: and nothing else — the notebook manager (`JupyterManager`) is constructed only by SPEC-0016's `studio::register`, which owns the `KernelPolicyResolver` it needs; pre-A1 this line also built `MarimoManager`)* (zero cost at app start), implements `WatchlistSource` over `sentinel-storage` state (read-only), and exports via `tauri-specta`:
  - `squant_control(op: String, payload_json: String) -> Result<String, IpcError>`
  - `squant_arrow(op: String, payload_json: String) -> Result<tauri::ipc::Response, IpcError>` *(Arrow IPC bytes; Rule S3)*
  - `squant_events(channel: tauri::ipc::Channel<SquantEventDto>) -> Result<u64, IpcError>` and `squant_events_close(id: u64) -> Result<(), IpcError>`, where `SquantEventDto { topic: String, payload_json: String }` (job progress/logs, provisioning, schedule ticks; payload ≤ 64 KiB).
- New ops/topics in Wave 6 require no binding regeneration (stringly-routed `op`/`topic`, each validated by serde inside the crate).
- CSP: `frame-src http://127.0.0.1:*` is appended so SPEC-0016 can embed token-authenticated loopback notebook views *(A1 wording)*; no other CSP directive changes. *(A1-r1)* Exactly as delta D-CSP-1 below, and only after its sign-off.
- *(A1-r1)* **Proposed CSP delta D-CSP-1 — PROPOSED, NOT APPROVED** (needs owner and Tech Lead sign-off, like SPEC-0020 A4; MUST NOT be applied before both sign it off). SPEC-0020 A4 (merged with PR #64, status PROPOSED) proposes the exact production `app.security.csp`:
  `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'`
  D-CSP-1 adds **one directive, `frame-src http://127.0.0.1:*`**, inserted after `worker-src 'self'`, and changes nothing else. Result (A4 + D-CSP-1):
  `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; frame-src http://127.0.0.1:*; object-src 'none'; base-uri 'none'; frame-ancestors 'none'`
  - *Why.* Without a `frame-src`, frames fall back to `default-src 'self'` and the loopback notebook iframe is blocked. `connect-src` is untouched, so the main document still cannot open a socket to `127.0.0.1` (ADR-0002 §8.3). A static CSP cannot name the per-launch port, hence `:*`; SPEC-0016's exact-origin navigation guard confines each frame to its session origin (SPEC-0016 §4.3.3, S-M3-7).
  - *Who applies it, when.* This Spec's **M3** applies it in `tauri.conf.json` if it is signed off by then; otherwise a one-line follow-up chore PR (`tauri.conf.json` only) applies it later. Whichever of A4 and D-CSP-1 lands second writes the combined string above, and SPEC-0020's `WINDOW_CHROME_CONFIG_OK` exact-match string is updated to it in the same PR. SPEC-0016 M3 merges only after D-CSP-1 is on `main`. If A4 is revised, D-CSP-1 is re-stated against the revised string (still exactly one added directive).
  - *Dev builds.* `devCsp` (SPEC-0020 Q3) gains the same directive.

### 4.10 Desktop Client & Registry Hooks (`apps/desktop/src/ipc/squant/`, `apps/desktop/src/registry/bootstrap.ts`) *(A1 paths)*

```ts
export interface SquantEvent { readonly topic: string; readonly payload: unknown }
export interface SquantClient {
  control<TRes>(op: string, payload: unknown): Promise<TRes>;
  arrow(op: string, payload: unknown): Promise<ArrayBuffer>;
  events(onEvent: (e: SquantEvent) => void): Promise<() => Promise<void>>;
}
export function createSquantClient(): SquantClient;                         // over tauri-specta bindings
export function createMockSquantClient(fixtures: Readonly<Record<string, unknown>>): SquantClient; // tests
```

- *(A1)* The client lives in `apps/desktop/src/ipc/squant/index.ts` (+ private siblings under `ipc/squant/`), exempt from `static-invariants.test.ts` like the rest of `src/ipc/`. It is **not** re-exported by `src/ipc/index.ts` (the DataHub bootstrap module stays untouched) and is imported directly by the SQuant widget pack (`../../ipc/squant` from `src/widgets/squant/*`).
- *(A1)* SQuant widget registrations are discovered by the **existing** `import.meta.glob("../widgets/*/index.ts", { eager: true })` through the SPEC-0016-owned pack `apps/desktop/src/widgets/squant/index.ts`; `bootstrap.ts` gains no glob and its existing glob lines remain byte-identical (the invariant test asserts them).
- `findWidget` falls back to the registration whose `codes` include `".*"` when a code starting with `.` has no exact match — the only `bootstrap.ts` change. Existing `src/__tests__/**` keep passing unchanged.

### 4.11 Security (Rules S1, S5, D3)

- Workers keep SPEC-0009 defaults: `NetworkPolicy::Denied`, read-only production data, `squant_scratch` for writes. The query layer adds no network, no secrets and no write path.
- Raw `duckdb.connect` by user code remains possible (read-only); such access is **not** PIT-guaranteed and is flagged by SPEC-0016's publish lint. All SQuant APIs are PIT-guaranteed.
- Logs never include query literal values (may contain user data); only `query_hash` and error codes. *(A1)* Error hints never echo literal values; the function registry contains no user data.

### 4.12 Python Dependency License Audit (pre-installed layers — Rule S6)

No model weights are bundled or downloaded by any SQuant layer (Weights column = N/A). Versions are lower bounds pinned exactly in `uv.lock`; the audit runs on the resolved environment, including transitive packages and bundled native-library notices.

*(A1)* The notebook engine moves from Marimo to embedded Jupyter (separate SPEC-0009/0016 amendment). The three rows marked *superseded* below are no longer audited by this Spec; the replacement packages and any reviewed exceptions they need are defined and audited by the SPEC-0009 Jupyter amendment, not here.

| Package | Layer (owner) | Code license | Weights license | Notes |
|---|---|---|---|---|
| `pyarrow` | core (0009) | Apache-2.0 | N/A | |
| `duckdb` | core (0009) | MIT | N/A | |
| `numpy` | core (0009) | BSD-3-Clause (+0BSD, MIT, Zlib, CC0 parts) | N/A | ⚠ wheels bundle OpenBLAS (BSD-3) and gfortran runtime (GPL-3.0 WITH GCC-exception-3.1); any bundled `libquadmath` (LGPL-2.1+) → human decision (see report) |
| ~~`marimo`~~ *(A1: superseded by the SPEC-0009 Jupyter amendment)* | core (0009) | Apache-2.0 | N/A | transitive: click, jedi, parso, markdown, pymdown-extensions, pygments, tomlkit, pyyaml, uvicorn, h11, starlette, anyio, sniffio, idna, python-multipart, websockets, psutil, itsdangerous, narwhals, packaging, msgspec, typing-extensions — all MIT/BSD/Apache-2.0 |
| ↳ ~~`docutils`~~ *(A1: superseded with `marimo`)* | core (marimo dep) | Public domain / BSD-2-Clause (package); GPL-3.0 classifier covers editor-support files | N/A | ⚠ reviewed exception: audit MUST confirm no GPL file is present in the installed wheel RECORD |
| ↳ ~~`pyzmq` (as a marimo dep)~~ *(A1: superseded with `marimo`; any Jupyter use is audited by the SPEC-0009 amendment)* | core (marimo dep) | BSD-3-Clause | N/A | ⚠ wheel bundles `libzmq` (MPL-2.0, file-level copyleft, unmodified) → reviewed exception, human approval (mirrors the approved Rust MPL-2.0 exceptions) |
| `pandas` | data (0015) | BSD-3-Clause | N/A | transitive: python-dateutil, six, tzdata (Apache-2.0) |
| `polars` | data (0015) | MIT | N/A | |
| `plotly` | viz (0017) | MIT | N/A | |
| `altair` | viz (0017) | BSD-3-Clause | N/A | transitive: jinja2, markupsafe, jsonschema, referencing, rpds-py, attrs (MIT/BSD) |
| `anywidget` | viz (0017) | MIT | N/A | transitive: ipywidgets, ipython, traitlets, comm, widgetsnbextension, jupyterlab-widgets, prompt-toolkit, stack-data, decorator, matplotlib-inline, wcwidth, pexpect/ptyprocess (ISC), colorama, psygnal — all BSD/MIT/ISC. *(A1-r1)* `ipywidgets` itself is owned by SPEC-0009's `jupyter` layer; it appears here only as a transitive dependency |
| `perspective-python` | viz (0017) | Apache-2.0 | N/A | notebook grid parity with the desktop Perspective engine. *(A1-r1)* Its bundled lab extension runs in the notebook server env and is audited by SPEC-0009's npm gate; if it carries the MPL-2.0 `leb128`/`buffer-pipe` packages (as `@perspective-dev/viewer` does, SPEC-0020 A3.1), owner approval of a reviewed exception or removal from `viz` is needed before SPEC-0009 M2's gate passes |
| `bqplot` *(A1-r1, I10)* | viz (this Spec declares; used by SPEC-0016/0017) | Apache-2.0 | N/A | 0.13.1 (SPEC-0009 §4.12.1 audit); transitive `bqscales` 0.3.7 (Apache-2.0), `traittypes` (BSD-3-Clause); ships a prebuilt lab extension (server-env allowlist, SPEC-0009 §4.9.3) |
| `ipydatagrid` *(A1-r1, I10)* | viz (this Spec declares; used by SPEC-0016 `sq.ui.Grid`) | BSD-3-Clause | N/A | 1.4.0; transitive `py2vega` (BSD-3-Clause) → `gast` (BSD-3-Clause); ships a prebuilt lab extension (allowlisted) |
| `scipy` | analytics (0017) | BSD-3-Clause | N/A | ⚠ same bundled-runtime note as numpy (scipy-openblas BSD-2) |
| `statsmodels` | analytics (0017) | BSD-3-Clause | N/A | transitive: patsy (BSD-2), formulaic (MIT) |
| `scikit-learn` | analytics (0017) | BSD-3-Clause | N/A | transitive: joblib, threadpoolctl (BSD-3) |
| `skfolio` | analytics (0017) | BSD-3-Clause | N/A | transitive: cvxpy-base (Apache-2.0), clarabel (Apache-2.0), qdldl (Apache-2.0), sparsediffpy (Apache-2.0), cffi (MIT-0), pycparser (BSD-3) |
| `arch` | analytics (0017) | NCSA (OSI-permissive) | N/A | allowlist entry required |
| ~~`nbformat`~~ *(A1-r1: superseded — `nbformat` and `ipython` are in SPEC-0009 A2's `core` layer, §4.12.1 there; the `studio` layer adds nothing for them)* | studio (0016) | BSD-3-Clause | N/A | `.ipynb` import/export; transitive: fastjsonschema, jupyter-core, platformdirs, traitlets (BSD/MIT); Windows: pywin32 (PSF) |
| *(none)* | ai (0018) | — | N/A | assistant uses host services only |
| `pytest`, `pytest-benchmark` | dev group only (not shipped) | MIT, BSD-2-Clause | N/A | |

**Excluded (MUST NOT appear in any layer):** `vectorbt` (Apache-2.0 + Commons Clause — not permissive, forbids selling), `riskfolio-lib` (hard-depends on `vectorbt`), `backtrader` (GPL-3.0), `ecos` (GPL-3.0; cvxpy-base does not require it), `quantstats` (pulls `yfinance` web scraping), `zipline-reloaded`/`bcolz-zipline` (unmaintained native stack), `hypothesis` (MPL-2.0, avoidable), any package with GPL/AGPL/LGPL metadata. `license-allowlist.toml` lists only: permissive SPDX ids (MIT, MIT-0, BSD-2/3-Clause, 0BSD, Apache-2.0, ISC, Zlib, PSF-2.0, NCSA, CC0-1.0, Unlicense-dual) plus the reviewed ⚠ exceptions in force — those of this table not marked superseded, and those approved by the SPEC-0009 Jupyter amendment *(A1)* — each with a written justification and package-version pin.

---

## 5. Performance & RAM Budget

Fixture: deterministic synthetic store (seed `20261207`) — 5,000 instruments × 1 year daily + 500 instruments × 10 years daily OHLCV (≈ 2.5 M rows), 2,000 corporate actions, 40,000 fundamentals vintages, 200 macro series with revisions, 3 index-membership histories. *(A1)* Plus 20,000 `estimates_pit` snapshots (500 entities × 2 fiscal years × ~20 revisions), 60 `holdings_pit` disclosures × 200 positions, a 5,000-row `entity_map` with sectors, and one 300-row portfolio ledger fixture (materialised through a test double of `squant.portfolio`).

- **Compile** (text → `CompiledQuery`, 20-stage query): **p95 < 2 ms** (`benches/query_bench.rs`); *(A1)* the bench query includes `group by`, two `ts.*` reducers, one pair statistic, one `of(...)`, per-field params and an `options` stage. `query.compile` host-service round trip **p95 < 3 ms**. *(A1)* `catalog.functions` host round trip **p95 < 3 ms** (cached).
- **Cold first query** in a freshly spawned worker (imports + DuckDB read-only open + dataset probe), excluding SPEC-0009 cold spawn: **< 400 ms**.
- **Warm single-instrument time series** (10 y daily close, `total_return`): **p95 < 60 ms** end-to-end in the worker.
- **Warm cross-sectional screen** (5,000 instruments, 8 fields incl. 3 fundamentals, single date, `pit rolling`): **p95 < 250 ms**.
- **Warm panel** (500 instruments × 10 y daily, 3 fields + `xs.zscore(..., by=ref.sector)`): **p95 < 1,500 ms**; worker **peak RSS < 450 MB** (inside SPEC-0009's 512 MB default).
- *(A1)* **Warm rolling pair statistic** (500 instruments × 5 y, `ts.beta(px.return, of(…, px.return), 252B)`, monthly calendar): **p95 < 1,200 ms**, peak RSS < 450 MB.
- *(A1)* **Warm grouped screen** (5,000 instruments, `group by ref.sector`, 6 aggregates, single date): **p95 < 300 ms**.
- **Arrow result transfer** worker → host → WebView for 100,000 rows: **< 8.33 ms** per hop (inherits SPEC-0006/0009 budgets).
- **Desktop startup:** zero added cost before the first SQuant command (lazy construction verified by test).
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`. *(A1)* Each milestone runs the subset listed in §8; the full list applies to M3.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant
cargo test -p sentinel-desktop squant
cargo bench -p sentinel-squant --bench query_bench
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests
uv run --project python/squant --frozen python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 tools/sentinel_progress.py --local
git diff main -- Cargo.lock
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

*(A1)* `git diff main -- Cargo.lock` output is pasted into the PR body; `Cargo.lock` is no longer reverted by the last command.

---

## 7. Binary Acceptance Criteria

*(A1)* Each criterion carries the milestone(s) that must satisfy it: **[M1]**, **[M2]**, **[M3]**, or **[all]** (every milestone PR).

- [ ] **[all]** `python3 tools/check_deps.py` exits `0`: `sentinel-squant` still depends ONLY on `sentinel-core` (no DB driver, no HTTP client); `sentinel-desktop` gains no forbidden edge.
- [ ] **[M2]** `build.rs` + `lib.rs` compile with and without empty `src/{studio,analytics,assistant}/mod.rs` present (test creates them in a temp copy), and `build_router` calls each module's frozen `register` only under its cfg.
- [ ] **[M2]** *(A1-r1)* `squant.__getattr__` resolves exactly `studio`, `apps`, `ui`, `backtest`, `portfolio`, `risk`, `factors`, `viz`, `ai` (a temp `squant/ui/__init__.py` fixture is importable as `sq.ui`; an absent one raises the documented `AttributeError`); `pyproject.toml`'s `viz` group contains `bqplot`, `ipydatagrid` (and, resolved, `bqscales`, `traittypes`, `py2vega`, `gast`) at the §4.12 licences; `sq.query(..., as_of=<naive datetime>)` raises `TypeError` and `as_of=date(d)` equals `as_of=d 23:59:59.999999999Z`.
- [ ] **[M1]** Parser/typeck tests: every grammar production of §4.6.1 *(A1: including every A1 production)* round-trips text → AST → canonical JSON → AST; bare tickers fail `NonCanonicalIdentifier`; each error carries a stable code and byte span. **[M2]** The Python builder and the text form of the 24 reference queries (12 pre-A1 + Q13–Q24) produce byte-identical canonical AST JSON and identical `query_hash`.
- [ ] **[M1]** Golden tests: the 24 reference queries *(A1: was 12)* compile to SQL byte-identical to `tests/fixtures/query/golden/*.sql`; a fuzz/property test over 10,000 random literal strings proves no user string appears in SQL text (all bound parameters).
- [ ] **[M2]** **Look-ahead suite (offline fixtures, MUST all pass):** (a) fundamentals restatement — revenue filed 2023-05-10 = 100, restated 2024-02-20 = 90: `rolling` returns 100 at 2023-12-29 and 90 at 2024-03-28; `fixed` with `as_of` 2023-12-31 returns 100 everywhere; (b) split announced 2024-06-01 (ex 2024-06-10) is invisible to a screen evaluated 2024-05-31; (c) index member added with `known_at` 2024-03-01 / `valid_from` 2024-03-15 is absent at 2024-02-29 and a removed member is present before its removal (survivorship-bias-free); (d) ALFRED CPI vintage leak test of SPEC-0003 returns 0 rows through `sq.query`; (e) `as_of` beyond the job ceiling raises.
- [ ] **[M2]** *(A1)* **Look-ahead suite, A1 additions (MUST all pass):** (f) **estimate revision** — FY2025 consensus EPS mean 2.00 known 2024-10-01, revised to 1.80 known 2024-11-15: `rolling` returns 2.00 at 2024-10-31 and 1.80 at 2024-11-29; `ts.diff(est.eps(fiscal = FY2025), 1)` on a monthly calendar is 0 at 2024-10-31 and −0.20 at 2024-11-29; `fixed` with `as_of` 2024-11-01 returns 2.00 at every date; an FY2024 actual known 2025-02-20 moves FY1 from FY2024 to FY2025 only from the first evaluation date ≥ 2025-02-20; (g) **holdings change with filing lag** — disclosure for `report_date` 2024-03-31 (A 60 % / B 40 %, known 2024-05-15) replacing the 2023-12-31 disclosure (A 50 % / C 50 %): at 2024-04-30 the universe is {A, C} with weights 0.5/0.5, at 2024-05-31 it is {A, B} with 0.6/0.4; `fixed` with `as_of` 2024-05-01 never contains B; a later restatement (new `vintage_id`, known 2024-07-01) of the March disclosure changes no row dated before 2024-07-01; (h) **portfolio** — a ledger BUY with `trade_date` 2024-06-12 is absent at 2024-06-11 and present at 2024-06-12, with `_quality = 'unversioned_user_data'`; (i) **curated peers** — a peer row with `known_at` 2024-04-02 / `valid_from` 2024-03-01 is absent at 2024-03-29; (j) **deletion invariance** — for each of Q13–Q24 and each evaluation date `d`, deleting every fixture row with `known_at`/`known_at_ns` > `eval_ts(d)` (rolling) or > `as_of` (fixed) leaves the output rows dated `≤ d` byte-identical.
- [ ] **[M1]** Missing `as_of` → `E301`; conflicting `as_of` → `E302`; adjustment-sensitive field without `adjust` → `E303`; `kpi(...)` on a dataset without `known_at` → `FieldNotPointInTimeSafe`; absent optional dataset → `DatasetUnavailable` (no empty fabricated result).
- [ ] **[M2]** Adjustment parity test: SQL `split_adjusted` and `total_return` closes on a fixture with splits, reverse splits, dividends and JCP equal `sentinel_core::compute_adjusted_ohlcv` within `1e-10` relative error, including events announced after `as_of` (excluded). *(A1)* The reference values are produced by an M1 Rust test from `sentinel_core` and committed under `tests/fixtures/query/` (byte-compared), so the M2 pytest never re-implements the reference; the same fixture covers `ts.*` window back-adjustment relative to `d` (§4.7.1).
- [ ] **[M2]** Pushdown "poison partition" test: an unreadable Parquet file placed in a partition the query must prune (other year / asset class) does not cause a failure, proving partition pruning; `explain` output lists the pushed `figi` filter and the `known_at` cutoffs.
- [ ] **[M2]** Every result table carries the six `squant.*` schema-metadata keys; re-running the same query on the same fixture yields an identical `data_fingerprint` and bit-identical data.
- [ ] **[M2]** Cross-sectional functions (`xs.rank`, `xs.zscore`, `xs.winsorize`, `xs.neutralize`, `xs.bucket`) match reference NumPy/pandas implementations on fixture data within `1e-12` absolute; `LTM` falls back to `FY` only with a `_quality` flag.
- [ ] **[M2]** *(A1)* Every `ts.*` reducer, `rolling`, pair statistic (`ts.corr/cov/beta/alpha/rsq`), `ts.skew/kurt/quantile/cagr`, every `xs.*` aggregate and `xs.quantile/skew/kurt/corr/cov/top/bottom` matches a pandas/NumPy reference on fixture data within `1e-10` relative (`1e-12` absolute near zero), including the `min_obs` null rule; `BF1`/`BF2` match the §4.6.7 formula; `group by` output equals pandas `groupby` per date (row count, keys, values).
- [ ] **[M2]** *(A1)* Per-field params: an item with `dates = -1M..0D` produces rows only on its own dates (null elsewhere); `fill = prev` sets `_quality = 'filled'`; `currency = "USD"` equals the manual `fx.close` product; `options` (`nulls`, `sort`, `date_format`, `scale`, `addcols = meta`) change only presentation — `data_fingerprint` and the unscaled values are identical with and without them; metadata accessors satisfy `.known_at ≤ eval_ts(d)` on every row.
- [ ] **[M1]** *(A1)* Literals & dates: a table test covers `5m` = 5e6 vs `5M` (5 months), `10bn`, `2k`, `1.5e3k`, `2023Q3`, `FY2022`, `2023Q5` → `E123`, `nan` → `E122`, `today`/`now` → `E321`; relative-date resolution for `as_of` 2024-03-31T21:00:00Z gives `-1M` = 2024-02-29, `-1Y` = 2023-03-31, `-3B` = 2024-03-26, `0D` = 2024-03-31, `+1D` → `E320`; `rg -n "SystemTime::now|Timestamp::now|Zoned::now|Instant::now|chrono" crates/sentinel-squant/src/query crates/sentinel-squant/src/catalog` returns no match.
- [ ] **[M1]** *(A1)* Axis & aliases: each of the 18 aliases of §4.6.4 yields the same canonical AST and `query_hash` as its namespaced target; each of `avg`, `sum`, `median`, `count`, `min`, `max`, `wavg` fails `E220` with a hint naming both `ts.` and `xs.` spellings; `rolling(x, 63B, std)` ≡ `ts.std(x, 63B)`.
- [ ] **[M1]** *(A1)* Typing: one failing fixture query per A1 error code `E120`–`E244`, `E320`–`E323` returns exactly that code and a span inside the offending token(s); `let` bindings resolve inside `screen(...)` with `xs.*` ranging over the screen's base universe (golden SQL); `of` with an `ODI:` literal fails `E235`.
- [ ] **[M1]** *(A1)* Dataset gating: with a probe lacking each of `estimates_pit`, `holdings_pit`, `peers`, `portfolios`, `entity_map`, `fundamentals_pit`, every construct of §4.6.7–§4.6.8 that needs it fails `DatasetUnavailable { dataset }` naming that dataset; with all datasets present the same queries compile to golden SQL.
- [ ] **[M1]** *(A1)* Function registry: `functions_registry_json()` is byte-identical across two runs and to `tests/fixtures/query/functions.v1.json`, ≤ 256 KiB, and validates against the §4.5.2 shape; the set of names the type checker accepts (functions, universe constructors, stages, options, accessors) equals the registry's set (bidirectional test); every entry has a non-empty `doc`, a `pit` line and ≥ 1 example, and every example compiles against the all-datasets-present probe.
- [ ] **[M2]** *(A1)* `catalog.functions` through the router returns the registry JSON byte-identical to `functions_registry_json()`; `sq.fn.registry()` returns the same document.
- [ ] **[M3]** *(A1-r1)* No code under `apps/desktop/src-tauri/src/squant/**` names `JupyterManager` (grep); if D-CSP-1 is applied in this PR, `app.security.csp` equals exactly the combined string of §4.9 (or, if SPEC-0020 A4 is not yet applied, `main`'s CSP plus exactly the one `frame-src http://127.0.0.1:*` directive) and `connect-src` contains no `127.0.0.1`; if it is not signed off, `tauri.conf.json` is not in the diff.
- [ ] **[M3]** Desktop tests: SQuant runtime is NOT constructed before the first `squant_*` command; `squant_control("catalog.fields")` returns the catalog; *(A1)* `squant_control("catalog.functions")` returns the registry; `squant_arrow("query.run")` returns Arrow IPC bytes for a 100,000-row fixture result and JSON is never used for it; unknown op prefixes fail with `IpcError::Squant { code: "unknown_op", .. }`; `bindings.ts` is regenerated and in sync.
- [ ] **[M3]** `squant-bootstrap.test.ts` proves *(A1)* a `../widgets/squant/index.ts` module in the widget `ModuleMap` is discovered by the existing pack glob when present and ignored when absent, that `apps/desktop/src/ipc/squant/index.ts` is never picked as the DataHub module, and that `.VOLARB` resolves to a `".*"` registration when no exact match exists; all pre-existing `src/__tests__/**` — including `static-invariants.test.ts`, byte-unchanged — pass.
- [ ] **[M2]** License audit exits `0` on the fully resolved `--all-extras` environment: zero GPL/AGPL/LGPL packages; only the documented ⚠ exceptions in force (§4.12 rows not superseded, plus those approved by the SPEC-0009 Jupyter amendment) *(A1: was "only the three documented ⚠ exceptions")* appear, each pinned; none of the Excluded packages is resolvable from `uv.lock`.
- [ ] **[M1–M3]** §5 budgets met on the fixture (compile and registry budgets in M1; worker budgets in M2; transfer-to-WebView and startup budgets in M3); benchmark output recorded.
- [ ] **[all]** Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks across `.await` in production Rust; zero `console.log` in `apps/desktop/src/ipc/squant/**` *(A1 path)*; zero `print(` in `python/squant/src/squant/{query,universe,fields,entities}/**` (structured logging only).
- [ ] **[all]** *(A1, replaces the pre-A1 "do not commit `Cargo.lock`" hygiene)* `git diff main -- Cargo.lock` adds only packages newly introduced by this PR's `Cargo.toml` change (no version change or removal of any pre-existing package), and the PR body contains that diff verbatim.
- [ ] **[all]** All commands in Section 6 (the milestone subset of §8) exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] **[all]** `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`) — and *(A1)* zero files outside the milestone's subset in §8 — and zero files under the Wave 6 reserved paths.
- [ ] **[all]** Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Implementation Milestones *(A1)*

Each milestone is one PR from its own worktree/branch, reviewed and merged independently. Every PR commits its own `Cargo.lock` delta (§2) and runs the listed command subset.

| | **M1 — pure-Rust compiler, catalog, function registry** | **M2 — Python SDK & worker execution** | **M3 — desktop host & typed client** |
|---|---|---|---|
| **Branch** | `feat/spec-0015-m1-query-compiler` | `feat/spec-0015-m2-sdk-execution` | `feat/spec-0015-m3-host-wiring` |
| **Needs merged** | nothing beyond `main` today (`sentinel-core` only) | SPEC-0009 (worker pool, host services, read-only handles, `_runtime`) and M1 | M2 |
| **Paths** | `crates/sentinel-squant/Cargo.toml` (M1 deps of §4.2 + `[[bench]] query_bench`), `Cargo.lock` (delta), `src/lib.rs` (`pub mod query; pub mod catalog;` only), `src/query/**`, `src/catalog/**`, `tests/query_*.rs`, `tests/catalog_*.rs`, `tests/fixtures/query/**`, `benches/query_bench.rs` | remaining `Cargo.toml` deps + `[[bench]]` stubs, `Cargo.lock` (delta), `build.rs`, `src/lib.rs` (`pub mod control;` + cfg-gated Wave 6 modules), `src/control/**`, `tests/control_*.rs`, `benches/{studio,backtest}_bench.rs`, all `python/squant/**` paths of §2 | all `apps/desktop/**` paths of §2 |
| **Commands (§6 subset)** | `cargo check`, `cargo clippy`, `cargo test -p sentinel-squant`, `cargo bench -p sentinel-squant --bench query_bench`, `cargo deny check`, `python3 tools/check_deps.py`, `sentinel_progress.py --local`, `git diff main -- Cargo.lock` | M1 set + `uv sync …`, `pytest`, license audit | full §6 list |
| **§7 criteria** | those tagged **[M1]** and **[all]** | **[M2]** and **[all]** | **[M3]** and **[all]** |

- **M1 may start before SPEC-0009 merges**: it has no runtime coupling — no `WorkerPool`, `SQuantError`, host service, Python or DuckDB; `QueryError` is self-contained and `DatasetProbe` is a plain struct built by tests. Its overlap with SPEC-0009 is limited to distinct lines of `crates/sentinel-squant/Cargo.toml`, `src/lib.rs` and `Cargo.lock`; whichever PR merges second rebases (no semantic conflict). SPEC-0009 creates nothing under `src/{query,catalog,control}/**`.
- **A1 features by milestone.** *M1 (grammar, typeck, sqlgen, registry, golden SQL — no data needed):* everything in §4.6 — `ts.*`/`xs.*`/`rolling`, aliases and `E220`, literals/relative dates, per-field params, metadata accessors, `in`/`between`, string/date/math functions, `group by`, `let` in `screen`, fiscal references/ranges/calendarisation, `est.*` and `BFn`, all new universes, `of`, pair statistics, `options`, error codes, `squant.functions.v1`. *M2 (execution over synthetic fixtures):* numeric parity, look-ahead (a)–(j), `catalog.functions` op, Python builder parity, `portfolios` materialisation via `squant.portfolio`. *M3:* desktop exposure of `catalog.functions` through `squant_control`.
- **Dataset-gated in production** (fully specified and tested on synthetic fixtures; `DatasetUnavailable` on a real store until a writer exists): `est.*` (`estimates_pit` — no writer Spec yet), `holdings("ODI:…")` (`holdings_pit` — no writer Spec yet), `peers(scheme = "curated:…")` (`peers` — no writer Spec yet), `holdings("PORT:…")`/`portfolio` (`portfolios` — until SPEC-0017's `squant.portfolio` is installed), `fa.*` fiscal features, `all`, `listing`, `primary`, `peers(scheme = "sector")`, per-field `currency` (`fundamentals_pit` / `entity_map` — SPEC-0029 writers).
- *(A1-r1)* **Merge gates.** None of M1–M3 relies on the `AGENTS.md` rules ADR-0002 changes, so none waits for that governance PR (ADR-0002 §9). M2 needs CI increment 1 of SPEC-0009 §6.1 (uv/pytest/licence/advisory jobs) on `main`. Only the D-CSP-1 edit in M3 waits for its sign-off.
- **Wave 6 unblocking:** SPEC-0016/0017/0018 Rust/Python registration hooks land with M2; desktop hooks (typed client, `.*` fallback) land with M3. SPEC-0016's SQQ Builder/Reference and SPEC-0018 may consume the registry JSON fixture from M1 for their own tests before M2/M3 merge.
