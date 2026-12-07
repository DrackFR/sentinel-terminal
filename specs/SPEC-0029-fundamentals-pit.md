# SPEC-0029: Point-in-Time Brazilian Fundamentals, Share Counts, Listing Universe & Index Membership (CVM DFP/ITR/FCA + Manual B3 Portfolio Import)

- **Spec ID:** `SPEC-0029`
- **Status:** `Draft`
- **Execution Wave:** `Wave 6 side lane. The branch is cut from main only after SPEC-0010 (PR #4) and the SPEC-0025 implementation are merged and the Architect pre-flight PF-1..PF-5 (§2.2) has landed.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*. Codex is not used (quota).
- **Depends On (hard):** `SPEC-0002` *(identifier types `Cnpj`, `CvmCode`, `Figi`, `ExchangeMic`; `CorporateActionEvent`; `AssetClass`; `parquet_partition_path`)*, `SPEC-0003` *(storage crate, DuckDB + Parquet, PIT guard rules)*, `SPEC-0004` *(`HttpGateway`, `Clock`, `provider.toml`)*, `SPEC-0010` *(CVM Dados Abertos connector `global::cvm`, merged with its review fixes)*, `SPEC-0025` *(Rosetta core types `RosettaSnapshot`, `TickerAlias`, `InstrumentRecord`, `EntityProfile`, `AliasNamespace`)*, Architect pre-flight `PF-1..PF-5` (§2.2).
- **Consumers (soft, not blocking):** `SPEC-0015` *(dataset read contract §4.3: `fundamentals_pit`, `entity_map`, `index_membership_pit` are "optional — no writer yet")*, `SPEC-0017`, `SPEC-0021`, `SPEC-0022` *(XS-12)*, `SPEC-0024`, `SPEC-0026` *(host scheduling and writer callbacks, CS-3)*.
- **Closes / unblocks:** PersonalBB audit item **P-10** (writers of `fundamentals_pit`, `entity_map`, `index_membership_pit`); unblocks **P-32**, **P-37**, **P-61** (`docs/research/2026-12-07-personalbb-port-audit.md` §3 and step 10).
- **Target Subsystem(s):** `crates/sentinel-core` (new `fundamentals` module: pure domain rules), `crates/sentinel-providers` (new `fundamentals_br` module: CVM side-file parsers, B3 manual-import parser, pure normalization pipeline), `crates/sentinel-storage` (new `fundamentals` module: Parquet writers and PIT readers).
- **Branch / Worktree Convention:** `feat/spec-0029-fundamentals-pit`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-core/AGENTS.md`, `crates/sentinel-providers/AGENTS.md`, `crates/sentinel-storage/AGENTS.md`, `specs/SPEC-0015-squant-sdk-and-query.md` §4.3–§4.7, `specs/SPEC-0025-entity-resolution-rosetta-stone.md` §4.1.2, §4.1.6, §4.1.11.

> **Pre-flight facts (Architect, 2026-12-07; audited against `main` @ `55b48a0` and `origin/feat/spec-0010-global-providers-eodhd-filings` @ `33443ae`).** These facts constrain the design.
>
> **Official sources (verifiable).**
>
> | # | Fact | Source |
> |---|---|---|
> | F1 | DFP and ITR are published as yearly ZIPs (`dfp_cia_aberta_<YYYY>.zip`, `itr_cia_aberta_<YYYY>.zip`) and are "atualizados semanalmente com as eventuais reapresentações". | https://dados.cvm.gov.br/dataset/cia_aberta-doc-dfp, https://dados.cvm.gov.br/dataset/cia_aberta-doc-itr, https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/DADOS/ |
> | F2 | The DFP/ITR datasets also carry the "Dados da Empresa / Composição do Capital" section (share counts: paid-in capital and treasury, by ON/PN/total). The section was added to the datasets in late 2024. | https://dados.cvm.gov.br/dataset/cia_aberta-doc-dfp (description), https://dados.cvm.gov.br/pages/novidades |
> | F3 | The FCA dataset splits the form into CSVs; `fca_cia_aberta_valor_mobiliario` is Section 2 of Annex 22 of ICVM 480 (securities, trading code, market, segment, trading start/end). The dataset holds filings of the **last five years** only. | https://dados.cvm.gov.br/dataset/cia_aberta-doc-fca |
> | F4 | CVM dataset pages label the data ODbL; the portal terms require citing the source and the portal. | https://dados.cvm.gov.br/dataset/cia_aberta-doc-itr, https://dados.cvm.gov.br/about |
> | F5 | The Ibovespa theoretical portfolio is rebalanced every four months, effective on the first Monday of January, May and September (before 2011: first business day); each portfolio is in force for four months; B3 publishes three previews before each rebalance. | https://www.b3.com.br/pt_br/market-data-e-indices/indices/indices-amplos/ibovespa.htm, https://www.b3.com.br/data/files/D5/70/03/E6/D3E7A9105B12E5A9AC094EA8/Manual-de-procedimentos-pt-br%20_Modelo%20Novo_%20nov25.pdf, https://www.b3.com.br/data/files/6A/D6/BE/66/AC2238101E311E28AC094EA8/PT%20Historico-das-Adequacoes-Metodologicas%20Port%20Ago172022.pdf |
>
> **Code facts.**
> - C1. The reviewed pre-fix CVM connector converted date-only `DT_RECEB` to midnight UTC. That is 21:00 on the preceding civil day when São Paulo is on UTC−03:00. The Tech Lead's SPEC-0010 contract is to use the start of the next day in the source zone for date-only publication fields. For CVM the zone is `America/Sao_Paulo`. EDGAR uses `America/New_York` and stays outside this Spec. Consume the corrected CVM timestamp through SPEC-0010 (CS-1).
> - C2. The connector's public API is `CvmDadosAbertos::fetch_archive(dataset, year) -> CvmRawArchive { bytes, archive_sha256, .. }`, `parse_statement_zip`, `parse_filing_meta_zip`, `CvmStatementRow` (with `known_at`, `version`, `vintage_id`, `fiscal_order`, `currency_scale`, `scaled_value`, `period_start`, `observation_date`) and `CvmFilingMeta`. It parses **no** `composicao_capital` CSV, **no** FCA `valor_mobiliario` CSV and **no** cadastro file.
> - C3. The connector's module doc states that CVM ZIPs keep only the latest `VERSAO` of each filing (observed behaviour; no CVM page states it, see U2).
> - C4. `TickerAlias` visibility in SPEC-0025 uses a single `as_of` on both axes (`known_at <= as_of` and `valid_from <= as_of`). A historical ticker learned today is therefore invisible to `RosettaIndex::resolve` at a past `as_of` (§4.1.2 there). This Spec resolves listing identities over the public `RosettaSnapshot` instead (§4.6.3, CS-2).
> - C5. `sentinel-core` has `jiff` without a tz database; `sentinel-providers` has `jiff` with `tzdb-bundle-always`. Every civil-date → instant conversion in `America/Sao_Paulo` happens in providers.
> - C6. SPEC-0015 §4.3 keys `fundamentals_pit` by `open_data_id`, but SPEC-0025 §4.3.4 keeps every live `OpenDataId` empty until its CS-10. A writer that fills `open_data_id` live would fabricate ids. This Spec writes the column as null and adds an issuer key (§4.1, CS-4).
> - C7. Ledger decisions (2026-12-07): the B3 site is never downloaded automatically by default (manual import is the default path); usage is private and non-commercial for now; FinceptTerminal is clean-room only. No FinceptTerminal code or data informs this Spec.
>
> **Unverified items (Architect verifies in PF-5 before `Approved`; the implementer never guesses them).**
> - U1. Exact CSV column literals of `*_composicao_capital_*.csv`, `fca_cia_aberta_valor_mobiliario_*.csv` and the cadastro file `cad_cia_aberta.csv`, and whether share quantities carry an explicit scale column.
> - U2. Whether DFP/ITR ZIPs ever hold more than one `VERSAO` per `(CNPJ_CIA, DT_REFER)`. The design handles both cases (§4.3.3).
> - U3. The account-code/description literals of the frozen metric map (§4.3.2), including `3.99.01.xx` (basic EPS per class).
> - U4. Whether the cadastro file keeps cancelled issuers (`SIT` cancelled, `DT_CANCEL` filled).
> - U5. The layout of the B3 portfolio CSV that a user downloads by hand (header line, `Código;Ação;Tipo;Qtde. Teórica;Part. (%)` columns, `Quantidade Teórica Total` and `Redutor` footer lines).

---

## 1. Goal

Sentinel has no writer for point-in-time fundamentals, share counts, the Brazilian listing universe or index membership, so every consumer that needs them (SPEC-0015 field catalog and universes, SPEC-0017 factor research, SPEC-0021/0022 index views, SPEC-0024 risk models) fails closed with `DatasetUnavailable`. This Spec delivers, as library code plus offline tests, the pure domain rules (`sentinel-core::fundamentals`), the CVM side-file parsers and the manual B3 portfolio import (`sentinel-providers::fundamentals_br`), and the Parquet writers and PIT readers (`sentinel-storage::fundamentals`) for nine datasets: raw CVM account facts, canonical fundamentals, share counts, a CVM filing index, `entity_map`, the Brazilian listing universe, index snapshots, snapshot members, and index membership intervals. When complete, a synthetic store answers "what was known on `as_of`" for every dataset with no look-ahead, labels unrecoverable history as an explicit gap instead of a number, marks every heuristic output `approx`, and serves Arrow batches whose columns are a superset of the SPEC-0015 §4.3 contract.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. Every registration line in a shared file is landed by the Architect pre-flight (§2.2) **before** the branch is cut, so the implementation diff touches no shared file.

### 2.1 Authorized Paths (Closed List)

**Core (`sentinel-core`, pure, `std` + existing deps)**
- `crates/sentinel-core/src/fundamentals/**`: `mod.rs` *(the PF-1 doc-only stub; the implementer fills it)*, `identity.rs`, `known_at.rs`, `metric.rs`, `period.rs`, `version.rs`, `shares.rs`, `universe.rs`, `membership.rs`, `arrow.rs`, `fixtures.rs` (`#[cfg(test)]`), `perf.rs` (`#[cfg(test)]`, ignored release-mode gate).

**Providers (`sentinel-providers`)**
- `crates/sentinel-providers/src/fundamentals_br/**` *(compiled through the PF-2 hook)*: `mod.rs`, `error.rs`, `known_at.rs`, `cvm_statements.rs`, `cvm_capital.rs`, `cvm_fca.rs`, `cvm_cad.rs`, `b3_portfolio.rs`, `pipeline.rs`, `perf.rs` (`#[cfg(test)]`), `fixtures/**` *(synthetic only, §4.11)*.

**Storage (`sentinel-storage`)**
- `crates/sentinel-storage/src/fundamentals/**`: `mod.rs` *(the PF-3 doc-only stub; the implementer fills it)*, `writer.rs`, `reader.rs`, `sql.rs`.
- `crates/sentinel-storage/tests/fundamentals_pit.rs` *(new)*.

**Handoff**
- `.sentinel/handoff.json`

### 2.2 Architect Pre-Flight (landed on `main` before the branch is cut; registration only, zero logic)

| ID | File(s) | Exact change | Why pre-flight |
|---|---|---|---|
| **PF-1** | `crates/sentinel-core/src/lib.rs`; new `crates/sentinel-core/src/fundamentals/mod.rs` | One line `pub mod fundamentals;` (alphabetical among `pub mod` lines) and one module-doc bullet. `fundamentals/mod.rs` holds only a `//!` doc comment naming SPEC-0029. | `lib.rs` is a shared serialization point (SPEC-0022, SPEC-0025, SPEC-0026 own hunks there). |
| **PF-2** | `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs` | Mirror the existing `sentinel_has_global` lines: `cargo::rustc-check-cfg=cfg(sentinel_has_fundamentals_br)`, `cargo::rerun-if-changed=src/fundamentals_br/mod.rs`, and `cargo::rustc-cfg=sentinel_has_fundamentals_br` when that file exists; in `lib.rs`, `#[cfg(sentinel_has_fundamentals_br)] pub mod fundamentals_br;` plus one doc line. | File-existence hook; compiles with no stub. Same pattern as SPEC-0004 and SPEC-0025 CS-1. |
| **PF-3** | `crates/sentinel-storage/src/lib.rs`; new `crates/sentinel-storage/src/fundamentals/mod.rs` | One line `pub mod fundamentals;` and a `//!`-only stub. | Storage `lib.rs` is protected for implementers. |
| **PF-4** | `docs/ledger.json` | Add SPEC-0029 (status `drafting`), reserve the nine dataset names of §4.8, record CS-1..CS-8 and the open risks of §4.13. | Ledger is Architect-owned. |
| **PF-5** | this Spec | Verify U1–U5 against the official dictionaries (`meta_*_txt.zip` on each dataset page) and one hand-downloaded B3 portfolio file. Replace every *(PF-5)* marker in §4.3.2, §4.5.1, §4.6.1, §4.7.2 with the verified literal, then move the Spec to `Approved`. No real data enters the repository. | Column literals must be verified, never guessed. |

If PF-1..PF-3 are not on `main` at branch time, the implementer stops and asks the Architect. There is **no** implementer fallback hunk.

### 2.3 Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/global/**` (`SPEC-0010`), including `global/cvm/**`; this Spec only **calls** its public API.
- `crates/sentinel-providers/src/rosetta/**`, `crates/sentinel-core/src/rosetta/**`, `crates/sentinel-storage/src/state/rosetta.rs` (`SPEC-0025`); this Spec only **reads** `RosettaSnapshot` values.
- `crates/sentinel-providers/src/official/**`, `src/brapi/**`, `src/http/**`, `src/manifest.rs`, `src/registry/**`, `src/rate_limit/**`, `src/error.rs`, `src/stream/**` (`SPEC-0004`/`SPEC-0007`).
- `crates/sentinel-storage/src/analytical/**`, `src/state/**`, `src/pit_guard.rs`, `migrations/**` (`SPEC-0003` and its amendments). This Spec adds **no** SQLite migration.
- `crates/sentinel-host/**` (`SPEC-0026`), `crates/sentinel-squant/**`, `python/**` (`SPEC-0009`, `SPEC-0015`–`SPEC-0018`), `apps/desktop/**`.
- **Sibling packages (disjoint by construction):** Brazilian rates/fixed income, official economic calendars, and news. This Spec adds no module under `official/`, no calendar type, no DataHub topic, no news type, and it never computes business days: every effective date comes from a source file (§4.7).

### 2.4 Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- Every `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml` *(zero new dependencies; `git diff` on them MUST be empty)*
- `crates/sentinel-core/src/lib.rs`, `crates/sentinel-providers/src/lib.rs`, `crates/sentinel-providers/build.rs`, `crates/sentinel-storage/src/lib.rs` *(after PF-1..PF-3)*
- Every existing file of `crates/sentinel-core/src/*.rs`, `benches/**` of every crate
- `tools/**`, `.github/**`, `docs/**`, `specs/**`, `.sentinel/**` *(except `.sentinel/handoff.json`)*

> **Worktree, Branch & PR Hygiene:** create the worktree on `feat/spec-0029-fundamentals-pit` from an up-to-date `main` that contains SPEC-0010, SPEC-0025 and PF-1..PF-3. Open a **draft PR** with the first commit; commit and push often; never commit `docs/progress.*` or `Cargo.lock`; never run repo-wide formatters; never use `[skip ci]`.

---

## 3. Out of Scope

- **Running the pipeline in production:** scheduling, the weekly capture job, opening the gateway, calling Rosetta, calling the writers, `DataReady` events, the manual-import intake from the desktop. All of it is a SPEC-0026 amendment (CS-3). This Spec ships library code and test-only wiring.
- **Editing** `global/cvm/**`, Rosetta code, the resolver, or any shared registration file (§2.2, §2.3).
- **Automatic download of anything from the B3 site** (P-04, ledger C7). B3 portfolio files enter only through `b3_portfolio::parse` on bytes the host read from a user-chosen local file.
- **Regulatory free float** ("ações em circulação" in the CVM sense, which excludes controlling-group, management and treasury holdings) and every FRE dataset. This Spec's `outstanding_ex_treasury` is **not** free float and is never labelled with that term (future port FP-1, §4.13).
- **IPE-derived corporate events** (P-10 `cvm_events`), split derivation from CVM/B3 notices, FX conversion of non-BRL statements, valuation (P-37), factor screens (P-32), breadth/pairs (P-61), any UI, IPC command, MCP tool or DataHub topic.
- **Metric maps for financial-institution or insurer statement plans.** Their raw account facts are stored; no canonical metric is derived from them in v1 (§4.3.2).
- **SEC EDGAR fundamentals.** The schemas are issuer-scheme-generic (§4.1) so a later Spec can add `sec_cik` rows without a migration, but no US writer ships here.
- **Committing real data:** no CVM row, no B3 portfolio, no real ticker, CNPJ or FIGI appears in fixtures (§4.11).

---

## 4. Contracts & Types

All production code obeys S2 (no `.unwrap()`, `.expect()`, `println!`, `dbg!`, no lock across `.await`; every DuckDB/Parquet call inside `spawn_blocking`) and S5 (log fields are dataset ids, years, counts, durations and SHA-256 prefixes, never company names). New error types: `FundamentalsError` (core, `thiserror`), `FundamentalsBrError` (providers), and existing `StorageError` variants (storage). `ProviderError`, `CoreError` and `StorageError` are not modified.

### 4.1 Canonical identity (Rule D1)

```rust
// sentinel_core::fundamentals::identity
#[non_exhaustive]
pub enum IssuerId { Cnpj(Cnpj) }                 // future: SecCik(SecCik), added by amendment
impl IssuerId {
    pub fn scheme(&self) -> &'static str;        // "cnpj"
    pub fn value(&self) -> &str;                 // 14 upper-case characters, no mask
}
pub struct IssuerRef { pub issuer: IssuerId, pub cvm_code: Option<CvmCode> }
```

- **Issuer-level rows** (account facts, fundamentals, share counts, filing index) are keyed by `(issuer_scheme, issuer_id)`. A CNPJ is an official registry identifier validated by the frozen `Cnpj::parse` (check digits, alphanumeric CNPJ of IN RFB 2.229/2024 accepted). It is not a vendor ticker.
- **Instrument-level rows** (`entity_map`, `br_listing_pit`, snapshot members, membership intervals) are keyed by canonical `Figi`. A raw ticker is an **attribute** (`ticker` column), never a key. A row whose FIGI cannot be resolved deterministically is written only where §4.6/§4.7 allow it, with `figi = NULL` and `resolution_state = 'unresolved'`; readers exclude such rows unless asked, and count them in the completeness verdict.
- `open_data_id` and `lei` columns exist for SPEC-0015 compatibility. Writers fill them **only** from Rosetta versions visible at the row's `known_at`; `open_data_id` is therefore always null live until SPEC-0025 CS-10 (C6). No writer derives an id from a name.
- **Identity resolution time is not knowledge time.** Mapping a ticker on date *d* to a FIGI is a D1 normalization performed at ingestion with everything Rosetta knows at `ingested_at`. The fact's `known_at` stays the source's knowledge time. The alias version used is recorded in `identity_known_at`. This prevents capture-time aliases (C4) from hiding history, and it leaks no market information: whether ticker *T* denoted instrument *X* on *d* says nothing about prices or results after *d*.

### 4.2 Knowledge time (Rule D3)

```rust
// sentinel_core::fundamentals::known_at
#[non_exhaustive]
pub enum KnownAtBasis {
    SourceDateConservative, // source gives a civil date only → start of the NEXT São Paulo civil day
    SourceTimestamp,        // source gives a true instant (kept as is)
    SourcePrecisionUnspecified, // corrected connector timestamp; source precision absent
    CaptureTime,            // no source date: the capture instant from the injected Clock
    EffectiveDateFloor,     // B3 portfolio with no declared publication: 00:00 São Paulo on the effective date
    DeclaredPublication,    // B3 portfolio with a user-declared publication date d ≤ effective date: next-day rule on d; approx
}
```

- **Conservative date rule (CVM, SPEC-0010):** a date-only publication field becomes the first representable instant of the following civil day in `America/Sao_Paulo`, using the bundled tz database (C5) and storing the resulting UTC instant. A source date with an exact timestamp keeps that instant. The same next-civil-day convention applies to any explicit B3 publication date imported by this Spec (§4.7), with its separately labelled basis.
- **Connector contract (C1, CS-1):** pass the corrected `known_at` through unchanged from `CvmStatementRow` and `CvmFilingMeta`. Populate `SourceDateConservative` or `SourceTimestamp` only when explicit source precision is available. Otherwise use `SourcePrecisionUnspecified`. The UTC time of day carries no precision information, so a true `00:00:00Z` timestamp remains unchanged.
- **`ingested_at`** (system time) is written on every row from the injected clock and never used as knowledge time. Readers may filter `ingested_at <= ingested_before` to reproduce an earlier run.
- Every row carries `known_at` (`Timestamp(ns, "UTC")`, non-null) and `known_at_basis` (utf8).

### 4.3 Statement facts, metric map, versions and gaps

#### 4.3.1 Facts

```rust
// sentinel_core::fundamentals::{metric, version}
pub enum Consolidation { Consolidated, Individual }
pub enum FactSource { OwnFiling, Comparative }   // ORDEM_EXERC: ÚLTIMO → OwnFiling; PENÚLTIMO → Comparative
pub struct FilingRef {
    pub dataset: CvmFilingKind,                  // Dfp | Itr | Fca
    pub issuer: IssuerRef, pub dt_refer: jiff::civil::Date, pub version: u32, pub vintage_id: VintageId,
    pub known_at: Timestamp, pub known_at_basis: KnownAtBasis,
    pub archive_sha256: [u8; 32], pub filing_content_sha256: [u8; 32], // per-filing content hash (all rows of that filing)
}
pub struct AccountFact {
    pub filing: FilingRef, pub source: FactSource, pub consolidation: Consolidation,
    pub statement: StatementCode,                // Bpa | Bpp | Dre | Dra | DfcMd | DfcMi | Dmpl | Dva
    pub account_code: String, pub account_name: String, pub fixed_account: Option<bool>,
    pub period: PeriodSpan,                      // { start: Option<Date>, end: Date }
    pub value: f64,                              // currency units after ESCALA_MOEDA (CvmStatementRow.scaled_value)
    pub currency: String,                        // MOEDA, verbatim (e.g. "REAL")
    pub equity_column: Option<String>,
}
```

`AccountFact` is built from `CvmStatementRow` by `fundamentals_br::cvm_statements::to_account_fact` (pure), which preserves the corrected connector `known_at` (§4.2). Every DFP/ITR line, fixed or not, is kept in `fundamentals_accounts_pit` (the audit trail of the account map).

#### 4.3.2 Frozen canonical metric map (`metric.rs`)

A canonical metric is emitted **only** when both the account code and the normalized description (case-folded, accents stripped, whitespace collapsed) match a row of this table. This rejects financial-institution and insurer plans, whose codes reuse the same numbers with other meanings, with no plan-detection heuristic. Consolidated facts are preferred; an issuer–filing with no consolidated statement uses individual facts with `consolidation = 'ind'`.

| Metric (`metric` column) | Statement | Code | Normalized description *(PF-5 confirms each literal)* | Kind | Unit |
|---|---|---|---|---|---|
| `total_assets` | BPA | `1` | `ativo total` | stock | currency |
| `cash` | BPA | `1.01.01` | `caixa e equivalentes de caixa` | stock | currency |
| `debt_current` | BPP | `2.01.04` | `emprestimos e financiamentos` | stock | currency |
| `debt_noncurrent` | BPP | `2.02.01` | `emprestimos e financiamentos` | stock | currency |
| `total_equity` | BPP | `2.03` | `patrimonio liquido consolidado` \| `patrimonio liquido` | stock | currency |
| `revenue` | DRE | `3.01` | `receita de venda de bens e/ou servicos` | flow | currency |
| `ebit` | DRE | `3.05` | `resultado antes do resultado financeiro e dos tributos` | flow | currency |
| `net_income` | DRE | `3.11` | `lucro/prejuizo consolidado do periodo` \| `lucro/prejuizo do periodo` | flow | currency |
| `net_income_parent` | DRE | `3.11.01` | `atribuido a socios da empresa controladora` | flow | currency |
| `eps_basic_on` / `eps_basic_pn` | DRE | `3.99.01.01` / `3.99.01.02` | `on` / `pn` under `lucro basico por acao` | flow | currency_per_share |
| `operating_cash_flow` | DFC | `6.01` | `caixa liquido atividades operacionais` | flow | currency |

- `total_debt = debt_current + debt_noncurrent` is derived (`quality = 'derived'`) only when both come from the same filing and version.
- `ebitda` and `capex` are **not** mapped: their CVM lines are not fixed accounts. SPEC-0015 fields over them return null with `_quality = 'not_available'` (CS-4).
- The table is frozen. Changing it needs a Spec amendment. A PF-5 mismatch makes the implementer stop and ask the Architect, never edit the table to fit.

#### 4.3.3 Version store and PIT selection (`version.rs`)

**Write rule (append-only, D3).** A fact row is never mutated. Rows are deduplicated by `(issuer, dataset, dt_refer, version, statement, consolidation, account_code, period, source, filing_content_sha256)`. If a later capture finds the same `(issuer, dataset, dt_refer, version)` with a **different** `filing_content_sha256` (CVM changed a filing without bumping `VERSAO`), the new rows are written with `known_at_basis = CaptureTime`, `known_at = capture instant`, and `silent_revision = true`.

```rust
pub enum VersionMode { LatestKnown /* default; SPEC-0015 "latest vintage per period filed by then" */, FirstReported }
pub enum PitOutcome<T> {
    Value { value: T, chosen: FilingRef, source: FactSource, version_gap: bool },
    NotYetFiled,
    Gap(GapReason),
}
pub enum GapReason {
    PriorVersionUnavailable { first_stored_version: u32, first_stored_known_at: Timestamp },
}
pub fn select_pit(facts: &[AccountFact], key: &FactKey, as_of: Timestamp, mode: VersionMode) -> PitOutcome<f64>;
```

Selection for one `(issuer, metric or account, period, consolidation)` at `as_of`:
1. **Candidates** = facts with `known_at <= as_of` (own filings of that period **and** comparative rows of later filings, which restate it).
2. **No candidate:**
   - if the earliest stored **own** filing of the period has `version == 1`, or no own filing is stored at all, the result is `NotYetFiled`;
   - if the earliest stored own filing has `version = k > 1`, a version `< k` existed at some unknown earlier instant but is absent from every capture (C3/U2). The result is `Gap(PriorVersionUnavailable { first_stored_version: k, .. })`. **Never** the value of version *k*.
3. **Candidates exist:** `LatestKnown` picks the max by `(known_at, source rank OwnFiling > Comparative, version)`; `FirstReported` picks the min `known_at` own filing (falling back to `LatestKnown` rules if none). `version_gap = true` when the stored own versions of that period are not contiguous and the chosen own version is lower than some stored later version (an unseen intermediate version may have superseded it before `as_of`).
4. This rule is the **only** source of PIT values for fundamentals. Storage applies `known_at <= as_of` in SQL (§4.9); core applies steps 2–3 on the returned batch.

**Restatement policy, stated plainly.** If the archive only keeps the latest version (C3), a period restated before Sentinel's first capture has **no** value for any `as_of` before the restatement's `known_at`. That interval is reported as a gap, not filled. Continuous history across restatements exists only from the first weekly capture on (CS-3 schedules weekly captures because F1 says the archives update weekly).

### 4.4 Periods, fourth quarter and trailing twelve months (`period.rs`)

```rust
pub enum FiscalPeriod { Fy, Q1, Q2, Q3, Q4 }
pub enum PeriodKind { Discrete, Ytd, Fy }       // stock metrics: Discrete at period end
pub fn classify(span: PeriodSpan, fiscal_year_start: Date) -> Option<(FiscalPeriod, PeriodKind, i32 /* fiscal_year */)>;
pub fn derive_discrete_quarters(facts: &[SelectedFact]) -> Vec<DerivedFact>;   // flow metrics only
pub fn ttm_at(issuer: &IssuerId, metric: Metric, as_of: Timestamp, facts: &[SelectedFact]) -> PitOutcome<TtmValue>;
```

- **Classification:** months between `period.start` and `period.end` (inclusive end): 3 → `Discrete`; 6 or 9 → `Ytd`; 12 → `Fy`. The quarter number is `months from fiscal-year start to period end / 3`. The fiscal-year start comes from the DFP `DT_INI_EXERC`, so non-December fiscal years work. Any other span is stored as an account fact and gets no canonical period.
- **Discrete quarters:** ITR DRE gives 3-month rows (used directly). ITR DFC gives YTD only: `Q(n) = YTD(n) − YTD(n−1)`. Q4 is never filed: `Q4 = FY(DFP) − YTD9M(ITR Q3)`. A missing input means no derived quarter (never a guess).
- **Derived rows are versioned like inputs (D3).** For every combination of input versions, one derived row is written with `known_at = max(known_at of inputs)`, `quality = 'derived'`, and `derived_from` listing the input vintages (`"dfp:2024-12-31:v1-itr:2024-09-30:v1"`). A restatement of either input yields a new derived row at its own `known_at`; earlier derived rows stay visible to earlier `as_of`.
- **TTM** (flow currency metrics only) at `as_of` = sum of the four most recent **consecutive** discrete quarters visible at `as_of` (`quality = 'quarters'`). If four consecutive quarters are not available, the latest visible FY with `quality = 'fy_fallback'` (matches SPEC-0015 §4.7). Otherwise `NotYetFiled` or the propagated `Gap`. TTM is computed at read time and never stored. Stock metrics have no TTM. EPS is not summed.

### 4.5 Share counts — "pitshares" (`shares.rs`)

#### 4.5.1 Observations

```rust
pub enum ShareClass { On, Pn, Total }
pub enum ShareCountKind { IssuedPaidIn, Treasury, OutstandingExTreasury }
pub enum ShareScale { Unit, Thousand, Unresolved }
pub enum ShareQuality {
    Reported,                              // explicit scale in the source (only if PF-5 finds one, U1)
    ScaleInferred { method: ScaleMethod }, // approx = true
    Derived,                               // OutstandingExTreasury = IssuedPaidIn − Treasury
    CorporateActionAdjusted,               // read time only, approx = true
    ScaleUnresolved,                       // value_shares = None
}
pub enum ScaleMethod { EpsCrossCheck, Continuity }
pub struct ShareCountObservation {
    pub filing: FilingRef, pub reference_date: Date, pub class: ShareClass, pub kind: ShareCountKind,
    pub raw_value: f64, pub scale: ShareScale, pub value_shares: Option<u64>,
    pub quality: ShareQuality, pub approx: bool,
}
```

`fundamentals_br::cvm_capital` parses the composição-do-capital CSV *(column literals: PF-5, U1)* from the same DFP/ITR ZIP bytes the connector fetched (`fetch_archive`), using the connector's `FilingRef` data (`known_at`, `version`) from the index CSV of the same archive. Unit: **shares** (a count), never currency.

#### 4.5.2 Scale inference (deterministic, flagged `approx`)

Candidate scales are `{1, 1000}`. Rules apply in this order; the first that yields exactly one passing scale wins.
1. **EPS cross-check** (same filing, same version, consolidated if available): applicable when `|net_income_parent| ≥ 1,000,000` BRL and every class with a non-zero count has `|eps_basic_<class>| ≥ 0.01`. For each scale *s*: `implied = Σ_class eps_basic_class × raw_issued_class × s`, `r(s) = |implied − net_income_parent| / |net_income_parent|`. A scale passes when `r(s) ≤ 0.10` (period-end vs weighted-average share counts explain the tolerance).
2. **Continuity:** the latest resolved `IssuedPaidIn` observation of the same issuer and class with `known_at <=` this filing's `known_at`. Expected ratio `e = 1`, or the product of share-ratio factors of `Split`/`ReverseSplit`/`Bonus` events for the class FIGI with `ex_date` in `(prev.reference_date, this.reference_date]` and `known_at <=` this filing's `known_at`. A scale passes when `raw × s / (prev × e) ∈ [0.5, 2.0]`.
3. Otherwise `ScaleUnresolved`: `value_shares = None`, `raw_value` kept. The observation is excluded from every per-share or market-cap computation.

`OutstandingExTreasury(class) = IssuedPaidIn(class) − Treasury(class)` is emitted (`Derived`) only when both come from the same filing and resolve to the same scale; a negative result yields `ScaleUnresolved` with `approx = true`. The `Total` class is summed from `On` and `Pn` when the source total is absent. The issuer-level `Total`/`OutstandingExTreasury` is also projected into `fundamentals_pit` as metric `shares_outstanding` (unit `shares`) for SPEC-0015 `fa.shares_outstanding`.

#### 4.5.3 Effective shares at a date (read time)

`shares_effective_at(issuer, class, d, as_of, events)`: take the latest `OutstandingExTreasury` with `known_at <= as_of` and `reference_date <= d`; multiply by the share-ratio factor of every `Split`/`ReverseSplit`/`Bonus` event (frozen `CorporateActionEvent`) of that class FIGI with `ex_date ∈ (reference_date, d]` and `known_at <= as_of`. If any factor was applied, `quality = CorporateActionAdjusted`, `approx = true`. `stale = (d − reference_date) > 200 days`. Buybacks and issuances between filings are invisible to this function; the `approx` flag says so.

### 4.6 Brazilian listing universe (`universe.rs`)

#### 4.6.1 Sources
- **Cadastro** (`cad_cia_aberta.csv`, *URL and columns: PF-5, U1/U4*): issuer registration interval `[DT_REG, DT_CANCEL)`, status, CVM code. It is a current-state file without per-row receipt dates, so its rows get `known_at_basis = CaptureTime`. It is fetched by `fundamentals_br::cvm_cad::fetch` through the **injected** gateway that the host built for `cvm_dados_abertos`, with that provider id, so it shares that rate-limit bucket. No new manifest and no new provider id.
- **FCA `valor_mobiliario`** (fetched with `CvmDadosAbertos::fetch_archive(CvmDataset::Fca, year)`; *columns: PF-5, U1*): per security, the class, trading code, market, listing segment, and trading start and end dates. Rows inherit the FCA filing's `known_at` (§4.2) and `version` (latest-known per §4.3.3). Horizon: the oldest FCA year present in the archive (F3). Before it, security-level history is not recoverable from CVM.
- **Rosetta** (`RosettaSnapshot`, public SPEC-0025 type): ticker → FIGI (§4.6.3).

#### 4.6.2 Bitemporal rule and modes

```rust
pub enum ListingKnowledge { Strict /* default */, ValidTimeReconstruction /* opt-in; requires Q2 sign-off */ }
pub struct UniverseQuery { pub date: Date, pub as_of: Timestamp, pub knowledge: ListingKnowledge, pub include_unresolved: bool }
pub struct UniverseResult { pub members: Vec<ListingRow>, pub completeness: Completeness, pub reconstructed_rows: u32, pub unresolved_rows: u32 }
```

- **Strict:** a listing row is visible when `known_at <= as_of` and `valid_from <= date < valid_to`.
- **ValidTimeReconstruction (opt-in, explicit deviation):** the knowledge cutoff `known_by` is set later than `as_of` (default: the latest `ingested_at`), so rows learned **after** `as_of` whose valid interval covers `date` are admitted with `reconstructed = true`. This is survivorship-free: a listing's existence on `date` was public on `date`. Values never leak, because the mode applies only to listing existence, never to fundamentals, share counts or index membership. Any `valid_to > as_of` is returned as `NULL` (a future delisting is not revealed). Because `crates/sentinel-storage/AGENTS.md` §5 binds PIT helpers to `known_at <= as_of_date`, this mode ships only if the human owner approves Q2 before this Spec is `Approved`; if refused, it is deleted from this Spec and only `Strict` remains.
- **Completeness:** `Incomplete { SourceHorizon }` when `date` precedes the FCA horizon, or when the issuer list contains registered issuers without any security row; `Incomplete { UnresolvedMembers }` when unresolved rows exist. Otherwise `Complete`.

#### 4.6.3 Listing identity over the snapshot

```rust
pub struct ListingAliasView { /* built from RosettaSnapshot.aliases; std only */ }
impl ListingAliasView {
    pub fn from_snapshot(s: &RosettaSnapshot) -> Self;
    /// DeterministicVerified versions in namespace ExchangeTicker(BVMF), known by `known_by` and not superseded
    /// by then, whose valid interval [valid_from, valid_to) covers `valid_at` (the caller passes 00:00
    /// America/Sao_Paulo of the civil date, computed in providers, C5). Exactly one canonical FIGI → Resolved.
    pub fn figi_on(&self, ticker: &str, valid_at: Timestamp, known_by: Timestamp) -> ListingIdentity;
}
pub enum ListingIdentity { Resolved { figi: Figi, identity_known_at: Timestamp }, Unresolved(UnresolvedReason) }
pub enum UnresolvedReason { NoVerifiedAlias, Ambiguous { candidates: u16 } }
```

Ingestion calls `figi_on(ticker, valid_at, known_by = ingested_at)` (§4.1). Unresolved tickers are returned to the host in `PipelineOutput.unresolved` for `RosettaService::resolve` / `ingest_listing_history` (CS-3). They are written only as `figi = NULL` listing rows; they are never published and never used as keys.

### 4.7 Index membership (`membership.rs`)

#### 4.7.1 Snapshots and completeness

```rust
pub struct IndexId(String);                       // frozen v1 set: "IBOV"; others by amendment
pub enum SnapshotKind { TheoreticalPortfolio, DailyPortfolio, Preview }
pub struct IndexSnapshot {
    pub snapshot_id: [u8; 32],                    // SHA-256 of the source file bytes
    pub index: IndexId, pub kind: SnapshotKind,
    pub effective_date: Date, pub declared_publication: Option<Date>,
    pub known_at: Timestamp, pub known_at_basis: KnownAtBasis,
    pub members: Vec<SnapshotMember>, pub completeness: Completeness,
    pub ingest_generation: u32,
}
pub struct SnapshotMember { pub figi: Option<Figi>, pub identity_known_at: Option<Timestamp>,
                            pub theoretical_qty: f64, pub weight_bp: u32 /* Part. (%) × 100, rounded */ }
pub enum Completeness { Complete, Incomplete { reasons: Vec<IncompleteReason> } }
pub enum IncompleteReason {
    StructurallyTruncated,                     // footer missing or a row failed to parse
    WeightSumOutOfTolerance { sum_bp: u32 },   // outside [9_950, 10_050]
    UnresolvedMembers { count: u16, weight_bp: u32 },
    PreviewNotDefinitive,
    MissingExpectedRebalance { month: (i16, i8) },
    SourceHorizon,
}
```

- **Complete** iff the file parsed fully with its footer, `Σ weight_bp ∈ [9_950, 10_050]`, every member resolved, and `kind != Preview`. A snapshot that fails only on `UnresolvedMembers` is **structurally sound**.
- **known_at:** `EffectiveDateFloor` (00:00 São Paulo on `effective_date`) unless the import declares a publication date `≤ effective_date`, which gives `DeclaredPublication` (next-day rule, `approx`). Import time is never used as `known_at`; it is `ingested_at`.
- **Raw tickers and B3 weights** are user-local data: rows carry `redistributable = false` (SPEC-0014 exports must drop them, CS-6). Nothing from a real portfolio file is ever committed.

#### 4.7.2 Manual import parser (`fundamentals_br::b3_portfolio`)

`parse(bytes: &[u8], index: IndexId, kind: SnapshotKind, effective_date: Date, declared_publication: Option<Date>) -> Result<ParsedPortfolio, FundamentalsBrError>`. Input is decoded from Windows-1252 with `encoding_rs`. The layout *(PF-5, U5)* is frozen on a synthetic fixture. The user supplies `effective_date` and `kind` explicitly; the parser never infers them from a calendar.

#### 4.7.3 Intervals

`build_intervals(snapshots: &[IndexSnapshot]) -> Vec<MembershipIntervalVersion>` over non-`Preview` snapshots of one index, ordered by `effective_date`:
- A FIGI **opens** at the `effective_date` of the first snapshot that contains it after a snapshot that did not, or at the first snapshot (`continuity = LeftCensored`).
- A FIGI **closes** at the `effective_date` of the first later **structurally sound** snapshot that does not contain it. A truncated snapshot never closes an interval.
- **Continuity** of a boundary at `S_k` is `Certain` iff `S_k` is `Complete`, the previous non-preview snapshot is `Complete`, and no expected rebalance month (January, May, September for `TheoreticalPortfolio`, F5) is missing between them; otherwise `Uncertain`.
- **Versions (D3):** the open emits a row `(index, figi, valid_from, valid_to = NULL, known_at = S_open.known_at)`; the close emits a new version `(…, valid_to = S_close.effective_date, known_at = S_close.known_at)`. Readers take, per `(index, figi, valid_from)`, the latest version with `known_at <= as_of`.
- **Re-materialization:** when Rosetta later resolves a member, the host re-runs `build_intervals` with `ingest_generation + 1`. `known_at` values are unchanged; readers use the max generation unless `ingested_before` is given.

#### 4.7.4 Reader semantics

`members_at(index, date, as_of, policy)`: the **governing snapshot** is the latest non-preview snapshot with `effective_date <= date` and `known_at <= as_of`. With `CompletenessPolicy::RequireComplete` (default), an incomplete governing snapshot returns `Err(IncompleteSnapshot { snapshot_id, reasons })`. `AllowIncomplete` returns the resolved members and the reasons. If an expected rebalance falls in `(governing.effective_date, date]` and no snapshot for it is known at `as_of`, the result is `Incomplete { MissingExpectedRebalance }`.

### 4.8 Datasets, Arrow schemas and Parquet layout (`core::fundamentals::arrow`)

`pub struct DatasetSpec { pub name: &'static str, pub schema: fn() -> Schema, pub natural_key: &'static [&'static str] }` plus one `pub const` per dataset. Timestamps are `Timestamp(Nanosecond, "UTC")`, dates `Date32`. Files are written under `<parquet_root>/<name>/` with `parquet_partition_path(root, AssetClass::Eq, "BR", year)`, where `year` is the year of `period_end`, `reference_date`, `valid_from` or `effective_date`.

| Dataset | Columns (non-null unless `?`) | Natural key (latest-visible partition) |
|---|---|---|
| `fundamentals_accounts_pit` | `issuer_scheme`, `issuer_id`, `cvm_code?`, `dataset`, `statement`, `consolidation`, `account_code`, `account_name`, `fixed_account?` bool, `period_start?`, `period_end`, `dt_refer`, `source` (`own_filing`\|`comparative`), `value` f64, `currency`, `version` u32, `vintage_id`, `known_at`, `known_at_basis`, `silent_revision` bool, `archive_sha256`, `filing_content_sha256`, `equity_column?`, `ingested_at` | issuer, dataset, statement, consolidation, account_code, period_start, period_end |
| `fundamentals_pit` *(superset of SPEC-0015 §4.3)* | `open_data_id?` (null live), `issuer_scheme`, `issuer_id`, `metric`, `period_end`, `period_start?`, `fiscal_period` (`FY`/`Q1`..`Q4`), `fiscal_year` i32, `period_kind` (`discrete`\|`ytd`\|`fy`), `value` f64, `unit` (`currency`\|`currency_per_share`\|`shares`), `currency?` (ISO 4217 when mapped from `MOEDA`, else null), `consolidation`, `source`, `vintage_id`, `source_provider` (`cvm_dados_abertos`), `known_at`, `known_at_basis`, `quality`, `approx` bool, `version_gap` bool, `derived_from?`, `ingested_at` | issuer, metric, fiscal_period, fiscal_year, period_kind, consolidation |
| `share_counts_pit` | `issuer_scheme`, `issuer_id`, `figi?`, `share_class`, `kind`, `reference_date`, `raw_value` f64, `scale`, `value_shares?` i64, `quality`, `approx` bool, `dataset`, `version` u32, `vintage_id`, `known_at`, `known_at_basis`, `archive_sha256`, `ingested_at` | issuer, share_class, kind, reference_date |
| `cvm_filing_index_pit` | `dataset`, `issuer_scheme`, `issuer_id`, `cvm_code`, `dt_refer`, `version` u32, `known_at`, `known_at_basis`, `filing_content_sha256`, `archive_sha256`, `captured_at`, `ingested_at` | dataset, issuer, dt_refer, version |
| `entity_map` *(superset of SPEC-0015 §4.3)* | `figi?`, `open_data_id?`, `lei?`, `isin?`, `mic?`, `asset_class?`, `country?`, `currency?`, `sector?` (null in v1), `name?`, `valid_from`, `valid_to?`, `known_at`, `issuer_scheme?`, `issuer_id?`, `cvm_code?`, `ticker?`, `share_class?`, `resolution_state` (`verified`\|`pending`\|`unresolved`), `identity_known_at?`, `source`, `ingested_at` | figi, ticker, valid_from |
| `br_listing_pit` | `issuer_scheme`, `issuer_id`, `cvm_code`, `figi?`, `ticker?`, `share_class?`, `market?`, `listing_segment?`, `level` (`issuer`\|`security`), `valid_from`, `valid_to?`, `known_at`, `known_at_basis`, `resolution_state`, `identity_known_at?`, `source` (`cvm_cad`\|`cvm_fca`), `ingested_at` | issuer, level, share_class, ticker, valid_from |
| `index_snapshots` | `index_id`, `snapshot_id`, `kind`, `effective_date`, `declared_publication?`, `known_at`, `known_at_basis`, `completeness`, `incomplete_reasons?` (`;`-joined), `member_count` u32, `resolved_count` u32, `weight_sum_bp` u32, `redistributable` bool (=false), `ingest_generation` u32, `ingested_at` | index_id, snapshot_id |
| `index_snapshot_members` | `index_id`, `snapshot_id`, `figi?`, `identity_known_at?`, `theoretical_qty` f64, `weight_bp` u32, `redistributable` bool (=false), `ingest_generation` u32, `ingested_at` | index_id, snapshot_id, figi |
| `index_membership_pit` *(superset of SPEC-0015 §4.3)* | `index_id`, `figi`, `valid_from`, `valid_to?`, `known_at`, `known_at_basis`, `continuity` (`certain`\|`uncertain`\|`left_censored`), `opening_snapshot_id`, `closing_snapshot_id?`, `ingest_generation` u32, `ingested_at` | index_id, figi, valid_from |

- `entity_map` rows are a projection (`identity::project_entity_map(&RosettaSnapshot, &[ListingRow], ingested_at)`): one row per `TickerAlias` version in `ExchangeTicker(BVMF)`, with instrument and issuer attributes taken from the `InstrumentRecord`/`EntityProfile` versions visible at that alias version's `known_at`, plus BR listing attributes. `Pending` aliases are projected with `resolution_state = 'pending'` (SPEC-0015 `sq.entities.resolve` needs them). Non-BVMF aliases are out of scope in v1.
- `natural_key` is schema metadata used by the generic latest-visible SQL (§4.9). It holds no domain rule.

### 4.9 Storage writers and readers (`sentinel_storage::fundamentals`)

```rust
pub struct FundamentalsStore { /* parquet_root: PathBuf, duckdb_memory_limit_mb: u32 (default 256) */ }
impl FundamentalsStore {
    pub fn new(parquet_root: &std::path::Path, duckdb_memory_limit_mb: u32) -> Self;
    /// Pure Arrow→Parquet (zstd), content-addressed file name (SHA-256 of the IPC bytes), create-new, never
    /// overwrite: an identical batch is a no-op. No DuckDB is opened (compatible with the SPEC-0026 host rule).
    pub async fn write(&self, dataset: &DatasetSpec, batch: RecordBatch) -> Result<WrittenPartitions, StorageError>;
    /// Read-only: an in-memory DuckDB connection over read_parquet('<root>/<name>/**/*.parquet').
    pub async fn read(&self, q: PitReadQuery) -> Result<Vec<RecordBatch>, StorageError>;
}
pub struct PitReadQuery {
    pub dataset: &'static DatasetSpec,
    pub as_of: Timestamp,
    pub known_by: Timestamp,                   // == as_of, enforced by PitReadQuery::new; only
                                               // PitReadQuery::listing_reconstruction (Q2) sets it later
    pub ingested_before: Option<Timestamp>,
    pub keys: KeyFilter,                       // issuers | figis | index_id | All
    pub date_range: Option<(Date, Date)>,      // on the dataset's date column
    pub latest_per_key: bool,                  // QUALIFY row_number() … = 1 over natural_key
}
```

- **Every** read puts the bound predicate `known_at <= $known_by` in the SQL `WHERE` clause (storage AGENTS §5). For every dataset and mode `known_by == as_of`, except `br_listing_pit` built by `PitReadQuery::listing_reconstruction` (§4.6.2, Q2), which also returns `reconstructed` computed in SQL as `known_at > $as_of`. A test asserts the predicate text and the `known_by == as_of` invariant for every other constructor.
- `latest_per_key` orders by `known_at DESC, version DESC NULLS LAST, ingest_generation DESC NULLS LAST`. Gap labelling, `FirstReported`, TTM, scale handling and completeness verdicts are core functions applied to the returned batches (storage holds no domain rule).
- Results are Arrow `RecordBatch`es. Anything above 1,000 rows leaves the process only as Arrow IPC (S3/D4); no JSON serializer exists for these types.
- If the dataset directory is absent, the result is `Ok(vec![])` and the caller maps it to `DatasetUnavailable` (SPEC-0015 semantics).

### 4.10 Providers pipeline (`sentinel_providers::fundamentals_br`)

```rust
pub struct CvmCapture<'a> { pub archive: &'a CvmRawArchive, pub captured_at: Timestamp }
pub struct PipelineContext<'a> {
    pub listing_identity: &'a ListingAliasView, pub ingested_at: Timestamp,
    pub prior_shares: &'a [ShareCountObservation],     // read by the host from share_counts_pit
    pub known_filings: &'a [FilingKey],                // read by the host from cvm_filing_index_pit
    pub corporate_actions: &'a [CorporateActionEvent],
}
pub struct PipelineOutput {
    pub batches: Vec<(&'static DatasetSpec, RecordBatch)>,
    pub entity_identifiers: Vec<(Cnpj, CvmCode)>,      // host forwards to RosettaService::link_entity_identifiers
    pub unresolved: Vec<UnresolvedListing>,            // host resolves through Rosetta, then re-runs (CS-3)
    pub stats: PipelineStats,                          // rows seen/emitted/deduplicated, gaps, scale outcomes
}
pub fn normalize_cvm_capture(c: CvmCapture<'_>, ctx: &PipelineContext<'_>) -> Result<PipelineOutput, FundamentalsBrError>;
pub fn normalize_cadastro(bytes: &[u8], captured_at: Timestamp, ctx: &PipelineContext<'_>) -> Result<PipelineOutput, FundamentalsBrError>;
pub fn normalize_portfolio(p: ParsedPortfolio, ctx: &PipelineContext<'_>, generation: u32) -> Result<PipelineOutput, FundamentalsBrError>;
pub async fn fetch_cadastro(gateway: &HttpGateway, url: &str) -> Result<(Vec<u8>, [u8; 32]), FundamentalsBrError>;
pub const CVM_ATTRIBUTION: &str = "Fonte: CVM — Portal Dados Abertos (dados.cvm.gov.br), ODbL";
```

- The `normalize_*` functions are pure and synchronous (no I/O, no clock). The host runs them inside `spawn_blocking`. ZIPs are streamed entry by entry (no full-archive `String`), reusing the connector's `parse_statement_zip` for statement CSVs and its index CSV for `FilingRef`.
- An archive whose `archive_sha256` equals an already-ingested one for the same `(dataset, year)` yields an empty output (archive-level dedup via `known_filings`/`cvm_filing_index_pit`).
- `fetch_cadastro` is the only network function. It takes an injected gateway; nothing under `fundamentals_br/**` constructs `HttpGateway` or a transport.

### 4.11 Synthetic fixtures and worked examples

The real-world restatement and share-unit cases named in the PersonalBB audit (P-10) are replaced by the synthetic cases below; no real figure is reproduced. All fixtures are synthetic: fictitious issuers named `SINTETICA <X> S.A.`, CNPJs with valid check digits in the `90.000.000/0001-xx` range, CVM codes `99901`–`99904`, tickers `ZZ??n`, FIGIs `BBGSYNTH0…` with valid check digits. Files under `fundamentals_br/fixtures/` are named `synthetic_*` and contain the literal `SINTETICA`. ZIPs are assembled in memory at test time. No real company, figure or portfolio is copied.

| Issuer | CNPJ | CVM | Securities (ticker → FIGI) |
|---|---|---|---|
| SINTETICA ALFA S.A. | `90000000000184` | `99901` | `ZZAA3` → `BBGSYNTH0B16` |
| SINTETICA BETA S.A. | `90000000000265` | `99902` | `ZZBB3` → `BBGSYNTH0C23`, `ZZBB4` → `BBGSYNTH0D30` |
| SINTETICA GAMA S.A. | `90000000000346` | `99903` | `ZZCC3` → `BBGSYNTH0F44` |
| SINTETICA DELTA S.A. | `90000000000427` | `99904` | `ZZDD3` → `BBGSYNTH0G51` |
| *(index-only names)* | — | — | `ZZEE3` → `BBGSYNTH0H68`, `ZZFF3` → `BBGSYNTH0J73` |

**E1 — knowledge time.** `DT_RECEB = 2024-03-28` (date-only) → `known_at = 2024-03-29T03:00:00Z` (`SourceDateConservative`; BRT −03:00). `DT_RECEB = 2018-02-10` → `2018-02-11T02:00:00Z` (daylight saving −02:00 in force until 2018-02-18). The corrected SPEC-0010 rows at those outputs retain their exact instants. A true source timestamp `2024-03-28T00:00:00Z` stays unchanged, even when its source precision is unspecified (`SourcePrecisionUnspecified`).

**E2 — versions, comparatives, gaps** (ALFA, `revenue`, FY2023, consolidated, BRL million):
- v1: `DT_RECEB 2024-03-28` → `known_at 2024-03-29T03:00:00Z`, value **1,000**. v2: `DT_RECEB 2024-08-15` → `2024-08-16T03:00:00Z`, value **950**. FY2024 DFP v1 (`DT_RECEB 2025-03-27` → `2025-03-28T03:00:00Z`) carries a `PENÚLTIMO` FY2023 row of **940**.
- *Store A* (v1 captured 2024-04-01, v2 captured 2024-08-19): `as_of 2024-03-29T02:59:59Z` → `NotYetFiled`; `as_of 2024-06-28T21:00:00Z` → 1,000; `as_of 2024-09-02T21:00:00Z` → 950 (`LatestKnown`) / 1,000 (`FirstReported`); `as_of 2025-04-01T21:00:00Z` → 940 (`source = comparative`) / 1,000 (`FirstReported`).
- *Store B* (first capture 2024-10-07; the archive holds only v2): `as_of 2024-06-28T21:00:00Z` → `Gap(PriorVersionUnavailable { first_stored_version: 2 })`, value null, **never 950**; `as_of 2024-09-02T21:00:00Z` → 950.
- *Store C* (v1 and v3 stored, v3 `DT_RECEB 2024-11-20` value 960, v2 never captured): `as_of 2024-09-02T21:00:00Z` → 1,000 with `version_gap = true`; `as_of 2024-11-22T21:00:00Z` → 960.

**E3 — discrete quarters, Q4, TTM** (ALFA, `revenue`, BRL million, fiscal year = calendar year):
- ITR 1Q24 (`known_at 2024-05-10T03:00:00Z`) 3M = 200; ITR 2Q24 (`2024-08-09T03:00:00Z`) 3M = 250, YTD = 450; ITR 3Q24 (`2024-11-08T03:00:00Z`) 3M = 260, YTD = 710; DFP 2024 (`2025-03-28T03:00:00Z`) FY = 1,000 → **Q4 2024 = 1,000 − 710 = 290**, `known_at 2025-03-28T03:00:00Z`, `derived_from "dfp:2024-12-31:v1-itr:2024-09-30:v1"`. ITR 1Q25 (`2025-05-09T03:00:00Z`) 3M = 230.
- FY2023 versions as in E2 (store A) and ITR 3Q23 YTD9M = 700 (known 2023-11-10T03:00:00Z): Q4 2023 = 1,000 − 700 = **300** (`known_at 2024-03-29T03:00:00Z`) and a second derived version **250** (`known_at 2024-08-16T03:00:00Z`).
- TTM `as_of 2024-06-28T21:00:00Z` → Q2 2023 + Q3 2023 + Q4 2023 (300) + Q1 2024 (200), given synthetic Q2/Q3 2023 3M = 240/230 → **970**. `as_of 2025-01-15T21:00:00Z` → 250 + 200 + 250 + 260 = **960**. `as_of 2025-03-31T21:00:00Z` → 200 + 250 + 260 + 290 = **1,000**. `as_of 2025-05-12T21:00:00Z` → 250 + 260 + 290 + 230 = **1,030**.
- DFC `operating_cash_flow` YTD 120 / 200 / 330, FY 500 → discrete **120, 80, 130, 170**.
- GAMA with DFP only (no ITR): TTM = latest FY, `quality = 'fy_fallback'`.

**E4 — share-scale inference** (reference date 2024-12-31, DFP 2024 v1, `known_at 2025-03-28T03:00:00Z`):
- ALFA: raw ON issued **500,000**, PN 0, ON treasury **10,000**; `net_income_parent` = 100,000,000 BRL; `eps_basic_on` = 0.2041. s = 1: implied 102,050 → r = 0.99898 ✗. s = 1,000: implied 102,050,000 → r = 0.0205 ✓ → `Thousand`, `ScaleInferred { EpsCrossCheck }`, `approx = true`. Issued 500,000,000; treasury 10,000,000; **outstanding ex-treasury 490,000,000** (`Derived`).
- BETA: raw ON 1,200,000,000, PN 800,000,000; EPS ON 0.50, PN 0.55; `net_income_parent` 1,040,000,000 → s = 1: r = 0 ✓; s = 1,000 ✗ → `Unit`, `ScaleInferred { EpsCrossCheck }`.
- GAMA (ITR 1Q25): raw ON 3,000,000; `eps_basic_on` 0.0001 (< 0.01: cross-check not applicable); prior resolved issued 3,000,000,000 (DFP 2024), no share-ratio event → s = 1: 0.001 ✗; s = 1,000: 1.0 ✓ → `Thousand`, `ScaleInferred { Continuity }`.
- DELTA: first filing, cross-check not applicable, no prior → `ScaleUnresolved`, `value_shares = null`, raw 7,500,000 kept.

**E5 — effective shares.** ALFA 2:1 `Split` on `BBGSYNTH0B16`, `ex_date 2025-06-02`, `known_at 2025-05-20T22:00:00Z`; latest outstanding = 490,000,000 from ITR 1Q25 (`reference_date 2025-03-31`, `known_at 2025-05-09T03:00:00Z`).
- `d = 2025-06-30`, `as_of 2025-06-30T21:00:00Z` → **980,000,000**, `CorporateActionAdjusted`, `approx = true`.
- `d = 2025-05-19`, `as_of 2025-05-19T21:00:00Z` → 490,000,000 (split not yet known).
- `d = 2025-05-30`, `as_of 2025-05-30T21:00:00Z` → 490,000,000 (known, ex-date after `d`).
- `d = 2025-12-01`, `as_of 2025-12-01T21:00:00Z`, no newer filing stored → 980,000,000 with `stale = true` (245 days).

**E6 — index membership** (`IBOV`, synthetic files):
- S1 `TheoreticalPortfolio`, effective **2025-01-06** (Monday), no declared publication → `known_at 2025-01-06T03:00:00Z` (`EffectiveDateFloor`). Members ZZAA3 4,000 bp, ZZBB4 3,000, ZZCC3 2,000, ZZDD3 1,000 (Σ 10,000) → `Complete`.
- S2 effective **2025-05-05** (Monday), declared publication 2025-05-02 → `known_at 2025-05-03T03:00:00Z` (`DeclaredPublication`, approx). Members ZZAA3 4,500, ZZBB4 3,000, ZZCC3 1,500, ZZEE3 1,000. At ingestion (generation 1) the only verified alias of ZZEE3 was captured on 2025-08-20 with `valid_from 2025-08-20`, so it does not cover 2025-05-05 → `Incomplete { UnresolvedMembers { count: 1, weight_bp: 1000 } }`, structurally sound.
- S3 effective **2025-09-01** (Monday) → `known_at 2025-09-01T03:00:00Z`. Members ZZAA3 4,001, ZZCC3 2,500, ZZEE3 2,000 (now resolved to `BBGSYNTH0H68`), ZZFF3 1,501 (Σ 10,002) → `Complete`. A `Preview` of S3 imported on 2025-08-15 is stored and never builds intervals.
- Intervals (generation 1): `B16` [2025-01-06, open) `left_censored`; `D30` [2025-01-06, 2025-09-01) close `uncertain` (S2 before it is incomplete); `F44` [2025-01-06, open) `left_censored`; `G51` [2025-01-06, 2025-05-05) close `uncertain` (S2 incomplete), close version `known_at 2025-05-03T03:00:00Z`; `H68` [2025-09-01, open) `uncertain`; `J73` [2025-09-01, open) `uncertain`.
- `members_at(IBOV, 2025-03-10, as_of 2025-03-10T21:00:00Z)` → {B16, D30, F44, G51}, `Complete`. `members_at(…, 2025-05-04, as_of 2025-05-04T15:00:00Z)` → governed by S1. `members_at(…, 2025-06-10, as_of 2025-06-10T21:00:00Z, RequireComplete)` → `Err(IncompleteSnapshot { reasons: [UnresolvedMembers { 1, 1000 }] })`; with `AllowIncomplete` → {B16, D30, F44}. `members_at(…, 2025-09-02, as_of 2025-08-31T21:00:00Z)` → governed by S2 (S3 not yet known), `Incomplete`.
- Interval read at `as_of 2025-05-02T15:00:00Z` → `G51` still open (its close version is not yet known). G51 is a member on 2025-03-10 although removed later (survivorship-free).
- **Generation 2:** on 2025-10-01 Rosetta verifies `ZZEE3 → BBGSYNTH0H68` with `valid_from 2025-04-28` (dated history, SPEC-0025 CS-9). The re-run makes S2 `Complete`; `H68` opens at 2025-05-05; the `G51` close at S2 becomes `certain`; the `D30` close at S3 becomes `certain`. Every `known_at` is unchanged; `ingested_before = 2025-09-30T00:00:00Z` reproduces generation 1.
- **Missing rebalance:** with S2 deleted from the store, `members_at(…, 2025-06-10, …)` → `Incomplete { MissingExpectedRebalance { month: (2025, 5) } }`.

**E7 — listing universe.** ALFA: cadastro registration from 2005-03-01, active; FCA 2023 v1 (`DT_RECEB 2023-05-31` → `known_at 2023-06-01T03:00:00Z`) lists ON `ZZAA3`, segment `Novo Mercado`, trading from 2010-07-01, open. DELTA: cadastro registration 2001-01-02, cancelled 2019-12-20; no FCA row inside the horizon (oldest FCA year present: 2021). Cadastro captured 2025-10-06T12:00:00Z (`CaptureTime`).
- `br_universe_at(2018-06-01, as_of 2018-06-01T21:00:00Z, Strict)` → empty, `Incomplete { SourceHorizon }`.
- `br_universe_at(2024-01-15, as_of 2024-01-15T21:00:00Z, Strict)` → ALFA's `ZZAA3`/`B16` only (FCA row known 2023-06-01); the cadastro rows are not yet known (captured 2025-10-06), so the issuer-level list is `Incomplete { SourceHorizon }`.
- *(Only if Q2 is approved.)* The 2018 query with `ValidTimeReconstruction` → issuers {ALFA, DELTA}; securities {B16 (`reconstructed`)}; `Incomplete { SourceHorizon }` (DELTA has no security row). `br_universe_at(2019-06-01, as_of 2019-06-01T21:00:00Z, ValidTimeReconstruction)` → DELTA present with `valid_to = NULL` (its 2019-12-20 cancellation is after `as_of`).

### 4.12 Rule S1 and dependencies

- `sentinel-core::fundamentals` uses only `std`, `jiff`, `arrow-*`, `thiserror`, `serde` and the crate's own `entity`, `corporate_actions`, `datahub` and `rosetta` modules.
- `sentinel-providers::fundamentals_br` depends on core and the providers crate's own `global::cvm`, `http` and `official::clock` modules, never on storage (`tools/check_deps.py` unchanged).
- `sentinel-storage::fundamentals` depends on core only. No new crate, no new dependency, no new SQLite migration, no new DataHub topic.

### 4.13 Cross-Spec Needs, future ports and owners

| ID | Owner | Need | Until it lands |
|---|---|---|---|
| **CS-1** | SPEC-0010 owner (hard dependency) | Verify the corrected connector implements the Tech Lead's date-only rule before branching. Expose explicit source precision if available and retain the test for a true midnight UTC timestamp. | SPEC-0029 passes corrected `known_at` through. Until the upstream correction lands, the implementation is blocked. |
| **CS-2** | SPEC-0025 follow-up | A native bitemporal lookup `resolve_on(valid_on, known_by)` and a public BVMF alias iterator on `RosettaIndex`. | `ListingAliasView::from_snapshot` over the public `RosettaSnapshot` (§4.6.3). |
| **CS-3** | SPEC-0026 amendment (**callback/registration owner**) | Host job `fundamentals_br`: weekly capture of every available DFP/ITR/FCA year archive (a restatement updates the archive of its reference year; unchanged archives are a no-op after the SHA-256 check) plus the cadastro; `normalize_*` in `spawn_blocking`; forward `entity_identifiers` to `link_entity_identifiers`; resolve `unresolved` through `RosettaService` and re-run; write via `FundamentalsStore::write`; emit `HostEvent::DataReady` per dataset; accept a manual B3 portfolio import (path, index, kind, effective date, optional publication date) from the desktop. | Library and tests only; datasets are produced by test wiring. |
| **CS-4** | SPEC-0015 amendment | Accept the superset schemas; add issuer literals `CNPJ:<14>` mapped to `(issuer_scheme, issuer_id)` while `open_data_id` is null; map `quality`/`approx`/`version_gap` into `_quality`; `members()` raises `UniverseIncomplete` unless `allow_incomplete = true`; universe `BR:LISTED` over `br_listing_pit`; LTM parity test with `ttm_at`. | SPEC-0015 keeps `DatasetUnavailable` for these fields. |
| **CS-5** | SPEC-0021/0022/0024 | Read `IDX.IBOV`/`members()` from `index_membership_pit` + `index_snapshots` when present and show the incomplete state; `mkt.heatmap` `shares_out` from `shares_effective_at`. | DEMO fixtures. |
| **CS-6** | SPEC-0014 | Drop `redistributable = false` rows (`index_snapshots`, `index_snapshot_members`) from every export; show `CVM_ATTRIBUTION` next to CVM-derived rows. | Not exported. |
| **CS-7** | Architect | PF-1..PF-5; after merge, update the ledger (datasets have writers; SPEC-0015 "no writer yet" closed for these three plus six new datasets). | — |
| **CS-8** | Human owner | ODbL share-alike posture for derived datasets before any public release (ledger: private and non-commercial now). | Private use only. |

**Future ports (not in this Spec):** FP-1 FRE free float and capital distribution (future BR fundamentals amendment); FP-2 IPE-derived corporate events and splits from B3/CVM notices (P-10 `cvm_events`; SPEC-0004 A-next or a new Spec); FP-3 metric maps for bank and insurer plans; FP-4 SEC EDGAR `fundamentals_pit` writer (P-09; issuer scheme `sec_cik`); FP-5 an official B3 index-data connector if B3 licensing allows (SPEC-0021 "B3 reference files" provider); FP-6 DCF/valuation (P-37); FP-7 factor screens (P-32, SPEC-0015/0017); FP-8 breadth/pairs (P-61, SPEC-0021/0022); FP-9 non-BRL statement FX conversion (SPEC-0015 `fx.close`).

**Open risks recorded in the handoff:** R-A restated history before the first capture is unrecoverable (C3), reported as gaps; R-B FCA horizon of five years limits security-level history (F3); R-C scale inference is empirical (`approx`); R-D B3 portfolio data is user-supplied and non-redistributable; R-E `open_data_id` null live (SPEC-0025 CS-10); R-F PF-5 literals unverified until the Architect checks them.

### 4.14 Merge preconditions

- **To branch:** SPEC-0010 merged on `main` (PR #4 with its review fixes, including the PIT-gap module doc); the SPEC-0025 implementation merged (core `rosetta` types available); SPEC-0003 merged; PF-1..PF-5 done; this Spec `Approved`.
- **To merge:** every §7 criterion PASS with literal outputs in the handoff; the diff limited to §2.1; human stage-gate sign-off. SPEC-0015 and the SPEC-0026 amendment are **not** merge preconditions (soft consumers). Sibling packages (rates, calendars, news) are not preconditions; they share no file with this diff.

---

## 5. Performance & RAM Budget

Measured by ignored release-mode tests (`perf.rs` / `perf_*` in the storage test), because `benches/**` is protected. Fixtures are synthetic and deterministic (seed `20261207`). Ceilings MUST NOT regress by more than +10% once recorded.

- **Composição-do-capital parse** (50,000 synthetic Windows-1252 rows in a ZIP): median **< 40 ms**, peak **< 16 MB**.
- **Statement normalization** (100,000 `CvmStatementRow` → `AccountFact` + metric map + preservation of `known_at`): median **< 60 ms**, peak **< 64 MB**, streaming (never the full uncompressed CSV in one `String`).
- **Quarter/Q4 derivation and version store** (2,000 issuers × 40 quarters × 12 metrics ≈ 960,000 facts, 10% with 2 versions): **< 400 ms**.
- **Writer** (1,000,000 account-fact rows, zstd): **< 2.5 s**, peak **< 256 MB**.
- **Reader** `fundamentals_pit` latest-visible for 5,000 issuers × 12 metrics at one `as_of` (warm, DuckDB `memory_limit = 256 MB`): **p95 < 150 ms**. `members_at` over 10 years of IBOV-shaped snapshots (30 snapshots × 90 members): **p95 < 20 ms**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core fundamentals::
cargo test -p sentinel-providers fundamentals_br::
cargo test -p sentinel-storage --test fundamentals_pit
cargo test --workspace
cargo test --release -p sentinel-core fundamentals::perf -- --ignored --nocapture
cargo test --release -p sentinel-providers fundamentals_br::perf -- --ignored --nocapture
cargo test --release -p sentinel-storage --test fundamentals_pit perf_ -- --ignored --nocapture
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
if git diff --name-only origin/main...HEAD | grep -vE '^(crates/sentinel-core/src/fundamentals/|crates/sentinel-providers/src/fundamentals_br/|crates/sentinel-storage/src/fundamentals/|crates/sentinel-storage/tests/fundamentals_pit\.rs$|\.sentinel/handoff\.json$)'; then echo SCOPE_VIOLATION; exit 1; else echo SCOPE_OK; fi
if grep -rnE 'HttpGateway::new|ReqwestTransport::new|reqwest::' crates/sentinel-providers/src/fundamentals_br; then echo GATEWAY_CONSTRUCTION_FOUND; exit 1; else echo NO_GATEWAY_CONSTRUCTION_OK; fi
for f in crates/sentinel-providers/src/fundamentals_br/fixtures/*; do case "$(basename "$f")" in synthetic_*) grep -q SINTETICA "$f" || { echo "NOT_SYNTHETIC $f"; exit 1; };; *) echo "BAD_FIXTURE_NAME $f"; exit 1;; esac; done; echo SYNTHETIC_FIXTURES_OK
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

**Knowledge time and identity**
- [ ] E1 holds exactly, including the 2018 daylight-saving case and passthrough of a true midnight UTC timestamp even if explicit source precision is absent.
- [ ] No dataset row has a raw ticker in its natural key; a test over every `DatasetSpec.natural_key` asserts it contains no `ticker` column except as the tie-breaker of `entity_map`/`br_listing_pit`, where `figi` or `issuer_id` is also part of the key.
- [ ] `open_data_id` is null in every row written from fixtures with no `OpenDataId` in the Rosetta snapshot (no fabricated id).
- [ ] `ListingAliasView::figi_on` resolves a ticker whose verified alias has `known_at` after `valid_on` (C4 case) and returns `Ambiguous` for two verified FIGIs on the same date.

**Fundamentals**
- [ ] E2 stores A, B and C return exactly the listed values, `NotYetFiled` and `Gap` outcomes in both `LatestKnown` and `FirstReported` modes; no test path returns 950 for store B at `2024-06-28T21:00:00Z`.
- [ ] A silent revision (same version, different content hash) is written with `CaptureTime` basis and `silent_revision = true`; the earlier rows are unchanged.
- [ ] E3 values (Q4 = 290; Q4 2023 versions 300 and 250; TTM 970, 960, 1,000, 1,030; DFC 120/80/130/170; GAMA `fy_fallback`) hold.
- [ ] The metric map emits no canonical metric for a synthetic bank-plan filing whose `3.01` description differs; its account facts are stored.

**Share counts**
- [ ] E4 outcomes (ALFA thousand/EpsCrossCheck, BETA unit, GAMA thousand/Continuity, DELTA unresolved) and E5 effective shares (980,000,000; 490,000,000 twice; `stale = true`) hold; every inferred row has `approx = true`.

**Universe and index membership**
- [ ] E6 intervals, continuity labels, `members_at` results (including `Err(IncompleteSnapshot)` and the S3-not-yet-known case), generation-2 re-materialization and `ingested_before` reproduction hold; a `Preview` never creates an interval.
- [ ] E7 strict outputs hold. If Q2 is approved, the reconstruction outputs hold and no reconstructed row exposes a `valid_to` after `as_of`; if Q2 is refused, `PitReadQuery::listing_reconstruction` does not exist.

**Storage and transport**
- [ ] For every dataset and constructor, the generated SQL contains the bound `known_at <= ?` predicate (asserted on the SQL text); every constructor except `listing_reconstruction` binds it to `as_of`; a look-ahead regression (fact known one nanosecond after `as_of`) returns zero rows for every dataset.
- [ ] Writing the same batch twice produces one file (content-addressed no-op); no existing Parquet file is ever opened for writing.
- [ ] Every `DatasetSpec` schema is a column superset of its SPEC-0015 §4.3 row (asserted for `fundamentals_pit`, `entity_map`, `index_membership_pit`), and reads of >1,000 rows are returned only as Arrow `RecordBatch`/IPC.
- [ ] Reading an absent dataset returns `Ok(vec![])`.

**Hygiene and boundary**
- [ ] Zero live network calls in every test; `fetch_cadastro` is tested with a scripted transport through `HttpGateway::with_transport` and asserts the `cvm_dados_abertos` provider id on the recorded request.
- [ ] §5 ceilings are met; the perf test outputs are pasted literally.
- [ ] `git diff` of every `Cargo.toml`, `Cargo.lock`, `lib.rs`, `build.rs`, `global/**`, `rosetta/**`, `official/**` and `migrations/**` is empty.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!` or locks held across `.await` in production code (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` (including `SCOPE_OK`, `NO_GATEWAY_CONSTRUCTION_OK`, `SYNTHETIC_FIXTURES_OK`) and literal outputs are recorded in `.sentinel/handoff.json`, together with the open risks R-A..R-F.
- [ ] `git diff --name-only` contains zero files outside Section 2.1.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Questions for Human Sign-Off (defaults applied until answered)

- **Q1 — Default version mode.** *Default:* `LatestKnown` (matches SPEC-0015); `FirstReported` is opt-in.
- **Q2 — Listing reconstruction (deviation from storage AGENTS §5).** Should `br_listing_pit` offer the opt-in `ValidTimeReconstruction` read (knowledge cutoff later than `as_of`, listing existence only, flagged `reconstructed`)? Without it, the BR universe is empty before Sentinel's first capture of the cadastro and before the FCA horizon. *Default until answered:* `Strict` only; the reconstruction constructor is not implemented. Fundamentals, share counts and index membership are always strict.
- **Q3 — Index knowledge time without a declared publication date.** *Default:* `EffectiveDateFloor`. Alternative: require a declared publication date for every import.
- **Q4 — Thresholds.** *Default:* scale tolerance 10%, continuity band [0.5, 2.0], staleness 200 days, weight-sum band ±0.5 pp.
- **Q5 — Bank and insurer metric maps.** *Default:* raw account facts only in v1 (FP-3).
- **Q6 — ODbL share-alike for derived datasets.** *Default:* private, non-commercial use only until the license posture is revisited before public release (CS-8).
