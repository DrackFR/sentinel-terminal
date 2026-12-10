# SPEC-0030: Brazilian Rates & Fixed Income Core: DI1 PU/DV01, Flat-Forward 252 Curve, Copom-Implied Path (WIRP/PREM) and STN/VNA Pricing

- **Spec ID:** `SPEC-0030`
- **Status:** `Completed` *(practical core, see Amendment A1 (2026-12-10) below)*
- **Execution Wave:** `Wave 5 side lane. Branched from main only after the dependency gates DG-1…DG-4 (§4.13.1) are merged and the Architect pre-flight items PF-1, PF-4, PF-5 and PF-6 (§4.13.2) have landed.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*. Codex is not used (quota).
- **Depends On:**
  - `SPEC-0002` *(core types: `MacroObservation`, `FreshnessBadge`, `VintageId`, `ProviderId`)*, `SPEC-0003` *(storage crate, `StorageConfig`, Parquet partition convention, PIT guard pattern)*, `SPEC-0004` *(`HttpGateway`, `RateLimiter`, `provider.toml`, `official::clock::Clock`, `ScriptedTransport`)*.
  - `SPEC-0028` **M1** *(provider policy manifest `src/policy/providers.toml`, `policy_gate`, `FetchMode` opt-in gate)*, **M2** *(`sentinel_core::calendar::{Anbima, B3Sessions, CalendarError}`; `SGS_CATALOG` with 432, 11, 1178 and 4389; `sgs_windows`; Olinda `ExpectativasMercadoSelic`)* and **M3** *(`tests/fixtures/FIXTURES.toml`, `fixtures_provenance`)*. Hard dependency (DG-1…DG-3).
  - `SPEC-0031` @ draft `f4814a3` *(`sentinel_core::econ_calendar::{ReleaseEventVersion, ReleaseStatus, ChangeKind, CalendarSnapshotMeta, CalendarScope, CaptureHealth, Completeness, SnapshotDiff, CalendarQuery, select_calendar_as_of}` and the curated Copom file loader `CuratedCalendarFile`, `provider_id = "curated_official"`, scope `bcb:copom`)*. Hard dependency (DG-4).
  - This Spec **consumes** those contracts and never asks a neighbour Spec to implement a trait defined here (§4.1).
- **Consumers (soft, not blocking):** the follow-up rates UI Spec (`WIRP` and `GC` widgets, DataHub wiring X-30-02), `SPEC-0024` *(PORT risk: DV01 of DI1 and Tesouro positions)*, `SPEC-0017`/`SPEC-0015` *(SQuant: read-only curve access)*, `SPEC-0025` *(Rosetta: FIGI for DI1 contracts and federal bonds, §4.9)*.
- **Origin:** PersonalBB port audit item **P-34** (`docs/research/2026-12-07-personalbb-port-audit.md`, T2, "rewrite in Rust"). This is a clean-room rewrite **from official sources only** (§4.0). No PersonalBB, Soar-Terminal or FinceptTerminal code is copied.
- **Target Subsystem(s):** `crates/sentinel-core`, `crates/sentinel-providers`, `crates/sentinel-storage` (one new rates module in each: pure math and contracts in core; the Tesouro Transparente connector, the manual DI1 importer, neighbour-contract adapters and source gates in providers; append-only Parquet datasets and PIT readers in storage).
- **Branch / Worktree Convention:** `feat/spec-0030-br-fixed-income`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (Brazilian sources, rate limiter), `docs/architecture/02-engineering-governance-and-ui.md` (`WIRP`, `GC`), `crates/sentinel-core/src/bitemporal.rs`, `crates/sentinel-core/src/freshness.rs`, `crates/sentinel-storage/src/pit_guard.rs`, `crates/sentinel-providers/src/official/bcb/mod.rs`, `specs/SPEC-0028-providers-hardening.md` (§4.3–§4.5, §4.8), `specs/SPEC-0031-official-economic-calendars.md` (§4.3–§4.5, §4.7.5).

> **Amendment A1 (2026-12-10, finishing pass under the owner's fast-dev process): what was built, what was cut.**
> - **Built.** Tesouro DU/252 pricing (LTN, NTN-F, NTN-B, NTN-B Principal, LFT; STN truncation rules, DV01, scenarios), swap flat-forward and breakeven in `sentinel_core::rates_br` (`BOND`/`TD`/`SWAP`); `GC.BR` and `WIRP.BR` in the host (`market/rates.rs`, op `market.rates`, dataset `rates.curves`). This pass adds **§4.6** as `sentinel_core::rates::copom` (pure, `f64`): ANBIMA DU; effective date = next business day (H3); H2 spread = median of SGS 4389 − SGS 432 (target as a step function) over the ≤ 5 most recent business days within 10 DU before the session, ≥ 3 pairs, **no default** (`SPREAD_UNAVAILABLE`); the deterministic pass solver of §4.6.5 (tie-break, residuals); horizon = end of the curated Copom calendar (1 January after its last listed year); typed per-meeting reasons (`NO_VERTEX_AFTER_MEETING`, `ZERO_DU_REGIME`, `MULTIPLE_MEETINGS_BETWEEN_VERTICES`, `NUMERIC_FAILURE`, plus `IMPLAUSIBLE_MOVE` over 300 bp); H7 two-point odds on the 25 and 50 bp grids (widget toggle, Q-2 default 25).
> - **`WIRP PREM`** is a modifier of `WIRP` (no catalog code): `PREM = (implied target − Focus median) × 100` bp per meeting, from the host's `bcb.focus.selic.<YYYY>r<N>` series (the meeting is in the Olinda filter, so X-30-01 / `REUNIAO_MAP` are not needed), latest row visible at the request `as_of` (D3); older than 8 days ⇒ `STALE_SURVEY`, none ⇒ `SURVEY_UNAVAILABLE`, no implied target ⇒ `TARGET_INDETERMINATE`. The widget shows H1–H8 always and H9 in PREM mode.
> - **Owner decisions applied:** Q-1 and Q-7 answered yes for personal local use (SGS 4389 and Focus are used); DI1 stays personal use (TradingView, off by default, labelled "Personal use").
> - **Session and inputs:** the DI1 session `d0` is the São Paulo date of the scanner capture (the previous ANBIMA business day before 09:00 or off a business day); vertices are the scanner's DI1 rates, not imported B3 settlements. Official inputs are cut at the request `as_of` only.
> - **Deliberate cuts:** the decimal backend and unit types (§4.2, PF-6); the other `rates/` core modules as specced (`di1.rs` PU/DV01/AD, `curve.rs` type, `tesouro.rs`/`vna.rs` contracts, `freshness.rs`, `calendar_port.rs`, `ids.rs`, the 24-field `arrow.rs` WIRP schema); providers `rates/**` (Tesouro Transparente connector, manual DI1 importer, B3 access gate, SPEC-0031 schedule adapter) and storage `rates/**` (append-only Parquet, PIT readers): WIRP is derived on demand from the live scan and the curated `cb.calendar`, never persisted. Also cut: the `d0 16:20 BRT` price cut-off and SGS recapture maturity (§4.6.1, §4.6.4 step 0), decision observation (`DecidedAfterSnapshot`), the licence-gate enums, and residuals / excluded vertices on the wire (computed in core only). §7.0 lists the delivered acceptance; the original §7 boxes stay open where cut.

> **Pre-flight facts (Architect draft, 2026-12-07, audited against `main` @ `ca16b0b`; round 3 re-read `/AGENTS.md` D3 and SPEC-0028 at `origin/main` @ `6fe53b8` (D3 time-of-day rule of PR #12 / `837002e` included) and SPEC-0031 at draft `f4814a3`).** These facts constrain the design below.
> - **`WIRP` and `GC` already exist** in the 82-command catalog (`crates/sentinel-core/src/commands.rs`, domain 4, `Planned`). The CI gate asserts exactly 82 functions, so **this Spec adds no command code**. "PREM" is a **modifier of `WIRP`** (`WIRP PREM`), not a new catalog entry (§4.6.7).
> - **No `rates` module exists** in any crate. There is no decimal dependency in the workspace (`rust_decimal` is absent). The numeric backend is a pre-flight decision (PF-6, §4.2).
> - **Time zones.** SPEC-0028 M2 adds `jiff` `tzdb-bundle-always` to `sentinel-core` for its calendar module. This Spec still keeps every instant→civil conversion in `sentinel-providers` and passes civil values into core, the same rule SPEC-0031 §4.1 applies to `econ_calendar`.
> - **BCB series on `main` today** are five (`SGS_CATALOG`: 432, 11, 1, 24363, 433). After SPEC-0028 M2 the catalogue holds 432 (Selic target, % a.a.), 11 (Selic daily, % a.d.), 1178 (Selic annualized base 252, % a.a.) and **4389 (CDI annualized base 252, % a.a.)**, plus `ExpectativasMercadoSelic`. This Spec uses **4389, never SGS 12** (12 is % a.d.; §4.0 S-06). It adds nothing to `official/bcb/**`.
> - **`b3_cotahist` downloads from the B3 site by default** (`DEFAULT_BASE_URL`). The owner's decision of 2026-12-07 (`docs/ledger.json`) is binding: *"COTAHIST/B3-site auto-download stays opt-in (off by default); manual import is the default path."* The P-34 audit extends that decision to TaxaSwap and DI1 settlement files. SPEC-0028 M1 encodes it as policy rows (`b3_cotahist` `opt_in_download`, `b3_di1_settlement` `opt_in_download`, `b3_taxaswap` `manual_import`, all `default_enabled = false`). **This Spec ships no code that contacts any B3 host** (§4.8.3).
> - **Storage split.** `crates/sentinel-storage/migrations/` belongs to SQLite transactional state (`StateStore`). Analytical history is DuckDB over immutable Parquet (`AnalyticalStore`, `pit_guard.rs` ranks vintages with `QUALIFY ROW_NUMBER() … ORDER BY known_at DESC, vintage_id DESC`). This Spec stores rates history **only** as append-only Parquet and adds **no SQLite table and no migration** (§4.9).
> - **DataHub.** `DataHubPublisher::publish` takes a `MarketTickEnvelope` whose `MarketTickPayload` has only `Quote` and `BookDelta`. A curve topic alone would be an incomplete contract, so **DataHub publication is deferred** to the follow-up rates UI Spec (X-30-02). v1 exposes curves and WIRP through pure functions, storage PIT reads and frozen Arrow schemas (§4.12).
> - **Calendars and the Copom schedule are not owned here.** ANBIMA business days (DU) and B3 sessions come from SPEC-0028 M2; the Copom meeting schedule comes from SPEC-0031's curated official file; the **effective-date ("vigência") rule** comes from the BCB regulation itself (Res. BCB 61/2021, S-14), applied here, not by SPEC-0031.
> - **Round-2 correction note.** PF-2 (DataHub topic) and PF-3 (`Protocol::ManualFile`) are withdrawn. PF-7, PF-8 and PF-9 no longer ask neighbour Specs to implement anything: they are replaced by the consume-only dependency gates DG-1…DG-4. The remaining PF numbers are unchanged for traceability.
> - **Round-3 correction note.** The Copom adapter follows SPEC-0031 `f4814a3` (scope pair, `VintageId`, effective completeness and health, source status separate from `ChangeKind`; §4.6.2). Every WIRP pricing input is cut at the session's price cut-off, and later information only feeds decision observation (§4.6.4). Golden 14 is recomputed with `e_1 = 1` (§4.10). Tesouro and DI1 rows follow D3 explicitly, and SGS 432/4389 rows mature only on recapture evidence under SPEC-0028 P-16 (§4.6.1, §4.9.1, X-30-04).

---

## 1. Goal

Sentinel has no Brazilian rates layer. `WIRP` and `GC` are catalog placeholders. P-34 found the domain logic worth rebuilding (DI1 PU and DV01, flat-forward interpolation, Copom-implied path, STN pricing and VNA), but the old code mixes calendars, scrapes ANBIMA, and downloads B3 files automatically.

This Spec delivers a **pure, source-cited, offline-testable rates core**:

- **`sentinel_core::rates`** (pure, no I/O):
  - explicit unit types (`Rate252Pct`, `Bp`, `Pu`, `Factor`), the 252-business-day convention, sign conventions and STN rounding rules as data;
  - DI1 contract math: PU, implied rate, DV01, the daily-adjustment correction factor and the adjustment value;
  - the flat-forward 252 curve built from DI1 settlement rates;
  - the Copom-implied policy path (`WIRP`) with explicit hypotheses, a deterministic solver, a bounded horizon, typed indeterminacy and the survey premium (`WIRP PREM`);
  - STN pricing for LTN, NTN-F, NTN-B and LFT, with VNA kinds that separate observed, computed and projected values and carry validity windows.
- **`sentinel_providers::rates`**:
  - a Tesouro Transparente connector for the ODbL dataset "Taxas dos Títulos Ofertados pelo Tesouro Direto", registered under SPEC-0028's policy manifest;
  - a **manual** DI1 settlement importer (Sentinel-neutral CSV schema, no network, no manifest);
  - adapters that turn SPEC-0028 calendars, SGS observations and SPEC-0031 Copom schedule versions into core inputs;
  - a `B3DataAccess` gate whose default is `ManualImport`.
- **`sentinel_storage::rates`**: append-only Parquet datasets (new rows and tombstones, never updates) and point-in-time readers enforcing `known_at <= as_of` in SQL.

**Measurable end state:**
- Every formula in §4.4–§4.7 reproduces its golden values (§4.10) exactly at the published decimal places.
- Both official STN worked examples (LTN `753,315323`; NTN-F `903,075616`) reproduce exactly.
- `WIRP` returns either a solved meeting path with every hypothesis listed, or a typed `Indeterminate` reason. It never silently guesses, never falls back to an invented spread, and never reads past the published schedule coverage.
- The offline test `rates_source_gate` finds no B3 or ANBIMA host string and no `println!`/`dbg!` in any rates source tree.
- Every fixture file under `crates/sentinel-providers/tests/fixtures/rates/**` carries the synthetic marker and has a `FIXTURES.toml` row with `origin = "synthetic"`.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. Paths marked *(new)* do not exist on `main`. Shared files are either **Architect pre-flight (PF) hunks** landed before branching (§4.13.2), or **approved shared implementation lines** whose exact content this Spec freezes. If a PF or dependency gate has not landed at branch time, the Spec is **blocked**; there is no fallback edit.

### Authorized Paths (Closed List)

**Core (`sentinel-core`)**
- `crates/sentinel-core/src/rates/**` *(the doc-only `mod.rs` stub is created by PF-1; everything else is new)*: `mod.rs`, `units.rs` (`Rate252Pct`, `Bp`, `Pu`, `Factor`, conversions), `rounding.rs` (STN Table 3 as data), `numeric.rs` (PF-6 backend wrapper), `di1.rs`, `curve.rs` (flat-forward), `copom.rs` (WIRP/PREM), `tesouro.rs` (LTN/NTN-F/NTN-B/LFT), `vna.rs`, `freshness.rs` (rates staleness policy), `calendar_port.rs` (adapters over `sentinel_core::calendar`, §4.1), `ids.rs` (rates-namespace instrument keys), `arrow.rs` (curve/WIRP Arrow schemas), `error.rs` (`RatesError`).
- `crates/sentinel-core/tests/rates_*.rs` *(new)*.

**Providers (`sentinel-providers`)**
- `crates/sentinel-providers/src/rates/**` *(new)*: `mod.rs` (`RATES_BUNDLED`, `register_rates_providers`), `access.rs` (`B3DataAccess` gate), `tesouro_transparente/{mod.rs,provider.toml}`, `di1_manual/mod.rs` (no `provider.toml`: local-file importer, §4.8.2), `copom_schedule.rs` (SPEC-0031 adapter, §4.6.2), `policy_inputs.rs` (SGS/Focus observation adapter, §4.6.1), `revision.rs` (row diff → new rows and tombstones, §4.9).
- `crates/sentinel-providers/tests/rates_*.rs` *(new)*.
- `crates/sentinel-providers/tests/fixtures/rates/**` *(new; synthetic only, §4.10.1)*.

**Storage (`sentinel-storage`)**
- `crates/sentinel-storage/src/rates/**` *(the doc-only `mod.rs` stub is created by PF-5; everything else is new)*: `mod.rs`, `datasets.rs` (Arrow/Parquet schemas of §4.9.2), `write.rs` (append-only writers), `pit.rs` (PIT readers).
- `crates/sentinel-storage/tests/rates_*.rs` *(new)*.

### Approved Shared Implementation Lines (inside this Spec's PR; content frozen here, nothing else in these files may change)
- `crates/sentinel-providers/src/policy/providers.toml` *(owned by SPEC-0028 M1)*: append **exactly** the `[providers.tesouro_transparente]` row and its one `[[providers.tesouro_transparente.limits]]` row given verbatim in §4.8.4. No other row is added, removed or edited. In particular the existing `b3_di1_settlement`, `b3_taxaswap` and `b3_cotahist` rows stay untouched.
- `crates/sentinel-providers/tests/fixtures/FIXTURES.toml` *(owned by SPEC-0028 M3)*: append one `[[fixture]]` row per file under `tests/fixtures/rates/**`, each with `origin = "synthetic"` and the `provider` value fixed in §4.10.1. `tests/fixtures/FAMILIES.toml` is **not** touched (its 24 PersonalBB families stay at 24).
- These lines land in the same PR as the files they describe, because SPEC-0028's `policy_gate` (rules 1, 8 and 9) and `fixtures_provenance` fail if a row exists without its manifest or fixture directory, or a manifest or fixture exists without its row. On a rebase conflict, re-append the frozen lines; never hand-merge other rows.

### Architect Pre-flight Hunks (NOT editable by the implementer; see §4.13.2)
- `crates/sentinel-core/src/lib.rs` (`pub mod rates;`, no re-exports) + doc-only stub `crates/sentinel-core/src/rates/mod.rs`: PF-1.
- `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs`, `crates/sentinel-providers/src/manifest.rs` (`sentinel_has_rates` cfg, `#[cfg(sentinel_has_rates)] pub mod rates;`, `RATES_BUNDLED` merged into the manifest scan): PF-4.
- `crates/sentinel-storage/src/lib.rs` (`pub mod rates;`, no re-exports) + doc-only stub `crates/sentinel-storage/src/rates/mod.rs`: PF-5.
- `Cargo.toml` / `crates/*/Cargo.toml` / `deny.toml` (numeric dependency, if any): PF-6.

### Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-core/src/calendar/**` (ANBIMA DU, B3 sessions, market hours): **SPEC-0028 M2**. Consumed read-only.
- `crates/sentinel-core/src/econ_calendar/**`, `crates/sentinel-providers/src/official/econ_calendar/**` (Copom schedule versions and the curated-file loader): **SPEC-0031**. Consumed read-only.
- `crates/sentinel-providers/src/official/bcb/**` (SGS catalogue, windowing, Olinda Focus parsers): **SPEC-0004 / SPEC-0028 M2**. Consumed read-only.
- `crates/sentinel-providers/src/policy/**` except the frozen lines above, `src/http/**`, `src/rate_limit/**`, `src/registry/**`, `tests/fixture_families.rs`, `tests/fixtures/FAMILIES.toml`: **SPEC-0028**.
- `crates/sentinel-core/src/{datahub.rs,provider.rs,bitemporal.rs,freshness.rs,error.rs,commands.rs,registry.rs}`: no new `DataHubTopic`, no `MarketTickPayload` variant, no `Protocol` variant, no command-status promotion.
- `crates/sentinel-storage/src/{analytical/**,state/**,pit_guard.rs,blocking.rs,error.rs}`, `crates/sentinel-storage/migrations/**`: SPEC-0003. Read-only; `blocking.rs` and `pit_guard.rs` may be **called** from `src/rates/**`, never edited.
- News, fundamentals PIT, `ECAL`: their own Specs.
- `crates/sentinel-providers/src/official/b3_cotahist/**`: SPEC-0004 / P-04 amendment / SPEC-0028.
- `apps/desktop/**` (all `WIRP`/`GC` UI) and any DataHub wiring: the follow-up rates UI Spec.
- `crates/sentinel-core/src/rosetta/**`: SPEC-0025.

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `docs/architecture/**`, `docs/research/**`, `docs/ledger.json`
- `specs/**` (except status updates by Architect/Human)
- `crates/*/benches/**`, reference benchmarks, `tools/**`, `.github/**`, `Cargo.lock`

---

## 3. Out of Scope

- **Any automated download from B3** (DI1 settlement files, TaxaSwap, COTAHIST, `Ajustes do pregão`, BVBG files). Only the gate type and its refusal path ship here (§4.8.3). An authorized integration is a future Spec and must go through SPEC-0028's `FetchMode` opt-in gate.
- **Any collection from ANBIMA** (IPCA projections, VNA, secondary-market rates, holiday XLS). ANBIMA's terms forbid automated collection (S-10). Holidays reach Sentinel only through SPEC-0028 M2.
- **ANBIMA's IPCA projection methodology** (P-34 note: "não portar a projeção de IPCA da ANBIMA").
- **Ingesting SGS or Focus data.** SPEC-0028 M2 owns the BCB catalogue and parsers; this Spec reads already-stored `MacroObservation`s (or caller-supplied slices) through `policy_inputs.rs`.
- **Owning or persisting the Copom schedule.** SPEC-0031 owns the curated loader and the version model; this Spec reads versions and one snapshot meta supplied by the caller.
- **DataHub publication** (`DataHubTopic`, `MarketTickPayload` variant, `TopicPolicy`) of curves or WIRP runs: X-30-02, follow-up rates UI Spec.
- **Any SQLite table, migration or in-place update** for rates history.
- B3 Copom digital options as a probability source (B3 OC 047/2025 exists, S-13), DI1 options, swaps (DI×Pré, DI×IPCA, TaxaSwap), DAP/DDI/FRC, cupom cambial.
- NTN-C pricing beyond the rounding table rows (the instrument is legacy). NTN-B Principal computed pricing and the Tesouro Renda+/Educa+ products (formulas not in S-04, §4.7.6). Observed prices for these still ingest.
- Intraday/real-time DI1 quotes (they need a licensed real-time feed; BYOK, a future Spec).
- UI widgets, IPC commands and promoting `WIRP`/`GC` above `Planned`.
- Credit curves, corporate bonds (debêntures), CRI/CRA.
- Executing anything from a downloaded archive (P-34: "Nunca executar o .exe do ZIP").

---

## 4. Contracts & Types

### 4.0 Source register (verifiable citations, checked 2026-12-07)

Status legend:
- **V**: read in the official document on 2026-12-07.
- **O**: observed API behaviour on a sample. It is a fact about one response, not a documented rule.
- **U**: unconfirmed; the Spec MUST NOT treat it as validated, and code paths depending on it are gated or flagged.

| ID | Source (official) | Facts used | Status |
|---|---|---|---|
| S-01 | B3, *Ofício Circular 034/2025-VPC* (17 Jul 2025), Annex 1 "Contrato Futuro de Taxa Média de Depósitos Interfinanceiros de Um Dia (DI1)": <https://www.b3.com.br/data/files/BB/B1/68/03/49818910A3717F79AC094EA8/OC%20034-2025-VPC%20ALTERACAO%20DO%20CONTRATO%20FUTURO%20DE%20DI%20E%20REPUBLICACAO%20DOS%20CONTRATOS%20DE%20JUROS_PT.pdf> | See the list after the table. | V |
| S-02 | B3 DI1 product page: <https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/juros/futuro-de-taxa-media-de-depositos-interfinanceiros-de-um-dia.htm> | "O contrato vale 100.000 pontos no vencimento"; settlement-price VWAP "janela de 10 minutos (16h10 às 16h20)". | V |
| S-03 | B3 DI training page "04 – Especificações do Contrato": <https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/juros/programa-de-treinamento-di/04-especificacoes-do-contrato.htm> | Month letters `F G H J K M N Q U V X Z`; hours "09:00 a.m. a 06:00 p.m.". The page also shows a stale code "DII" and a stale tick, so it is treated as secondary. | U (hours), V-secondary (letters) |
| S-04 | STN, *Metodologia de Cálculo dos Títulos Públicos Federais Ofertados nos Leilões Primários* (file `Metodologia de Calculo - 290424.pdf`): <https://cdn.tesouro.gov.br/sistemas-internos/apex/producao/sistemas/thot/arquivos/publicacoes/26310_1658601/Metodologia%20de%20Calculo%20-%20290424.pdf> | See the list after the table. | V |
| S-05 | BCB, *Copom – Definição e histórico*: <https://www.bcb.gov.br/htms/copom_normas/a-hist.asp?frame=1> | Legacy page ("a partir das 18h", "Relatório de Inflação"). **Superseded by S-14** for the effective date and the communiqué time. Kept only as history. | V (superseded) |
| S-06 | BCB SGS API, series 432, 4389 and 12: <https://api.bcb.gov.br/dados/serie/bcdata.sgs.432/dados?formato=json&dataInicial=15/09/2024&dataFinal=21/09/2024> (same URL shape for `sgs.4389` and `sgs.12`) | 432: `18/09/2024 → 10.50`, `19/09/2024 → 10.75` (the new target appears on the business day after the decision). 4389 over the same days: `18/09/2024 → 10.40`, `19/09/2024 → 10.65` (CDI − target = −10 bp, both in % a.a., 2 decimals). Latest rows on 2026-12-07: 4389 `04/12/2026 → 13.65`; 12 `04/12/2026 → 0.050788` (% a.d.; `(1 + 0.050788/100)^252 − 1 = 13.6500 %`); 432 also returned **future-dated** rows up to `09/12/2026` (forward-filled). | O |
| S-07 | BCB open-data portal (CKAN API `package_search`): `11-taxa-de-juros---selic`, `1178-taxa-de-juros---selic-anualizada-base-252`, `432-taxa-de-juros---meta-selic-definida-pelo-copom` | `license_id = odc-odbl` for these three. Series 11 notes: "A partir de 26 de março de 2025 … Consultas por período de datas serão limitadas a 10 anos". SGS 11 is "% a.d.". A `package_search` for `4389` and for `CDI` returned **zero** datasets on 2026-12-07: no licence statement exists for the CDI mirror. | V (11, 432, 1178); U (4389, 12) |
| S-08 | BCB Olinda `Expectativas` `$metadata`: <https://olinda.bcb.gov.br/olinda/servico/Expectativas/versao/v1/odata/$metadata> | EntitySet `ExpectativasMercadoSelic` with `Indicador`, `Data`, `Reuniao` (String), `Media`, `Mediana`, `DesvioPadrao`, `Minimo`, `Maximo`, `numeroRespondentes`, `baseCalculo`. The value format of `Reuniao` is not documented. Dataset licence not checked. | V (fields), U (`Reuniao` format, licence) |
| S-09 | Tesouro Transparente CKAN dataset `df56aa42-484a-4a59-8184-7676580c81e3`, "Taxas dos Títulos Ofertados pelo Tesouro Direto": <https://www.tesourotransparente.gov.br/ckan/dataset/df56aa42-484a-4a59-8184-7676580c81e3> | See the list after the table. | V (licence, header, frequency); U (encoding, revision cadence, row order) |
| S-10 | ANBIMA feriados <https://www.anbima.com.br/feriados/> and Termos de Uso <https://www.anbima.com.br/pt_br/termos-de-uso.htm> (updated 1 Jul 2026) | Feriados: "Esta listagem não inclui os feriados municipais, eleições e o último dia do ano." Terms cl. 2.4: "terminantemente proibida a utilização de aplicativos spider ou de mineração de dados". Cl. 8.2 forbids use of its databases without written authorization. | V |
| S-11 | B3 Termos de Uso: <https://www.b3.com.br/pt_br/termos-de-uso/> | The page returned "Erro 500" on 2026-12-07. The audit's claim that B3 forbids automated collection is **not re-verified** here. The owner decision (ledger, 2026-12-07) governs regardless. | U |
| S-12 | IBGE SIDRA API, agregado 1737 metadata: <https://servicodados.ibge.gov.br/api/v3/agregados/1737/metadados> | Variable `2266` "IPCA - Número-índice (base: dezembro de 1993 = 100)", monthly. | V |
| S-13 | B3 *Ofício Circular 047/2025-PRE* (Copom option contract amendment) | Title only; contents not read. | U |
| S-14 | BCB, **Resolução BCB nº 61, de 13 de janeiro de 2021** (Regulamento do Copom), DOU 14/1/2021, Seção 1, p. 219/220. Official text via the BCB normative search API: <https://www.bcb.gov.br/api/conteudo/app/normativos/exibenormativo?p1=Resolu%C3%A7%C3%A3o%20BCB&p2=61> (record `Revogado = False`, `Cancelado = False`, `VersaoNormativo = 1.0`, no `Atualizacoes`, on 2026-12-07). It revoked Circular 3.868/2017. | See the list after the table. | V |

**S-01 facts (B3 DI1 contract):**
- Object: "acumulação da Taxa DI, divulgada pela B3".
- Quote: "Taxa de juros efetiva anual, base 252 dias úteis, com três casas decimais".
- Tick: "0,001 ponto de taxa … até 3 meses; 0,005 ponto de taxa … acima de 3 meses", effective "a partir de 18/08/2025".
- Maturity: "Primeiro dia de sessão de negociação … do mês de vencimento". Last trading day: "Dia de sessão de negociação imediatamente anterior ao vencimento". Months: "Todos os meses".
- `PO = 100.000 / (1 + i/100)^(n/252)`, where `n` = "dias úteis … entre a data da operação, inclusive, e a data de vencimento do contrato, exclusive".
- `AD_t = (PA_t − PO) × M × N` and `AD_t = [PA_t − (PA_{t−1} × FC_t)] × M × N`, with `FC_t = (1 + DI_{t−1}/100)^(1/252)` (one business day) or `FC_t = ∏_{j=1..n} (1 + DI_{t−j}/100)^(1/252)` (several). `DI` has "até seis casas decimais".
- "Na data de vencimento … o preço de ajuste será de 100.000". Positive `AD` is "creditado ao comprador da posição em PU (vendedor original em taxa)".
- "dia útil" follows CMN *Resolução 4.880/2020*; "dia de sessão de negociação" follows the "calendário divulgado pela B3".
- Extraordinary-holiday rule: no correction when no Taxa DI is published; maturity is postponed to the next session.

**S-04 facts (STN methodology):**
- Table 1 (instruments), Table 2 (formulas) and **Table 3** (rounding/truncation rules, reproduced in §4.2.3).
- Base dates: LFT/NTN-C "01/07/2000", NTN-B "15/07/2000"; face value R$ 1.000.
- `du` = "dias úteis entre a data de liquidação (inclusive) e a data de vencimento (exclusive)".
- NTN-B projection factor `pr1 = dc(liquidação − 15º dia do mês atual ou anterior) / dc(15º dia do mês posterior ou atual − 15º dia do mês atual ou anterior)`.
- LFT example: the VNA is carried to settlement with the Meta Selic over one business day, `(1 + Meta)^(1/252)`.
- Worked hypothetical examples: LTN 14,36 %, du 532 → `753,315323`; NTN-F 13,66 % → `903,075616` with flows `48,80885`; NTN-B semester flow `2,956301`.

**S-09 facts (Tesouro Transparente):**
- License "Licença Aberta para Bases de Dados (ODbL) do Open Data Commons"; frequency "Diariamente"; data since "janeiro de 2002".
- CSV URL `…/resource/796d2059-14e9-44e3-80c9-2d9e30b405c1/download/precotaxatesourodireto.csv`.
- Header observed via a byte-range GET: `Tipo Titulo;Data Vencimento;Data Base;Taxa Compra Manha;Taxa Venda Manha;PU Compra Manha;PU Venda Manha;PU Base Manha`, with `;` separator and `,` decimal.
- The metadata PDF says values may be revised.

**S-14 facts (Res. BCB 61/2021, Regulamento Anexo; quoted verbatim):**
- Art. 1º, § 2º: "O período de vigência da meta para a Taxa Selic terá início no dia útil seguinte ao do término de cada reunião do Copom."
- Art. 3º: "O Copom reunir-se-á ordinariamente oito vezes por ano e extraordinariamente por convocação do Presidente." Parágrafo único: the annual calendar of ordinary meetings is published by Comunicado "até o final do mês de junho do ano anterior …, admitidos ajustes até o último dia do ano em que ocorrer a divulgação".
- Art. 7º, caput: "O Comunicado da decisão do Copom será divulgado na data da segunda sessão da reunião ordinária, a partir das 18h30 (dezoito horas e trinta minutos) e imediatamente após o término da sessão." § 2º: for an extraordinary meeting, the time "será determinado pelo Diretor de Política Monetária".
- The regulation does not define which business-day calendar "dia útil" means. Sentinel maps it to the ANBIMA national business day (SPEC-0028 `Anbima`, which follows the national holidays of CMN Res. 4.880/2020 cited by S-01). This mapping is **Sentinel's interpretation**, consistent with the S-06 observation; it is named in hypothesis H3.

**Rule:** any constant, endpoint, formula or licence statement in code MUST carry a doc comment with its `S-xx` id. A `U` item MUST be behind a typed flag (`Unconfirmed`), a typed licence gate, or a config input, never a silent default presented as official.

### 4.1 Calendars: consumed from SPEC-0028 M2 through rates-local ports

SPEC-0028 M2 publishes `sentinel_core::calendar::{Anbima, B3Sessions, CalendarError}`:
- `Anbima` covers 1998-01-01..=2099-12-31: `is_business_day`, `business_days(start, end)` over `[start, end)` (0 when `end ≤ start`) and `add_business_days(date, n)`.
- `B3Sessions` covers dates ≥ 1998-01-01: `is_session`.
- Out-of-coverage dates give `CalendarError::OutsideCoverage { calendar, date }`.

This Spec defines two **rates-local ports** in `rates/calendar_port.rs` and implements them itself over those types. No neighbour Spec implements anything for this Spec. The ports exist so that tests can inject call-recording synthetic calendars (§7 separation test).

```rust
/// ANBIMA national business days ("dia útil"). Used for every `du`/`n` count,
/// every 252-base exponent and the Copom effective-date rule (§4.6.2).
pub trait BusinessDays: Send + Sync {
    fn calendar_id(&self) -> &'static str;                         // e.g. "sentinel_core::calendar::Anbima"
    fn is_business_day(&self, d: Date) -> Result<bool, RatesError>;
    /// Business days in [from, to): from inclusive, to exclusive (S-01, S-04). Err if to < from.
    fn business_days_between(&self, from: Date, to: Date) -> Result<u32, RatesError>;
    /// The first business day strictly after `d`.
    fn next_business_day_after(&self, d: Date) -> Result<Date, RatesError>;
}

/// B3 trading sessions (MIC BVMF). Used ONLY for DI1 maturity dates, the last
/// trading day and settlement-snapshot staleness. Never used for accrual.
pub trait Sessions: Send + Sync {
    fn calendar_id(&self) -> &'static str;                         // e.g. "sentinel_core::calendar::B3Sessions"
    fn is_session(&self, d: Date) -> Result<bool, RatesError>;
    fn first_session_of_month(&self, year: i16, month: i8) -> Result<Date, RatesError>;
    fn previous_session(&self, d: Date) -> Result<Date, RatesError>;
}

pub struct AnbimaPort;      // impl BusinessDays over sentinel_core::calendar::Anbima
pub struct B3SessionsPort;  // impl Sessions over sentinel_core::calendar::B3Sessions
```

**Adapter rules (`AnbimaPort`, `B3SessionsPort`):**
- `CalendarError::OutsideCoverage{calendar, date}` maps to `RatesError::CalendarOutOfCoverage{calendar, date}`. Any other `CalendarError` maps to `RatesError::Calendar(String)`.
- `business_days_between` checks both endpoints with `is_business_day` first (coverage), then calls `Anbima::business_days`. A negative or reversed interval is `Err(RatesError::ReversedInterval)`, never 0.
- `next_business_day_after(d)` scans `d + 1, d + 2, …` with `Anbima::is_business_day` and returns the first `true`, for at most 31 calendar days (otherwise `Err(RatesError::Calendar)`). It does not rely on how `add_business_days` treats a non-business start date, so a meeting that ends on a weekend or holiday still gets the next business day (S-14).
- `first_session_of_month` scans day 1..=last day of the month with `B3Sessions::is_session` (≤ 31 calls) and returns the first `true`. A month with no session is `Err(RatesError::NoSessionInMonth)`.
- `previous_session(d)` scans `d − 1, d − 2, …` for at most 31 calendar days. No hit is `Err(RatesError::NoSessionInMonth)`.
- `calendar_id` is a constant. The holiday tables are compiled code in SPEC-0028, so the version of a result is the crate version, recorded as `calendar_versions` in outputs.

**Separation rules (binding):**
1. **`du`/`n` always come from `BusinessDays`**, never from `Sessions`. Canonical divergence: ANBIMA's list "não inclui … o último dia do ano" (S-10), so the last weekday of the year is a DU, while SPEC-0028 `B3Sessions` returns `false` for it. The test uses synthetic port doubles where the two differ.
2. **DI1 maturity = `Sessions::first_session_of_month`** (S-01). Its `n` is still counted with `BusinessDays`.
3. **Copom effective date ("vigência")** = `BusinessDays::next_business_day_after(decision_date)` (S-14 Art. 1º § 2º). The rule is `EffectiveDateRule::NextBusinessDayResBcb61`, listed in H3. It is never taken from SPEC-0031, whose loader supplies dates only.
4. **Time zone**: all cut-offs are `America/Sao_Paulo` civil times. Providers convert instants to civil `(Date, Time)` with the bundled tzdb and pass civil values into core.
5. **Coverage**: if any date needed falls outside a calendar's coverage, the result is `Err(RatesError::CalendarOutOfCoverage{calendar, date})`. There is never a weekday-only fallback.

### 4.2 Numeric policy and units

#### 4.2.1 Representation and backend
- Monetary values, PUs, rates, factors and probabilities are **decimals**. The backend is decided in **PF-6**:
  - **(a)** a decimal crate (e.g. `rust_decimal`, MIT/Apache, S6-compatible), or
  - **(b)** no new dependency: an `i128` scaled fixed-point type for storage, truncation and rounding, plus `f64` only inside `pow`/`ln`/`exp`.
- Either way, **truncation and rounding operate on an exact decimal representation**, never on an `f64` printed with `{:.6}`.
- Transcendental steps must have a relative error ≤ `1e-13`. When a pre-truncation value lies within `1e-9` of a truncation boundary, the function returns its value **and** a `PrecisionBoundary` warning. Tests assert the flag on a constructed boundary case.

#### 4.2.2 Unit types (`rates/units.rs`; every public signature uses them, never a bare number)

| Type | Meaning | Unit and example | Conversion rule |
|---|---|---|---|
| `Rate252Pct(Decimal)` | Annual effective rate, exponential, base 252 DU | **percent per year**: `13.250` = 13,250 % a.a. | Used in a formula only as `i/100` (§4.4–§4.7 write the `/100` explicitly). |
| `DailyRatePct(Decimal)` | Rate for one business day | percent per day: SGS 11 `% a.d.` | Used as `(1 + x/100)`. Never mixed with `Rate252Pct`. |
| `Bp(Decimal)` | Basis points | `1 bp = 0.01` percentage point | `Bp = (Rate252Pct_a − Rate252Pct_b) × 100`; `Rate252Pct = Rate252Pct + Bp/100`. |
| `Pu(Decimal)` | Price per unit, points (DI1) or R$ (STN) | DI1 base 100000; LTN/NTN-F R$ per 1000 face; LFT/NTN-B R$ | — |
| `CotacaoPct(Decimal)` | STN cotação | percent of VNA (base 100) | `PU = cotação/100 × VNA`. |
| `Factor(Decimal)` | Dimensionless compounding factor | `1.000455…` | — |
| `Probability(Decimal)` | Display probability | `[0, 1]`, 4 decimals | — |
| `Du(u32)` | Business-day count from `BusinessDays` | — | Exponents are `Du/252`, written explicitly. |

- **`f64` boundary.** `f64` appears only (1) in `MacroObservation::value` read from SPEC-0028/SPEC-0003 storage, and (2) inside transcendental evaluation under PF-6 (b). An `f64` input is converted at the provider boundary (`policy_inputs.rs`) by formatting it with Rust's shortest round-trip `Display` and parsing that string as an exact decimal. A non-finite value is `Err(RatesError::InvalidInput)`. `as` casts and binary expansion are forbidden. SGS 432 and 4389 publish 2 decimals (S-06), so this conversion is exact for them.
- **Arrow decimals.** Outputs are rounded **only at the Arrow/presentation boundary**, half-up away from zero, to the scale of the column (§4.12). Internal values stay unrounded unless an STN rule (§4.2.3) applies.

#### 4.2.3 STN Table 3 as data (S-04, verbatim; `A` = arredondar, `T` = truncar)

| Variable | LTN | LFT | NTN-B | NTN-C | NTN-F |
|---|---|---|---|---|---|
| Juros semestrais | – | – | A6 | A6 | A5 |
| Projeções | – | – | A2 | A2 | – |
| Fator acumulado taxa Selic | – | A16 | – | – | – |
| Fluxo de pagamento descontado | – | – | A10 | A10 | A9 |
| Fator pro rata (projeções) | – | – | T14 | T14 | – |
| Fator acumulado índice de preços | – | – | T16 | T16 | – |
| Taxa de retorno (% a.a.) | T6 | T6 | T6 | T6 | T6 |
| VNA / VNA projetado | – | T6 | T6 | T6 | – |
| PU | T6 | T6 | T6 | T6 | T6 |
| Exponencial de dias | T14 | T14 | T14 | T14 | T14 |
| Cotação (%) | – | T4 | T4 | T4 | – |
| Valor financeiro | T2 | T2 | T2 | T2 | T2 |

- Base: LTN and NTN-F are base 1000; LFT, NTN-B and NTN-C are base 100 (cotação).
- Footnote: the rate "deve ser truncada após 6 casas decimais".
- Encoded as `const STN_ROUNDING: &[(StnInstrument, StnVariable, RoundMode, u8)]`, with a table-driven test enumerating all 39 non-empty cells.
- **Rounding mode for `A` is not stated in S-04 (U).** Sentinel uses half-up away from zero on the exact decimal and reports `RoundingAssumption::HalfUpForStnA` in pricing outputs. Goldens avoid exact ties (open question Q-3).
- **Truncation is toward zero**; this matters for negative LFT spreads such as `-0,0200`.

#### 4.2.4 Values without an official rounding rule
- **DI1 `PO`/PU, `FC_t` and `AD_t`: S-01 states no rounding.** Sentinel computes them unrounded at backend precision, exposes them unrounded, and rounds **only in presentation**: PU to 2 decimals, AD to cents.
- Settlement PUs *imported* from a source are stored exactly as received (up to 8 decimals; more is a quarantine, §4.8.2).
- No function may claim to reproduce a B3-published PU to more decimals than the source file shows.

### 4.3 Sign conventions (binding, test-asserted)

| Quantity | Definition (units explicit) | Sign |
|---|---|---|
| `bp` | `0.01` percentage point of a `Rate252Pct` | — |
| `dv01_pu(i, n)` | `PU(i, n) − PU(i + 0.01, n)`, with `i` in % a.a. (`+0.01` = +1 bp) | **> 0** for `n > 0` |
| `dv01_brl` | `dv01_pu × M × N`, with `M` = R$ per PU point (S-01: set by B3; S-02: R$ 1,00) | sign of `N` |
| DI1 position `N` | Stored **in PU terms**: `N > 0` = comprado em PU = vendido em taxa ("dado"); `N < 0` = vendido em PU = comprado em taxa ("tomado") | — |
| P&L for `+Δ` bp | `≈ −Δ × dv01_pu × M × N` | rates up ⇒ PU-long loses |
| `AD_t` | S-01 formulas, credited to the PU buyer when positive | as S-01 |
| Forward `f(a,b)` | `Rate252Pct` implied between DU `a` and `b` | > spot if the curve slopes up |
| WIRP `Δ_k` | `(target_k − target_{k−1}) × 100`, in bp, both targets in % a.a. | **> 0 = hike** |
| `PREM_k` | `(target_k(implied) − Mediana_k) × 100`, in bp, both in % a.a. | > 0 = market prices more tightening than the survey |
| Spread `s` | `(CDI4389_d − target432_d) × 100`, in bp | usually < 0 |

### 4.4 DI1 (`rates/di1.rs`)

```rust
pub struct Di1ContractMonth { pub year: i16, pub month: i8 }      // ticker form DI1<letter><yy>
pub struct Di1Contract { pub month: Di1ContractMonth, pub maturity: Date } // maturity per §4.1 rule 2

pub fn di1_ticker(m: Di1ContractMonth) -> Result<String, RatesError>;        // "DI1F27"; letters S-03 (V-secondary); year 2000..=2099
pub fn di1_parse_ticker(s: &str) -> Result<Di1ContractMonth, RatesError>;   // <yy> ⇒ year 2000 + yy
pub fn di1_pu(rate: Rate252Pct, n: Du) -> Result<Pu, RatesError>;
pub fn di1_rate_from_pu(pu: Pu, n: Du) -> Result<Rate252Pct, RatesError>;   // n == 0 ⇒ Err(ZeroTenor)
pub fn di1_dv01_pu(rate: Rate252Pct, n: Du) -> Result<Pu, RatesError>;      // §4.3 forward bump
pub fn di1_dv01_pu_analytic(rate: Rate252Pct, n: Du) -> Result<Pu, RatesError>;
pub fn di1_correction_factor(di_rates: &[Rate252Pct]) -> Result<Factor, RatesError>; // 1..=n days, oldest first
pub fn di1_daily_adjustment(pa_t: Pu, prev: AdjustmentBase, m_brl: Decimal, n_contracts: i64)
    -> Result<Decimal, RatesError>;  // R$; AdjustmentBase::TradeToday{po: Pu} | Carried{pa_prev: Pu, fc: Factor}
```

**Formulas (S-01; `i` in % a.a., `n` in DU):**
- `PU(i, n) = 100000 / (1 + i/100)^(n/252)`; `n == 0` ⇒ `PU = 100000` (S-01 "preço de ajuste será de 100.000").
- `i(PU, n) = ((100000 / PU)^(252/n) − 1) × 100`.
- `dv01_pu(i, n) = PU(i, n) − PU(i + 0.01, n)`.
- `dv01_pu_analytic(i, n) = PU(i, n) × (n/252) / (1 + i/100) × 0.0001` (first-order derivative for a 1 bp move).
- `FC = ∏_{j=1..n} (1 + DI_{t−j}/100)^(1/252)` (one factor per business day).
- `AD_t = (PA_t − PO) × M × N` for a trade today; `AD_t = (PA_t − PA_{t−1} × FC_t) × M × N` for a carried position.

**Inputs:**
- `n` = `business_days_between(trade_or_as_of_date, maturity)`.
- The quote has at most 3 decimals (S-01); more decimals ⇒ `Err(QuotePrecision)`.
- Rates ≤ −100 % ⇒ `Err(InvalidRate)`.

**Tick validation (optional helper):**
- tick 0.001 if the time to maturity is ≤ 3 months, 0.005 otherwise, for trades dated on or after 2025-08-18 (S-01);
- the "3 months" boundary definition is not stated (U), so the helper returns `TickCheck::Unknown` within ±3 calendar days of the boundary.

### 4.5 Flat-forward 252 curve (`rates/curve.rs`)

```rust
pub struct CurveVertex { pub du: Du, pub rate: Rate252Pct, pub source: VertexSource, pub known_at: Timestamp, pub vintage_id: VintageId }
pub enum VertexSource { Di1Settlement { contract: Di1ContractMonth, session: Date } }
pub struct FlatForwardCurve { /* sorted unique du, session_date, as_of, vintage ids */ }

impl FlatForwardCurve {
    pub fn build(as_of: Timestamp, price_cutoff: Timestamp, vertices: Vec<CurveVertex>, policy: CurvePolicy)
        -> Result<Self, RatesError>;   // price_cutoff = session 16:20 America/Sao_Paulo as UTC, converted in providers (§4.1 rule 4)
    pub fn factor(&self, du: Du) -> Result<Factor, RatesError>;
    pub fn rate(&self, du: Du) -> Result<Rate252Pct, RatesError>;
    pub fn forward(&self, du_a: Du, du_b: Du) -> Result<Rate252Pct, RatesError>;
}
pub struct CurvePolicy { pub extrapolation: Extrapolation /* None (default) | FlatLastForward */, pub min_vertices: u8 /* default 2 */ }
```

**Formulas (`r` in % a.a.):**
- Vertex factor: `F_x = (1 + r_x/100)^(x/252)`.
- Interior point, `du_a < du < du_b`: `factor(du) = F_a × (F_b / F_a)^((du − du_a)/(du_b − du_a))`.
- Spot rate: `rate(du) = (factor(du)^(252/du) − 1) × 100`.
- Forward: `forward(a, b) = ((factor(b) / factor(a))^(252/(b − a)) − 1) × 100`.

**Rules:**
- **Short end:** anchored at `(du = 0, F = 1)`. The rate at `du = 1` comes from the first segment. There is no overnight CDI vertex in v1: the CDI of the snapshot day is not published inside the 16:10–16:20 settlement window (S-02), and WIRP carries CDI through its own regime 0 (§4.6.3), not through the curve.
- **Beyond the last vertex:** `Err(OutOfRange)` unless `Extrapolation::FlatLastForward`, which sets `extrapolated = true` on the result.
- **Vertex validation:**
  - every vertex comes from the same `session` date;
  - DU values are unique;
  - `du > 0`;
  - every vertex satisfies `known_at <= as_of`;
  - every vertex satisfies `known_at >= price_cutoff(session)` (§4.6.4 step 0: `session 16:20 America/Sao_Paulo`, the end of the S-02 settlement window). A settlement cannot be known before it is struck, so an earlier `known_at` is look-ahead under D3 ⇒ `Err(VertexKnownBeforeSettlement)`. The importer quarantines such rows first (§4.8.2);
  - a negative forward is allowed, but the curve carries a `NegativeForward{du_a,du_b}` diagnostic.
- **Mixed sessions** ⇒ `Err(MixedSessions)`. Two vertices with the same `du` but different rates ⇒ `Err(DuplicateVertex)`.

### 4.6 Copom-implied path: `WIRP` and `WIRP PREM` (`rates/copom.rs`)

#### 4.6.1 Policy-rate inputs and licence gates (`providers/rates/policy_inputs.rs` → core)

```rust
pub struct RateObs {                       // one SGS vintage, already converted at the provider boundary
    pub observation_date: Date,
    pub value: Rate252Pct,                 // % a.a. (432 and 4389 only)
    pub known_at: Timestamp,               // MacroObservation::known_at (SPEC-0028 P-16: Fetch basis, first_seen of the segment)
    pub vintage_id: VintageId,
    pub evidence: ObsEvidence,
}
pub enum ObsEvidence {
    /// This vintage itself proves a capture on or after its observation date: `is_preliminary == false`
    /// and civil date (America/Sao_Paulo) of `known_at` >= `observation_date`.
    Recaptured,
    /// Anything else: a preliminary (forward-filled) row, or a vintage first held before its
    /// observation date. It never becomes `Recaptured` by itself (rule below).
    ProjectionFill,
}
pub struct PolicyRateInputs {
    pub target_432: Vec<RateObs>,          // SGS 432, Meta Selic, % a.a. (S-06, S-07 ODbL)
    pub cdi: CdiInput,
}
pub enum CdiInput {
    /// Default until Q-1 is answered: the CDI licence is U (S-07).
    NotAuthorized,
    /// SGS 4389, CDI annualized base 252, % a.a. (S-06). Requires the owner's licence decision.
    Sgs4389 { obs: Vec<RateObs>, licence: LicenceDecisionRef },
}
pub struct LicenceDecisionRef { pub decided_on: Date, pub reference: String } // e.g. "docs/ledger.json 2027-01-10"
```

- `policy_inputs.rs` reads `MacroObservation`s for series 432 and 4389 (series ids as SPEC-0028 M2 defines them) from caller-supplied slices or from `AnalyticalStore::query_macro_pit_arrow`, with `known_at <=` the cut-off that §4.6.4 step 0 assigns to the use (pricing or decision observation). It converts `value: f64` with the §4.2.2 rule and classifies `evidence` per vintage with the bundled tzdb.
- **SGS 12 is never used** (it is % a.d.). Mixing 12 with 432 is a unit error of about `−1200 bp`.
- **Maturity by recapture evidence (S-06 forward-fill under SPEC-0028 P-16).** SGS 432 returns future-dated rows (S-06). Under the P-16 fold (SPEC-0028 §4.6.2 rule 3), an identical recapture only extends `last_seen` and keeps `known_at = first_seen`. A forward-filled row would therefore keep a `known_at` dated before its observation date for ever, including a Copom **hold**, whose value never changes. The rule is:
  1. For each `(series, observation_date)`, take the PIT-latest vintage by `(known_at, vintage_id)` with `known_at <=` the cut-off. The date is **usable** only if that vintage is `Recaptured`. A `ProjectionFill` vintage makes the date unusable at that cut-off.
  2. **Promotion comes only from a verifiable recapture**: a vintage with `is_preliminary == false` whose own `known_at` (its first capture) falls on or after the observation date. Under P-16 such a vintage exists exactly when the recapture changed `(value, is_preliminary)`. That happens when the ingest marks forward-filled rows preliminary, which X-30-04 asks SPEC-0028 M2 to do for 432 and 4389.
  3. **None of these is evidence:** the passage of time (`as_of` or the cut-off reaching the observation date); the projected future value itself; and `last_seen` or any other current-state field. `last_seen` is overwritten by later captures and has no history at a past `as_of`, so `policy_inputs.rs` never reads it.
  4. Until X-30-04 lands, a forward-filled row that is recaptured unchanged (an `Extend`) stays `ProjectionFill`. WIRP is then fail-closed (`SpreadUnavailable` or `Pending`), which is late but never look-ahead.
- `ProjectionFill` dates are excluded from `target_0`, from H2 and from decision observation (§4.6.4).
- **Focus (PREM):** `SurveyInput::NotAuthorized` (default until Q-7) or `SurveyInput::FocusSelic { rows: Vec<FocusSelicRow>, licence: LicenceDecisionRef }`, with `FocusSelicRow { reuniao: String, data: Date, mediana: Rate252Pct, base_calculo: u8, known_at, vintage_id }` built from SPEC-0028 M2's `ExpectativasMercadoSelic` parser output. If that output does not carry `Reuniao` per row, `FocusSelic` cannot be built, and PREM is `PremIndeterminate(SurveyMeetingUnavailable)` until the cross-Spec request X-30-01 lands. Nothing is guessed.

#### 4.6.2 Copom schedule input (consumed from SPEC-0031; `providers/rates/copom_schedule.rs` → core)

```rust
/// The Copom feed this Spec reads (SPEC-0031 §4.7.5 curated loader).
pub const COPOM_SOURCE_PROVIDER: &str = "curated_official";   // ProviderId
pub const COPOM_SCOPE: &str = "bcb:copom";                      // CalendarScope "<authority-lowercase>:<calendar_key>"

/// One stamped SPEC-0031 snapshot as the caller holds it. SPEC-0031 computes the effective
/// values in `SnapshotDiff`; the caller keeps them next to the meta (persisting either is not this Spec's concern).
pub struct CopomSnapshotRecord {
    pub meta: CalendarSnapshotMeta,              // snapshot_id: VintageId, source_provider, scope, captured_at, capture_health, coverage, completeness
    pub effective_completeness: Completeness,    // SnapshotDiff::effective_completeness of the diff that stamped `meta`
    pub effective_health: CaptureHealth,         // SnapshotDiff::effective_health of that diff
}

pub struct CopomScheduleView {             // pure core input, built by the providers adapter
    pub snapshot_id: VintageId,            // CalendarSnapshotMeta::snapshot_id
    pub snapshot_captured_at: Timestamp,   // CalendarSnapshotMeta::captured_at (<= price_cutoff)
    pub coverage_start: Date,              // inclusive, America/Sao_Paulo civil date
    pub coverage_end: Date,                // exclusive, America/Sao_Paulo civil date
    pub meetings: Vec<CopomMeeting>,       // sorted by (decision_date, meeting_id)
}
pub struct CopomMeeting {
    pub meeting_id: String,                // ReleaseEventKey::source_event_id (curated `id`), unique inside the (provider, scope) pair
    pub decision_date: Date,               // civil date of the policy_decision event (end of the meeting)
    pub source_status: SourceStatus,       // from ReleaseEventContent::status (what the source says)
    pub last_change: ScheduleChange,       // from ReleaseEventVersion::change (how Sentinel's versions moved)
    pub known_at: Timestamp,               // ReleaseEventVersion::known_at
    pub vintage_id: VintageId,             // ReleaseEventVersion::vintage_id
}
pub enum SourceStatus { Scheduled, Tentative }                       // ReleaseStatus::Cancelled is excluded
pub enum ScheduleChange { Added, Changed, Rescheduled { previous_decision_date: Date } } // Cancelled/Withdrawn excluded
```

Core receives `ScheduleInput = Available(CopomScheduleView) | Unavailable(ScheduleCause)`. The adapter checks every cause except `CoverageDoesNotContainSession`, which core checks against `d0` (§4.6.6).

**Adapter (`build_copom_schedule_view(versions, snapshots, price_cutoff) -> ScheduleInput`):**
- **Cut-off.** Every read uses `price_cutoff` (§4.6.4 step 0), never the run's `as_of`. A snapshot or version first held after the curve's price was struck cannot inform that price.
- **Scope.** Only the pair `(source_provider, scope) == (COPOM_SOURCE_PROVIDER, COPOM_SCOPE)` is read. `snapshots` and `versions` in any other pair are ignored, not errors: SPEC-0031 isolates scopes, and the same `source_event_id` may legitimately exist in another scope.
- **Snapshot.** The latest snapshot of the pair by `(captured_at, snapshot_id)` with `meta.captured_at <= price_cutoff`. Then, in order:
  - none ⇒ `NoSnapshotAsOf`;
  - `meta.capture_health != Usable` or `effective_health != Usable` ⇒ `Degraded`;
  - `meta.completeness != Complete` or `effective_completeness != Complete` ⇒ `Partial`.
  - The SPEC-0031 rule 7 mass-withdrawal guard leaves `meta.completeness == Complete` and `meta.capture_health` as captured, and sets only the effective values (`Partial(MassWithdrawalGuard)`, `Degraded`). Reading the meta alone would accept it; the effective values make it `Degraded`.
  - There is no fallback to an older snapshot: a degraded or partial latest capture cannot prove that no meeting was added since.
- **Events.** Filter `versions` to the pair first, then `select_calendar_as_of(filtered, &CalendarQuery { as_of: price_cutoff, window: meta.coverage, regions: vec![CalendarRegion::Br], include_terminal: false })`, then keep `content.kind == ReleaseKind::PolicyDecision`. Inside the pair, an event with `content.authority != "BCB"` ⇒ `InvalidEvent`.
- **Two separate axes.** SPEC-0031 keeps the source status (`ReleaseStatus`: `Scheduled | Tentative | Cancelled`) apart from the version transition (`ChangeKind`: `Added | Changed | Rescheduled | Cancelled | Withdrawn`), and so does this Spec:
  - a version is excluded if `content.status` is `Cancelled` **or** `change` is `Cancelled` or `Withdrawn`;
  - otherwise `source_status` copies `content.status`, and `last_change` copies `change`. For `Rescheduled { previous }`, `previous_decision_date` is the civil decision date of `previous`, converted with the decision-date rule below;
  - neither axis overrides the other. `Tentative` + `Rescheduled` is reported as both. Neither changes the solver: H3 uses the decision date of every non-excluded meeting.
- Decision date: `DateOnly { date, tz }` ⇒ `date`; `ZonedWallTime { local, tz }` ⇒ `local.date()`; `UtcInstant { at }` ⇒ `at` converted to `America/Sao_Paulo` with the bundled tzdb. Any `tz` other than `America/Sao_Paulo` ⇒ `InvalidEvent`.
- Coverage: `meta.coverage.start` and `.end` converted to `America/Sao_Paulo` civil dates (`end` is exclusive).
- SPEC-0031 does not distinguish ordinary from extraordinary meetings. An extraordinary meeting enters the model only if the curated file lists it as a `policy_decision` event (H3).

#### 4.6.3 Hypotheses (each is echoed in every result as `hypotheses: Vec<Hypothesis>`)

| Id | Hypothesis | Consequence if false |
|---|---|---|
| H1 | **Expectations hypothesis**: a DI1 rate equals the DU-weighted geometric average of the expected CDI to maturity. No term or risk premium, no convexity. | Implied moves absorb premia. Outputs are "market-implied", not forecasts or real-world probabilities. |
| H2 | **CDI − Selic-target spread `s` is constant** over the horizon. `s` is estimated from SGS 4389 (CDI, % a.a.) and SGS 432 (target, % a.a.) per §4.6.5, only when `CdiInput::Sgs4389` is authorized. | Level bias, the same for every meeting. |
| H3 | **Regime changes happen only on effective dates of the `policy_decision` events in the BCB schedule snapshot** known at `as_of`. Effective date = next ANBIMA business day after the decision date (S-14 Art. 1º § 2º, `EffectiveDateRule::NextBusinessDayResBcb61`; "dia útil" read as ANBIMA DU, Sentinel's interpretation). No meeting absent from the snapshot (for example an unlisted extraordinary meeting) occurs before the horizon end. | The move is misattributed. |
| H4 | **CDI is flat within a regime** (no month-, quarter- or year-end effects). | Small noise near those dates. |
| H5 | **All vertices come from one session's settlement rates** (S-01/S-02: VWAP 16:10–16:20). | Mixed-session error (rejected by §4.5). |
| H6 | **DU from the ANBIMA calendar** (§4.1). | Exponent error. |
| H7 | **Two-point probability mapping** on step grid `G` (default 25 bp; allowed {25, 50}) between the adjacent grid points around `Δ_k`. This is a **display convention, not identified by prices**. | "Probabilities" are not identified. Raw `Δ_k` in bp stays the primary output. |
| H8 | `Rate252Pct` exponential compounding throughout. | — |

#### 4.6.4 Evaluation order (status before pricing)

`wirp(as_of, cutoffs, curve, schedule, inputs, bdays, policy) -> WirpRun` evaluates in this fixed order. The first failing whole-run gate wins, and no later step runs.

0. **Cut-offs (D3; fixed before any input is read).** The run has two cut-offs, and every input uses exactly one of them:
   - **`price_cutoff`** = `d0 16:20 America/Sao_Paulo` as a UTC instant, where `d0` is the curve's session date. This is the end of the S-02 settlement window, the instant the curve's price is struck. Providers compute it with the bundled tzdb (§4.1 rule 4) and pass it in `WirpCutoffs { session: d0, price_cutoff, as_of }`. Every vertex has `price_cutoff <= known_at <= as_of` (§4.5), so `price_cutoff <= as_of` always holds.
   - **`as_of`** is the run's information cut-off. It is used **only** for curve versions and for decision observation.

   | Input | Cut-off | Rule |
   |---|---|---|
   | Curve versions (DI1 vertices) | `as_of` | The PIT-latest import of session `d0` with `known_at <= as_of` (§4.9.3). Each vertex is a price struck at `price_cutoff`. A later re-import of the same session is a revision of that price and shows up in `curve_vintages`. |
   | `target_0` (SGS 432, date `d0`) | `price_cutoff` | `known_at <= price_cutoff`, `Recaptured` (§4.6.1). |
   | H2 pairs (SGS 4389 and 432) | `price_cutoff` | Dates strictly before `d0`, `known_at <= price_cutoff`, both `Recaptured` (§4.6.5). |
   | Copom schedule snapshot and versions | `price_cutoff` | §4.6.2. |
   | Focus (`WIRP PREM`) | `price_cutoff` | §4.6.9. |
   | Decision observation (SGS 432, date `E_k`) | `as_of` | Step 4. It never feeds pricing. |

   Information first held in `(price_cutoff, as_of]` therefore cannot change `c_k`, `target_k`, `Δ_k`, `s`, `target_0` or `PREM_k`. Moving `as_of` with the same curve vintages leaves pricing bit-identical (golden 14).
1. **Whole-run gates, in order:** `MixedSessions` → `StaleCurve` (§4.11) → `ScheduleNotPublished` (§4.6.6) → `SpreadUnavailable` (spread of §4.6.5 and `target_0` of step 2) → `NoVertexWithinScheduleCoverage` (§4.6.5). `CalendarOutOfCoverage` is not a step: any calendar call in steps 1–5 that returns it aborts the run with that reason at once.
2. **Snapshot anchors** (computed inside the `SpreadUnavailable` gate): `d0` = the curve's session date. `target_0` = the usable SGS 432 value for `observation_date = d0` at `price_cutoff` (§4.6.1 rule 1); missing ⇒ `SpreadUnavailable{cause: NoTargetForSession}`. `CDI_0 = target_0 + s/100` (% a.a.).
3. **Meeting selection:** meetings with `decision_date >= d0` and `decision_date < coverage_end`. A meeting with `decision_date < d0` is already reflected in `target_0`, so it is not listed.
4. **Decision status, per selected meeting, before any pricing:**
   - `Pending`: no observed decision at `as_of`.
   - `DecidedAfterSnapshot { observed_target, observed_delta_bp, observed_known_at, observed_vintage }`: the SGS 432 date `E_k` is usable at `as_of` (§4.6.1 rule 1: its PIT-latest vintage at `as_of` is `Recaptured`), while `decision_date >= d0`. The 16:20 settlement on `d0` (S-02) precedes the 18:30 communiqué (S-14 Art. 7º), so the curve is **pre-decision** for this meeting. `Recaptured` means a capture on or after `E_k` produced its own vintage, so neither a forward-filled value nor the passage of time is read as a decision. A Copom **hold** is observed the same way: its value equals `observed_base`, and `observed_delta_bp = 0`.
   - An observed decision **never enters the solver**. The solver prices only from inputs cut at `price_cutoff` (step 0).
5. **Pricing:** the solver of §4.6.5 runs on every selected meeting, regardless of decision status.
6. **Assembly:** each meeting gets one `MeetingResult` (§4.6.6).

#### 4.6.5 Model and deterministic solver

**Spread (H2).** Let `P` be the set of dates `d` among the 10 ANBIMA business days **strictly before** `d0` (`d0 − 10 DU … d0 − 1 DU`) for which both SGS 4389 and SGS 432 are usable at `price_cutoff` (§4.6.1 rule 1: PIT-latest vintage with `known_at <= price_cutoff` is `Recaptured`). `d0` itself is never in `P`: the CDI of `d0` is not published by the price cut-off (§4.5), and a value captured later belongs to `(price_cutoff, as_of]`. Keep the up to 5 most recent dates of `P`.
- `CdiInput::NotAuthorized` ⇒ `SpreadUnavailable{cause: CdiLicenceNotAuthorized}`.
- Fewer than 3 kept dates ⇒ `SpreadUnavailable{cause: InsufficientPairs{found}}`.
- `s` = median of `(CDI4389_d − target432_d) × 100` in bp over the kept dates. For an even count, `s` = the arithmetic mean of the two middle values (exact decimal).
- **There is no fallback**: no default spread, no CDI-space-only output. `SpreadUnavailable` makes the whole run indeterminate, because `CDI_0` needs `s`.

**Horizon.** `e_cov = business_days_between(d0, coverage_end)`. Only vertices with `du <= e_cov` enter WIRP. Each vertex with `du > e_cov` is listed in `excluded_vertices` with `BeyondScheduleCoverage`, because the interval to it could contain meetings not yet published. If no vertex remains ⇒ `NoVertexWithinScheduleCoverage`. Let `V_last` be the largest DU used.

**Regimes.** For the selected meetings in order `k = 1..K`, `E_k = next_business_day_after(decision_date_k)` and `e_k = business_days_between(d0, E_k)` (`e_k ≥ 1`). Regime `0` covers DU `[0, e_1)` at the known `CDI_0`. Today's DI counts in DI1's `n`: S-01 counts "data da operação, inclusive". Regime `k ≥ 1` covers `[e_k, e_{k+1})` (with `e_{K+1} = +∞`) at an unknown `c_k` (% a.a.). The DU of regime `k` inside `[a, b)` is `du_k(a,b) = max(0, min(b, e_{k+1}) − max(a, e_k))`.

**Equations.** Each consecutive pair of used vertices `(V_a, V_b)`, with `V_0 = (0, F = 1)`, gives one interval equation:

`F_b / F_a = ∏_k (1 + c_k/100)^(du_k(a,b)/252)`, with `F_x = (1 + r_x/100)^(x/252)`.

Closed form for the single unknown `c_u` of an interval: `c_u = ((F_b/F_a ÷ ∏_{k≠u}(1 + c_k/100)^(du_k(a,b)/252))^(252/du_u(a,b)) − 1) × 100`.

**Solver (deterministic passes):**
1. Mark `c_0 = CDI_0` known.
2. **Pass:** using the known set at the start of the pass, collect every interval with exactly one unknown regime `u` and `du_u(a,b) > 0` as a candidate for `u`.
3. **Tie-break:** for each unknown `u` with several candidates, choose the interval with the **largest** `du_u(a,b)`; on equal overlap, the one with the **smallest** start `a`. Record the winner as `solved_from = (a, b)`.
4. Solve every chosen candidate of the pass in closed form, then mark them known. The result does not depend on iteration order: candidates are fixed at the pass start, and each unknown has exactly one winner.
5. Repeat passes until a pass solves nothing.
6. Every interval whose regimes are all known and that was not a winner yields a **consistency residual**: `residual_bp = (r_obs(a,b) − r_model(a,b)) × 100`, with `r(a,b) = ((F_b/F_a)^(252/(b−a)) − 1) × 100` for the observed and the model factor. Residuals are reported and never fed back.
7. Implied target: `target_k = c_k − s/100` (% a.a.). Move: `Δ_k = (target_k − target_{k−1}) × 100` in bp, with `target_0` observed (step 2 of §4.6.4) and `target_{k−1}` the **implied** value from the same run, even when meeting `k−1` is `DecidedAfterSnapshot`. If `target_{k−1}` is indeterminate, `Δ_k` is `None` and `target_k` is still reported.

#### 4.6.6 Results and indeterminacy (typed, never guessed)

```rust
pub enum RunStatus { Ok, Indeterminate(RunReason) }
pub enum RunReason {
    CalendarOutOfCoverage { calendar: &'static str, date: Date },
    MixedSessions,
    StaleCurve,
    ScheduleNotPublished { cause: ScheduleCause },  // NoSnapshotAsOf | Degraded | Partial | CoverageDoesNotContainSession | InvalidEvent
    SpreadUnavailable { cause: SpreadCause },       // CdiLicenceNotAuthorized | InsufficientPairs{found: u8} | NoTargetForSession
    NoVertexWithinScheduleCoverage,
}
pub enum Pricing {
    Solved { c_k: Rate252Pct, target_k: Rate252Pct, delta_bp: Option<Bp>, probs: Option<TwoPoint>,
             solved_from: (Du, Du), implausible_move: bool },
    Indeterminate(MeetingReason),
}
pub enum MeetingReason { MultipleMeetingsBetweenVertices, NoVertexAfterMeeting, ZeroDuRegime, NumericFailure }
pub enum DecisionStatus { Pending, DecidedAfterSnapshot { observed_target: Rate252Pct, observed_delta_bp: Bp,
                          observed_known_at: Timestamp, observed_vintage: VintageId } }
pub struct MeetingResult {
    pub meeting: CopomMeeting, pub effective_date: Date, pub effective_du: Du,
    pub decision: DecisionStatus,
    pub pricing: Pricing,                  // always from the snapshot curve; labelled PreDecisionPricing when decided
    pub prem: Option<PremResult>,          // Some only for WIRP PREM
}
```

- For `DecidedAfterSnapshot`, `observed_delta_bp = (observed_target − observed_base) × 100`, where `observed_base` is the value of the latest SGS 432 date before `E_k` that is usable at `as_of` (§4.6.1 rule 1). The output shows the observed decision **next to** the pre-decision pricing, labelled `PreDecisionPricing`.
- `ScheduleNotPublished` triggers, in the adapter's order (§4.6.2), each reachable and tested:
  - `NoSnapshotAsOf`: no snapshot of the pair `(curated_official, bcb:copom)` with `captured_at <= price_cutoff`.
  - `Degraded`: the latest such snapshot has `capture_health` or `effective_health` other than `Usable` (this includes the mass-withdrawal guard).
  - `Partial`: its `completeness` or `effective_completeness` is not `Complete`. A partial schedule cannot prove that no other meeting exists.
  - `InvalidEvent`: an event of the pair has a zone other than `America/Sao_Paulo` or an authority other than `BCB`.
  - `CoverageDoesNotContainSession` (core): `d0 < coverage_start` or `coverage_end <= d0` (the half-open coverage `[coverage_start, coverage_end)` must contain `d0`).

| `MeetingReason` | Trigger (checked in this order) |
|---|---|
| `NoVertexAfterMeeting` | `e_k >= V_last`: regime `k` starts at or after the last used vertex. Every later meeting is also `NoVertexAfterMeeting`. |
| `ZeroDuRegime` | `e_k == e_{k+1}`: two selected meetings share one effective date (e.g. decisions on a Saturday and on the following Sunday). The **earlier** meeting gets this reason; the later one carries the regime. |
| `MultipleMeetingsBetweenVertices` | `c_k` is still unknown after the last solver pass. |
| `NumericFailure` | A non-finite intermediate, or `c_k ≤ −100 %`. |

#### 4.6.7 Probability convention (H7)
- `Δ` and `G` are in bp. `lo = G·⌊Δ/G⌋`, `hi = lo + G`, `P(hi) = (Δ − lo)/G`, `P(lo) = 1 − P(hi)`, each computed from the unrounded `Δ` and rounded half-up to 4 decimals for display. The two displayed values may differ from 1 by `0.0001`.
- `|Δ| > 300 bp` is reported, but `probs = None` and `implausible_move = true` (a policy threshold, configurable).

#### 4.6.8 Outputs
`WirpRun { as_of, session: d0, price_cutoff, status: RunStatus, spread_s_bp: Option<Bp>, target_0: Option<Rate252Pct>, hypotheses, meetings: Vec<MeetingResult>, residuals: Vec<IntervalResidual>, excluded_vertices: Vec<(Du, ExclusionReason)>, curve_vintages, calendar_versions, schedule_snapshot_id, input_vintages, freshness }`.
- When `status` is `Indeterminate`, `meetings` is empty.
- Outputs are **derived on demand and never persisted** (S4: no parallel cache). Provenance fields list every input `vintage_id`.

#### 4.6.9 `WIRP PREM` (survey premium)
- `PREM_k = (target_k(implied) − Mediana_k) × 100` in bp, using the `FocusSelicRow` with the latest `data` such that `known_at <= price_cutoff` (§4.6.4 step 0), `base_calculo = 0` (SPEC-0028 M2 default), matched to meeting `k` by `Reuniao`. A Focus row first held after `price_cutoff` (for example a survey taken after the decision) is ignored, so the survey is never compared with an earlier price.
- **The `Reuniao` format is U.** The mapping `Reuniao → meeting_id` is an explicit table in `providers/rates/policy_inputs.rs`, `REUNIAO_MAP: &[(&str, &str)]`, shipped **empty** by this Spec. Entries are added only by a later Architect amendment, after PF-10 confirms the format against a captured Focus response and X-30-01 lands. A contract test asserts that the table is consulted. An unmapped meeting ⇒ `PremIndeterminate(UnmappedSurveyMeeting)`.
- `SurveyInput::NotAuthorized` ⇒ `PremIndeterminate(SurveyLicenceNotAuthorized)`. Focus older than 8 calendar days at `price_cutoff` ⇒ `PremIndeterminate(StaleSurvey)`. A meeting whose `target_k` is indeterminate ⇒ `PremIndeterminate(TargetIndeterminate)`.
- `PREM` inherits every WIRP hypothesis plus **H9**: the survey median is a point expectation, not a market price. This is labelled in the output.

### 4.7 Tesouro: STN pricing and VNA (`rates/tesouro.rs`, `rates/vna.rs`)

#### 4.7.1 Instruments and the indexed/non-indexed split
`StnInstrument = Ltn | NtnF | NtnB | Lft | NtnC`.
- **Non-indexed** (LTN, NTN-F): face value R$ 1.000, **no VNA** (S-04 Table 1).
- **Indexed** (NTN-B → IPCA, LFT → Selic, NTN-C → IGP-M): price = `cotação/100 × VNA projetado`.
- The type system enforces the split: `price_ltn`/`price_ntnf` take no VNA, while `price_lft`/`price_ntnb` require a `VnaValue`.
- Every pricing function returns `StnPricing { pu: Pu, cotacao: Option<CotacaoPct>, rounding_assumption: RoundingAssumption, warnings: Vec<PricingWarning>, freshness: FreshnessBadge, known_at: Timestamp, inputs: Vec<VintageRef> }`.

#### 4.7.2 Formulas (S-04; rounding per §4.2.3; `du` per §4.1; `taxa` in % a.a.)
- **LTN:** `PU = T6( 1000 / (1 + T6(taxa)/100)^T14(du/252) )`. Inverse: `taxa = T6( ((1000/PU)^(252/du) − 1) × 100 )`.
- **NTN-F:**
  - coupon flow `A5( 1000 × (1.10^0.5 − 1) ) = 48,80885`;
  - each discounted flow `A9( flow / (1 + T6(taxa)/100)^T14(du_j/252) )`;
  - `PU = T6(Σ)`;
  - coupon dates 1 Jan and 1 Jul (S-04 example schedule). The DU count uses the date given by the schedule; whether a business-day roll applies is a U item, open question Q-4.
- **NTN-B:**
  - flow `A6( 100 × (1.06^0.5 − 1) ) = 2,956301` (base 100);
  - each discounted flow `A10( flow / (1 + T6(taxa)/100)^T14(du_j/252) )`;
  - `cotação = T4(Σ)`;
  - `PU = T6( cotação/100 × VNA_projetado )`;
  - coupon dates 15 Feb/Aug or 15 May/Nov as listed per bond. The schedule is an input, not inferred.
- **LFT:**
  - `cotação = T4( 100 / (1 + T6(taxa)/100)^T14(du/252) )`;
  - `PU = T6( cotação/100 × VNA_projetado )`.
- **Valor financeiro:** `T2(PU × quantity)`.

#### 4.7.3 VNA kinds, validity ("vigência") and projected vs observed

```rust
pub enum VnaValue {
    /// Published by an authorized source and imported with provenance (no automated source in v1).
    Observed   { value: Pu, valid_from: Date, valid_to: Date, provenance: Provenance },
    /// Computed by Sentinel from official index/rate observations (all known_at <= as_of).
    Computed   { value: Pu, valid_from: Date, valid_to: Date, inputs: Vec<VintageRef> },
    /// A VNA carried to the settlement date with a projection (not an observation).
    Projected  { value: Pu, base: Box<VnaValue>, projection: Projection, settlement: Date },
}
pub enum Projection {
    LftMetaSelic { meta_selic: Rate252Pct, du_proj: Du },                        // exponent T14(du_proj/252)
    NtnbIpca     { ipca_month_pct: Decimal /* % a.m., before A2 */, pr1: Decimal /* T14 */, source: ProjectionSource },
}
pub enum ProjectionSource { UserSupplied { note: String }, FocusMonthlyMedian { vintage: VintageRef } }
```

- **LFT (`Computed`):**
  - `VNA_d = T6( 1000 × A16( ∏_j (1 + selic_j/100) ) )`, with `selic_j` the SGS 11 daily rate (`DailyRatePct`, % a.d., S-07) for every business day `j` in `[2000-07-01, d)`. The value is valid for `d` only (`valid_from = valid_to = d`). Per-day factor rounding is not stated in S-04 (U), so it is flagged `RoundingAssumption::SelicDailyFactorUnrounded`.
  - `Projected` to settlement `t`: `VNA_proj = T6( VNA_b × (1 + meta_selic/100)^T14(du_proj/252) )`, with `b` the latest date whose `VNA_b` is computable at `as_of` and `du_proj = business_days_between(b, t)`. S-04's example has `du_proj = 1` (SGS 11 for day `t − 1` is not yet published on the morning of `t`).
  - `du_proj = 0` ⇒ no projection: the `Computed` value is used as is. `du_proj ≥ 2` is allowed, with the warning `PricingWarning::MultiDayProjection{du_proj}`, because S-04 only illustrates one day.
- **NTN-B (`Computed`):**
  - VNA steps on the 15th of each month: `valid_from` = the 15th, `valid_to` = the day before the next 15th;
  - between steps, `Projected`: `VNA_proj = T6( VNA_15 × (1 + A2(ipca_month_pct)/100)^T14(pr1) )`, with `pr1` per S-04 (calendar days between the 15ths).
  - **The mapping from VNA date to IPCA reference month is U.** S-04's example uses "Projeção para o IPCA abr/2008" for settlement 21/05/2008. Until PF-10 pins the mapping against S-04 p.6, `vna_ntnb_computed` returns `Err(RatesError::Unconfirmed("ntnb_vna_month_mapping"))`. The **projection arithmetic** (`pr1`, factor, `A2`/`T14`/`T6`) is implemented and golden-tested now on a synthetic `Computed` base.
  - IPCA comes from IBGE SIDRA 1737/2266 (S-12) through the existing IBGE connector.
  - The ANBIMA projection is **never** used (S-10; P-34).
  - `ProjectionSource::FocusMonthlyMedian` is Sentinel's own proxy and is labelled as such. It will not match ANBIMA- or Tesouro-published prices.
- **Observed vs computed prices:**
  - Tesouro Direto prices from S-09 are stored as **observed** rows (`PU Base Manha` etc., as published);
  - Sentinel never overwrites an observed price with a computed one;
  - the comparison API returns both plus `residual_brl` (a diagnostic only).

#### 4.7.4 Tesouro Direto product mapping
`Tipo Titulo` strings map to `StnInstrument` through an explicit table. Only `"Tesouro Selic" → Lft` was observed (S-09 sample). Every other mapping (Prefixado, Prefixado com Juros Semestrais, IPCA+, IPCA+ com Juros Semestrais, IGPM+ com Juros Semestrais, Renda+, Educa+) is **U**. Each must be pinned by PF-10 before it is enabled. Unmapped strings ⇒ `QuarantinedRow{UnmappedTitleType}`, counted in the ingest report and never guessed.

#### 4.7.5 Official cross-check goldens (S-04 hypothetical examples, labelled as such by STN)
- LTN: taxa `14,3600`, du `532` ⇒ PU `753,315323` (exponent `2.11111111111111`).
- NTN-F: taxa `13,6600`, du `[28,159,281,409,532,660,784,911,1036,1162,1285,1415]` ⇒ PU `903,075616` (flow `48,80885`).
- These are the methodology's own invented inputs (S-04: "exemplo hipotético"), not market data. They are permitted as goldens (open question Q-5).

#### 4.7.6 Not in v1
- NTN-B Principal and Renda+/Educa+ computed pricing: no formula in S-04.
- NTN-C computed VNA (IGP-M, base 01/07/2000, `pr` on the 1st of the month per S-04): the rounding rows ship, the pricing function returns `Unsupported`.

### 4.8 Data sources, licensing and access gates

#### 4.8.1 Source matrix

| Input | Source | Access in this Spec | Licence (status) |
|---|---|---|---|
| Tesouro Direto prices/rates | Tesouro Transparente CSV (S-09) | **Automated GET** through `HttpGateway`, governed by the SPEC-0028 policy row of §4.8.4 (`fetch_mode = automatic`). 1 request per 60 s. Conditional GET is used only if the server sends `ETag`/`Last-Modified` (not verified: U). | ODbL (V). Attribution "Fonte: Tesouro Nacional – Tesouro Transparente (ODbL)" on every surface. ODbL share-alike applies to any **publicly distributed** derived database (Q-6). |
| Selic daily (SGS 11), target (SGS 432), Selic 252 (SGS 1178) | BCB SGS via the `bcb` connector (SPEC-0028 M2 catalogue) | Read-only consumption of stored observations | ODbL (V, S-07) |
| CDI annualized (SGS 4389, % a.a.) | BCB SGS via the `bcb` connector (SPEC-0028 M2 catalogue) | Read-only consumption, **only** under `CdiInput::Sgs4389` with a recorded licence decision (Q-1) | **U** (S-07: no dataset found). CDI is calculated by B3 ("Taxa DI, divulgada pela B3", S-01). Default: `NotAuthorized` ⇒ `SpreadUnavailable`. |
| Focus Selic per meeting | BCB Olinda `ExpectativasMercadoSelic` (S-08) via SPEC-0028 M2 | Read-only consumption, **only** under `SurveyInput::FocusSelic` with a recorded licence decision (Q-7) | U. Default: `NotAuthorized` ⇒ `PremIndeterminate`. |
| IPCA number index | IBGE SIDRA 1737/2266 (S-12), existing connector | Read-only consumption | per the SPEC-0028 `ibge` row |
| **DI1 settlement rates** | **Manual import only** of a Sentinel-neutral CSV that the user fills from a source they are entitled to use | `di1_manual` importer. **No network** at all. | User's responsibility; recorded as `license_ref` text in provenance |
| Copom schedule | SPEC-0031 curated official file (BCB) | Consumed versions + snapshot meta (§4.6.2) | per SPEC-0031 PF-3 |
| Business days / sessions | SPEC-0028 M2 `sentinel_core::calendar` | Consumed via rates-local ports (§4.1) | compiled code |

#### 4.8.2 Manual DI1 import schema (`rates_di1_settlement_v1`, UTF-8, `,` separator, `.` decimal)
`session_date (YYYY-MM-DD), contract (DI1F27 form), settlement_rate_pct (≤ 3 decimals), settlement_pu (optional, ≤ 8 decimals), open_interest (optional integer), volume (optional integer), source_label (required free text), license_ref (required free text)`.
- `di1_manual` is a **local-file importer**, like SPEC-0031's curated loader. It has **no `provider.toml`**, performs no I/O other than reading caller-supplied bytes, and is therefore not a manifest provider and needs no `Protocol` variant (PF-3 withdrawn).
- `known_at` = import instant from the injectable `Clock`. `vintage_id` = `rates:di1:<known_at epoch nanoseconds>:<64 hex SHA-256 of the file bytes>` (§4.9.1 D3 table). Re-importing identical content appends nothing (§4.9.1 run-length rule).
- **D3 guard:** a row whose `session_date 16:20 America/Sao_Paulo` (the S-02 price cut-off) is later than the import instant is quarantined as `SettlementNotYetStruck`. A settlement cannot be known before it is struck, so such a row is look-ahead.
- Rows violating §4.4 input rules are quarantined with a reason; nothing is silently fixed.
- **Adapters for B3-native file formats are out of scope.** No B3 format is declared valid here.

#### 4.8.3 B3 access gate (owner decision 2026-12-07; S-11; P-04/P-34)

```rust
pub enum B3DataAccess {
    ManualImport,                                                   // DEFAULT
    AuthorizedIntegration { integration_id: String, license_ref: String }, // future Spec only
}
```

- `rates` code contains **no B3 or ANBIMA host constant** (test `rates_source_gate`, §7).
- Any request that needs automated B3 data under `ManualImport` returns `Err(RatesError::B3AutomationNotAuthorized)`.
- `AuthorizedIntegration` exists only as a type in this Spec. Constructing a fetcher from it returns `Err(RatesError::NoAuthorizedIntegrationImplemented)`.
- This gate does not replace SPEC-0028's policy. A future automated B3 source must be a manifest provider with its own policy row (today: `b3_di1_settlement`, `opt_in_download`, `default_enabled = false`, `implemented = false`) and must pass `ProviderRegistry`'s `FetchMode` opt-in check. This Spec does not edit that row.
- **COTAHIST:** this Spec never calls `b3_cotahist`'s network path. It may read COTAHIST-derived rows only if they were already ingested through a manual import.

#### 4.8.4 Tesouro Transparente manifest and policy row (frozen)

`crates/sentinel-providers/src/rates/tesouro_transparente/provider.toml` must satisfy `ProviderManifest::validate` (non-empty `protocols`, positive `rate_limit.requests` and `rate_limit.per_seconds`):
`id = "tesouro_transparente"`, `region = "BR"`, `asset_classes = ["BND"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = false` (Q-6), `rate_limit = { kind = "sequential_burst_one", requests = 1, per_seconds = 60 }`. Field names follow the `ProviderManifest` schema on `main` at branch time.

Policy row appended verbatim to `crates/sentinel-providers/src/policy/providers.toml` (schema of SPEC-0028 §4.3.2):

```toml
[providers.tesouro_transparente]
tos_class       = "open_data"
export_class    = "attribution_required"
licence         = "ODbL-1.0"
attribution     = "Fonte: Tesouro Nacional – Tesouro Transparente (ODbL)"
share_alike     = true
ai_exposure     = "open"
terms_url       = "https://www.tesourotransparente.gov.br/ckan/dataset/df56aa42-484a-4a59-8184-7676580c81e3"
unverified      = ["revision"]
fetch_mode      = "automatic"
default_enabled = true
delay           = { kind = "eod", minutes = 0, basis = "fetch" }
revision        = "silent_revisions"
canary_gap      = "SPEC-0030 adds no live canary; a Tesouro check needs a SPEC-0028 canary amendment"
fixtures        = "rates/tesouro_transparente"
implemented     = true

[[providers.tesouro_transparente.limits]]
credential = "none"
max        = 1
per_s      = 60
burst      = 1
unit       = "request"
```

- `verified_at` is added by the implementer **only** after reading `terms_url` on the implementation date, with the date written literally. If the licence text cannot be read, `"licence"` is appended to `unverified` and `ai_exposure` stays `open` only if SPEC-0028 rule 5 still passes. Otherwise the PR is blocked for human review.
- `policy_gate` must pass with this row (rules 1–10 of SPEC-0028 §4.3.4).

### 4.9 Identity (D1) and bitemporality (D3): append-only Parquet

**D3 source (`/AGENTS.md` at `origin/main` @ `6fe53b8`, including PR #12 / `837002e`).** `known_at` is never earlier than the moment a value became public. A local wall time is read in the source's IANA zone with `jiff`. A date-only field maps to the start of the next day in the source's zone, never to midnight UTC. `vintage_id` identifies one publication uniquely within a series. First-capture time `captured_at` is an allowed upper bound when the source publishes no time. Applied per input:

| Input | `known_at` | Basis | `vintage_id` |
|---|---|---|---|
| `rates_tesouro_observed` (S-09) | `captured_at` from the injectable `Clock`, stamped after the full body is received. S-09 publishes no time of day. `Data Base` is a date-only **observation** date and is never used as `known_at`, neither as midnight UTC nor as any other instant. | Fetch (D3 upper bound; SPEC-0028 P-16 `Fetch`) | `rates:tesouro:<known_at epoch ns>:<64 hex SHA-256 of the raw CSV bytes>` (98 bytes). It is unique per download, and `snapshot_sha256` carries the same hash. |
| `rates_di1_settlement` (manual) | import instant from `Clock`, never earlier than `session_date 16:20 America/Sao_Paulo` (§4.8.2 guard) | Fetch (import) | `rates:di1:<known_at epoch ns>:<64 hex SHA-256 of the file bytes>` |
| SGS 432 / 4389 / 11 (consumed) | as stamped by SPEC-0028: P-16 `Fetch`, `known_at` = `first_seen` of the segment | Fetch | SPEC-0028 `capture_vintage` |
| Focus Selic (consumed) | as stamped by SPEC-0028 M2 (Fetch) | Fetch | SPEC-0028 |
| Copom schedule (consumed) | SPEC-0031 first capture (`CalendarKnownAtBasis::FirstCapture`) | FirstCapture | SPEC-0031 `VintageId` |

- A Tesouro row whose `Data Base` is later than the civil date (America/Sao_Paulo) of `captured_at` is quarantined as `FutureBaseDate`. It cannot yet be an observation, and storing it would recreate the forward-fill problem of §4.6.1.
- The basis of every stored rates row is `Fetch`. No rates row claims an official publication instant, because neither S-09 nor the manual file states one.

#### 4.9.1 Keys and revision model
- **D1:** rates records are keyed by rates-namespace canonical keys, never raw tickers:
  - `rates:br:di1:<YYYY-MM>`;
  - `rates:br:stn:<ltn|ntnf|ntnb|lft|ntnc>:<YYYY-MM-DD maturity>`.
  - The raw ticker (`DI1F27`) or `Tipo Titulo` is kept only as an alias column.
  - FIGI linkage is attached through SPEC-0025's `EntityResolver` when available, with `ResolutionState::Pending` until then (PF-11).
- **D3, append-only:** every stored row carries `(instrument_key, session_date or base_date, known_at, vintage_id, is_tombstone)`. Rows are **never updated or deleted**, and no Parquet file is ever rewritten:
  - **Revision:** a changed value for an existing key is a **new row** with a later `known_at` and a new `vintage_id`. The older row stays as it was.
  - **Removal:** a key that disappears from a full republication is a new **tombstone** row (`is_tombstone = true`, value columns null) with the new `known_at`.
  - **Diffs are domain logic and live in providers** (`rates/revision.rs`): for Tesouro, the new full file is compared with the PIT view at the previous snapshot. For DI1, a re-import for a session is compared with that session's PIT view; keys missing from the new file get tombstones for that `session_date` only.
  - **Mass-removal guard:** if a Tesouro snapshot would tombstone more than `max(5, 1 %)` of the currently visible keys, no rows are appended, the raw snapshot is still stored, and the ingest report shows `QuarantinedSnapshot{MassRemovalGuard}`.
  - **Run-length (P-16 analogue):** a row whose values equal the PIT-visible row for its key appends nothing, so an identical re-download or re-import appends zero rows even though its `vintage_id` is new. A return to an earlier value is a change and appends a new row.
  - **Idempotency:** a `vintage_id` already present in the dataset appends nothing.
- **Raw snapshots:** each Tesouro download is stored byte-for-byte with the existing `AnalyticalStore::write_immutable_snapshot("rates_tesouro_csv", bytes)`, keyed by content SHA-256 (storage AGENTS §2). The host calls it; storage `rates` does not wrap it.
- **SGS 432 future-dated rows (S-06 O):** classified `ProjectionFill` on read (§4.6.1), and excluded from `target_0`, H2 and decision observation until a recapture produces a `Recaptured` vintage. Nothing is written for them by this Spec.

#### 4.9.2 Datasets (`storage/src/rates/datasets.rs`)
Files live at `parquet_partition_path(parquet_root, asset_class, "BR", year)` under a dataset directory, one new file per append (`part-<vintage sha>-<n>.parquet`). A batch that spans years is split per year before writing. Timestamps are `Int64` nanoseconds UTC, the existing storage convention.

| Dataset | `asset_class`, year | Columns (all non-null unless marked `?`) |
|---|---|---|
| `rates_di1_settlement` | `FUT`, year of `session_date` | `instrument_key Utf8`, `contract_alias Utf8`, `session_date Date32`, `maturity Date32`, `settlement_rate_pct Decimal128(9,3)?`, `settlement_pu Decimal128(24,8)?`, `open_interest Int64?`, `volume Int64?`, `source_label Utf8`, `license_ref Utf8`, `known_at Int64`, `vintage_id Utf8`, `is_tombstone Boolean` |
| `rates_tesouro_observed` | `BND`, year of `base_date` | `instrument_key Utf8`, `title_type_alias Utf8`, `maturity Date32`, `base_date Date32`, `buy_rate_pct Decimal128(12,4)?`, `sell_rate_pct Decimal128(12,4)?`, `buy_pu Decimal128(20,6)?`, `sell_pu Decimal128(20,6)?`, `base_pu Decimal128(20,6)?`, `snapshot_sha256 FixedSizeBinary(32)`, `known_at Int64`, `vintage_id Utf8`, `is_tombstone Boolean` |

Value columns are null only on tombstones, or where the source cell is empty. A source value with more decimals than its column scale is a quarantined row, never rounded.

#### 4.9.3 Storage API (`sentinel_storage::rates`; zero domain logic)

```rust
pub struct RatesStore { /* parquet_root, an in-memory DuckDB connection used only for read_parquet */ }
impl RatesStore {
    pub async fn open(config: &StorageConfig) -> Result<Self, StorageError>;           // memory_limit = min(64 MB, config)
    pub async fn append(&self, dataset: RatesDataset, rows: RecordBatch) -> Result<AppendReport, StorageError>;
    pub async fn vintage_exists(&self, dataset: RatesDataset, vintage_id: &str) -> Result<bool, StorageError>;
    pub async fn read_pit(&self, q: &RatesPitQuery) -> Result<AnalyticalBatch, StorageError>; // Arrow
}
pub struct RatesPitQuery { pub dataset: RatesDataset, pub as_of: Timestamp /* mandatory */, pub keys: Vec<String> /* empty = all */,
                           pub from: Option<Date>, pub to: Option<Date> }
```

- `append` validates the batch schema against §4.9.2, writes new files through a temp file + rename, and **never** opens an existing file for writing. The connection is a separate in-memory DuckDB, so `AnalyticalStore` and its files are untouched. All work runs through the crate's existing blocking wrapper (S2).
- `read_pit` SQL (bound parameters only):

  ```sql
  SELECT * EXCLUDE (rn) FROM (
    SELECT *, ROW_NUMBER() OVER (
        PARTITION BY instrument_key, <session_date|base_date>
        ORDER BY known_at DESC, vintage_id DESC) AS rn
    FROM read_parquet(?, hive_partitioning = false)
    WHERE known_at <= ? AND <date window> AND <key filter>)
  WHERE rn = 1 AND NOT is_tombstone
  ORDER BY instrument_key, <session_date|base_date>
  ```

  The `known_at <= as_of` predicate is in SQL (storage AGENTS §5). Tombstones are removed **after** ranking, so a removal hides the key from that `as_of` on, and earlier `as_of` still see the old row.
- **PIT query rule:** every reader takes a mandatory `as_of`. Look-ahead tests: a DI1 import at `T` is invisible to `as_of = T − 1 s`; a Tesouro download captured at `T` is invisible to `as_of = T − 1 s`; an SGS 432 decision row with `known_at = T` is invisible to `as_of = T − 1 s` (§4.6.4).

### 4.10 Synthetic golden examples (exact; recomputed at 60-digit decimal precision, 2026-12-07)

All inputs below are **invented**. Expected values are given to the stated decimals. `F_x = (1 + r_x/100)^(x/252)` throughout. Goldens 1–10 are unchanged from the first draft; round 2 recomputed them with the explicit `/100` and `× 100` conversions and got identical results. Goldens 11–14 are new. Round 3 corrected golden 14: `d0` equal to the decision day gives `e_1 = 1`, not the `e_1 = 10` of SYN-WIRP-1.

1. **SYN-LTN:** taxa `12.345678`, du `500` ⇒ exponent `T14 = 1.98412698412698` ⇒ PU `793.760974`.
2. **SYN-LFT:**
   - taxa `0.0512`, du `750` ⇒ exponent `2.97619047619047`, cotação `99.8477`.
   - VNA `15000.123456`, Meta `12.25` % a.a., `du_proj = 1` ⇒ VNA projetado `T6(15000.123456 × 1.1225^T14(1/252)) = 15007.003562` ⇒ PU `14984.147895`.
3. **SYN-NTNB:**
   - taxa `6.5`, flows at du `[100, 226, 352]`, base 100 ⇒ PVs `2.8833385024`, `2.7939641382`, `94.2866714108` ⇒ cotação `99.9639`.
   - Computed VNA on the 15th `4500.000000`, projection `0.40` % a.m., settlement 6 days after the 15th in a 31-day window ⇒ `pr1 = 0.19354838709677` ⇒ VNA projetado `T6(4500 × 1.004^pr1) = 4503.478265` ⇒ PU `4501.852509`.
4. **SYN-DI1:**
   - `i = 13.250`, `n = 210` ⇒ PU `100000 / 1.1325^(210/252) = 90150.5037319212…` (display `90150.50`);
   - `di1_rate_from_pu(90150.50, 210) = 13.2500056…` (shows why imported PUs are not re-derived);
   - `dv01_pu` (forward bump) `6.6330542597…`; analytic `90150.50373… × (210/252) / 1.1325 × 0.0001 = 6.6335911502…`.
5. **SYN-ADJ:**
   - `PA_{t−1} = 89000.00`, `DI_{t−1} = 12.150000`, `PA_t = 89030.00`, `M = 1`, `N = +10` ⇒ `FC = 1.1215^(1/252) = 1.000455131616288…` ⇒ `AD = −105.0671…` (display `−105.07`, debited to the PU buyer).
6. **SYN-FF:** vertices `(21, 13.000)`, `(63, 13.300)` ⇒ forward `13.4502985405…` ⇒ `rate(42) = 13.2249254143…`.
7. **SYN-WIRP-1:**
   - `target_0 = 12.25`, `s = −10 bp` ⇒ `CDI_0 = 12.15`; one meeting with `e_1 = 10`; vertex `(30, 12.300)` ⇒ `c_1 = 12.3750752173…` ⇒ `target_1 = 12.4750752173…` ⇒ `Δ_1 = +22.5075 bp`;
   - `G = 25` ⇒ `P(+25) = 0.9003`, `P(0) = 0.0997`.
8. **SYN-WIRP-2 (back-substitution):**
   - `CDI_0 = 12.15`; `e = 10, 25, 70`; vertices `(30, 12.300)`, `(60, 12.450)`, `(90, 12.500)`; coverage `e_cov ≥ 90`;
   - pass 1: only `[30, 60)` has one unknown (regime 2) ⇒ `c_2 = 12.6002003562…`;
   - pass 2: `[0, 30)` ⇒ `c_1 = 12.3001335710…`; `[60, 90)` ⇒ `c_3 = 12.5999998813…`;
   - ⇒ `Δ = +15.0134, +30.0067, −0.0200 bp`, so `P(+25) = 0.6005`, `P(0) = 0.3995`; `P(+50) = 0.2003`, `P(+25) = 0.7997`; `P(0) = 0.9992`, `P(−25) = 0.0008`.
9. **SYN-WIRP-3 (indeterminate):** SYN-WIRP-2 without the `(60, 12.450)` vertex ⇒ meetings 1 and 2 `MultipleMeetingsBetweenVertices`; meeting 3 `MultipleMeetingsBetweenVertices` too, because `[30, 90)` holds regimes 2 and 3, both unknown.
10. **SYN-DU-vs-SESSION:** a synthetic port pair in which 31 Dec (weekday) is a DU but not a session. A DI1 maturity on 2 Jan with as-of 30 Dec has `n = 2`. The session port is not consulted for `n`.
11. **SYN-WIRP-4 (tie-break, new):**
    - `CDI_0 = 12.15` (`target_0 = 12.25`, `s = −10 bp`); one meeting with `e_1 = 12`; vertices `(21, 12.200)`, `(41, 12.300)`.
    - Both intervals have only regime 1 unknown: overlap `9` in `[0, 21)` and `20` in `[21, 41)`. The rule picks `[21, 41)` ⇒ `c_1 = 12.4050959239…`, `solved_from = (21, 41)`. (Had `[0, 21)` won, `c_1` would be `12.2667013442…`: the rule matters.)
    - `target_1 = 12.5050959239…` ⇒ `Δ_1 = +25.5096 bp` ⇒ `P(+50) = 0.0204`, `P(+25) = 0.9796`.
    - `[0, 21)` becomes a residual: `residual_bp = −5.9255859239…`.
    - The same result is asserted with the vertex list given in reverse order.
12. **SYN-WIRP-5 (horizon truncation, new):** SYN-WIRP-2 with the schedule `coverage_end` such that `e_cov = 70` ⇒ vertex `(90, 12.500)` is excluded (`BeyondScheduleCoverage`), `V_last = 60`; meetings 1 and 2 are solved exactly as in SYN-WIRP-2 (`c_2` from `[30, 60)`, then `c_1`); meeting 3 (`e_3 = 70 ≥ 60`) ⇒ `NoVertexAfterMeeting`.
13. **SYN-H2 (spread, new):** pairs over 5 kept dates with `CDI4389 = 10.40`, `target432 = 10.50` on each ⇒ `s = −10 bp`. Pairs `−10, −9, −10, −8` bp (4 kept dates) ⇒ `s = −9.5 bp` (mean of the two middle values). 2 kept dates ⇒ `SpreadUnavailable{InsufficientPairs{found: 2}}`. `CdiInput::NotAuthorized` ⇒ `SpreadUnavailable{CdiLicenceNotAuthorized}` and `meetings` is empty.
14. **SYN-DECIDED (decision status and cut-offs; recomputed in round 3):**
    - **Setup.** `d0` = the meeting's decision day (a Wednesday business day), so `E_1 = next_business_day_after(d0)` and **`e_1 = business_days_between(d0, E_1) = 1`**. Curve: vertex `(30, 12.300)` for session `d0`, imported at `d0 18:00 BRT` (after `price_cutoff = d0 16:20 BRT`). `target_0 = 12.25`: SGS 432 for `d0`, non-preliminary, first captured at `d0 09:00 BRT`. H2: 5 pairs dated `d0 − 5 … d0 − 1 DU`, each `CDI4389 = 12.15`, `target432 = 12.25`, captured before `price_cutoff` ⇒ `s = −10 bp`, `CDI_0 = 12.15`. Schedule: one complete, usable `bcb:copom` snapshot captured before `price_cutoff` listing this meeting.
    - **Pricing (every case below):** `c_1 = ((F_30 / 1.1215^(1/252))^(252/29) − 1) × 100 = 12.3051759906…` ⇒ `target_1 = 12.4051759906…` ⇒ `Δ_1 = +15.5176 bp` ⇒ `G = 25`: `P(+25) = 0.6207`, `P(0) = 0.3793`. (With the `e_1 = 10` of SYN-WIRP-1 the same vertex gives `12.3750752173…`; that value does not apply here.)
    - (a) SGS 432 for `E_1` = `12.50`, non-preliminary, first captured at `E_1 09:00 BRT`. `as_of = E_1 08:59` ⇒ `Pending`.
    - (b) Same data, `as_of = E_1 10:00` ⇒ `DecidedAfterSnapshot { observed_target = 12.50, observed_delta_bp = +25, observed_known_at = E_1 09:00 BRT }`, labelled `PreDecisionPricing`. Its pricing equals case (a) **bit for bit**: the curve vintages are the same, and every pricing input is cut at `price_cutoff`.
    - (c) **Late information.** Add, all first captured at `E_1 09:30 BRT`: revised SGS 4389 vintages with value `11.75` (spread `−50 bp`) for `d0 − 3`, `d0 − 2` and `d0 − 1 DU`; a new `bcb:copom` snapshot adding an extraordinary meeting; and a Focus row. `as_of = E_1 10:00` ⇒ `s = −10 bp` and the same pricing as (a), bit for bit, because all of these were first held after `price_cutoff`. `input_vintages` lists the pre-cut-off vintages. (Negative control: had the cut-off been `as_of`, the pairs would be `−50, −50, −50, −10, −10` ⇒ `s = −50 bp`, `CDI_0 = 11.75`, `c_1 = 12.3190137216…`, `target_1 = 12.8190137216…`, `Δ_1 = +56.9014 bp`.)
    - (d) **Hold.** SGS 432 for `E_1` = `12.25`, non-preliminary, first captured at `E_1 09:00 BRT` ⇒ at `E_1 10:00`, `DecidedAfterSnapshot { observed_target = 12.25, observed_delta_bp = 0 }`, same pricing.
    - (e) **No maturation by the clock.** SGS 432 for `E_1` = `12.50` exists only as a preliminary vintage first captured at `d0 19:00 BRT`, and later captures only `Extend` it (P-16: no new vintage) ⇒ `ProjectionFill` ⇒ `Pending` at `as_of = E_1 10:00` and still `Pending` at `as_of = E_1 + 5 DU`. A non-preliminary vintage first captured at `d0 19:00` (civil date before `E_1`) is also `ProjectionFill` ⇒ `Pending`.
    - (f) **Promotion by recapture.** Case (e) followed by a non-preliminary vintage of the same value `12.50` first captured at `E_1 09:00 BRT` (a new P-16 segment, because `is_preliminary` changed) ⇒ `Pending` at `E_1 08:59`, `DecidedAfterSnapshot` at `E_1 10:00`, same pricing.

#### 4.10.1 Fixture hygiene
- Fixture **files** exist only under `crates/sentinel-providers/tests/fixtures/rates/{tesouro_transparente,di1_manual}/`, each with `success`, `empty`, `revision` and `error` cases (`.csv`; the Tesouro `error` case is an upstream error body with its status in `FIXTURES.toml`).
- Each file starts with the marker line `# SYNTHETIC — invented values, not market data`. The test harness strips that one line before calling the parser; the production parser never accepts comment lines. A test enumerates the directory and fails on a missing marker.
- Each file has one `FIXTURES.toml` row with `origin = "synthetic"` and `provider = "tesouro_transparente"` or `provider = "b3_di1_settlement"` (the DI1 data are B3 settlements, so SPEC-0028's `fixtures_provenance` enforces synthetic-only through that row's `tos_class = prohibited_automated`).
- Core, storage, calendar-port, SGS, Focus and Copom-schedule inputs are **inline Rust test constants**, never files. The Copom schedule in tests is built as SPEC-0031 `ReleaseEventVersion` values with fake ids (`COPOM-SYN-01`…).
- **No real market data** (DI1 settlements, Tesouro rows, SGS values, Focus rows, S-06 observations) enters any fixture or constant.
- The S-04 STN examples are allowed only as inline test constants with the comment `S-04 hypothetical example` (Q-5).

### 4.11 Freshness and staleness (D5)

All thresholds below are **Sentinel policy**, not source facts. They live as named constants in `rates/freshness.rs`, overridable by config.

| Surface | Badge rule |
|---|---|
| DI1 curve / WIRP | `*` (DelayedEod) when `session == latest_completed_session(as_of)`. A session counts as completed when `as_of ≥ session 16:20 BRT + G_pub` (S-02 window end; `G_pub` default 90 min because B3's publication time is U). `STALE` when the snapshot is older than the latest completed session. |
| CDI / Selic target (H2 inputs: SGS 4389, 432) | `*`; `STALE` if the last `Recaptured` observation (§4.6.1) is older than the previous business day after 12:00 BRT on the next business day (publication time U). |
| Tesouro Direto observed | `*`; `STALE` if the latest `Data Base` is older than the previous business day after 12:00 BRT. |
| Copom schedule | Not a badge. A schedule problem (including a `Degraded` or `Partial` latest capture) yields `ScheduleNotPublished{cause}` for the whole run (§4.6.6). |
| Focus (PREM) | `*`; `STALE` after 8 calendar days. |
| Computed VNA / pricing | Inherits the **worst** badge of its inputs. |

Every rates output struct carries `freshness: FreshnessBadge`, `known_at` of its newest input, and `inputs: Vec<VintageRef>`.

### 4.12 Transport and failure modes

- **DataHub (D2/S4): not wired in v1.** No topic, payload or publisher is added (§3). Consumers call the pure core functions over storage PIT reads. The follow-up rates UI Spec adds the topic, the payload variant and the `TopicPolicy` together (X-30-02), so no partial contract ships.
- **Arrow (S3/D4).** Arrow is always used, even below 1,000 rows. Decimal columns are rounded half-up at export (§4.2.2).
  - `rates_curve_arrow_schema()` (one row per vertex; all non-null): `instrument_key Utf8`, `contract_alias Utf8`, `session_date Date32`, `du UInt32`, `rate_pct Decimal128(20,10)`, `factor Decimal128(38,18)`, `known_at Timestamp(Microsecond, "UTC")`, `vintage_id Utf8`.
  - `wirp_arrow_schema()` (one row per selected meeting; frozen field order):

    | # | Field | Arrow type | Null? |
    |---|---|---|---|
    | 1 | `meeting_id` | `Utf8` | no |
    | 2 | `decision_date` | `Date32` | no |
    | 3 | `effective_date` | `Date32` | no |
    | 4 | `effective_du` | `UInt32` | no |
    | 5 | `source_status` | `Utf8` (`scheduled`/`tentative`; SPEC-0031 `ReleaseStatus`) | no |
    | 6 | `schedule_change` | `Utf8` (`added`/`changed`/`rescheduled`; SPEC-0031 `ChangeKind`) | no |
    | 7 | `decision_status` | `Utf8` (`pending`/`decided_after_snapshot`) | no |
    | 8 | `pricing` | `Utf8` (`solved`/`indeterminate`) | no |
    | 9 | `reason` | `Utf8` (snake_case `MeetingReason`) | yes, null iff `pricing = solved` |
    | 10 | `cdi_implied_pct` | `Decimal128(20,10)` | yes, null iff `indeterminate` |
    | 11 | `target_implied_pct` | `Decimal128(20,10)` | yes, null iff `indeterminate` |
    | 12 | `delta_bp` | `Decimal128(20,10)` | yes |
    | 13 | `prob_lo_bp` | `Int32` | yes |
    | 14 | `prob_lo` | `Decimal128(5,4)` | yes |
    | 15 | `prob_hi_bp` | `Int32` | yes |
    | 16 | `prob_hi` | `Decimal128(5,4)` | yes |
    | 17 | `implausible_move` | `Boolean` | no |
    | 18 | `solved_from_du` | `UInt32` | yes, null iff `indeterminate` |
    | 19 | `solved_to_du` | `UInt32` | yes, null iff `indeterminate` |
    | 20 | `observed_target_pct` | `Decimal128(20,10)` | yes, null iff `pending` |
    | 21 | `observed_delta_bp` | `Decimal128(20,10)` | yes, null iff `pending` |
    | 22 | `observed_known_at` | `Timestamp(Microsecond, "UTC")` | yes, null iff `pending` |
    | 23 | `prem_bp` | `Decimal128(20,10)` | yes |
    | 24 | `prem_status` | `Utf8` (`ok` or snake_case `PremIndeterminate` reason) | yes, null iff not a PREM run |

    Schema metadata keys (values per batch): `sentinel.rates.wirp.as_of`, `.session_date`, `.price_cutoff`, `.run_status` (`ok` or the snake_case `RunReason` with its cause), `.spread_s_bp`, `.target_0_pct`, `.hypotheses` (comma list, e.g. `H1,…,H8[,H9]`), `.curve_vintages`, `.schedule_snapshot_id`, `.calendar_versions`, `.freshness`. An indeterminate run is a zero-row batch with these keys.
  - `wirp_residuals_arrow_schema()`: `from_du UInt32`, `to_du UInt32`, `residual_bp Decimal128(20,10)` (all non-null); and `wirp_excluded_vertices_arrow_schema()`: `du UInt32`, `reason Utf8`.
- **Failure modes** (all are `RatesError` variants or typed result states; none panics):

| Failure | Behaviour |
|---|---|
| Tesouro CSV HTTP error / 429 | Gateway retry/backoff per SPEC-0028 M1. The last good snapshot remains, and the badge escalates to `STALE`. |
| CSV header differs from S-09 | `Err(SchemaDrift{expected, got})`. The snapshot is stored raw for audit but not parsed. |
| Unknown `Tipo Titulo` | Row quarantined (§4.7.4). |
| Tesouro `Data Base` after the capture's civil date | Row quarantined as `FutureBaseDate` (§4.9). |
| DI1 row imported before `session_date 16:20 BRT` | Row quarantined as `SettlementNotYetStruck` (§4.8.2); `FlatForwardCurve::build` also rejects such a vertex with `VertexKnownBeforeSettlement` (§4.5). |
| Decimal parse failure (`,` vs `.`) or too many decimals | Row quarantined. |
| Encoding not UTF-8 | Decode as declared by the response; otherwise try Windows-1252 (U). Failure ⇒ `SchemaDrift`. |
| Calendar out of coverage | `CalendarOutOfCoverage` (no weekday fallback). |
| Manual DI1 file with mixed sessions | Split per session. A duplicate contract in one session ⇒ the file is rejected. |
| Rate ≤ −100 % / NaN / ∞ | `InvalidRate` / `NumericFailure`. |
| Precision boundary | Value + `PrecisionBoundary` warning. |
| Tesouro snapshot would tombstone too many keys | `QuarantinedSnapshot{MassRemovalGuard}`; raw bytes stored, no rows appended. |
| Any attempt at automated B3/ANBIMA access | `B3AutomationNotAuthorized`; there is no ANBIMA fetcher at all. |

### 4.13 Dependency gates, pre-flight and cross-Spec requests

#### 4.13.1 Dependency gates (consume-only; merged on `main` before branching)

| DG | Neighbour contract consumed | Used by |
|---|---|---|
| DG-1 | SPEC-0028 **M1**: `src/policy/providers.toml`, `policy_gate`, `FetchMode`/`OptInGrant` | §4.8.3, §4.8.4 |
| DG-2 | SPEC-0028 **M2**: `sentinel_core::calendar::{Anbima, B3Sessions, CalendarError}`; `SGS_CATALOG` with 432/11/1178/4389; `ExpectativasMercadoSelic`; the P-16 vintage-segment fold (§4.6, `Fetch` basis for SGS and Focus) | §4.1, §4.6.1, §4.7.3, §4.9 |
| DG-3 | SPEC-0028 **M3**: `tests/fixtures/FIXTURES.toml`, `fixtures_provenance` | §4.10.1 |
| DG-4 | SPEC-0031 (contract as of draft `f4814a3`): `econ_calendar::{ReleaseEventVersion, ReleaseStatus, ChangeKind, CalendarSnapshotMeta, CalendarScope, CaptureHealth, Completeness, SnapshotDiff, CalendarQuery, select_calendar_as_of}`, `CuratedCalendarFile` | §4.6.2 |

If a neighbour's merged contract differs from what §4.1, §4.6.1 or §4.6.2 assume (a signature, a series id, a missing `Reuniao` field), the Architect amends **this** Spec before branching. The implementer never edits the neighbour.

#### 4.13.2 Architect pre-flight (PF) items

These items are landed by the Architect **before** this Spec is branched. The implementer touches none of them.

| PF | Owner | Change | Blocking? |
|---|---|---|---|
| PF-1 | Architect | `sentinel-core/src/lib.rs`: `pub mod rates;` (no re-exports) + doc-only stub `src/rates/mod.rs` | Yes |
| PF-2 | — | **Withdrawn** (round 2): DataHub wiring moves to X-30-02. | — |
| PF-3 | — | **Withdrawn** (round 2): `di1_manual` has no manifest, so no `Protocol::ManualFile`. | — |
| PF-4 | Architect | providers `build.rs` cfg `sentinel_has_rates` (set when `src/rates/mod.rs` exists), `lib.rs` hook `#[cfg(sentinel_has_rates)] pub mod rates;`, `manifest.rs` registration of `rates::RATES_BUNDLED` under the same cfg | Yes |
| PF-5 | Architect (SPEC-0003 amendment) | storage `src/lib.rs`: `pub mod rates;` + doc-only stub `src/rates/mod.rs`. **No migration, no `state/` or `analytical/` hunk.** | Yes |
| PF-6 | Architect + Human | Numeric backend decision (§4.2.1); if a crate is added: `Cargo.toml`, `deny.toml`, licence audit (S6) | Yes |
| PF-7 | — | **Replaced by DG-2** (consume-only). | — |
| PF-8 | — | **Replaced by DG-4** (consume-only) and S-14 (effective date from the regulation). | — |
| PF-9 | — | **Replaced by DG-2** (consume-only) and the licence gates Q-1/Q-7. | — |
| PF-10 | Architect | Pin from S-04 and a captured response: NTN-B VNA date → IPCA month mapping; Tesouro Direto `Tipo Titulo` mapping; NTN-F/NTN-B coupon-date roll for DU (Q-4); `REUNIAO_MAP` entries | Yes for the gated functions only |
| PF-11 | SPEC-0025 | Rosetta lookup for DI1 contract months and federal bonds (FIGI). Until it lands, keys stay rates-namespace with `Pending` | No |
| PF-12 | Human | Q-1…Q-7 answers (defaults below apply until answered) | No |

#### 4.13.3 Cross-Spec requests (filed by the Architect; not implemented here)

| ID | Target | Request |
|---|---|---|
| X-30-01 | SPEC-0028 M2 | Expose `Reuniao` (and `baseCalculo`) per `ExpectativasMercadoSelic` row in the parser output, so PREM can match meetings. Until then PREM is `PremIndeterminate(SurveyMeetingUnavailable)`. |
| X-30-02 | Follow-up rates UI Spec (with SPEC-0006) | Add `DataHubTopic::RatesCurve`, a matching `MarketTickPayload` variant (or an Arrow-batch payload) and its `TopicPolicy` together, then publish curves; WIRP stays derived on demand. |
| X-30-03 | SPEC-0028 M3 (optional) | A `tesouro_transparente` canary check, replacing this Spec's `canary_gap`. |
| X-30-04 | SPEC-0028 M2 (SGS catalogue "preliminary rule") | For SGS 432 and 4389, mark a row `is_preliminary = true` when its observation date is later than the civil date (America/Sao_Paulo) of the capture's `captured_at`. A later capture on or after that date then flips `is_preliminary`, which P-16 rule 3 treats as a change, so it creates a new `Fetch` vintage that serves as recapture evidence (§4.6.1). Until it lands, forward-filled dates never mature and WIRP stays fail-closed. No change to the fold itself is requested. |

### 4.14 Rule compliance matrix

| Rule | How this Spec complies | Gate |
|---|---|---|
| S1 | Core `rates` is pure (no HTTP/DB/tz conversion; it reads `sentinel_core::calendar` and `econ_calendar` types only). Providers depend on core only; storage on core only. No desktop code. | `python3 tools/check_deps.py` |
| S2 | All I/O (`HttpGateway`, file import, DuckDB, Parquet writes) is async / `spawn_blocking`. No `.unwrap()`/`.expect()` outside tests. | clippy `-D warnings` |
| S3 | Curve/WIRP payloads are Arrow with frozen schemas (§4.12). No JSON for analytical batches. | schema unit tests |
| S4 | No DataHub topic and no rates cache in v1. WIRP is derived on demand; storage holds only append-only source datasets. | test that `WirpRun` has no storage writer + review |
| S5 | `tracing` only. No keys exist (all sources are keyless). `license_ref` is not a secret but is redacted in logs anyway. | clippy lint set + `rates_source_gate` (`println!`/`dbg!`) |
| S6 | No new dependency without PF-6. Source licences are recorded in the policy row (§4.8.4) and §4.8.1; CDI and Focus sit behind licence gates. | `cargo deny check`, `policy_gate` |
| D1 | Rates-namespace canonical keys at the ingest boundary; raw tickers are aliases only; FIGI via PF-11. | test: no dataset keyed by raw ticker |
| D2 | No publication in v1; when added (X-30-02), via DataHub only. | review |
| D3 | `/AGENTS.md` D3 at `origin/main` @ `6fe53b8` (PR #12 time-of-day rule). Append-only rows and tombstones, snapshots by SHA-256, PIT `known_at <= as_of` in SQL, no update path. `known_at` and `vintage_id` per input are fixed in §4.9: Tesouro uses `captured_at` and never `Data Base`, and DI1 is never known before `session 16:20 BRT`. WIRP pricing inputs are cut at `price_cutoff` (§4.6.4 step 0). SGS dates mature only on recapture evidence under P-16 (§4.6.1). | look-ahead, cut-off, maturity and revision tests (§7) |
| D4 | Arrow for every batch. | test |
| D5 | `freshness` + provenance on every output (§4.11). | test per row of §4.11 |

---

## 5. Performance & RAM Budget

Measured as `#[ignore]` release-mode tests named `rates_perf_*` (`benches/` is protected), on synthetic inputs, single thread:

| Metric | Ceiling (p95) | Crate |
|---|---|---|
| `di1_pu` + `di1_dv01_pu` (one contract) | ≤ 2 µs | core |
| `FlatForwardCurve::build` (40 vertices) + `rate()` over du 1…2520 | ≤ 2 ms | core |
| `WIRP` solve (16 meetings, 40 vertices) | ≤ 1 ms | core |
| STN pricing of 100 bonds (mixed instruments) | ≤ 5 ms | core |
| Tesouro CSV parse, 150,000 synthetic rows (~14 MiB, S-09 size class) | ≤ 1.5 s; peak RSS increment ≤ 64 MB (streaming parser, no full-file `String`) | providers |
| Resident rates state (one curve + one WIRP run + 100 bonds) | ≤ 16 MB | core |
| `RatesStore::append` of one DI1 session (40 rows) | ≤ 50 ms | storage |
| `RatesStore::read_pit` of one DI1 session (40 rows) over 250 appended sessions | ≤ 20 ms; DuckDB `memory_limit` ≤ 64 MB | storage |

There is no regression baseline yet. These are first ceilings, and any later change MUST NOT regress them by more than +10%.

---

## 6. Deterministic Verification Commands

All commands are offline, portable (no `rg`, no shell-specific pipes) and exit `0` on success.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p sentinel-core rates
cargo test -p sentinel-providers rates
cargo test -p sentinel-storage rates
cargo test -p sentinel-providers --test rates_source_gate
cargo test -p sentinel-providers policy_gate
cargo test -p sentinel-providers fixtures_provenance
cargo test --release -p sentinel-core -- --ignored rates_perf
cargo test --release -p sentinel-providers -- --ignored rates_perf
cargo test --release -p sentinel-storage -- --ignored rates_perf
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 -m unittest discover -s tools/tests
python3 tools/sentinel_progress.py --local
git diff --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

### 7.0 Delivered acceptance (Amendment A1, 2026-12-10; literal outputs in the PR)

- [x] `cargo test -p sentinel-core --lib rates::copom`: closed-form step, two-meeting round trip with residuals and order-independence, every per-meeting reason, horizon exclusion, implausible move, 25 / 50 bp two-point odds, spread median with no default, PREM sign and staleness, effective dates (Wednesday → Thursday, Friday before a Monday holiday → Tuesday, Saturday → Monday).
- [x] `cargo test -p sentinel-host --test wirp_copom`: `cmd_wirp_copom_implied_path_moves_steps_and_prem` over a fake transport (DI1 scan, SGS 432 / 4389, Focus): implied targets, moves, odds, PREM with `STALE_SURVEY` / `SURVEY_UNAVAILABLE`, hypotheses, spread −10 bp, personal-use label; without SGS 4389 ⇒ `SPREAD_UNAVAILABLE` and no points. The existing `cmd_wirp_implied_policy_paths_from_futures_and_focus` passes on the bootstrap.
- [x] Desktop: `vitest run src/widgets/markets/__tests__/markets.test.ts` (path columns, 25 / 50 toggle, `WIRP PREM` column, hypotheses) and `tsc --noEmit` pass.
- [x] `cargo fmt --all -- --check` and `cargo clippy -p sentinel-core -p sentinel-host -p sentinel-desktop --all-targets -- -D warnings` pass.

- [ ] Every golden item of §4.10 (1–14) passes exactly at the stated decimals.
- [ ] Both S-04 cross-checks (LTN `753.315323`, NTN-F `903.075616`) pass exactly.
- [ ] A table-driven test covers all 39 non-empty cells of STN Table 3 (§4.2.3), including truncation toward zero for a negative LFT rate.
- [ ] Unit tests: every public rates signature uses the §4.2.2 unit types; a test converts `f64` SGS values through the shortest round-trip path and rejects `NaN`/`∞`; `Bp`↔`Rate252Pct` conversions round-trip exactly.
- [ ] Sign tests: `dv01_pu > 0` for `n > 0`; P&L for `+1 bp` is negative for `N > 0`; `AD < 0` in SYN-ADJ; `Δ > 0` is a hike; `PREM` sign per §4.3.
- [ ] `di1_correction_factor` is tested for 1 and 3 business days (S-01 cases i and ii). `n == 0` ⇒ PU `100000`. A quote with 4 decimals ⇒ `QuotePrecision`. `di1_parse_ticker("DI1F27")` ⇒ year 2027, month 1.
- [ ] Flat-forward: an exact-vertex query returns the vertex rate; an interior query matches SYN-FF; beyond the last vertex ⇒ `OutOfRange`; `FlatLastForward` sets `extrapolated = true`; mixed sessions ⇒ `MixedSessions`.
- [ ] Calendar ports: `AnbimaPort` and `B3SessionsPort` map `OutsideCoverage` to `CalendarOutOfCoverage` (tested with `1997-12-31`); `first_session_of_month` and `previous_session` match SPEC-0028's CAL-B3-SESSIONS vector dates; a reversed interval ⇒ `ReversedInterval`.
- [ ] Separation test (SYN-DU-vs-SESSION): the DI1 `n` count never calls `Sessions`, and the maturity date never calls `BusinessDays::next_business_day_after` (asserted with call-recording port doubles).
- [ ] Effective-date test: a decision on a Wednesday business day ⇒ effective Thursday; a decision on a Friday before a Monday holiday ⇒ effective Tuesday; a decision on a Saturday ⇒ the next business day. Each output lists `EffectiveDateRule::NextBusinessDayResBcb61` in H3.
- [ ] WIRP evaluation order: a test per whole-run gate in §4.6.4 order, including two simultaneous failures where the earlier gate wins.
- [ ] Every `RunReason` cause and every `MeetingReason` in §4.6.6 has at least one dedicated test (`ScheduleNotPublished` × 5 causes, `SpreadUnavailable` × 3 causes, `ZeroDuRegime` via a Saturday/Sunday decision pair, `NoVertexAfterMeeting` via SYN-WIRP-5), and each WIRP result lists H1–H8 (and H9 for PREM).
- [ ] Determinism: SYN-WIRP-4 gives the same `c_1`, `solved_from = (21, 41)` and residual for the vertex list in forward and reverse order and for meetings supplied in reverse order.
- [ ] No fallback: with `CdiInput::NotAuthorized`, `WirpRun.status == Indeterminate(SpreadUnavailable{CdiLicenceNotAuthorized})`, `meetings` is empty, and no `c_k` is emitted anywhere (including Arrow).
- [ ] SYN-DECIDED passes for cases (a)–(f) with `e_1 = 1` and `c_1 = 12.3051759906…`. The pricing at `as_of = E_1 08:59` (`Pending`) and at `as_of = E_1 10:00` (`DecidedAfterSnapshot`, hike and hold) is bit-identical, including with the late inputs of case (c). Pricing is not compared with SYN-WIRP-1.
- [ ] Cut-off test (§4.6.4 step 0): for each pricing input (H2 pair, `target_0`, Copom snapshot, Copom version, Focus row), a copy first held at `price_cutoff + 1 s` is ignored and one held at `price_cutoff` is used. A vertex with `known_at < price_cutoff(session)` ⇒ `VertexKnownBeforeSettlement`. `price_cutoff` is `d0 16:20 America/Sao_Paulo`, also on a historical São Paulo DST date.
- [ ] Maturity test (§4.6.1): a `ProjectionFill` date stays unusable as `as_of` advances when later captures only `Extend` it. `last_seen` is never read (asserted by a call-recording input double). A non-preliminary vintage first captured on or after the observation date makes the date usable from its `known_at` on, and not before.
- [ ] PREM: `SurveyInput::NotAuthorized` ⇒ `SurveyLicenceNotAuthorized`; an empty `REUNIAO_MAP` ⇒ `UnmappedSurveyMeeting`; a 9-day-old survey ⇒ `StaleSurvey`.
- [ ] Copom schedule adapter (synthetic SPEC-0031 `f4814a3` values):
  - versions and snapshots of another `(source_provider, scope)` pair, including one that reuses a `source_event_id` of `bcb:copom`, are ignored;
  - `content.status = Cancelled`, `change = Cancelled` and `change = Withdrawn` are each excluded;
  - `Tentative` + `Added` and `Scheduled` + `Rescheduled { previous }` are reported on both axes (`source_status`, `schedule_change`, with `previous_decision_date`), and `Tentative` + `Rescheduled` reports both values;
  - a snapshot captured after `price_cutoff` ⇒ `NoSnapshotAsOf`; `capture_health = Degraded` ⇒ `Degraded`; `meta.completeness = Complete` with `effective_completeness = Partial(MassWithdrawalGuard)` and `effective_health = Degraded` ⇒ `Degraded`; `effective_health = Usable` with `completeness = Partial(SourceDeclaredPartial)` ⇒ `Partial`; an event of the pair with `authority = "FRB"` ⇒ `InvalidEvent`;
  - `snapshot_id` is a `VintageId`;
  - a `UtcInstant` event at `2027-01-28T01:30:00Z` maps to decision date `2027-01-27`.
- [ ] `vna_ntnb_computed` returns `Unconfirmed("ntnb_vna_month_mapping")` until PF-10. The NTN-B projection arithmetic passes SYN-NTNB. LFT `du_proj = 0` returns the computed VNA unchanged, and `du_proj = 2` carries `MultiDayProjection`.
- [ ] Observed Tesouro rows are never overwritten by computed values. A comparison returns both values and the residual.
- [ ] Look-ahead tests (§4.9.3): a DI1 import at `T` is invisible at `T − 1 s`; a Tesouro download captured at `T` is invisible at `T − 1 s`; an SGS 432 decision row with `known_at = T` is invisible at `T − 1 s`; S-06-style `ProjectionFill` rows are excluded from `target_0`, H2 and decision status.
- [ ] D3 stamping (§4.9): a Tesouro row gets `known_at` = the `Clock` capture instant, never derived from `Data Base` (a synthetic file whose `Data Base` is the capture date yields `known_at == captured_at`, not midnight UTC of that date); a `Data Base` after the capture's civil date ⇒ `FutureBaseDate`; `vintage_id` matches `rates:tesouro:<ns>:<64 hex>` (and `rates:di1:<ns>:<64 hex>`), and two downloads of identical bytes at different instants get different `vintage_id`s but append zero rows the second time; a DI1 row imported at `session 16:19 BRT` ⇒ `SettlementNotYetStruck`.
- [ ] Append-only revision test: re-importing a changed DI1 file for the same session appends new rows and tombstones; the SHA-256 of every pre-existing Parquet file is unchanged after the import; `read_pit` at the old `as_of` returns the old values and at the new `as_of` the new ones; a removed contract is absent from the new `as_of` only. Re-importing identical bytes appends zero rows.
- [ ] The mass-removal guard test: a Tesouro snapshot missing 30 % of the visible keys appends zero rows and reports `MassRemovalGuard`.
- [ ] Storage scope: `git diff --name-only origin/main...HEAD` lists no path under `crates/sentinel-storage/migrations/`, `src/state/`, `src/analytical/` or `src/pit_guard.rs`, and the rates storage code contains no `UPDATE` or `DELETE` statement (asserted by `rates_source_gate`).
- [ ] Arrow: `wirp_arrow_schema()` equals the 24 fields of §4.12 in order, with those types and nullabilities; an indeterminate run exports a zero-row batch whose metadata carries `run_status`; `rates_curve_arrow_schema()` and the residual and excluded-vertex schemas match §4.12.
- [ ] Every §4.11 row has a freshness test (`*` ↔ `STALE` transitions at the configured thresholds).
- [ ] Every §4.12 failure-mode row has a test asserting the typed error or quarantine reason.
- [ ] Access gate: under `ManualImport`, any automated B3 request ⇒ `B3AutomationNotAuthorized`; `AuthorizedIntegration` ⇒ `NoAuthorizedIntegrationImplemented`.
- [ ] `rates_source_gate` passes: it scans `crates/sentinel-core/src/rates`, `crates/sentinel-providers/src/rates` and `crates/sentinel-storage/src/rates` and finds none of `b3.com.br`, `bmfbovespa`, `anbima.com.br`, `println!(`, `dbg!(`, and (storage only) `UPDATE ` or `DELETE ` in SQL strings. A self-test proves that the scanner detects a planted string in a temp directory.
- [ ] `policy_gate` passes with the frozen `tesouro_transparente` row; `tesouro_transparente/provider.toml` parses with `ProviderManifest::from_toml_str` and validates; `commercial_redistribution_allowed = false` (Q-6). `git diff` of `src/policy/providers.toml` adds exactly the §4.8.4 lines (plus `verified_at` or the `unverified` extension rule) and removes nothing.
- [ ] `fixtures_provenance` passes; every file under `tests/fixtures/rates/**` has one `FIXTURES.toml` row with `origin = "synthetic"`; the marker test passes; `tests/fixtures/FAMILIES.toml` is unchanged; a reviewer confirms that no real market data appears in any fixture or test constant.
- [ ] The perf tests of §5 pass under their ceilings in all three crates, and literal outputs are recorded in the handoff.
- [ ] All commands in Section 6 exit with code `0`, and literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [x] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Questions for the Human Owner / Architect (defaults applied until answered)

- **Q-1 (CDI licence):** may Sentinel use the SGS 4389 CDI mirror? CDI is B3-calculated and no BCB open-data licence was found for it (S-07). *Default: `CdiInput::NotAuthorized`. WIRP is then `SpreadUnavailable{CdiLicenceNotAuthorized}` for the whole run, with no fallback output. A "yes" is recorded in `docs/ledger.json` and passed as `LicenceDecisionRef`.*
- **Q-2 (probability grid):** is the default `G` 25 bp? *Default: 25 bp, user-switchable to 50 bp.*
- **Q-3 (STN "arredondar" mode):** half-up or half-even (ABNT)? *Default: half-up, reported as an assumption.*
- **Q-4 (coupon dates on holidays):** does the DU count to a coupon use the nominal date or the rolled payment date? *Default: nominal date (as in the S-04 example schedule), flagged U.*
- **Q-5 (STN examples as goldens):** may the S-04 hypothetical examples sit in tests as inline constants? *Default: yes, inline only, cited.*
- **Q-6 (ODbL share-alike):** private non-commercial use now (ledger 2026-12-07). Any public distribution of a derived Tesouro database would trigger ODbL share-alike and attribution. *Default: `commercial_redistribution_allowed = false` in the manifest.*
- **Q-7 (Focus Selic licence):** may PREM use `ExpectativasMercadoSelic`? The dataset licence was not checked (S-08). *Default: `SurveyInput::NotAuthorized` ⇒ `PremIndeterminate(SurveyLicenceNotAuthorized)`.*

## Open Risks (for the handoff)

- The B3 terms page could not be read (S-11). The prohibition on automated collection rests on the P-34 audit and the owner decision, not on a re-read clause.
- S-14 fixes the effective date as the "dia útil seguinte"; reading "dia útil" as the ANBIMA national business day is Sentinel's interpretation (consistent with S-06), named in H3.
- SPEC-0031's curated schedule does not mark extraordinary meetings, and the BCB Copom page has no verified structured endpoint. An unlisted extraordinary meeting violates H3 silently; the schedule's quality depends on human curation (SPEC-0031 R-6).
- Decision observation relies on SGS 432 being recaptured on or after the effective date with its own vintage (§4.6.1). Until X-30-04 lands, a forward-filled date recaptured unchanged never matures: `target_0` can be missing (`SpreadUnavailable{NoTargetForSession}`) and a decided meeting shows as `Pending`. This is conservative but late.
- The pricing cut-off makes WIRP depend on SGS, Focus and Copom captures made **before** `d0 16:20 BRT`. A backfill captured later cannot price a past session (it yields `SpreadUnavailable` or `ScheduleNotPublished`). This is the price of no look-ahead under D3.
- `Reuniao` format, the Tesouro product mapping and the NTN-B VNA month mapping are U. The dependent functions stay gated until PF-10 and X-30-01.
- Without PF-6 the precision rules cannot be implemented. Choosing `f64`-only would break the truncation goldens.
- The DI1 manual import puts the licensing burden on the user. The UI Spec must show `license_ref` and the source label.
- SGS 4389 has only 2 decimals, so `s` has a 1 bp resolution. This is a stated property of H2, not an error.
